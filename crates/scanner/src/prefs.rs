//! The scanner last used and what was last chosen for each, and what to start with for one not
//! seen before.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use scan_core::look::Mode;
use scan_device::{Color, Device, Offer, Paper, Settings, Source, SourceOffer};
use serde::{Deserialize, Serialize};

/// The finest resolution offered: a finer page is longer than is taken in.
pub const MAX_DPI: u32 = 600;
const USUAL_DPI: u32 = 300;
const PHOTO_DPI: u32 = 600;

/// What is being scanned.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Document,
    Photo,
}

impl Kind {
    /// The look its pages start with.
    pub fn look(self) -> Mode {
        match self {
            Kind::Document => Mode::Magic,
            Kind::Photo => Mode::Color,
        }
    }
}

/// The kind of scanner, as its picture shows it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Art {
    Glass,
    /// Glass with a feeder.
    Both,
    /// A feeder that takes a stack.
    Stack,
    /// A feeder that takes one sheet at a time, or of which nothing says otherwise.
    Sheet,
    /// A printer with a scanner.
    AllInOne,
}

/// Whether the next sheet is waited for after a single one: only a scanner that takes sheets
/// one at a time by hand does. `feeder` is what is known of a feeder without glass. A network
/// scanner never waits.
pub fn waits_for_sheets(feeder_only: bool, network: bool, feeder: Option<Art>) -> bool {
    feeder_only && !network && feeder != Some(Art::Stack)
}

impl Art {
    /// The best guess for a scanner never opened, from the words its driver has for it.
    pub fn guess(kind: &str) -> Art {
        let kind = kind.to_ascii_lowercase();
        if kind.contains("flatbed") {
            Art::Glass
        } else if kind.contains("multi") {
            Art::Both
        } else {
            Art::Sheet
        }
    }
}

/// Scanners are known by what they are called: SANE's name for a USB scanner changes when it
/// is plugged in again.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub struct Prefs {
    pub last: Option<String>,
    /// How SANE knew it, to use it again before a search has found it.
    pub device: Option<Device>,
    /// What was chosen for documents.
    pub of: BTreeMap<String, Settings>,
    #[serde(default)]
    pub photo: BTreeMap<String, Settings>,
    /// The looks chosen for each scanner's documents and photos, where they differ.
    #[serde(default)]
    pub document_looks: BTreeMap<String, Mode>,
    #[serde(default)]
    pub photo_looks: BTreeMap<String, Mode>,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub arts: BTreeMap<String, Art>,
    /// The scanners whose paper was kept while Automatic was the first choice for a feeder. What
    /// was kept before that is the paper then in use, chosen or not.
    #[serde(default)]
    pub automatic: BTreeSet<String>,
    #[serde(default)]
    pub new_pages: Automatic,
    /// The switch "Show cleaning steps" is off.
    #[serde(default)]
    pub hide_steps: bool,
    /// Languages read besides the desktop's, by Tesseract's names.
    #[serde(default)]
    pub languages: BTreeSet<String>,
    /// Scanners whose source the person chose, for documents and for photos.
    #[serde(default)]
    picked: BTreeSet<String>,
    #[serde(default)]
    picked_photo: BTreeSet<String>,
}

/// Which of the automatic steps a new page starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Automatic {
    pub crop: bool,
    pub straighten: bool,
    pub upright: bool,
    /// Blank pages are left out.
    pub blank: bool,
}

impl Default for Automatic {
    fn default() -> Automatic {
        Automatic {
            crop: true,
            straighten: true,
            upright: true,
            blank: true,
        }
    }
}

impl Prefs {
    pub fn load(path: &Path) -> Prefs {
        let read = fs::read(path).ok();
        read.and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Ok(bytes) = serde_json::to_vec(self) {
            // Written beside and moved into place, so that a crash loses no choice made before.
            // Forgetting the latest is harmless.
            let new = path.with_extension("json.new");
            if fs::write(&new, bytes).is_ok() {
                let _ = fs::rename(new, path);
            }
        }
    }

    /// The person chose where to scan from: it is kept from then on.
    pub fn pick_source(&mut self, scanner: &str) {
        let picked = match self.kind {
            Kind::Document => &mut self.picked,
            Kind::Photo => &mut self.picked_photo,
        };
        picked.insert(scanner.to_owned());
    }

    /// Back to "Automatic".
    pub fn unpick_source(&mut self, scanner: &str) {
        match self.kind {
            Kind::Document => &mut self.picked,
            Kind::Photo => &mut self.picked_photo,
        }
        .remove(scanner);
    }

    pub fn picked_source(&self, scanner: &str) -> bool {
        match self.kind {
            Kind::Document => self.picked.contains(scanner),
            Kind::Photo => self.picked_photo.contains(scanner),
        }
    }

