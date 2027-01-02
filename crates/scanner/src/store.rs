//! The pages not yet saved, kept in the app's data folder so that they survive
//! closing and crashing: each scan as its own file, and `document.json` with
//! their order and what is done to them. Only this user can read the folder.

use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use scan_core::ocr::Word;
use scan_core::tint::Tint;
use serde::{Deserialize, Serialize};

use crate::doc::{Document, Page};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Pages held at once.
    pub pages: usize,
    /// Room their scans may take.
    pub bytes: u64,
    /// Room the disk must keep free.
    pub keep_free: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            pages: 500,
            bytes: 2 << 30,
            keep_free: 1 << 30,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Full {
    /// As much is held as ever will be.
    Limit,
    /// The disk is nearly full.
    Disk,
    /// The file could not be written.
    Write,
}

/// The words read on a page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Text {
    /// What was read and by whom: words are of use only while this stays the same.
    pub key: String,
    /// The chosen reader failed and Tesseract read in its place.
    pub fell_back: bool,
    /// In pixels of the page as it is saved.
    pub words: Vec<Word>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    saved: bool,
    pages: Vec<Page>,
}

pub struct Store {
    dir: PathBuf,
    pub limits: Limits,
}

fn scans(dir: &Path) -> PathBuf {
    dir.join("scans")
}

fn incoming(dir: &Path) -> PathBuf {
    dir.join("incoming")
}

/// The words of each scan, in a file named after it.
fn texts(dir: &Path) -> PathBuf {
    dir.join("text")
}

/// A name the store gave: nothing that leads out of the folder.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
}

/// How long the files of a drag out stay: a program may read them late.
const DRAGGED_KEPT: Duration = Duration::from_secs(2 * 60 * 60);

/// The files of drags out, a folder for each.
fn dragged(dir: &Path) -> PathBuf {
    dir.join("dragged")
}

