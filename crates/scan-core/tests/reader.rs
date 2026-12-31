//! Readers that are programs of their own, played by shell scripts, and Tesseract
//! behind the same interface. Needs tesseract (eng) and bubblewrap, and fails without.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use image::{GrayImage, Luma, Rgb, RgbImage};
use scan_core::edit::Page;
use scan_core::ocr::{OcrError, Tesseract, Word};
use scan_core::reader::{Answer, External, Reader, Request, WithFallback, installed};
use scan_core::testpage::{Spec, make};

/// A reader in `folder` that runs `body` as a shell script.
fn script(folder: &Path, body: &str) -> External {
    let program = folder.join("read.sh");
    fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let reader = External::new(
        "Made up".into(),
        folder.to_path_buf(),
        vec!["./read.sh".into()],
        false,
    );
    assert!(reader.sandbox.is_some(), "bubblewrap is needed");
    reader
}

fn read(reader: &dyn Reader) -> Result<scan_core::reader::Answer, OcrError> {
    let picture = GrayImage::from_pixel(200, 100, Luma([255]));
    reader.read(&Request {
        picture: &picture,
        dpi: 150,
        languages: &["eng".into()],
        cancel: None,
    })
}

const ONE_WORD: &str = r#"{"version":1,"orientation":2,"words":[{"left":10,"top":20,"width":500,"height":30,"text":"orchard","line":4,"confidence":0.5}]}"#;

fn says(answer: &str) -> String {
    format!("cat >/dev/null\ncat <<'END'\n{answer}\nEND")
}

#[test]
fn a_reader_that_crashes_is_said_to_have_failed() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        read(&script(dir.path(), "exit 3")),
        Err(OcrError::Failed(3))
    );
    let signal = read(&script(dir.path(), "kill -SEGV $$"));
    assert!(matches!(signal, Err(OcrError::Failed(_))), "{signal:?}");
}

