//! Which text reader reads the pages when a document is saved: Tesseract, or an add-on
//! the person chose. An add-on of their own, or one that sends pages away, is used only
//! after they turned it on.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use cosmic::Element;
use cosmic::widget::{self, button};
use scan_core::reader::{External, Installed, installed};
use serde::{Deserialize, Serialize};

use super::app::Message;
use crate::fl;

/// Where packages put readers.
const SYSTEM: &str = "/usr/share/cosmic-ext-paperchute/readers";

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
struct Kept {
    #[serde(default)]
    chosen: Option<String>,
    /// The manifest of each reader turned on, as it was then.
    #[serde(default)]
    on: BTreeMap<String, String>,
}

pub struct Readers {
    system: PathBuf,
    own: PathBuf,
    file: PathBuf,
    kept: Kept,
    found: Vec<Installed>,
    /// The built-in reader and those found, for the list.
    names: Vec<String>,
    /// The one being asked about, before it is turned on.
    asking: Option<Installed>,
}

impl Readers {
    /// `own` is the person's folder of readers, `file` where the choice is kept.
    pub fn new(own: PathBuf, file: PathBuf) -> Readers {
        Readers::with_folders(SYSTEM.into(), own, file)
    }

    fn with_folders(system: PathBuf, own: PathBuf, file: PathBuf) -> Readers {
        let kept = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut readers = Readers {
            system,
            own,
            file,
            kept,
            found: Vec::new(),
            names: Vec::new(),
            asking: None,
        };
        readers.look();
        readers
    }

    /// Looks again at what is installed.
    pub fn look(&mut self) {
        self.found = installed(&self.system, &self.own);
        self.names = std::iter::once(fl!("reader-standard"))
            .chain(self.found.iter().map(|r| r.manifest.name.clone()))
            .collect();
    }

    /// The names to choose from, the built-in one first. None when there is nothing to choose.
    pub fn names(&self) -> Option<&[String]> {
        (self.names.len() > 1).then_some(&self.names)
    }

    fn chosen_one(&self) -> Option<&Installed> {
        let id = self.kept.chosen.as_ref()?;
        self.found
            .iter()
            .find(|r| &r.id == id && r.may_read(&self.kept.on))
    }

    /// Where the chosen one stands in `names`.
    pub fn at(&self) -> usize {
        let chosen = self.chosen_one();
        chosen
            .and_then(|c| self.found.iter().position(|r| r.id == c.id))
            .map_or(0, |at| at + 1)
    }

    /// The add-on that reads, if one does.
    pub fn chosen(&self) -> Option<External> {
        self.chosen_one().map(|r| r.reader.clone())
    }

    pub fn sends_pages(&self) -> bool {
        self.chosen_one().is_some_and(|r| r.manifest.sends_pages)
    }

    /// The person picked the one at `at` in `names`. One that may not read yet is asked
    /// about first.
    pub fn pick(&mut self, at: usize) {
        let picked = at.checked_sub(1).and_then(|i| self.found.get(i));
        match picked {
            Some(r) if !r.may_read(&self.kept.on) => self.asking = Some(r.clone()),
            picked => {
                self.kept.chosen = picked.map(|r| r.id.clone());
                self.keep();
            }
        }
    }

    pub fn asking(&self) -> bool {
        self.asking.is_some()
    }

    /// The answer to what was asked.
    pub fn answer(&mut self, turn_on: bool) {
        if let Some(r) = self.asking.take().filter(|_| turn_on) {
            self.kept.on.insert(r.id.clone(), r.stamp);
            self.kept.chosen = Some(r.id);
            self.keep();
        }
    }

    fn keep(&self) {
        // Forgetting the latest is harmless: Tesseract reads.
        if let Ok(bytes) = serde_json::to_vec(&self.kept) {
            let new = self.file.with_extension("json.new");
            if fs::write(&new, bytes).is_ok() {
                let _ = fs::rename(new, &self.file);
            }
        }
    }

    pub fn dialog<'a>(&self) -> Option<Element<'a, Message>> {
        let asked = self.asking.as_ref()?;
        let name = asked.manifest.name.as_str();
        let body = if asked.manifest.sends_pages {
            fl!("reader-ask-sends")
        } else {
            fl!("reader-ask-own")
        };
        let dialog = widget::dialog()
            .max_width(520.0)
            .title(fl!("reader-ask", name = name))
            .body(body)
            .primary_action(
                button::suggested(fl!("reader-turn-on")).on_press(Message::ReaderAnswer(true)),
            )
            .secondary_action(
                button::standard(fl!("cancel")).on_press(Message::ReaderAnswer(false)),
            );
        Some(dialog.into())
    }
}

/// The folder of the person's own readers, beside the folder of unsaved pages.
pub fn own_folder(unsaved: &Path) -> PathBuf {
    unsaved.with_file_name("readers")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(folder: &Path, id: &str, sends: bool) {
        let text = format!(
            r#"{{"protocol":1,"name":"{id}","version":"1","license":"MIT","languages":["eng"],"command":["./x"],"sends_pages":{sends}}}"#
        );
        fs::write(folder.join(format!("{id}.json")), text).unwrap();
    }

    #[test]
    fn a_reader_of_ones_own_is_used_only_after_it_is_turned_on() {
        let dir = tempfile::tempdir().unwrap();
        let (system, own) = (dir.path().join("system"), dir.path().join("own"));
        let file = dir.path().join("reader.json");
        fs::create_dir_all(&system).unwrap();
        fs::create_dir_all(&own).unwrap();
        let start = || Readers::with_folders(system.clone(), own.clone(), file.clone());
        // Tesseract alone is nothing to choose between.
        assert_eq!(start().names(), None);
        manifest(&system, "packaged", false);
        manifest(&own, "mine", false);
        let mut readers = start();
        assert_eq!(readers.names().unwrap(), ["Standard", "packaged", "mine"]);

        readers.pick(1);
        assert_eq!((readers.at(), readers.asking()), (1, false));

        readers.pick(2);
        assert_eq!((readers.at(), readers.asking()), (1, true));
        readers.answer(false);
        assert_eq!((readers.at(), readers.asking()), (1, false));

        readers.pick(2);
        readers.answer(true);
        assert_eq!(readers.chosen().unwrap().name, "mine");
        // Kept, and not asked about again.
        let mut readers = start();
        assert_eq!(readers.at(), 2);
        readers.pick(0);
        assert_eq!(readers.chosen(), None);
        readers.pick(2);
        assert_eq!((readers.at(), readers.asking()), (2, false));

        // Changed since it was turned on: Tesseract reads until it is turned on again.
        manifest(&own, "mine", true);
        let readers = start();
        assert_eq!((readers.at(), readers.chosen()), (0, None));
    }
}