    /// The glass, for a scan to fall back on when the feeder holds nothing: only while the
    /// person has not chosen where to scan from. `settings` are those of the feeder.
    pub fn otherwise(
        &self,
        scanner: &str,
        offer: &Offer,
        letter: bool,
        settings: &Settings,
    ) -> Option<Settings> {
        let from_feeder = settings.source != Source::Glass;
        if self.picked_source(scanner) || !from_feeder {
            return None;
        }
        offer.source(Source::Glass)?;
        let mut glass = settings.clone();
        glass.source = Source::Glass;
        Some(settle(offer, Some(&glass), letter))
    }

    /// Keeps what is chosen for the kind being scanned.
    pub fn remember(&mut self, scanner: &str, settings: &Settings) {
        self.last = Some(scanner.to_owned());
        let of = match self.kind {
            Kind::Document => {
                self.automatic.insert(scanner.to_owned());
                &mut self.of
            }
            Kind::Photo => &mut self.photo,
        };
        of.insert(scanner.to_owned(), settings.clone());
    }

    /// The look of pages of the kind being scanned on `scanner`.
    pub fn look(&self, scanner: &str) -> Mode {
        let looks = match self.kind {
            Kind::Document => &self.document_looks,
            Kind::Photo => &self.photo_looks,
        };
        looks.get(scanner).copied().unwrap_or(self.kind.look())
    }

    pub fn set_look(&mut self, scanner: &str, mode: Mode) {
        let looks = match self.kind {
            Kind::Document => &mut self.document_looks,
            Kind::Photo => &mut self.photo_looks,
        };
        looks.insert(scanner.to_owned(), mode);
    }

    /// "Automatic": a document goes through the feeder, both sides of one that reads both, with
    /// the glass behind it (`otherwise`); a photo goes on the glass.
    fn first_sources(&self) -> &'static [Source] {
        match self.kind {
            Kind::Document => &[Source::BothSides, Source::Feeder],
            Kind::Photo => &[Source::Glass, Source::Feeder],
        }
    }

    /// Where "Automatic" starts on a scanner that offers this.
    pub fn default_source(&self, offer: &Offer) -> Source {
        settle_first(offer, None, false, self.first_sources()).source
    }

    /// What to scan the kind being scanned with on `scanner`.
    pub fn settle(&self, scanner: &str, offer: &Offer, letter: bool) -> Settings {
        let mut before = self.before(scanner, offer);
        if let Some(before) = &mut before
            && !self.picked_source(scanner)
        {
            before.source = self.default_source(offer);
        }
        let mut settings = settle_first(offer, before.as_ref(), letter, self.first_sources());
        if before.is_none() && self.kind == Kind::Photo {
            settings.dpi = finest(offer, settings.source).unwrap_or(settings.dpi);
        }
        settings
    }
}

impl Prefs {
    /// The settings kept for a scanner, for what it offers.
    pub fn before(&self, scanner: &str, offer: &Offer) -> Option<Settings> {
        let of = match self.kind {
            Kind::Document => &self.of,
            Kind::Photo => &self.photo,
        };
        let mut settings = of.get(scanner)?.clone();
        let usual = matches!(settings.paper, Paper::Letter | Paper::A4);
        // Photo settings are all kept with Automatic on offer, so theirs are what was chosen.
        let document = self.kind == Kind::Document;
        if document && offer.feeder_only && usual && !self.automatic.contains(scanner) {
            settings.paper = Paper::Full;
        }
        Some(settings)
    }
}

/// The finest a photo starts with.
fn finest(offer: &Offer, source: Source) -> Option<u32> {
    let dpis = offer.source(source).map(resolutions);
    dpis.into_iter().flatten().filter(|&d| d <= PHOTO_DPI).max()
}

/// The resolutions of a source that are offered to the person.
pub fn resolutions(from: &SourceOffer) -> Vec<u32> {
    let all = from.resolutions.iter().copied();
    all.filter(|&d| d <= MAX_DPI).collect()
}

/// The colors offered to the person: a scanner that gives gray can be shown in black and white,
/// whether or not its driver has a mode for that.
pub fn colors(from: &SourceOffer) -> Vec<Color> {
    let mut colors = from.colors.clone();
    if colors.contains(&Color::Gray) && !colors.contains(&Color::BlackWhite) {
        colors.push(Color::BlackWhite);
    }
    colors
}

/// What to scan with: what was chosen before as far as the scanner still offers it, else color
/// at 300 dpi on the usual paper. A scanner with nothing but a feeder takes sheets of any size, so
/// there all of it is scanned and the sheet cropped.
pub fn settle(offer: &Offer, before: Option<&Settings>, letter: bool) -> Settings {
    settle_first(offer, before, letter, &[])
}

