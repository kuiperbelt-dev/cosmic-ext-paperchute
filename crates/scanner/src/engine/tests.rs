use std::collections::HashMap;
use std::time::Duration;

use scan_core::look::Picture;
use scan_core::reader::External;
use scan_core::testpage::{Spec, make};

use super::*;
use crate::store::Limits;

struct Rig {
    engine: Engine,
    events: mpsc::Receiver<Event>,
    dir: tempfile::TempDir,
}

fn rig(limits: Limits) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("kept"), limits).unwrap();
    let (send, events) = mpsc::channel();
    let engine = Engine::start(store, 1, move |e| {
        let _ = send.send(e);
    });
    Rig {
        engine,
        events,
        dir,
    }
}

impl Rig {
    /// Made-up scans as PNG files at 75 dpi.
    fn pictures(&self, count: u64) -> Vec<PathBuf> {
        (0..count)
            .map(|n| {
                let made = make(&Spec {
                    seed: n + 1,
                    dpi: 100,
                    lid: scan_core::testpage::Lid::Dark,
                    ..Spec::default()
                });
                let path = self.dir.path().join(format!("{n}.png"));
                let png = export::png(&Picture::Color(made.image), 100).unwrap();
                fs::write(&path, png).unwrap();
                path
            })
            .collect()
    }

    fn until<T>(&self, mut take: impl FnMut(Event) -> Option<T>) -> T {
        loop {
            let event = self
                .events
                .recv_timeout(Duration::from_secs(60))
                .expect("an event");
            if let Some(found) = take(event) {
                return found;
            }
        }
    }

    fn cleaned(&self, count: usize) -> HashMap<PageId, Cleaned> {
        let mut all = HashMap::new();
        self.until(|e| {
            if let Event::Cleaned(id, c) = e {
                all.insert(id, *c);
            }
            (all.len() == count).then_some(())
        });
        all
    }

    fn save(&self, job: SaveJob) -> Result<Vec<PathBuf>, SaveFailure> {
        self.engine.save(job);
        self.until(|e| match e {
            Event::Saved(done) => Some(done.map(|w| w.files)),
            _ => None,
        })
    }
}

fn job(rig: &Rig, cleaned: &Cleaned, pages: usize, format: Format) -> SaveJob {
    let page = SavePage {
        file: cleaned.file.clone(),
        dpi: cleaned.dpi,
        edit: PageEdit::default(),
    };
    SaveJob {
        pages: vec![page; pages],
        format,
        name: "out".into(),
        folder: rig.dir.path().join("to"),
        replace: false,
        quality: 80,
        reader: None,
    }
}

#[test]
fn places_are_made_in_order_and_each_page_is_cleaned_and_kept() {
    let rig = rig(Limits::default());
    let mut files = rig.pictures(3);
    let text = rig.dir.path().join("notes.txt");
    fs::write(&text, "not a picture").unwrap();
    files.insert(1, text);
    rig.engine.open(files, 0, 0);
    let (mut troubles, mut waiting) = (Vec::new(), Vec::new());
    rig.until(|e| match e {
        Event::Trouble(t) => {
            troubles.push(t);
            None
        }
        Event::Waiting(ids) => {
            waiting = ids;
            Some(())
        }
        _ => None,
    });
    assert_eq!(troubles, [Trouble::Unreadable("notes.txt".into())]);
    assert_eq!(waiting, [1, 2, 3]);
    let cleaned = rig.cleaned(3);
    for c in cleaned.values() {
        assert_eq!((c.dpi, c.blank), (100, false));
        assert!(c.found.is_some(), "{c:?}");
        assert!(rig.engine.store().path(&c.file).is_file());
    }
}

#[test]
fn pages_past_the_limit_are_left_out() {
    let rig = rig(Limits {
        pages: 2,
        ..Limits::default()
    });
    rig.engine.open(rig.pictures(3), 1, 0);
    let mut too_many = false;
    let waiting = rig.until(|e| match e {
        Event::Trouble(Trouble::TooManyPages) => {
            too_many = true;
            None
        }
        Event::Waiting(ids) => Some(ids),
        _ => None,
    });
    assert!(too_many);
    assert_eq!(waiting.len(), 1);
}

#[test]
fn a_document_is_saved_whole_and_never_over_a_file_unasked() {
    let rig = rig(Limits::default());
    rig.engine.open(rig.pictures(1), 0, 0);
    let cleaned = rig.cleaned(1)[&1].clone();
    let written = rig
        .save(job(&rig, &cleaned, 2, Format::SearchablePdf))
        .unwrap();
    assert_eq!(written, [rig.dir.path().join("to/out.pdf")]);
    let text = std::process::Command::new("pdftotext")
        .arg(&written[0])
        .arg("-")
        .output()
        .unwrap();
    // Both pages carry the words of the made-up page.
    let text = String::from_utf8_lossy(&text.stdout).into_owned();
    assert_eq!(text.matches('\u{c}').count(), 2, "{text}");
    assert!(text.split_whitespace().count() > 100, "{text}");

    let first = fs::read(&written[0]).unwrap();
    let again = rig.save(job(&rig, &cleaned, 1, Format::Pdf)).unwrap();
    assert_eq!(again, [rig.dir.path().join("to/out (1).pdf")]);
    assert_eq!(fs::read(&written[0]).unwrap(), first);
    let pictures = rig.save(job(&rig, &cleaned, 2, Format::Jpeg)).unwrap();
    assert_eq!(
        pictures,
        ["to/out-1.jpg", "to/out-2.jpg"].map(|f| rig.dir.path().join(f))
    );
}

