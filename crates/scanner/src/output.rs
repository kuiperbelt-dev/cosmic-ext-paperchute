//! Where a document is written. Files are written beside their targets first and
//! moved into place when all of them are whole, and nothing that exists is
//! replaced unless that was asked for.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, RenameFlags, renameat_with};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Format {
    /// A PDF whose words can be found and copied.
    #[default]
    SearchablePdf,
    Pdf,
    Jpeg,
    Png,
    /// The words alone.
    Text,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::SearchablePdf | Format::Pdf => "pdf",
            Format::Jpeg => "jpg",
            Format::Png => "png",
            Format::Text => "txt",
        }
    }

    /// One file for each page.
    pub fn is_picture(self) -> bool {
        matches!(self, Format::Jpeg | Format::Png)
    }

    pub fn is_pdf(self) -> bool {
        matches!(self, Format::SearchablePdf | Format::Pdf)
    }
}

/// The longest name, in bytes, leaving room for a number and an ending.
const NAME: usize = 200;

/// What a person typed as a file name, without what would lead elsewhere or hide
/// the file. `None` when nothing is left.
pub fn clean_name(typed: &str, format: Format) -> Option<String> {
    let name: String = typed
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if c == '/' { '-' } else { c })
        .collect();
    let mut name = name.trim().trim_start_matches('.').trim();
    // An ending typed with the name is not written twice.
    let ending = format!(".{}", format.extension());
    if name.to_ascii_lowercase().ends_with(&ending) {
        name = name[..name.len() - ending.len()].trim_end();
    }
    let mut end = name.len().min(NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    (end > 0).then(|| name[..end].to_owned())
}

/// The files a document of `pages` pages takes: one PDF, or one picture a page.
pub fn targets(folder: &Path, name: &str, format: Format, pages: usize) -> Vec<PathBuf> {
    let ending = format.extension();
    if !format.is_picture() || pages <= 1 {
        return vec![folder.join(format!("{name}.{ending}"))];
    }
    let width = pages.to_string().len();
    (1..=pages)
        .map(|n| folder.join(format!("{name}-{n:0width$}.{ending}")))
        .collect()
}

pub fn any_exists(files: &[PathBuf]) -> bool {
    files.iter().any(|f| f.symlink_metadata().is_ok())
}

/// The name with the first number that keeps every file new.
pub fn free_name(folder: &Path, name: &str, format: Format, pages: usize) -> String {
    let taken = |n: &str| any_exists(&targets(folder, n, format, pages));
    if !taken(name) {
        return name.to_owned();
    }
    (1..)
        .map(|n| format!("{name} ({n})"))
        .find(|n| !taken(n))
        .expect("some number is free")
}

/// Files written beside their targets. Dropped without `commit`, they are removed.
#[derive(Default)]
pub struct Staged(Vec<(PathBuf, PathBuf)>);

impl Staged {
    pub fn write(&mut self, target: PathBuf, bytes: &[u8]) -> io::Result<()> {
        let folder = target.parent().unwrap_or(Path::new("."));
        let part = folder.join(format!(
            ".scan-{}-{}.part",
            std::process::id(),
            self.0.len()
        ));
        let _ = fs::remove_file(&part);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)?;
        self.0.push((part, target));
        file.write_all(bytes)?;
        file.sync_all()
    }

    /// Moves every file into place. Without `replace`, a target that has appeared
    /// meanwhile stops it, and the files already moved are taken away again.
    pub fn commit(mut self, replace: bool) -> io::Result<()> {
        let mut moved: Vec<PathBuf> = Vec::new();
        for (part, target) in &self.0 {
            let done = if replace {
                fs::rename(part, target)
            } else {
                rename_new(part, target)
            };
            if let Err(e) = done {
                if !replace {
                    for file in &moved {
                        let _ = fs::remove_file(file);
                    }
                }
                return Err(e);
            }
            moved.push(target.clone());
        }
        self.0.clear();
        Ok(())
    }
}

/// A rename that never replaces.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // Some file systems do not know the flag.
        Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS) => {
            if to.symlink_metadata().is_ok() {
                Err(io::ErrorKind::AlreadyExists.into())
            } else {
                fs::rename(from, to)
            }
        }
        done => Ok(done?),
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        for (part, _) in &self.0 {
            let _ = fs::remove_file(part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_typed_name_stays_in_its_folder() {
        let name = |t| clean_name(t, Format::Pdf);
        assert_eq!(name("  Water bill .pdf "), Some("Water bill".into()));
        assert_eq!(name("../../etc/passwd"), Some("-..-etc-passwd".into()));
        assert_eq!(name(".hidden"), Some("hidden".into()));
        assert_eq!(name(" ./ "), Some("-".into()));
        assert_eq!(name(" .. "), None);
        assert_eq!(name(".pdf"), Some("pdf".into()));
        assert_eq!(name(&"é".repeat(150)).unwrap().len(), 200);
    }

    #[test]
    fn pictures_are_numbered_and_a_pdf_is_one_file() {
        let at = Path::new("/d");
        assert_eq!(
            targets(at, "a", Format::SearchablePdf, 3),
            [Path::new("/d/a.pdf")]
        );
        assert_eq!(targets(at, "a", Format::Jpeg, 1), [Path::new("/d/a.jpg")]);
        let ten = targets(at, "a", Format::Png, 10);
        assert_eq!(ten[0], Path::new("/d/a-01.png"));
        assert_eq!(ten[9], Path::new("/d/a-10.png"));
    }

    #[test]
    fn keeping_both_finds_a_number_free_for_every_page() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a-2.jpg"), "x").unwrap();
        fs::write(dir.path().join("a (1)-1.jpg"), "x").unwrap();
        assert_eq!(free_name(dir.path(), "a", Format::Jpeg, 2), "a (2)");
        assert_eq!(free_name(dir.path(), "a", Format::Pdf, 2), "a");
    }

    #[test]
    fn nothing_is_replaced_unasked_and_a_failed_save_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let second = dir.path().join("two");
        fs::write(&second, "old").unwrap();
        let mut staged = Staged::default();
        staged.write(dir.path().join("one"), b"new").unwrap();
        staged.write(second.clone(), b"new").unwrap();
        assert!(staged.commit(false).is_err());
        assert_eq!(files(dir.path()), ["two"]);
        assert_eq!(fs::read_to_string(&second).unwrap(), "old");

        let mut staged = Staged::default();
        staged.write(second.clone(), b"new").unwrap();
        staged.commit(true).unwrap();
        assert_eq!(fs::read_to_string(&second).unwrap(), "new");
        assert_eq!(files(dir.path()), ["two"]);
    }

    #[test]
    fn what_is_dropped_before_the_end_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let mut staged = Staged::default();
        staged.write(dir.path().join("one"), b"new").unwrap();
        drop(staged);
        assert!(files(dir.path()).is_empty());
    }
}