fn forget_dragged(dir: &Path) {
    let old = |at: SystemTime| at.elapsed().is_ok_and(|age| age > DRAGGED_KEPT);
    for entry in fs::read_dir(dragged(dir)).into_iter().flatten().flatten() {
        if entry.metadata().and_then(|m| m.modified()).is_ok_and(old) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Files for drops that brought only their contents.
pub fn dropped(dir: &Path) -> PathBuf {
    dir.join("dropped")
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

impl Store {
    pub fn open(dir: PathBuf, limits: Limits) -> io::Result<Store> {
        let mut folders = DirBuilder::new();
        folders.recursive(true).mode(0o700);
        folders.create(scans(&dir))?;
        // What a scan left unfinished is of no use.
        let _ = fs::remove_dir_all(incoming(&dir));
        folders.create(incoming(&dir))?;
        folders.create(texts(&dir))?;
        // A page taken from one of these has its own copy among the scans.
        let _ = fs::remove_dir_all(dropped(&dir));
        folders.create(dropped(&dir))?;
        forget_dragged(&dir);
        Ok(Store { dir, limits })
    }

    /// A new folder for the files of a drag out, and old ones are removed.
    pub fn drag_folder(&self, serial: u64) -> io::Result<PathBuf> {
        forget_dragged(&self.dir);
        let folder = dragged(&self.dir).join(format!("{}-{serial}", std::process::id()));
        let mut folders = DirBuilder::new();
        folders.recursive(true).mode(0o700);
        folders.create(&folder)?;
        Ok(folder)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        scans(&self.dir).join(name)
    }

    fn text_path(&self, scan: &str) -> PathBuf {
        texts(&self.dir).join(format!("{scan}.json"))
    }

    /// The words kept for a scan.
    pub fn text(&self, scan: &str) -> Option<Text> {
        serde_json::from_slice(&fs::read(self.text_path(scan)).ok()?).ok()
    }

    /// Keeps the words of a scan, in place of any read before.
    pub fn keep_text(&self, scan: &str, text: &Text) -> io::Result<()> {
        // Two threads may read the same page.
        static PART: AtomicU64 = AtomicU64::new(0);
        let number = PART.fetch_add(1, Ordering::Relaxed);
        let part = texts(&self.dir).join(format!("{number}.part"));
        let _ = fs::remove_file(&part);
        write_new(&part, &serde_json::to_vec(text)?)?;
        fs::rename(&part, self.text_path(scan))
    }

    /// The pages left from before, and removes scans nothing refers to. A list
    /// that cannot be read is put aside and its scans are left where they are.
    pub fn load(&self) -> Document {
        let list = self.dir.join("document.json");
        let bytes = match fs::read(&list) {
            Ok(bytes) => bytes,
            Err(e) => {
                if e.kind() == io::ErrorKind::NotFound {
                    self.sweep(&BTreeSet::new());
                } else {
                    cosmic_ext_log::warning!(
                        "pages-unreadable",
                        "The list of unsaved pages cannot be read: {}",
                        e.kind()
                    );
                }
                return Document::default();
            }
        };
        let Ok(saved) = serde_json::from_slice::<Saved>(&bytes) else {
            cosmic_ext_log::warning!(
                "pages-unreadable",
                "The list of unsaved pages is damaged and was set aside"
            );
            let _ = fs::rename(&list, self.dir.join("document.json.unreadable"));
            return Document::default();
        };
        // A document that was saved to a file has done its work.
        let mut pages = if saved.saved { Vec::new() } else { saved.pages };
        pages.retain(|p| plain(&p.file) && self.path(&p.file).is_file());
        let document = Document::new(pages, false);
        self.sweep(&document.files());
        document
    }

    /// The cast last taken off a scan, for a scan that cannot tell its own.
    pub fn tint(&self) -> Tint {
        let kept = fs::read(self.dir.join("tint.json")).ok();
        let kept = kept.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        kept.unwrap_or_default()
    }

    fn keep_tint(&self, tint: Tint) -> io::Result<()> {
        if tint == self.tint() {
            return Ok(());
        }
        let part = self.dir.join("tint.json.part");
        let _ = fs::remove_file(&part);
        write_new(&part, &serde_json::to_vec(&tint)?)?;
        fs::rename(&part, self.dir.join("tint.json"))
    }

    /// Writes the list of pages, whole or not at all.
    pub fn save(&self, document: &Document) -> io::Result<()> {
        let cast = document.pages().iter().rev().find(|p| !p.tint.is_none());
        if let Some(page) = cast {
            self.keep_tint(page.tint)?;
        }
        let saved = Saved {
            version: 1,
            saved: document.saved,
            // Pages still being read have no file yet.
            pages: document
                .pages()
                .iter()
                .filter(|p| !p.file.is_empty())
                .cloned()
                .collect(),
        };
        let part = self.dir.join("document.json.part");
        let _ = fs::remove_file(&part);
        write_new(&part, &serde_json::to_vec(&saved)?)?;
        fs::rename(&part, self.dir.join("document.json"))
    }

    fn used(&self) -> u64 {
        let entries = fs::read_dir(scans(&self.dir)).into_iter().flatten();
        entries
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum()
    }

    /// Whether there is room for a scan of this size.
    fn room(&self, size: u64) -> Result<(), Full> {
        if self.used().saturating_add(size) > self.limits.bytes {
            return Err(Full::Limit);
        }
        let free = rustix::fs::statvfs(&self.dir)
            .map(|s| s.f_bavail.saturating_mul(s.f_frsize))
            .map_err(|_| Full::Write)?;
        if free < size.saturating_add(self.limits.keep_free) {
            return Err(Full::Disk);
        }
        Ok(())
    }

    /// Keeps a scan under a name of its own.
    pub fn add(&self, id: u64, extension: &str, bytes: &[u8]) -> Result<String, Full> {
        self.room(bytes.len() as u64)?;
        let name = format!("{id}.{extension}");
        let path = self.path(&name);
        let _ = fs::remove_file(&path);
        // Words of an earlier scan of this name say nothing of this one.
        let _ = fs::remove_file(self.text_path(&name));
        write_new(&path, bytes).map_err(|_| {
            let _ = fs::remove_file(&path);
            Full::Write
        })?;
        Ok(name)
    }

    /// Where a page is put together while it arrives.
    pub fn incoming(&self, name: &str) -> PathBuf {
        incoming(&self.dir).join(name)
    }

    /// Keeps a scan already written to `incoming`, which is moved.
    pub fn take(&self, id: u64, extension: &str, from: &Path) -> Result<String, Full> {
        let size = fs::metadata(from).map_err(|_| Full::Write)?.len();
        let name = format!("{id}.{extension}");
        let _ = fs::remove_file(self.text_path(&name));
        // It already takes its room on the disk, but not yet among the scans.
        let kept = self
            .room(size)
            .and_then(|()| fs::rename(from, self.path(&name)).map_err(|_| Full::Write));
        if kept.is_err() {
            let _ = fs::remove_file(from);
        }
        kept.map(|()| name)
    }

    /// Removes every scan not named.
    pub fn sweep(&self, keep: &BTreeSet<&str>) {
        for entry in fs::read_dir(scans(&self.dir))
            .into_iter()
            .flatten()
            .flatten()
        {
            if !entry
                .file_name()
                .to_str()
                .is_some_and(|name| keep.contains(name))
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        for entry in fs::read_dir(texts(&self.dir))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            let scan = name.to_str().and_then(|n| n.strip_suffix(".json"));
            if !scan.is_some_and(|scan| keep.contains(scan)) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &Path, limits: Limits) -> Store {
        Store::open(dir.to_owned(), limits).unwrap()
    }

    fn roomy() -> Limits {
        Limits {
            pages: 10,
            bytes: 100,
            keep_free: 0,
        }
    }

    fn page(id: u64, file: &str) -> Page {
        Page {
            file: file.into(),
            turn: 1,
            ready: true,
            ..Page::waiting(id)
        }
    }

    #[test]
    fn pages_come_back_as_they_were_left() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), roomy());
        let a = s.add(1, "png", b"one").unwrap();
        let b = s.add(2, "jpg", b"two").unwrap();
        let orphan = s.add(3, "jpg", b"three").unwrap();
        let pages = vec![page(2, &b), page(1, &a)];
        s.save(&Document::new(pages.clone(), false)).unwrap();
        let back = store(dir.path(), roomy()).load();
        assert_eq!(back.pages(), pages);
        assert!(s.path(&a).is_file() && !s.path(&orphan).exists());
    }

    #[test]
    fn the_cast_of_a_scan_is_kept_for_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), roomy());
        assert!(s.tint().is_none());
        let tint = Tint([888, 1105, 2979]);
        let tinted = Page {
            tint,
            ..page(1, "1.png")
        };
        s.save(&Document::new(vec![tinted], false)).unwrap();
        // A document without one leaves it.
        s.save(&Document::default()).unwrap();
        assert_eq!(store(dir.path(), roomy()).tint(), tint);
    }

    #[test]
    fn a_saved_document_is_not_brought_back() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), roomy());
        let a = s.add(1, "png", b"one").unwrap();
        s.save(&Document::new(vec![page(1, &a)], true)).unwrap();
        assert!(s.load().pages().is_empty());
        assert!(!s.path(&a).exists());
    }

    #[test]
    fn a_list_that_cannot_be_read_costs_no_scan() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), roomy());
        let a = s.add(1, "png", b"one").unwrap();
        fs::write(dir.path().join("document.json"), "{ half").unwrap();
        assert!(s.load().pages().is_empty());
        assert!(s.path(&a).is_file());
        assert!(dir.path().join("document.json.unreadable").is_file());
    }

    #[test]
    fn a_name_leading_elsewhere_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), roomy());
        fs::write(dir.path().join("outside"), "x").unwrap();
        s.save(&Document::new(vec![page(1, "../outside")], false))
            .unwrap();
        assert!(s.load().pages().is_empty());
        assert!(dir.path().join("outside").is_file());
    }

    #[test]
    fn scans_stop_at_the_limit_and_before_the_disk_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), roomy());
        s.add(1, "png", &[0; 60]).unwrap();
        assert_eq!(s.add(2, "png", &[0; 41]), Err(Full::Limit));
        s.add(2, "png", &[0; 40]).unwrap();
        let tight = Limits {
            keep_free: u64::MAX / 2,
            ..roomy()
        };
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            store(dir.path(), tight).add(1, "png", b"x"),
            Err(Full::Disk)
        );
    }

    fn text(key: &str) -> Text {
        Text {
            key: key.into(),
            fell_back: false,
            words: vec![Word {
                left: 1,
                top: 2,
                width: 3,
                height: 4,
                text: "word".into(),
                line: (1, 1, 1),
                confidence: 0.5,
            }],
        }
    }

    #[test]
    fn words_stay_as_long_as_their_scan() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), roomy());
        let a = s.add(1, "png", b"one").unwrap();
        let b = s.add(2, "png", b"two").unwrap();
        s.keep_text(&a, &text("old")).unwrap();
        s.keep_text(&a, &text("new")).unwrap();
        s.keep_text(&b, &text("b")).unwrap();
        assert_eq!(s.text(&a), Some(text("new")));
        s.sweep(&[a.as_str()].into());
        assert_eq!((s.text(&a), s.text(&b)), (Some(text("new")), None));
        // A new scan under the same name, whole or written as it arrives.
        s.add(1, "png", b"other").unwrap();
        assert_eq!(s.text(&a), None);
        s.keep_text(&a, &text("new")).unwrap();
        fs::write(s.incoming("x"), "three").unwrap();
        s.take(1, "png", &s.incoming("x")).unwrap();
        assert_eq!(s.text(&a), None);
    }

    #[test]
    fn only_this_user_can_read_what_is_kept() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir.path().join("kept"), roomy());
        let a = s.add(1, "png", b"one").unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join("kept/scans")), 0o700);
        assert_eq!(mode(&s.path(&a)), 0o600);
        s.keep_text(&a, &text("k")).unwrap();
        assert_eq!(mode(&dir.path().join("kept/text")), 0o700);
        assert_eq!(mode(&dir.path().join("kept/text/1.png.json")), 0o600);
    }
}