/// A document of one page as cleaning left it, unturned and uncropped.
fn document_of(cleaned: &Cleaned) -> Document {
    let page = crate::doc::Page {
        file: cleaned.file.clone(),
        dpi: cleaned.dpi,
        ready: true,
        ..crate::doc::Page::waiting(1)
    };
    Document::new(vec![page], false)
}

#[test]
fn the_words_of_a_page_are_read_before_it_is_saved() {
    let rig = rig(Limits::default());
    rig.engine.open(rig.pictures(1), 0, 0);
    let cleaned = rig.cleaned(1)[&1].clone();
    let store = rig.engine.store();
    assert_eq!(store.text(&cleaned.file), None);
    rig.engine.keep(document_of(&cleaned));
    let start = std::time::Instant::now();
    let read = loop {
        if let Some(read) = store.text(&cleaned.file) {
            break read;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "never read");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(read.words.len() > 50, "{}", read.words.len());
    assert!(!read.fell_back);
}

#[test]
fn a_text_file_holds_the_words_of_every_page() {
    let rig = rig(Limits::default());
    rig.engine.open(rig.pictures(1), 0, 0);
    let cleaned = rig.cleaned(1)[&1].clone();
    let job = job(&rig, &cleaned, 2, Format::Text);
    let word = |text: &str, line| scan_core::ocr::Word {
        left: 0,
        top: 0,
        width: 1,
        height: 1,
        text: text.into(),
        line: (1, 1, line),
        confidence: 1.0,
    };
    let planted = Text {
        key: text::key(&job.pages[0], None, &["eng".into()]),
        fell_back: false,
        words: vec![word("two", 1), word("lines", 2)],
    };
    rig.engine
        .store()
        .keep_text(&cleaned.file, &planted)
        .unwrap();
    let saved = rig.save(job).unwrap();
    assert_eq!(saved, [rig.dir.path().join("to/out.txt")]);
    assert_eq!(
        fs::read_to_string(&saved[0]).unwrap(),
        "two\nlines\n\ntwo\nlines\n"
    );
}

#[test]
fn a_failed_save_leaves_nothing_behind() {
    let rig = rig(Limits::default());
    rig.engine.open(rig.pictures(1), 0, 0);
    let cleaned = rig.cleaned(1)[&1].clone();
    let mut pages = job(&rig, &cleaned, 2, Format::Png);
    pages.pages[1].file = "gone.png".into();
    assert_eq!(rig.save(pages), Err(SaveFailure::Page));
    assert_eq!(fs::read_dir(rig.dir.path().join("to")).unwrap().count(), 0);
}

#[test]
fn a_picture_is_made_a_common_size_only_when_it_states_its_resolution() {
    let rig = rig(Limits::default());
    // An A5 sheet at 100 dpi on a dark lid, saved with and without its resolution.
    let made = make(&Spec {
        dpi: 100,
        paper_mm: (148.0, 210.0),
        lid: scan_core::testpage::Lid::Dark,
        // The lid around it makes the picture as long as A4, so that the guess is right.
        bed_margin: Some(0.207),
        ..Spec::default()
    });
    let stated = rig.dir.path().join("stated.png");
    let png = export::png(&Picture::Color(made.image.clone()), 100).unwrap();
    fs::write(&stated, png).unwrap();
    let unstated = rig.dir.path().join("unstated.png");
    made.image.save(&unstated).unwrap();
    rig.engine.open(vec![stated, unstated], 0, 0);
    let cleaned = rig.cleaned(2);
    let size = |id: PageId| cleaned[&id].fit.map(|f| f.size);
    assert_eq!(size(1), Some(scan_core::sizing::Size::A5), "{cleaned:?}");
    assert_eq!(size(2), None, "{cleaned:?}");
}

#[test]
fn a_reader_that_fails_leaves_the_text_to_tesseract_and_is_named() {
    let rig = rig(Limits::default());
    rig.engine.open(rig.pictures(1), 0, 0);
    let cleaned = rig.cleaned(1);
    let mut job = job(
        &rig,
        cleaned.values().next().unwrap(),
        2,
        Format::SearchablePdf,
    );
    job.reader = Some(External::new(
        "Broken".into(),
        rig.dir.path().to_path_buf(),
        vec!["false".into()],
        false,
    ));
    rig.engine.save(job);
    let written = rig
        .until(|e| match e {
            Event::Saved(done) => Some(done),
            _ => None,
        })
        .unwrap();
    assert_eq!(written.fell_back.as_deref(), Some("Broken"));
    assert_eq!(written.unread, 0);
    let text = std::process::Command::new("pdftotext")
        .arg(&written.files[0])
        .arg("-")
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&text.stdout)
            .split_whitespace()
            .count()
            > 50
    );
}
