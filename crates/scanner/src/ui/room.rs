//! Making room once a scan has found the space for unsaved pages full. Steps back keep the
//! scans of pages that are gone, so those are given up, but only when the person has done
//! as told (saved or started over) and goes on to make new pages.

use std::collections::BTreeSet;

use crate::doc::{Document, PageId};
use crate::store::Store;

/// What the window has going that may read or hold a kept scan.
#[derive(Clone, Copy, Debug, Default)]
pub struct Using {
    /// A scan is under way, or one given up is still ending.
    pub scanning: bool,
    /// A file is asked for, being written, or failed and may be written again.
    pub saving: bool,
}

#[derive(Debug, Default)]
pub struct Room {
    /// A page did not fit.
    full: bool,
    /// Pages being cleaned, whether the document still has them or not.
    cleaning: BTreeSet<PageId>,
    /// Lists of files whose pages have no places yet.
    files: usize,
}

impl Room {
    pub fn filled(&mut self) {
        self.full = true;
    }

    pub fn files_asked(&mut self) {
        self.files += 1;
    }

    /// The pages of one list of files have their places, and are cleaned next.
    pub fn files_listed(&mut self, ids: &[PageId]) {
        self.files = self.files.saturating_sub(1);
        self.cleaning.extend(ids);
    }

    /// A page is kept and will be cleaned.
    pub fn kept(&mut self, id: PageId) {
        self.cleaning.insert(id);
    }

    /// A page has been cleaned, or given up.
    pub fn settled(&mut self, id: PageId) {
        self.cleaning.remove(&id);
    }

    /// Whether the steps back and the scans only they need may go. Everything that uses a
    /// kept scan is answered for here:
    ///
    /// - the document's own pages, and a page held back by Scan again, are in `doc.files()`
    ///   and are never removed;
    /// - the steps back go only once the person has done with them (`done_with`);
    /// - a save, a scan, pages being cleaned and files being added each forbid it;
    /// - the pictures on screen are of the document's pages, and a late one of a page that
    ///   has gone is only not made;
    /// - a list of pages on disk that still names a removed scan loses that page when read.
    pub fn may_free(&self, doc: &Document, using: Using) -> bool {
        self.full
            && doc.done_with()
            && !using.scanning
            && !using.saving
            && self.files == 0
            && self.cleaning.is_empty()
    }

    /// Gives up the steps back and removes the scans only they needed, if `may_free`.
    /// Returns whether it did, and if so whether the pages were in a saved file.
    pub fn free(&mut self, doc: &mut Document, store: &Store, using: Using) -> Option<bool> {
        if !self.may_free(doc, using) {
            return None;
        }
        let saved = doc.saved;
        doc.forget_steps();
        store.sweep(&doc.files());
        self.full = false;
        Some(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Page;
    use crate::store::{Full, Limits};

    const PICTURE: [u8; 100] = [7; 100];

    fn store(dir: &tempfile::TempDir) -> Store {
        let limits = Limits {
            bytes: 300,
            keep_free: 0,
            ..Limits::default()
        };
        Store::open(dir.path().to_owned(), limits).unwrap()
    }

    /// Pages 1 to `count`, which fill the store with three.
    fn document(store: &Store, count: u64) -> Document {
        let mut doc = Document::default();
        for id in 1..=count {
            let file = store.add(id, "png", &PICTURE).unwrap();
            doc.add(Page {
                file,
                ready: true,
                ..Page::waiting(id)
            });
        }
        doc
    }

    fn full() -> Room {
        let mut room = Room::default();
        room.filled();
        room
    }

    #[test]
    fn starting_over_after_the_space_was_full_makes_room_at_the_next_scan() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let mut doc = document(&store, 3);
        assert_eq!(store.add(4, "png", &PICTURE), Err(Full::Limit));
        doc.start_over();
        // Nothing has been asked for yet: Undo brings the pages back.
        assert!(store.path("1.png").is_file() && doc.can_undo());
        assert_eq!(full().free(&mut doc, &store, Using::default()), Some(false));
        assert!(!doc.can_undo());
        assert_eq!(store.add(4, "png", &PICTURE), Ok("4.png".into()));
    }

    #[test]
    fn saving_after_the_space_was_full_makes_room_and_keeps_what_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let mut doc = document(&store, 3);
        doc.set_aside(&[2].into(), true);
        doc.written(&doc.to_write(), false);
        assert_eq!(full().free(&mut doc, &store, Using::default()), Some(true));
        assert_eq!(doc.shown(true), [2]);
        assert!(!doc.saved && !doc.can_undo());
        assert!(store.path("2.png").is_file());
        assert!(!store.path("1.png").exists() && !store.path("3.png").exists());
    }

    /// Two pages started over, with the space found full: freeing is allowed.
    fn done(store: &Store) -> (Room, Document) {
        let mut doc = document(store, 2);
        doc.start_over();
        let room = full();
        assert!(room.may_free(&doc, Using::default()));
        (room, doc)
    }

    #[test]
    fn nothing_is_freed_unless_the_space_was_full_and_the_pages_are_done_with() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let (_, mut doc) = done(&store);
        assert!(!Room::default().may_free(&doc, Using::default()));
        // Neither saved nor started over: a page was deleted, which Undo takes back.
        doc.undo();
        doc.delete(&[1].into());
        assert_eq!(full().free(&mut doc, &store, Using::default()), None);
        assert!(store.path("1.png").is_file() && doc.can_undo());
    }

    #[test]
    fn nothing_is_freed_while_a_file_is_being_saved() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let mut doc = document(&store, 2);
        // Saved once, and being saved again.
        doc.written(&doc.to_write(), false);
        let saving = Using {
            saving: true,
            ..Using::default()
        };
        assert_eq!(full().free(&mut doc, &store, saving), None);
        assert!(store.path("1.png").is_file() && doc.pages().len() == 2);
    }

    #[test]
    fn nothing_is_freed_while_a_scan_runs_or_ends() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let (room, doc) = done(&store);
        let scanning = Using {
            scanning: true,
            ..Using::default()
        };
        assert!(!room.may_free(&doc, scanning));
    }

    #[test]
    fn a_list_of_pages_older_than_the_freeing_loads_without_the_removed_scans() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let mut doc = document(&store, 2);
        store.save(&doc).unwrap();
        doc.start_over();
        assert!(full().free(&mut doc, &store, Using::default()).is_some());
        // The app ended before the emptied list was written.
        assert!(store.load().pages().is_empty());
    }
}