/// As `settle`, starting from the first of `first` that is offered when none was chosen.
fn settle_first(
    offer: &Offer,
    before: Option<&Settings>,
    letter: bool,
    first: &[Source],
) -> Settings {
    fn keep<T: PartialEq + Copy>(offered: &[T], before: Option<T>, else_: &[T]) -> Option<T> {
        before
            .filter(|b| offered.contains(b))
            .or_else(|| else_.iter().copied().find(|e| offered.contains(e)))
            .or_else(|| offered.first().copied())
    }
    let sources: Vec<Source> = offer.sources.iter().map(|s| s.source).collect();
    let source = keep(&sources, before.map(|s| s.source), first).unwrap_or(Source::Glass);
    let from = offer.source(source);
    let dpis = from.map(resolutions).unwrap_or_default();
    let nearest = dpis.iter().copied().min_by_key(|d| d.abs_diff(USUAL_DPI));
    // A sheet longer than was asked for loses its end in a feeder.
    let paper = match (source != Source::Glass, letter) {
        (true, _) => Paper::Full,
        (false, true) => Paper::Letter,
        (false, false) => Paper::A4,
    };
    let colors = from.map(colors).unwrap_or_default();
    let papers = from.map_or(&[][..], |f| &f.papers);
    Settings {
        source,
        color: keep(&colors, before.map(|s| s.color), &[Color::Color]).unwrap_or(Color::Color),
        dpi: before
            .map(|s| s.dpi)
            .filter(|d| dpis.contains(d))
            .or_else(|| {
                // Else the finest this source has below what was chosen, or near the usual.
                let wanted = before.map_or(USUAL_DPI, |s| s.dpi);
                dpis.iter().copied().filter(|&d| d <= wanted).max()
            })
            .filter(|_| before.is_some())
            .or(nearest)
            .unwrap_or(USUAL_DPI),
        paper: keep(papers, before.map(|s| s.paper), &[paper]).unwrap_or(Paper::Full),
        depth: None,
        set: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer() -> Offer {
        let glass = SourceOffer {
            source: Source::Glass,
            colors: vec![Color::Gray, Color::Color],
            resolutions: vec![100, 200, 400, 600, 1200],
            papers: vec![Paper::Letter, Paper::A4, Paper::Full],
        };
        let feeder = SourceOffer {
            source: Source::Feeder,
            resolutions: vec![100, 200, 300],
            papers: vec![Paper::Letter, Paper::Legal, Paper::Full],
            ..glass.clone()
        };
        Offer {
            sources: vec![glass, feeder],
            feeder_only: false,
            options: Vec::new(),
        }
    }

    #[test]
    fn what_was_chosen_is_kept_as_far_as_the_source_offers_it() {
        let before = Settings {
            source: Source::Feeder,
            color: Color::BlackWhite,
            dpi: 600,
            paper: Paper::Legal,
            ..Settings::default()
        };
        let s = settle(&offer(), Some(&before), true);
        assert_eq!(
            (s.source, s.color, s.dpi, s.paper),
            (Source::Feeder, Color::BlackWhite, 300, Paper::Legal)
        );
        // The glass has no Legal, and does have 600.
        let glass = Settings {
            source: Source::Glass,
            ..before
        };
        let s = settle(&offer(), Some(&glass), true);
        assert_eq!((s.dpi, s.paper), (600, Paper::Letter));
    }

    #[test]
    fn choices_kept_by_an_earlier_version_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scanners.json");
        fs::write(&path, r#"{"last":"A","device":null,"of":{}}"#).unwrap();
        let prefs = Prefs::load(&path);
        assert_eq!(
            (prefs.last.as_deref(), prefs.kind),
            (Some("A"), Kind::Document)
        );
    }

    #[test]
    fn choices_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scanners.json");
        let mut prefs = Prefs::default();
        prefs.remember("Example Paper Mill", &settle(&offer(), None, true));
        prefs.save(&path);
        assert_eq!(Prefs::load(&path), prefs);
        assert_eq!(Prefs::load(&dir.path().join("none")), Prefs::default());
    }

    #[test]
    fn saving_puts_a_whole_new_file_in_place_of_the_old() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scanners.json");
        fs::write(&path, b"old").unwrap();
        // Another name for the old file, which writing in place would change.
        let other = dir.path().join("other");
        fs::hard_link(&path, &other).unwrap();
        Prefs::default().save(&path);
        assert_eq!(fs::read(&other).unwrap(), b"old");
        assert_eq!(Prefs::load(&path), Prefs::default());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
