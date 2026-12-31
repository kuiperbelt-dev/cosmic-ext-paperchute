//! What the app left under its earlier names, `cosmic-ext-papergone` and before that
//! `cosmic-ext-scanner`. Its folders (unsaved pages, scanner choices) are copied to the folders of
//! today's name by the first start that finds none there, all or nothing, and the old folders are
//! left as they are. The user's default apps and panel lists are pointed at today's ID.

use std::io;
use std::path::{Path, PathBuf};

use cosmic_ext_new_id::{Carried, Folder, carry, rename_applet, rename_default_app};

/// The earlier package names, the later one first: of those with a folder, the first counts.
const BEFORE: [&str; 2] = ["cosmic-ext-papergone", "cosmic-ext-scanner"];
const NOW: &str = env!("CARGO_PKG_NAME");
const IDS_BEFORE: [&str; 2] = [
    "dev.kuiperbelt.Papergone",
    "io.github.prestonbrown.cosmic_ext_scanner",
];

fn folder(place: &Path) -> Folder {
    let old = BEFORE.into_iter().find(|name| place.join(name).is_dir());
    Folder::within(place, old.unwrap_or(BEFORE[0]), NOW)
}

/// The folder of the unsaved pages below the data home `data`, after taking over the earlier
/// folders there and in `others` (the settings and state homes). When that fails, it is the
/// earlier folder and the error: a new folder would end all later tries.
pub fn folders(data: &Path, others: &[PathBuf]) -> (PathBuf, Option<io::Error>) {
    let pages = folder(data);
    // The last one gets its name after the others, so the pages go last.
    let mut all: Vec<Folder> = others.iter().map(|place| folder(place)).collect();
    all.push(pages.clone());
    let (kept, failed) = match carry(&all) {
        Carried::Nothing | Carried::Done => (pages.new, None),
        Carried::Failed(e) if pages.old.is_dir() && !pages.new.is_dir() => (pages.old, Some(e)),
        Carried::Failed(e) => (pages.new, Some(e)),
    };
    (kept.join("unsaved"), failed)
}

/// Puts today's ID where an earlier one stands in the settings home `config`: the default apps,
/// and the lists of panel and dock.
pub fn ids(config: &Path) -> io::Result<()> {
    for old in IDS_BEFORE {
        rename_default_app(config, old, crate::APP_ID)?;
        rename_applet(config, old, crate::APP_ID)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    fn earlier(data: &Path) {
        put(&data.join("cosmic-ext-scanner/scanners.json"), "choices");
        put(
            &data.join("cosmic-ext-scanner/unsaved/document.json"),
            "list",
        );
        put(&data.join("cosmic-ext-scanner/unsaved/scans/1.png"), "page");
    }

    #[test]
    fn pages_and_choices_come_along_once_and_stay_where_they_were() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path();
        earlier(data);
        let (folder, failed) = folders(data, &[]);
        assert!(failed.is_none());
        assert_eq!(folder, data.join("cosmic-ext-paperchute/unsaved"));
        assert_eq!(read(&folder.join("document.json")), "list");
        assert_eq!(read(&folder.join("scans/1.png")), "page");
        let choices = data.join("cosmic-ext-paperchute/scanners.json");
        assert_eq!(read(&choices), "choices");
        assert_eq!(
            read(&data.join("cosmic-ext-scanner/unsaved/scans/1.png")),
            "page"
        );
        // What the new one does since is not overwritten by another start.
        fs::write(&choices, "other choices").unwrap();
        fs::remove_file(folder.join("scans/1.png")).unwrap();
        folders(data, &[]);
        assert_eq!(read(&choices), "other choices");
        assert!(!folder.join("scans/1.png").exists());
    }

    #[test]
    fn a_copy_cut_off_halfway_is_made_again_whole() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path();
        earlier(data);
        let half = data.join(".cosmic-ext-paperchute.999999.part");
        put(&half.join("unsaved/scans/1.png"), "pa");
        let (folder, _) = folders(data, &[]);
        assert_eq!(read(&folder.join("scans/1.png")), "page");
        assert!(!half.exists());
    }

    #[test]
    fn when_the_copy_fails_the_earlier_folder_is_used_and_tried_again() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path();
        earlier(data);
        let page = data.join("cosmic-ext-scanner/unsaved/scans/1.png");
        fs::set_permissions(&page, fs::Permissions::from_mode(0o000)).unwrap();
        let (folder, failed) = folders(data, &[]);
        assert!(failed.is_some());
        assert_eq!(folder, data.join("cosmic-ext-scanner/unsaved"));
        assert!(!data.join("cosmic-ext-paperchute").exists());
        fs::set_permissions(&page, fs::Permissions::from_mode(0o600)).unwrap();
        let (folder, _) = folders(data, &[]);
        assert_eq!(read(&folder.join("scans/1.png")), "page");
    }

    #[test]
    fn settings_and_state_come_along_each_from_the_name_it_has() {
        let home = tempfile::tempdir().unwrap();
        let [data, config, state] = ["data", "config", "state"].map(|p| home.path().join(p));
        put(&config.join("cosmic-ext-scanner/settings"), "settings");
        put(&state.join("cosmic-ext-scanner/learned"), "older");
        put(&state.join("cosmic-ext-papergone/learned"), "learned");
        let (_, failed) = folders(&data, &[config.clone(), state.clone()]);
        assert!(failed.is_none());
        assert_eq!(
            read(&config.join("cosmic-ext-paperchute/settings")),
            "settings"
        );
        assert_eq!(
            read(&state.join("cosmic-ext-paperchute/learned")),
            "learned"
        );
    }
}
