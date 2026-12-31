//! Text readers. A reader takes a picture of a page and gives the words on it with
//! their places. Tesseract is built in; others are separate programs, described by a
//! manifest and spoken to in JSON (`docs/READERS.md`).

use std::sync::atomic::{AtomicBool, Ordering};

use image::GrayImage;

use crate::ocr::{OcrError, Tesseract, Word};

mod external;
mod installed;

pub use external::External;
pub use installed::{Installed, Manifest, installed};

/// The version of the request and answer, and of the manifest.
pub const PROTOCOL: u32 = 1;

/// What a reader is asked.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub picture: &'a GrayImage,
    pub dpi: u32,
    /// Tesseract's names for languages, such as `eng`.
    pub languages: &'a [String],
    /// Set from outside when the answer is no longer wanted; the reader is then stopped.
    pub cancel: Option<&'a AtomicBool>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answer {
    /// In pixels of the picture.
    pub words: Vec<Word>,
    /// The quarter turns clockwise that set the page upright, when the reader can tell.
    pub orientation: Option<u8>,
}

pub trait Reader {
    fn read(&self, request: &Request<'_>) -> Result<Answer, OcrError>;

    /// The languages it is asked for.
    fn languages(&self) -> Vec<String>;

    /// Whether a page on which print was left unread is worth reading a second time,
    /// from a flattened black and white copy.
    fn second_look(&self) -> bool {
        false
    }
}

/// The chosen reader, with Tesseract behind it. After the chosen one has failed once it
/// is not asked again, so a hanging one costs its time limit only once.
pub struct WithFallback<'a> {
    chosen: Option<&'a External>,
    tesseract: &'a Tesseract,
    failed: AtomicBool,
    cancel: Option<&'a AtomicBool>,
}

impl<'a> WithFallback<'a> {
    pub fn new(chosen: Option<&'a External>, tesseract: &'a Tesseract) -> WithFallback<'a> {
        WithFallback {
            chosen,
            tesseract,
            failed: AtomicBool::new(false),
            cancel: None,
        }
    }

    /// Stops whoever is reading once `cancel` is set.
    pub fn until(self, cancel: &'a AtomicBool) -> WithFallback<'a> {
        WithFallback {
            cancel: Some(cancel),
            ..self
        }
    }

    /// The name of the chosen reader, when it failed and Tesseract read in its place.
    pub fn failed(&self) -> Option<&str> {
        self.chosen
            .filter(|_| self.failed.load(Ordering::Relaxed))
            .map(|c| c.name.as_str())
    }
}

impl Reader for WithFallback<'_> {
    fn read(&self, request: &Request<'_>) -> Result<Answer, OcrError> {
        let request = &Request {
            cancel: self.cancel.or(request.cancel),
            ..*request
        };
        if let Some(chosen) = self.chosen.filter(|_| !self.failed.load(Ordering::Relaxed)) {
            match chosen.read(request) {
                Ok(answer) => return Ok(answer),
                // Stopped from outside: no fault of the reader's.
                Err(OcrError::Canceled) => return Err(OcrError::Canceled),
                Err(_) => self.failed.store(true, Ordering::Relaxed),
            }
        }
        self.tesseract.read(request)
    }

    fn languages(&self) -> Vec<String> {
        self.tesseract.languages()
    }

    fn second_look(&self) -> bool {
        let chosen = self.chosen.filter(|_| !self.failed.load(Ordering::Relaxed));
        chosen.map_or_else(|| self.tesseract.second_look(), External::second_look)
    }
}
