//! Tesseract, started as a separate program at low priority and with a time
//! limit. Recognized text is handed back and never logged.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use image::{GrayImage, RgbImage, imageops};
use serde::{Deserialize, Serialize};

use crate::child::{self, Ended};
use crate::plane;
use crate::reader::{Answer, Reader, Request};

#[derive(Debug, Clone, PartialEq)]
pub enum OcrError {
    /// Tesseract or its language data is not installed.
    Unavailable,
    TimedOut,
    Failed(i32),
    /// An add-on reader wrote more than is taken.
    TooMuch,
    /// An add-on reader's answer made no sense.
    Malformed,
    /// Stopped because what it was read for is no longer wanted.
    Canceled,
}

impl From<Ended> for OcrError {
    fn from(ended: Ended) -> OcrError {
        match ended {
            Ended::NotStarted | Ended::Failed(126 | 127) => OcrError::Unavailable,
            Ended::TimedOut => OcrError::TimedOut,
            Ended::Failed(code) => OcrError::Failed(code),
            Ended::TooMuch => OcrError::TooMuch,
            Ended::Canceled => OcrError::Canceled,
        }
    }
}

impl std::fmt::Display for OcrError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OcrError::Unavailable => write!(f, "the text reader is not installed"),
            OcrError::TimedOut => write!(f, "the text reader took too long"),
            OcrError::Failed(code) => write!(f, "the text reader failed with code {code}"),
            OcrError::TooMuch => write!(f, "the text reader wrote too much"),
            OcrError::Malformed => write!(f, "the text reader's answer made no sense"),
            OcrError::Canceled => write!(f, "reading the text was canceled"),
        }
    }
}

impl std::error::Error for OcrError {}

/// A recognized word and its box in pixels of the picture it was read from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
    pub text: String,
    /// Block, paragraph and line, the same for words that share a line.
    pub line: (u32, u32, u32),
    /// How sure the reader is of it, from 0 to 1.
    pub confidence: f32,
}

/// Tesseract's names for languages and their own names, by the start of a locale's name.
const LANGUAGES: [(&str, &str, &str); 24] = [
    ("zh_TW", "chi_tra", "繁體中文"),
    ("zh", "chi_sim", "简体中文"),
    ("cs", "ces", "Čeština"),
    ("da", "dan", "Dansk"),
    ("de", "deu", "Deutsch"),
    ("el", "ell", "Ελληνικά"),
    ("en", "eng", "English"),
    ("es", "spa", "Español"),
    ("fi", "fin", "Suomi"),
    ("fr", "fra", "Français"),
    ("hu", "hun", "Magyar"),
    ("it", "ita", "Italiano"),
    ("ja", "jpn", "日本語"),
    ("ko", "kor", "한국어"),
    ("nb", "nor", "Norsk"),
    ("nl", "nld", "Nederlands"),
    ("nn", "nor", "Norsk"),
    ("pl", "pol", "Polski"),
    ("pt", "por", "Português"),
    ("ro", "ron", "Română"),
    ("ru", "rus", "Русский"),
    ("sv", "swe", "Svenska"),
    ("tr", "tur", "Türkçe"),
    ("uk", "ukr", "Українська"),
];

/// What tesseract is asked to read: the languages of these locales that are `installed`,
/// in their order, and English, as `deu+eng`.
fn languages_for(locales: &[String], installed: &[&str]) -> String {
    let mut chosen: Vec<&str> = Vec::new();
    for locale in locales {
        let code = LANGUAGES
            .iter()
            .find(|(start, ..)| locale.starts_with(start))
            .map(|&(_, code, _)| code);
        if let Some(code) = code.filter(|c| installed.contains(c) && !chosen.contains(c)) {
            chosen.push(code);
        }
    }
    if !chosen.contains(&"eng") {
        chosen.push("eng");
    }
    chosen.join("+")
}

/// A language Tesseract can also read: its name for it, and the language's own.
pub type Language = (&'static str, &'static str);

/// The `installed` languages that are not among those `read`.
fn others(installed: &[&str], read: &str) -> Vec<Language> {
    let mut others: Vec<Language> = Vec::new();
    for &(_, code, name) in &LANGUAGES {
        let new = !read.split('+').any(|c| c == code) && !others.iter().any(|o| o.0 == code);
        if new && installed.contains(&code) {
            others.push((code, name));
        }
    }
    others.sort_by_key(|o| o.1);
    others
}