#[test]
fn a_reader_that_hangs_is_stopped_with_all_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let mut reader = script(dir.path(), "sleep 30 &\nsleep 30");
    reader.limit = Duration::from_millis(400);
    let started = Instant::now();
    assert_eq!(read(&reader), Err(OcrError::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn an_answer_that_makes_no_sense_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        "not json".to_string(),
        ONE_WORD.replace(r#""version":1"#, r#""version":2"#),
        ONE_WORD.replace(r#""left":10"#, r#""left":200"#),
    ];
    for answer in cases {
        assert_eq!(
            read(&script(dir.path(), &says(&answer))),
            Err(OcrError::Malformed),
            "{answer}"
        );
    }
}

#[test]
fn a_reader_sees_no_files_of_ours_and_no_network() {
    let ours = tempfile::tempdir().unwrap();
    let file = ours.path().join("private");
    fs::write(&file, "private").unwrap();
    let dir = tempfile::tempdir().unwrap();
    // The interfaces in /proc/net/dev are those of the network it is in; a sandbox of
    // its own has only the loopback after the two lines of headings.
    let body = format!(
        "cat >/dev/null\n[ -e '{}' ] && exit 4\n[ $(wc -l </proc/net/dev) -gt 3 ] && exit 5\n\
         cat <<'END'\n{ONE_WORD}\nEND",
        file.display()
    );
    let mut reader = script(dir.path(), &body);
    assert!(read(&reader).is_ok());
    let here = fs::read_to_string("/proc/net/dev").unwrap().lines().count();
    assert!(here > 3, "this computer has a network to keep it from");
    reader.sends_pages = true;
    assert_eq!(read(&reader), Err(OcrError::Failed(5)));
}

fn manifest(folder: &Path, name: &str, sends_pages: &str) {
    let text = format!(
        r#"{{"protocol":1,"name":"{name}","version":"1","license":"MIT","languages":["eng"],"command":["./x"]{sends_pages}}}"#
    );
    fs::write(folder.join(format!("{name}.json")), text).unwrap();
}

#[test]
fn readers_are_found_and_those_that_ask_are_off() {
    let system = tempfile::tempdir().unwrap();
    let own = tempfile::tempdir().unwrap();
    manifest(system.path(), "local", r#","sends_pages":false"#);
    manifest(system.path(), "cloud", r#","sends_pages":true"#);
    manifest(own.path(), "mine", r#","sends_pages":false"#);
    // Taken already, the built in name, and nothing said about sending.
    manifest(own.path(), "local", r#","sends_pages":false"#);
    manifest(own.path(), "tesseract", r#","sends_pages":false"#);
    manifest(own.path(), "silent", "");
    fs::write(own.path().join("broken.json"), "{").unwrap();
    let found = installed(system.path(), own.path());
    let names: Vec<(&str, bool, bool)> = found
        .iter()
        .map(|r| (r.id.as_str(), r.own, r.asks()))
        .collect();
    assert_eq!(
        names,
        [
            ("cloud", false, true),
            ("local", false, false),
            ("mine", true, true)
        ]
    );

    let mine = &found[2];
    let mut on = BTreeMap::new();
    assert!(!mine.may_read(&on));
    on.insert("mine".to_string(), mine.stamp.clone());
    assert!(mine.may_read(&on));
    assert!(found[1].may_read(&on));
    // Turned on as it was, not as it has become.
    manifest(own.path(), "mine", r#","sends_pages":true"#);
    assert!(!installed(system.path(), own.path())[2].may_read(&on));
}

#[test]
fn tesseract_reads_in_place_of_a_reader_that_fails_and_it_is_asked_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut chosen = script(dir.path(), "sleep 30");
    chosen.limit = Duration::from_millis(700);
    let tesseract = Tesseract::default();
    let mut page = Page::new(make(&Spec::default()).image, 300);
    let alone = page.words(&tesseract).unwrap();
    let both = WithFallback::new(Some(&chosen), &tesseract);
    assert_eq!(both.failed(), None);
    assert_eq!(page.words(&both).unwrap(), alone);
    assert_eq!(both.failed(), Some("Made up"));
    let again = Instant::now();
    let mut small = GrayImage::from_pixel(20, 20, Luma([255]));
    small.put_pixel(0, 0, Luma([0]));
    let _ = both.read(&Request {
        picture: &small,
        dpi: 150,
        languages: &["eng".into()],
        cancel: None,
    });
    assert!(again.elapsed() < Duration::from_millis(600));
}

/// What `tesseract` prints for the picture, asked without this crate: its words, each
/// as left, top, width, height, text and line.
/// A word's left, top, width, height, text, and its block, paragraph and line.
type Row = (u32, u32, u32, u32, String, (u32, u32, u32));

fn by_hand(gray: &GrayImage, dpi: u32) -> Vec<Row> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("page.pgm");
    let mut pgm = format!("P5\n{} {}\n255\n", gray.width(), gray.height()).into_bytes();
    pgm.extend_from_slice(gray.as_raw());
    fs::write(&path, pgm).unwrap();
    let out = Command::new("tesseract")
        .arg(&path)
        .args(["stdout", "-l", "eng", "--dpi", &dpi.to_string(), "tsv"])
        .env("OMP_THREAD_LIMIT", "1")
        .stderr(Stdio::null())
        .output()
        .expect("tesseract");
    assert!(out.status.success());
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 12 || f[0] != "5" || f[11].trim().is_empty() {
                return None;
            }
            let n = |i: usize| f[i].parse::<u32>().unwrap();
            let text = f[11].to_string();
            Some((n(6), n(7), n(8), n(9), text, (n(2), n(3), n(4))))
        })
        .collect()
}

#[test]
fn tesseract_behind_the_interface_reads_as_it_does_by_hand() {
    let spec = Spec::default();
    let tesseract = Tesseract::default();
    let made = make(&spec);
    let gray = scan_core::plane::luma(&made.image);
    let words = tesseract
        .read(&Request {
            picture: &gray,
            dpi: spec.dpi,
            languages: &tesseract.languages(),
            cancel: None,
        })
        .unwrap()
        .words;
    let ours: Vec<_> = words
        .into_iter()
        .map(|w| (w.left, w.top, w.width, w.height, w.text, w.line))
        .collect();
    assert_eq!(ours, by_hand(&gray, spec.dpi));
}

/// Keeps the pictures it is given, and reads more words off a black and white one.
struct Spy {
    seen: RefCell<Vec<GrayImage>>,
    again: bool,
}

impl Reader for Spy {
    fn read(&self, request: &Request<'_>) -> Result<Answer, OcrError> {
        self.seen.borrow_mut().push(request.picture.clone());
        let black_and_white = request.picture.pixels().all(|p| p[0] == 0 || p[0] == 255);
        // The first word covers the upper stripe of `paper`.
        let word = |line| Word {
            left: 100,
            top: 100,
            width: 300,
            height: 10,
            text: "orchard".into(),
            line: (1, 1, line),
            confidence: 0.9,
        };
        Ok(Answer {
            words: (0..if black_and_white { 2 } else { 1 }).map(word).collect(),
            orientation: None,
        })
    }

    fn languages(&self) -> Vec<String> {
        vec!["eng".into()]
    }

    fn second_look(&self) -> bool {
        self.again
    }
}

/// White paper with a stripe of print, and when `missed` a second one that no word of
/// the first reading covers.
fn paper(missed: bool) -> Page {
    let image = RgbImage::from_fn(600, 800, |x, y| {
        let line = (100..110).contains(&y) || (missed && (400..410).contains(&y));
        Rgb([if line && (100..400).contains(&x) {
            60
        } else {
            240
        }; 3])
    });
    Page::new(image, 150)
}

fn read_by(missed: bool, again: bool) -> (usize, Vec<GrayImage>) {
    let spy = Spy {
        seen: RefCell::default(),
        again,
    };
    let words = paper(missed).words(&spy).unwrap().len();
    (words, spy.seen.into_inner())
}

#[test]
fn print_left_unread_is_read_again_and_the_better_reading_kept() {
    let (words, seen) = read_by(true, true);
    assert_eq!((words, seen.len()), (2, 2));
    assert_eq!(seen[0].get_pixel(200, 405)[0], 60);
    // Only for a reader that asks for it.
    let (words, seen) = read_by(true, false);
    assert_eq!((words, seen.len()), (1, 1));
}
