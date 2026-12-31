//! Reads the words on the pages while the app is idle, so that they are there when a
//! document is saved. One page at a time, at low priority, and not while pages are
//! scanned, cleaned or saved. What is being read is stopped as soon as it is not wanted.

use cosmic_ext_log::{debug, warning};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use scan_core::ocr::{OcrError, Word};
use scan_core::reader::{External, Reader, WithFallback};
use scan_core::threads;

use super::{Event, SavePage, Shared, scan_of};
use crate::doc::Document;
use crate::store::Text;

/// A page being set up changes many times in a row: reading waits until it has stopped.
const SETTLE: Duration = Duration::from_millis(500);
/// How often it is looked whether a scan has ended.
const LOOK_AGAIN: Duration = Duration::from_millis(500);

/// The words of a page, as told to the window.
#[derive(Clone)]
pub struct PageText {
    pub file: String,
    pub key: String,
    pub words: Vec<Word>,
}

/// Recognized text is never logged.
impl std::fmt::Debug for PageText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} words of {}", self.words.len(), self.file)
    }
}

/// What words are kept under: it changes with all that changes the words. The look of a
/// page does not, since it is read in plain gray whatever it looks like.
pub(super) fn key(page: &SavePage, reader: Option<&External>, languages: &[String]) -> String {
    let reader = reader.map(|r| (&r.name, &r.command));
    let edit = page.edit;
    format!(
        "{} {:?} {:?} {} {reader:?} {languages:?}",
        page.dpi,
        edit.shape,
        edit.fit,
        edit.turn % 4
    )
}

struct Reading {
    page: SavePage,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    /// The pages to be read, in the document's order.
    pages: Vec<SavePage>,
    /// Some page is still being cleaned.
    unready: bool,
    saving: usize,
    reader: Option<External>,
    /// The chosen reader has failed: Tesseract reads until another is chosen.
    failed_reader: bool,
    /// Pages that could not be read, not to be tried again.
    failed: BTreeSet<(String, String)>,
    reading: Option<Reading>,
    /// What the window has been told the words of, by scan and key.
    told_words: BTreeSet<(String, String)>,
    changed: Option<Instant>,
    /// Counts what was told, so that nothing told while looking is missed.
    told: u64,
}

impl State {
    fn stop(&self) {
        if let Some(reading) = &self.reading {
            reading.stop.store(true, Ordering::Relaxed);
        }
    }

    /// The pages that may be read now.
    fn open(&self, scanning: bool) -> &[SavePage] {
        // One that sends pages off the computer is sent only what is being saved.
        let sends = self.reader.as_ref().is_some_and(|r| r.sends_pages);
        if scanning || self.unready || self.saving > 0 || sends {
            &[]
        } else {
            &self.pages
        }
    }
}

#[derive(Default)]
pub(super) struct Queue {
    state: Mutex<State>,
    news: Condvar,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tell(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        change(&mut state);
        state.told += 1;
        self.news.notify_all();
    }

    /// The pages as they are now.
    pub(super) fn document(&self, document: &Document) {
        let pages: Vec<SavePage> = document
            .kept()
            .into_iter()
            // Which way up it goes may still change.
            .filter(|p| !p.looking)
            .map(|p| SavePage {
                file: p.file.clone(),
                dpi: p.dpi,
                edit: p.edit(),
            })
            .collect();
        let unready = document.pages().iter().any(|p| !p.ready);
        self.tell(|s| {
            // The one being read goes on if it is still wanted as it is.
            let wanted = s
                .reading
                .as_ref()
                .is_some_and(|r| pages.iter().any(|p| same((p, &r.page))));
            if !wanted || unready {
                s.stop();
            }
            if s.pages.len() != pages.len() || !s.pages.iter().zip(&pages).all(same) {
                s.changed = Some(Instant::now());
            }
            (s.pages, s.unready) = (pages, unready);
        });
    }

    /// Which reader is chosen; told again and again, and mostly the same.
    pub(super) fn reader(&self, reader: Option<External>) {
        if self.lock().reader != reader {
            self.tell(|s| {
                s.stop();
                s.failed_reader = false;
                s.reader = reader;
            });
        }
    }

    /// What is being read is read over.
    pub(super) fn languages_changed(&self) {
        self.tell(|s| {
            s.stop();
            s.failed.clear();
        });
    }

    pub(super) fn scanning(&self) {
        self.tell(|s| s.stop());
    }

    pub(super) fn saving(&self, started: bool) {
        self.tell(|s| {
            if started {
                s.saving += 1;
                s.stop();
            } else {
                s.saving -= 1;
            }
        });
    }

    /// What words of this page are kept under now.
    pub(super) fn key(&self, page: &SavePage, languages: &[String]) -> String {
        key(page, self.lock().reader.as_ref(), languages)
    }

    /// Stops what is being read and reads nothing more, waiting a moment for the reader
    /// to have ended.
    pub(super) fn end(&self) {
        self.tell(|s| {
            s.pages.clear();
            s.stop();
        });
        let state = self.lock();
        let _ = self
            .news
            .wait_timeout_while(state, Duration::from_secs(1), |s| s.reading.is_some());
    }
}

/// Whether the words of both pages would be the same.
fn same((a, b): (&SavePage, &SavePage)) -> bool {
    a.file == b.file && key(a, None, &[]) == key(b, None, &[])
}