/// The locales the desktop's words are in, the first wanted first.
fn locales() -> Vec<String> {
    let set = |name| std::env::var(name).ok().filter(|v: &String| !v.is_empty());
    let main = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(set);
    let listed = set("LANGUAGE").unwrap_or_default();
    let listed = listed.split(':').filter(|l| !l.is_empty());
    listed.map(str::to_owned).chain(main).collect()
}

/// The words as text: a line break where the page has one, and an empty line between
/// paragraphs.
pub fn text(words: &[Word]) -> String {
    let mut out = String::new();
    let mut before: Option<(u32, u32, u32)> = None;
    for word in words {
        if let Some(line) = before {
            out.push_str(if line == word.line {
                " "
            } else if (line.0, line.1) == (word.line.0, word.line.1) {
                "\n"
            } else {
                "\n\n"
            });
        }
        out.push_str(&word.text);
        before = Some(word.line);
    }
    out
}

/// What a closer look at a page says of which way up it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closer {
    /// The quarter turns clockwise that set it upright.
    Turn(u8),
    /// It has words, too few or too evenly spread to go by.
    Unsure,
    /// Not a word is read in any direction.
    NoWords,
}

#[derive(Debug, Clone)]
pub struct Tesseract {
    pub program: PathBuf,
    pub language: String,
    pub limit: Duration,
}

impl Default for Tesseract {
    fn default() -> Tesseract {
        Tesseract {
            program: "tesseract".into(),
            language: "eng".into(),
            limit: Duration::from_secs(60),
        }
    }
}

/// Output above this is refused.
const MOST: u64 = 16 * 1024 * 1024;
/// Longer side of the picture used to tell which way up a page is.
const ORIENTATION_SIDE: u32 = 2000;
/// Tesseract's orientation confidence from which a turn is believed.
const ORIENTATION_SURE: f32 = 2.0;
/// Longer side of the picture read in all four directions.
const SECOND_SIDE: u32 = 1700;
/// Tesseract's confidence in a word, above which it counts.
const WORD_SURE: f32 = 70.0;
const FEWEST_WORDS: u32 = 5;
const AHEAD: u32 = 3;

impl Tesseract {
    /// Reading the languages of the desktop, as far as they are installed, and the other
    /// installed ones it could read too.
    pub fn for_desktop() -> (Tesseract, Vec<Language>) {
        let usual = Tesseract::default();
        let listed = std::process::Command::new(&usual.program)
            .arg("--list-langs")
            .output();
        let listed = listed.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let listed = listed.unwrap_or_default();
        let installed: Vec<&str> = listed.lines().map(str::trim).collect();
        let language = languages_for(&locales(), &installed);
        let others = others(&installed, &language);
        (Tesseract { language, ..usual }, others)
    }

