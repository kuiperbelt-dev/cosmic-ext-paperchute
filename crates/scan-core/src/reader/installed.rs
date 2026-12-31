//! The readers found on this computer: a manifest each, `NAME.json`, in the system's
//! folder or in the person's own.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

use serde::Deserialize;

use super::{External, PROTOCOL};

/// The name Tesseract goes by; no manifest can take it.
const BUILT_IN: &str = "tesseract";
const LARGEST_MANIFEST: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Manifest {
    pub protocol: u32,
    pub name: String,
    /// The reader's own.
    pub version: String,
    pub license: String,
    pub languages: Vec<String>,
    pub command: Vec<String>,
    /// Whether pages leave the computer. It has to be said either way.
    pub sends_pages: bool,
    #[serde(default)]
    pub orientation: bool,
    #[serde(default)]
    pub handwriting: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    /// The manifest's file name without `.json`.
    pub id: String,
    /// From the person's own folder.
    pub own: bool,
    pub manifest: Manifest,
    /// The manifest as written, to tell whether it is still the one that was turned on.
    pub stamp: String,
    pub reader: External,
}

impl Installed {
    /// Whether it is used only after the person turned it on.
    pub fn asks(&self) -> bool {
        self.own || self.manifest.sends_pages
    }

    /// Whether it may be used, `on` holding the stamps of those turned on.
    pub fn may_read(&self, on: &BTreeMap<String, String>) -> bool {
        !self.asks() || on.get(&self.id) == Some(&self.stamp)
    }
}

fn manifest(path: &Path) -> Option<(Manifest, String)> {
    // Only a plain file: a pipe would never end.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(LARGEST_MANIFEST)
        .read_to_string(&mut text)
        .ok()?;
    let manifest: Manifest = serde_json::from_str(&text).ok()?;
    let plain = |s: &str| !s.trim().is_empty() && s.len() <= 60 && !s.chars().any(char::is_control);
    (manifest.protocol == PROTOCOL && plain(&manifest.name) && !manifest.command.is_empty())
        .then_some((manifest, text))
}

/// Those of the system first, each folder by file name. A reader in the person's folder
/// cannot take the name of one of the system's.
pub fn installed(system: &Path, own: &Path) -> Vec<Installed> {
    let mut found: Vec<Installed> = Vec::new();
    for (folder, own) in [(system, false), (own, true)] {
        let mut paths: Vec<_> = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        paths.sort();
        for path in paths {
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if id == BUILT_IN || found.iter().any(|f| f.id == id) {
                continue;
            }
            let Some((manifest, stamp)) = manifest(&path) else {
                continue;
            };
            let reader = External::new(
                manifest.name.clone(),
                folder.to_path_buf(),
                manifest.command.clone(),
                manifest.sends_pages,
            );
            found.push(Installed {
                id: id.to_string(),
                own,
                manifest,
                stamp,
                reader,
            });
        }
    }
    found
}