/// The next page to read, waiting until there is one.
fn next(shared: &Shared) -> (SavePage, Option<External>, bool, String, Arc<AtomicBool>) {
    let queue = &shared.text;
    let mut state = queue.lock();
    loop {
        if let Some(left) = state
            .changed
            .and_then(|at| SETTLE.checked_sub(at.elapsed()))
        {
            state = wait(queue, state, Some(left));
            continue;
        }
        let scanning = shared.scanning.load(Ordering::SeqCst) > 0;
        let pages = state.open(scanning).to_vec();
        let (reader, told) = (state.reader.clone(), state.told);
        let failed = state.failed.clone();
        let known = state.told_words.clone();
        // The disk is read without holding up those who tell of changes.
        drop(state);
        let languages = shared.tesseract().languages();
        let found = pages.into_iter().find_map(|page| {
            let key = key(&page, reader.as_ref(), &languages);
            let of = (page.file.clone(), key.clone());
            if known.contains(&of) || failed.contains(&of) {
                return None;
            }
            match shared.store.text(&page.file).filter(|t| t.key == key) {
                // Read before: the window hears of it once.
                Some(read) => {
                    announce(shared, &page.file, &key, read.words);
                    None
                }
                None => Some((page, key)),
            }
        });
        state = queue.lock();
        if state.told != told {
            continue;
        }
        if let Some((page, key)) = found {
            let stop = Arc::new(AtomicBool::new(false));
            state.reading = Some(Reading {
                page: page.clone(),
                stop: stop.clone(),
            });
            return (page, reader, state.failed_reader, key, stop);
        }
        let again = (scanning && !state.pages.is_empty()).then_some(LOOK_AGAIN);
        state = wait(queue, state, again);
    }
}

fn announce(shared: &Shared, file: &str, key: &str, words: Vec<Word>) {
    let of = (file.to_owned(), key.to_owned());
    shared.text.lock().told_words.insert(of);
    (shared.send)(Event::Text(Box::new(PageText {
        file: file.to_owned(),
        key: key.to_owned(),
        words,
    })));
}

fn wait<'a>(
    queue: &Queue,
    state: MutexGuard<'a, State>,
    at_most: Option<Duration>,
) -> MutexGuard<'a, State> {
    match at_most {
        Some(time) => {
            let woken = queue.news.wait_timeout(state, time);
            woken.unwrap_or_else(|e| e.into_inner()).0
        }
        None => queue.news.wait(state).unwrap_or_else(|e| e.into_inner()),
    }
}

/// Reads one page after the other, for as long as the app runs.
pub(super) fn read_loop(shared: Arc<Shared>) {
    let Some(pool) = threads::alone() else { return };
    loop {
        let (page, chosen, failed_reader, key, stop) = next(&shared);
        let started = Instant::now();
        (shared.send)(Event::Reading(Some(page.file.clone())));
        let chosen_now = chosen.as_ref().filter(|_| !failed_reader);
        let tesseract = shared.tesseract();
        let reader = WithFallback::new(chosen_now, &tesseract).until(&stop);
        let words: Option<Result<Vec<Word>, OcrError>> = pool.install(|| {
            let mut scan = scan_of(&shared.store, &page.file, page.dpi, page.edit)?;
            (!stop.load(Ordering::Relaxed)).then(|| scan.words(&reader))
        });
        let fell_back = chosen.is_some() && (failed_reader || reader.failed().is_some());
        // A reading stopped half way may still come back with some of the words.
        let stopped = stop.load(Ordering::Relaxed);
        let done = match words {
            Some(Ok(words)) if !stopped => {
                let text = Text {
                    key: key.clone(),
                    fell_back,
                    words,
                };
                let kept = shared.store.keep_text(&page.file, &text).is_ok();
                announce(&shared, &page.file, &key, text.words);
                kept
            }
            _ => false,
        };
        if done {
            debug!(
                "text-read",
                "Text of a page read in {} ms",
                started.elapsed().as_millis()
            );
        }
        (shared.send)(Event::Reading(None));
        shared.text.tell(|s| {
            let gave_up = reader.failed().is_some() && s.reader == chosen;
            if gave_up && !s.failed_reader {
                warning!(
                    "reader-failed",
                    "The added text reader failed, Tesseract reads instead"
                );
            }
            s.failed_reader |= gave_up;
            if !done && !stopped {
                s.failed.insert((page.file.clone(), key));
            }
            s.reading = None;
        });
    }
}

#[cfg(test)]
mod tests {
    use scan_core::edit::{PageEdit, Shape};
    use scan_core::look::{Look, Mode};

    use super::*;

    fn page(edit: PageEdit) -> SavePage {
        SavePage {
            file: "1.png".into(),
            dpi: 300,
            edit,
        }
    }

    #[test]
    fn words_are_kept_through_a_change_of_look_and_not_of_crop_turn_or_reader() {
        let of = |edit, reader: Option<&External>| key(&page(edit), reader, &["eng".into()]);
        let plain = PageEdit::default();
        let gray = PageEdit {
            look: Look {
                mode: Mode::Gray,
                brightness: 0.5,
                contrast: 0.0,
            },
            ..plain
        };
        assert_eq!(of(plain, None), of(gray, None));
        let turned = PageEdit { turn: 1, ..plain };
        let cropped = PageEdit {
            shape: Shape::Straightened(2.0),
            ..plain
        };
        let other = External::new("Other".into(), "/x".into(), vec!["x".into()], false);
        for changed in [of(turned, None), of(cropped, None), of(plain, Some(&other))] {
            assert_ne!(changed, of(plain, None));
        }
    }
}