    /// Reading these languages too.
    pub fn also<'a>(&self, codes: impl Iterator<Item = &'a str>) -> Tesseract {
        let mut language = self.language.clone();
        for code in codes {
            language.push('+');
            language.push_str(code);
        }
        Tesseract {
            language,
            ..self.clone()
        }
    }

    /// Feeds the picture to tesseract and returns what it printed.
    fn run(
        &self,
        gray: &GrayImage,
        args: &[&str],
        cancel: Option<&AtomicBool>,
    ) -> Result<String, OcrError> {
        if !self.installed() {
            return Err(OcrError::Unavailable);
        }
        let mut command = child::held();
        command
            .args(["nice", "-n", "10"])
            .arg(&self.program)
            .args(["stdin", "stdout"])
            .args(args)
            // One thread: its own threading costs more than it gains.
            .env("OMP_THREAD_LIMIT", "1");
        let mut picture = format!("P5\n{} {}\n255\n", gray.width(), gray.height()).into_bytes();
        picture.extend_from_slice(gray.as_raw());
        let out = child::run(command, &picture, self.limit, MOST, cancel)?;
        String::from_utf8(out).map_err(|_| OcrError::Malformed)
    }

    fn installed(&self) -> bool {
        if self.program.components().count() > 1 {
            return self.program.is_file();
        }
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|d| d.join(&self.program).is_file())
        })
    }

    /// The quarter turns clockwise that set the page upright, or `None` when the
    /// page does not say clearly enough.
    pub fn upright(&self, image: &RgbImage) -> Result<Option<u8>, OcrError> {
        let gray = seen(image, ORIENTATION_SIDE);
        let out = match self.run(&gray, &["--psm", "0"], None) {
            Ok(out) => out,
            // Tesseract gives up with an error on a page with next to no text.
            Err(OcrError::Failed(1)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let value = |name: &str| {
            out.lines()
                .find_map(|l| l.strip_prefix(name))
                .and_then(|v| v.trim().parse::<f32>().ok())
        };
        Ok(match (value("Rotate:"), value("Orientation confidence:")) {
            (Some(degrees), Some(sure)) if sure >= ORIENTATION_SURE => {
                Some((degrees as u32 / 90 % 4) as u8)
            }
            _ => None,
        })
    }

    /// What is read of the page turned by each number of quarter turns clockwise: the
    /// words of three letters or more that tesseract is fairly sure of.
    pub fn words_each_way(&self, image: &RgbImage) -> Result<[u32; 4], OcrError> {
        let mut gray = seen(image, SECOND_SIDE);
        let mut read = [0; 4];
        for (turn, count) in read.iter_mut().enumerate() {
            if turn > 0 {
                gray = imageops::rotate90(&gray);
            }
            let out = match self.run(&gray, &["-l", &self.language, "--psm", "11", "tsv"], None) {
                Ok(out) => out,
                Err(OcrError::Failed(1)) => continue,
                Err(e) => return Err(e),
            };
            *count = telling_words(&out);
        }
        Ok(read)
    }

    /// As `upright`, for a page that did not say: it is read in all four directions,
    /// and turned only to one that clearly has more to say than any other.
    pub fn upright_by_words(&self, image: &RgbImage) -> Result<Closer, OcrError> {
        Ok(judge_words(self.words_each_way(image)?))
    }

    /// The words on an upright page.
    pub fn words(&self, image: &RgbImage, dpi: u32) -> Result<Vec<Word>, OcrError> {
        let request = Request {
            picture: &plane::luma(image),
            dpi,
            languages: &self.languages(),
            cancel: None,
        };
        Ok(self.read(&request)?.words)
    }
}

impl Reader for Tesseract {
    fn read(&self, request: &Request<'_>) -> Result<Answer, OcrError> {
        let dpi = request.dpi.to_string();
        let languages = request.languages.join("+");
        let args = ["-l", &languages, "--dpi", &dpi, "tsv"];
        Ok(Answer {
            words: parse_tsv(&self.run(request.picture, &args, request.cancel)?),
            orientation: None,
        })
    }

    fn languages(&self) -> Vec<String> {
        self.language.split('+').map(str::to_owned).collect()
    }

    // It passes over light print and whole parts of shaded paper, and does not say so.
    fn second_look(&self) -> bool {
        true
    }
}

/// A word's confidence from which it counts for a reading rather than against it.
const READ_SURE: f32 = 0.7;

/// What a reading is worth beside another of the same page: the words it is fairly sure
/// of, less those it is not. Confidence alone says nothing of words that were missed.
pub fn worth(words: &[Word]) -> i64 {
    words
        .iter()
        .map(|w| if w.confidence >= READ_SURE { 1 } else { -1 })
        .sum()
}

/// How much of the ink on the black and white rendering lies outside every word that was
/// read, from 0 to 1. Print a reader passed over shows up here; its confidence in the
/// words it did give says nothing of it.
pub fn unread(flat: &GrayImage, words: &[Word]) -> f32 {
    let mut left: Vec<bool> = flat.pixels().map(|p| p[0] < 128).collect();
    let ink = left.iter().filter(|&&l| l).count();
    let (width, height) = flat.dimensions();
    for word in words {
        // Boxes sit tight; the edges of letters reach a little past them.
        let grow = word.height / 4;
        let across = word.left.saturating_sub(grow)..(word.left + word.width + grow).min(width);
        for y in word.top.saturating_sub(grow)..(word.top + word.height + grow).min(height) {
            let row = (y * width) as usize;
            if !across.is_empty() {
                left[row + across.start as usize..row + across.end as usize].fill(false);
            }
        }
    }
    left.iter().filter(|&&l| l).count() as f32 / ink.max(1) as f32
}

/// The page as its turn is judged from it, no longer than `side`.
fn seen(image: &RgbImage, side: u32) -> GrayImage {
    // Of a long sheet the middle is enough, and made small as a whole its print is lost.
    let (width, height) = image.dimensions();
    let (w, h) = (width.min(2 * height), height.min(2 * width));
    let gray = if (w, h) == (width, height) {
        plane::luma(image)
    } else {
        let part = imageops::crop_imm(image, (width - w) / 2, (height - h) / 2, w, h);
        plane::luma(&part.to_image())
    };
    let (w, h, _) = plane::fit(w, h, side);
    plane::shrink_gray(&gray, w, h)
}

/// How many words in tesseract's TSV output speak for the page lying as it was read.
fn telling_words(tsv: &str) -> u32 {
    let telling = |line: &&str| {
        let f: Vec<&str> = line.split('\t').collect();
        f.len() >= 12
            && f[0] == "5"
            && f[10].parse::<f32>().is_ok_and(|sure| sure > WORD_SURE)
            && f[11].chars().filter(|c| c.is_alphabetic()).count() >= 3
    };
    tsv.lines().filter(telling).count() as u32
}

/// Turns to the one direction that has at least `FEWEST_WORDS`, and `AHEAD` times as
/// many as any other. `read[n]` is of the page turned by `n` quarter turns.
fn judge_words(read: [u32; 4]) -> Closer {
    let mut order = [0, 1, 2, 3];
    order.sort_by_key(|&turn| std::cmp::Reverse(read[turn]));
    let (best, next) = (read[order[0]], read[order[1]]);
    if best == 0 {
        Closer::NoWords
    } else if best >= FEWEST_WORDS && best >= AHEAD * next {
        Closer::Turn(order[0] as u8)
    } else {
        Closer::Unsure
    }
}

/// The words of tesseract's TSV output.
fn parse_tsv(tsv: &str) -> Vec<Word> {
    tsv.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 12 || f[0] != "5" || f[11].trim().is_empty() {
                return None;
            }
            let n = |i: usize| f[i].parse::<u32>().ok();
            Some(Word {
                left: n(6)?,
                top: n(7)?,
                width: n(8)?,
                height: n(9)?,
                text: f[11].to_string(),
                line: (n(2)?, n(3)?, n(4)?),
                confidence: f[10]
                    .parse::<f32>()
                    .map_or(0.0, |c| (c / 100.0).clamp(0.0, 1.0)),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn words_are_read_from_the_table() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
            4\t1\t1\t1\t1\t0\t10\t20\t300\t40\t-1\t\n\
            5\t1\t1\t1\t1\t1\t10\t22\t90\t30\t96\tgreen\n\
            5\t1\t2\t1\t3\t1\t120\t24\t80\t28\t91.0\triver\n\
            5\t1\t2\t1\t3\t2\t210\t24\t5\t28\t-1\t \n";
        let words = parse_tsv(tsv);
        assert_eq!(words.len(), 2);
        assert_eq!(
            words[0],
            Word {
                left: 10,
                top: 22,
                width: 90,
                height: 30,
                text: "green".into(),
                line: (1, 1, 1),
                confidence: 0.96
            }
        );
        assert_eq!(words[1].line, (2, 1, 3));
    }

    #[test]
    fn only_a_direction_that_clearly_wins_turns_the_page() {
        assert_eq!(judge_words([1, 0, 12, 2]), Closer::Turn(2));
        assert_eq!(judge_words([0, 5, 0, 1]), Closer::Turn(1));
        // Too few words to go by.
        assert_eq!(judge_words([0, 4, 0, 0]), Closer::Unsure);
        // Three times the next, and one word short of it.
        assert_eq!(judge_words([15, 0, 5, 0]), Closer::Turn(0));
        assert_eq!(judge_words([14, 0, 5, 0]), Closer::Unsure);
        assert_eq!(judge_words([9, 9, 0, 0]), Closer::Unsure);
        assert_eq!(judge_words([0, 0, 1, 0]), Closer::Unsure);
        assert_eq!(judge_words([0; 4]), Closer::NoWords);
    }

    #[test]
    fn canceling_stops_tesseract() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("slow");
        std::fs::write(&program, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let t = Tesseract {
            program,
            ..Tesseract::default()
        };
        let cancel = AtomicBool::new(true);
        let page = GrayImage::from_pixel(50, 50, image::Luma([255]));
        let started = Instant::now();
        let answer = t.read(&Request {
            picture: &page,
            dpi: 150,
            languages: &t.languages(),
            cancel: Some(&cancel),
        });
        assert_eq!(answer, Err(OcrError::Canceled));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_program_that_hangs_is_stopped() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("slow");
        std::fs::write(&program, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let t = Tesseract {
            program,
            limit: Duration::from_millis(300),
            ..Tesseract::default()
        };
        let started = Instant::now();
        // A page larger than a pipe holds, so writing it must not block either.
        let page = RgbImage::from_pixel(1000, 1000, image::Rgb([255; 3]));
        assert_eq!(t.words(&page, 150), Err(OcrError::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
