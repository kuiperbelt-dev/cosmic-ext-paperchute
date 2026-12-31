//! The scanner in the window: which one, what it is asked for, the scan under way and what
//! went wrong.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use cosmic::widget::image::Handle;
use cosmic_ext_devices::paper;
use scan_core::look::Mode;
use scan_device::{
    Color, Device, ErrorKind, Offer, Paper, Settings, Source, SourceOffer, search, usb,
};

use super::motion::Glide;
use crate::doc::PageId;
use crate::engine::{Reach, SILENT, ScanJob, Shown, fewest_sheets};
use crate::fl;
use crate::kind::{self, Announced, Clues, Connection, Usb, connection};
use crate::prefs::{self, Art, Automatic, Kind, Prefs};

#[derive(Debug, Clone)]
pub enum Choice {
    Scanner(usize),
    Source(usize),
    BothSides(bool),
    Color(usize),
    Resolution(usize),
    Paper(usize),
    /// Documents or photos.
    Kind(Kind),
    /// The look pages of this kind start with on this scanner.
    PageLook(Mode),
    Start,
    Stop,
    TryAgain,
    /// Time to look for scanners again.
    Watch,
    /// Time to hear the network again, while scanners to choose from are on show.
    Browse,
    SearchAgain,
}

/// How long after a press on the big button the next does nothing: what it says has changed
/// under the pointer, and a double click would press that too.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// Whether a press at `now` counts: not the second of a double click after the one at
/// `last`, which it then keeps.
pub fn first_press(last: &mut Option<Instant>, now: Instant) -> bool {
    let fresh = |at| now.saturating_duration_since(at) < DOUBLE_CLICK;
    if last.is_some_and(fresh) {
        return false;
    }
    *last = Some(now);
    true
}

#[derive(Default)]
pub struct Running {
    /// Both sides of each sheet were asked for.
    both_sides: bool,
    /// A sheet is through and the next is waited for.
    pub waiting: bool,
    pub stopping: bool,
    /// Done was pressed: no sheet after the one going through.
    pub finishing: bool,
    /// The scanner is being opened.
    pub opening: bool,
    /// A page has come, and whether another will is not known yet: the feeder may be empty.
    between: bool,
    /// The page on its way, as far as it has come.
    pub preview: Option<Handle>,
    /// The edge shown, which runs after the rows of the preview.
    pub glide: Glide,
    /// The look its pages start with.
    pub look: Option<Mode>,
    /// Pages this scan has brought.
    pub pages: u32,
    /// A sheet has been waited for.
    waited: bool,
    /// Given up: no page of it is taken.
    dropped: bool,
    /// A page is scanned again.
    again: Option<Again>,
    /// The front of the sheet whose back is to come.
    front: Option<PageId>,
    /// When the scanner last sent something.
    heard: Option<Instant>,
    silent: bool,
}

/// The words to choose from and the one chosen; `None` where there is nothing to choose.
pub struct Lists<'a> {
    /// Whether both sides are read, where the feeder can.
    pub both_sides: Option<bool>,
    pub sources: Option<(&'a [String], Option<usize>)>,
    pub colors: (&'a [String], Option<usize>),
    pub resolutions: (&'a [String], Option<usize>),
    pub papers: Option<(&'a [String], Option<usize>)>,
}

/// A scan that sends nothing for this long is said to be waited for.
const SILENT_AFTER: Duration = Duration::from_secs(60);

/// How long what a scanner said of one try is shown. It tells of a scanner only when a scan
/// starts, so whether it still holds cannot be known.
const MOMENT: Duration = Duration::from_secs(30);

/// Whether a scan's error is of a thing the person changes at the scanner, or that passes by
/// itself. One the scanner does not name can be a jam: Brother's network scanners do not say.
fn momentary(error: ErrorKind) -> bool {
    matches!(
        error,
        ErrorKind::NoPaper
            | ErrorKind::Jam
            | ErrorKind::CoverOpen
            | ErrorKind::Busy
            | ErrorKind::Other
    )
}

/// What went wrong last, and what trying again means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrong {
    Asking(ErrorKind),
    Scanning(ErrorKind),
}

/// How the last scan ended, when it did not end well: said above the page until the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    pub error: ErrorKind,
    /// Pages it brought first.
    pub pages: u32,
}

/// What the scanner's card says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// The first search is under way.
    Looking,
    NotFound,
    /// Several are there and none is chosen.
    Choose,
    NotConnected,
    /// Being asked what it offers.
    Connecting,
    /// Plugged in, and no driver gets an answer from it.
    NotResponding,
    Ready,
    Scanning,
    /// Cancel was pressed and the scanner has not stopped yet.
    Canceling,
    /// A scan under way has sent nothing for a while.
    Silence,
    NextSheet,
    Wrong(ErrorKind),
}

/// What the big button does, which is also what it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Scan,
    /// A scan that adds to the pages there are.
    NextPage,
    Cancel,
    /// Ends the wait for a next sheet.
    Done,
    /// The scanner is asked again; no page is taken.
    TryAgain,
    /// The scanner is not there to scan from.
    SearchAgain,
}

/// The page a scan is to put a new one in place of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Again {
    pub page: PageId,
    /// Its number, when it has one.
    pub number: Option<usize>,
    /// It is one side of a sheet read on both.
    pub both: bool,
    /// It was read from the glass.
    pub glass: bool,
}

/// What the engine should be asked next.
#[derive(Debug)]
pub enum Do {
    Nothing,
    /// Look for scanners.
    Find(Reach),
    Look(Box<Device>),
    /// Both: the scanner is asked at its address while the search goes on.
    FindAndLook(Reach, Box<Device>),
    /// Give up the look under way.
    StopLook,
    Scan(Box<ScanJob>),
    Stop,
    /// End the scan once the sheet going through, if any, is kept.
    Finish,
}

/// How often a scanner that is not there is asked for at its address without anyone having
/// asked for it.
const PROBE_AGAIN: Duration = Duration::from_secs(60);

/// How long a network scanner may take to wake up after the app has started. Until then it is
/// connecting, though a search has not found it.
const WAKES_WITHIN: Duration = Duration::from_secs(45);

pub struct Scanning {
    devices: Vec<Device>,
    chosen: Option<usize>,
    /// Finished searches in a row without the chosen scanner.
    missed: u32,
    /// A search of this run has found it, or it was picked.
    seen: bool,
    /// The chosen scanner is not there, and is listed to say so.
    away: bool,
    /// Its offer is being asked for.
    looking: bool,
    /// The chosen scanner, which a search did not find, is being asked at its address: one
    /// that sleeps may announce nothing and still answer. True when the person waits for it.
    probing: Option<bool>,
    /// When it last was.
    probed: Option<Instant>,
    /// The chosen scanner was opened while a search was under way, which may have missed it
    /// for that reason.
    opened: bool,
    offer: Option<Offer>,
    pub settings: Settings,
    colors: Vec<Color>,
    resolutions: Vec<u32>,
    source_words: Vec<String>,
    color_words: Vec<String>,
    resolution_words: Vec<String>,
    paper_words: Vec<String>,
    pub running: Option<Running>,
    /// When the big button was last pressed.
    pressed: Option<Instant>,
    /// A scan the window is done with, until the engine says that it is too.
    ending: VecDeque<Running>,
    /// The person gave up waiting for the chosen scanner.
    pub given_up: bool,
    /// When the app started.
    started: Option<Instant>,
    /// The last scan of both sides gave an odd number of pages.
    one_side: bool,
    wrong: Option<Wrong>,
    /// When a momentary error came in.
    said: Option<Instant>,
    /// A scan has been started in this window.
    scanned: bool,
    /// The last scan broke off.
    pub broke: Option<Ended>,
    /// A look for scanners is under way.
    finding: bool,
    /// One the person waits for: the first, or one asked for.
    asked: bool,
    /// USB scanners pulled out in this run, whose cards stay.
    gone: Vec<Device>,
    /// One has been made.
    looked: bool,
    prefs: Prefs,
    file: PathBuf,
    letter: bool,
    /// What scanners announce on the network.
    announced: Vec<Announced>,
    /// How the listed scanners on USB are made, by SANE's name for them.
    usb: BTreeMap<String, Usb>,
}

/// What a scanner is called: its maker and model, or only the model where the maker is the
/// protocol it speaks.
pub fn shown_name(device: &Device) -> String {
    match device.vendor.as_str() {
        "" | "eSCL" | "WSD" | "Noname" => device.model.clone(),
        vendor if device.model.starts_with(vendor) => device.model.clone(),
        vendor => format!("{vendor} {}", device.model),
    }
}

/// Where the scanner kept as the choice is among those found. One of the same name at
/// another address is taken only when the search is over: the one kept may answer later.
fn kept(wanted: &Device, devices: &[Device], done: bool) -> Option<usize> {
    let known = search::again(wanted, devices)
        .or_else(|| done.then(|| search::moved(wanted, devices)).flatten());
    let name = shown_name(wanted);
    let at = search::address(wanted);
    let by_model = || {
        devices.iter().find(|d| {
            let elsewhere = at.is_some() && search::address(d).is_some_and(|a| Some(a) != at);
            shown_name(d) == name && !elsewhere
        })
    };
    let found = known.or_else(by_model)?;
    devices.iter().position(|d| d == found)
}

/// Whether this is the card of a scanner that does not answer.
fn silent(device: &Device) -> bool {
    search::backend(&device.name) == SILENT
}

/// Whether two names are of one model, however a driver or the device itself writes it.
fn same_model(a: &Device, b: &Device) -> bool {
    let (a, b) = (shown_name(a).to_lowercase(), shown_name(b).to_lowercase());
    let last = |name: &str| name.split_whitespace().last().map(str::to_owned);
    a == b || last(&a).is_some_and(|model| last(&b) == Some(model))
}

/// The sources named in the list.
fn listed(offer: &Offer) -> impl Iterator<Item = Source> + '_ {
    let feeder = offer.source(Source::Feeder).is_some();
    let all = offer.sources.iter().map(|s| s.source);
    all.filter(move |&s| s != Source::BothSides || !feeder)
}

fn source_word(source: Source) -> String {
    match source {
        Source::Glass => fl!("source-glass"),
        Source::Feeder => fl!("source-feeder"),
        Source::BothSides => fl!("source-both"),
    }
}

fn color_word(color: Color) -> String {
    match color {
        Color::Color => fl!("color-color"),
        Color::Gray => fl!("look-gray"),
        Color::BlackWhite => fl!("look-bw"),
    }
}

fn paper_word(paper: Paper) -> String {
    match paper {
        Paper::Letter => fl!("paper-letter"),
        Paper::Legal => fl!("paper-legal"),
        Paper::A4 => "A4".into(),
        Paper::A5 => "A5".into(),
        Paper::Full => fl!("paper-full"),
    }
}

/// What to do about an error, where the person can do something; `button` is what the big
/// button says.
pub fn advice(kind: ErrorKind, button: &str) -> Option<String> {
    match kind {
        ErrorKind::NoPaper => Some(fl!("scan-no-paper-do", button = button)),
        ErrorKind::Jam => Some(fl!("scan-jam-do", button = button)),
        ErrorKind::CoverOpen => Some(fl!("scan-cover-do", button = button)),
        ErrorKind::Busy => Some(fl!("scan-busy-do", button = button)),
        ErrorKind::Other => Some(fl!("scan-error-do", button = button)),
        _ => None,
    }
}

/// An error in a sentence. An empty feeder is said with what to do.
pub fn wrong_words(kind: ErrorKind, button: &str) -> String {
    match kind {
        ErrorKind::NoPaper => {
            let found = fl!("scan-no-paper");
            let do_this = fl!("scan-no-paper-do", button = button);
            format!("{found}. {do_this}.")
        }
        _ => error_name(kind),
    }
}

/// The state on the scanner's card. Where the window has no pages, the stage beside it says
/// an empty feeder in full, and the card only names it.
pub fn card_words(kind: ErrorKind, button: &str, pages: bool) -> String {
    match kind {
        ErrorKind::NoPaper if !pages => fl!("scan-no-paper-short"),
        _ => wrong_words(kind, button),
    }
}

/// What the error is, in a few words.
pub fn error_name(kind: ErrorKind) -> String {
    match kind {
        ErrorKind::Jam => fl!("scan-jam"),
        ErrorKind::CoverOpen => fl!("scan-cover"),
        ErrorKind::NoPaper => fl!("scan-no-paper"),
        ErrorKind::Busy => fl!("scan-busy"),
        ErrorKind::AccessDenied => fl!("scan-denied"),
        ErrorKind::Gone => fl!("scan-gone"),
        ErrorKind::NoSupport => fl!("scan-no-support"),
        ErrorKind::Other => fl!("scan-error"),
    }
}

impl Running {
    /// The page this scan is to put a new one in place of.
    pub fn again(&self) -> Option<Again> {
        self.again
    }
}

impl Scanning {
    /// `file` keeps the choices.
    pub fn new(file: PathBuf) -> Scanning {
        Scanning {
            devices: Vec::new(),
            chosen: None,
            missed: 0,
            seen: false,
            away: false,
            looking: false,
            probing: None,
            probed: None,
            opened: false,
            offer: None,
            settings: Settings::default(),
            colors: Vec::new(),
            resolutions: Vec::new(),
            source_words: Vec::new(),
            color_words: Vec::new(),
            resolution_words: Vec::new(),
            paper_words: Vec::new(),
            running: None,
            pressed: None,
            ending: VecDeque::new(),
            given_up: false,
            started: None,
            one_side: false,
            wrong: None,
            said: None,
            scanned: false,
            broke: None,
            finding: true,
            asked: true,
            gone: Vec::new(),
            looked: false,
            prefs: Prefs::load(&file),
            file,
            letter: paper::paper() == Some(paper::LETTER),
            announced: Vec::new(),
            usb: BTreeMap::new(),
        }
    }

    pub fn ready(&self) -> bool {
        self.offer.is_some() && self.running.is_none()
    }

    /// Whether sizes are said in inches, as where Letter is the paper.
    pub fn inches(&self) -> bool {
        self.letter
    }

    /// Whether any scanner is known.
    pub fn any(&self) -> bool {
        !self.devices.is_empty()
    }

    /// The app has just started, and the scanner used last may be asleep.
    pub fn started(&mut self, now: Instant) {
        self.started = Some(now);
    }

    /// The scanner used last, to be asked at once without waiting for a search to find it.
    pub fn remembered(&mut self) -> Do {
        let Some(device) = self.prefs.device.clone() else {
            return Do::Nothing;
        };
        self.devices = vec![device];
        self.choose(0)
    }

    /// How the listed USB scanners are made, as the search that listed them read it.
    pub fn set_usb(&mut self, usb: BTreeMap<String, Usb>) {
        self.usb = usb;
        self.keep_art();
    }

    fn choose(&mut self, at: usize) -> Do {
        self.chosen = Some(at);
        self.probing = None;
        self.offer = None;
        self.wrong = None;
        self.given_up = false;
        self.one_side = false;
        match self.devices.get(at) {
            Some(device) if !self.away && !silent(device) => {
                self.looking = true;
                Do::Look(Box::new(device.clone()))
            }
            _ => Do::Nothing,
        }
    }

    fn chosen_device(&self) -> Option<&Device> {
        self.chosen.and_then(|i| self.devices.get(i))
    }

    /// Makes the chosen scanner the one to come back to. Only what the person does comes here.
    fn keep_choice(&mut self) {
        let Some(device) = self.chosen_device().filter(|d| !silent(d)).cloned() else {
            return;
        };
        self.prefs.last = Some(shown_name(&device));
        self.prefs.device = Some(device);
    }

    /// Scanners found so far; `done` when no more will come from this search. The one the
    /// person chose stays chosen whether it is found or not.
    pub fn found(&mut self, found: Result<Vec<Device>, ErrorKind>, done: bool) -> Do {
        let denied = matches!(found, Err(ErrorKind::AccessDenied));
        let asked = self.listed(found, done);
        let refused = Some(Wrong::Asking(ErrorKind::AccessDenied));
        if denied {
            self.wrong = refused;
        } else if done && (self.devices.is_empty() || self.away) && self.wrong == refused {
            self.wrong = None;
        }
        asked
    }

    fn listed(&mut self, found: Result<Vec<Device>, ErrorKind>, done: bool) -> Do {
        let mut probe = None;
        let waited_for = self.asked;
        if done {
            self.finding = false;
            self.asked = false;
            self.looked = true;
        }
        let mut devices = match found {
            Ok(devices) => devices,
            Err(ErrorKind::NoSupport) => {
                self.wrong = Some(Wrong::Asking(ErrorKind::NoSupport));
                Vec::new()
            }
            Err(_) => Vec::new(),
        };
        let found_count = Some(devices.len());
        // The one chosen before, or else the only one, on show.
        let was = self.chosen_device().cloned();
        let only = matches!(&found_count, Some(n) if *n <= 1);
        let wanted = self
            .prefs
            .device
            .clone()
            .or_else(|| was.clone().filter(|_| only));
        // The card of a silent scanner stands for the one of its model that is waited for.
        let stands_in = |w: &Device| devices.iter().position(|d| silent(d) && same_model(d, w));
        let at = wanted
            .as_ref()
            .and_then(|w| kept(w, &devices, done).or_else(|| stands_in(w)));
        match (at, &wanted) {
            (Some(_), _) => {
                self.missed = 0;
                self.seen = true;
                self.away = false;
                self.probing = None;
            }
            // A search still under way has not yet come to every scanner, and one that was
            // busy while it was asked for is none the less there.
            (None, Some(w)) if done && !self.opened && self.running.is_none() => {
                self.missed += 1;
                // One that has been there may be left out of one search.
                if self.missed > u32::from(self.seen) {
                    if self.may_sleep(w) && self.looking {
                        // Being asked already, and its answer decides.
                        self.probing = Some(waited_for);
                    } else if self.may_sleep(w) && self.probe_due(waited_for) {
                        probe = Some(w.clone());
                    } else if self.probing.is_none() {
                        self.away = true;
                    }
                }
            }
            _ => {}
        }
        if done {
            self.opened = false;
        }
        // Only a scanner the person chose, or one just pulled out, is waited for; another is
        // let go.
        let pulled = was.as_ref().is_some_and(|w| self.gone.contains(w));
        let keep = self.prefs.device.is_some() || pulled || !self.away;
        // Cards of scanners pulled out stay, so they count among those to choose from.
        let cards = devices.len() + self.gone.len();
        let chosen = match (at, wanted) {
            (Some(at), _) => Some(devices[at].clone()),
            (None, Some(wanted)) if keep => {
                // One pulled out has its card already.
                let card = self.gone.iter().find(|g| same_model(g, &wanted));
                Some(card.cloned().unwrap_or_else(|| {
                    devices.push(wanted.clone());
                    wanted
                }))
            }
            _ => {
                self.away = false;
                // Of several, none used before, the person chooses.
                let choice = self.prefs.device.is_none() && cards > 1;
                devices.first().filter(|_| !choice).cloned()
            }
        };
        self.devices = self.in_place(devices);
        let at = chosen.and_then(|c| self.devices.iter().position(|d| *d == c));
        let Some(at) = at else {
            self.chosen = None;
            self.looking = false;
            self.offer = None;
            return Do::Nothing;
        };
        self.chosen = Some(at);
        if let Some(device) = probe {
            return Do::Look(Box::new(self.probe(device, waited_for)));
        }
        if self.away {
            self.offer = None;
            self.looking = false;
            self.wrong = None;
            return Do::Nothing;
        }
        let same = was.is_some_and(|d| d.name == self.devices[at].name);
        let failed = matches!(self.wrong, Some(Wrong::Asking(_)));
        let settled = self.offer.is_some() || self.looking || self.given_up || (failed && !done);
        if same && settled {
            Do::Nothing
        } else {
            self.choose(at)
        }
    }

    /// The person asks for every backend to be searched.
    fn search_all(&mut self) -> Do {
        if self.running.is_some() || self.searching() {
            return Do::Nothing;
        }
        self.finding = true;
        self.asked = true;
        match self.chosen_device().cloned() {
            Some(device) if self.away && self.may_sleep(&device) => {
                Do::FindAndLook(Reach::All, Box::new(self.probe(device, true)))
            }
            _ => Do::Find(Reach::All),
        }
    }

    /// Whether this is a scanner that may be there and not announce itself.
    fn may_sleep(&self, device: &Device) -> bool {
        connection(device) == Some(Connection::Network) && !self.gone.contains(device)
    }

    /// Whether to ask the chosen scanner at its address: always for the person, and before
    /// one that was there is called away; now and then for one that is away.
    fn probe_due(&self, waited_for: bool) -> bool {
        let long_ago = self.probed.is_none_or(|at| at.elapsed() >= PROBE_AGAIN);
        self.probing.is_none() && (waited_for || !self.given_up && (!self.away || long_ago))
    }

    fn probe(&mut self, device: Device, waited_for: bool) -> Device {
        self.probing = Some(waited_for);
        self.probed = Some(Instant::now());
        device
    }

    /// What the scanner a search did not find answered at its address. True when that is all
    /// there is to do about it.
    fn probe_answered(&mut self, offer: &Result<Offer, ErrorKind>) -> bool {
        self.probing = None;
        let there = match offer {
            Ok(_) => true,
            Err(kind) => *kind == ErrorKind::Busy,
        };
        if there {
            (self.away, self.seen, self.missed) = (false, true, 0);
            // One that was ready all along keeps its settings.
            return self.offer.is_some();
        }
        if self.running.is_none() {
            (self.away, self.looking, self.offer, self.wrong) = (true, false, None, None);
        }
        true
    }

    /// The chosen scanner is listed as not there.
    pub fn waiting_for_it(&self) -> bool {
        self.away
    }

    /// Looks again without anyone having asked.
    fn look_again(&mut self, reach: Reach) -> Do {
        if self.running.is_some() || self.finding {
            return Do::Nothing;
        }
        self.finding = true;
        Do::Find(reach)
    }

    /// USB scanners were pulled out. Their cards stay, and say that they are not connected.
    pub fn unplugged(&mut self, addresses: &[(u32, u32)], none_left: bool) {
        let went = |d: &Device| match usb::numbers(&d.name) {
            Some(at) => addresses.contains(&at),
            None => none_left && connection(d) != Some(Connection::Network),
        };
        for device in self.devices.iter().filter(|d| went(d)) {
            if !silent(device) && !self.gone.contains(device) {
                self.gone.push(device.clone());
            }
        }
        if self.chosen_device().is_some_and(went) {
            // Gone for certain: the next search's word is taken at once.
            self.probing = None;
            self.seen = false;
            self.opened = false;
            self.away = true;
            self.looking = false;
            self.offer = None;
            self.wrong = None;
        }
    }

    /// `found` in the order of the list there is: each scanner keeps its place, the card of
    /// one pulled out stays where it was, and new ones come last.
    fn in_place(&mut self, found: Vec<Device>) -> Vec<Device> {
        let mut new: Vec<Option<Device>> = found.into_iter().map(Some).collect();
        let mut listed = Vec::with_capacity(new.len());
        for old in &self.devices {
            let pulled = self.gone.contains(old);
            let is = |d: &Device| {
                d == old
                    || d.name == old.name
                    || (silent(d) || silent(old) || pulled) && same_model(d, old)
                    || search::again(old, std::slice::from_ref(d)).is_some()
            };
            let at = new.iter().position(|d| d.as_ref().is_some_and(is));
            match at.and_then(|at| new[at].take()) {
                Some(back) => {
                    self.gone.retain(|g| g != old);
                    listed.push(back);
                }
                None if pulled => listed.push(old.clone()),
                None => {}
            }
        }
        listed.extend(new.into_iter().flatten());
        listed
    }

    /// Whether the card at `at` is of a scanner pulled out.
    fn is_gone(&self, at: usize) -> bool {
        self.devices.get(at).is_some_and(|d| self.gone.contains(d))
    }

    /// The person chose from the list.
    fn pick(&mut self, mut at: usize) -> Do {
        // The scan under way is the chosen one's.
        if at >= self.devices.len() || self.running.is_some() || self.is_gone(at) {
            return Do::Nothing;
        }
        if self.away {
            let Some(gone) = self.chosen else {
                return Do::Nothing;
            };
            if at == gone {
                return Do::Nothing;
            }
            // No longer the choice, so no longer listed, unless its card was on show when
            // it was pulled out.
            if !self.gone.contains(&self.devices[gone]) {
                self.devices.remove(gone);
                at -= usize::from(at > gone);
            }
            self.away = false;
        }
        self.missed = 0;
        self.seen = true;
        let asked = self.choose(at);
        self.keep_choice();
        self.prefs.save(&self.file);
        asked
    }

    pub fn offered(&mut self, name: &str, offer: Result<Offer, ErrorKind>) {
        // An answer about a scanner no longer chosen is of no interest.
        let Some(device) = self.chosen_device().cloned() else {
            return;
        };
        if device.name != name || self.away && self.probing.is_none() {
            return;
        }
        if self.probing.is_some() && self.probe_answered(&offer) {
            return;
        }
        self.looking = false;
        match offer {
            Ok(offer) => {
                self.opened = self.finding;
                let name = shown_name(&device);
                self.settings = self.prefs.settle(&name, &offer, self.letter);
                self.offer = Some(offer);
                self.keep_art();
                self.wrong = None;
                // SANE's name for the choice may have changed since it was kept.
                if self.prefs.last == Some(shown_name(&device))
                    && self.prefs.device != Some(device.clone())
                {
                    self.prefs.device = Some(device);
                    self.prefs.save(&self.file);
                }
                self.words();
            }
            Err(kind) => {
                self.offer = None;
                // A scanner only remembered may be switched off; that is no news.
                self.wrong = self.looked.then_some(Wrong::Asking(kind));
            }
        }
    }

    /// What the chosen source offers.
    fn from(&self) -> Option<&SourceOffer> {
        self.offer.as_ref()?.source(self.settings.source)
    }

    /// Scans from `source` from now on; the other lists follow it.
    fn take_from(&mut self, source: Source) {
        let Some(offer) = &self.offer else { return };
        let mut wanted = self.settings.clone();
        wanted.source = source;
        self.settings = prefs::settle(offer, Some(&wanted), self.letter);
        self.words();
    }

    fn pick_source(&mut self) {
        if let Some(name) = self.chosen_device().map(shown_name) {
            self.prefs.pick_source(&name);
        }
    }

    pub fn new_pages(&self) -> Automatic {
        self.prefs.new_pages
    }

    pub fn set_new_pages(&mut self, auto: Automatic) {
        self.prefs.new_pages = auto;
        self.prefs.save(&self.file);
    }

    /// Languages the person added to those of the desktop.
    pub fn languages(&self) -> &BTreeSet<String> {
        &self.prefs.languages
    }

    pub fn set_language(&mut self, code: &str, read: bool) {
        if read {
            self.prefs.languages.insert(code.to_owned());
        } else {
            self.prefs.languages.remove(code);
        }
        self.prefs.save(&self.file);
    }

    /// The lists to choose from, for the chosen source.
    fn words(&mut self) {
        let Some(offer) = &self.offer else { return };
        // "Automatic" leads the list.
        let automatic = std::iter::once(fl!("source-automatic"));
        let named = listed(offer).map(source_word);
        self.source_words = automatic.chain(named).collect();
        let Some(from) = offer.source(self.settings.source) else {
            return;
        };
        self.colors = prefs::colors(from);
        self.color_words = self.colors.iter().map(|&c| color_word(c)).collect();
        self.paper_words = from.papers.iter().map(|&p| paper_word(p)).collect();
        self.resolutions = prefs::resolutions(from);
        self.resolution_words = self
            .resolutions
            .iter()
            .map(|&d| fl!("status-dpi", dpi = d))
            .collect();
    }

    /// Scans one sheet, for its page to take the place of one there is.
    pub fn start_again(&mut self, again: Again, held: usize) -> Do {
        // What it replaces does not count against the pages that fit.
        self.start(held.saturating_sub(2), Some(again))
    }

    /// The page the running scan is to put a new one in place of.
    pub fn again(&self) -> Option<Again> {
        self.running.as_ref()?.again
    }

    /// The sheet and side of the page `id` that has just arrived, when both sides are read.
    pub fn sheet_of(&mut self, id: PageId, glass: bool) -> Option<(PageId, bool)> {
        // The glass answers for an empty feeder, and what lies on it has no back.
        if let Some(running) = self.told_of()
            && glass
        {
            running.both_sides = false;
        }
        let running = self.told_of().filter(|r| r.both_sides)?;
        if running.pages % 2 == 0 {
            running.front = Some(id);
            Some((id, false))
        } else {
            running.front.map(|front| (front, true))
        }
    }

    fn start(&mut self, held: usize, again: Option<Again>) -> Do {
        let (Some(offer), Some(at), None) = (&self.offer, self.chosen, &self.running) else {
            return Do::Nothing;
        };
        let mut settings = self.settings.clone();
        // A page scanned again is read from where it came: the glass, or the feeder's one
        // or two sides. A glass picked in "From" stays; one that is only Automatic's does
        // not, as the glass does not hold a page that came from the feeder.
        if let Some(again) = again {
            let feeder = if again.both {
                [Source::BothSides, Source::Feeder]
            } else {
                [Source::Feeder, Source::BothSides]
            };
            let feeder = feeder.into_iter().find(|&s| offer.source(s).is_some());
            let picked = self.prefs.picked_source(&shown_name(&self.devices[at]));
            match (again.both, settings.source) {
                _ if again.glass && offer.source(Source::Glass).is_some() => {
                    let mut glass = settings.clone();
                    glass.source = Source::Glass;
                    settings = prefs::settle(offer, Some(&glass), self.letter);
                }
                (true, Source::Feeder) if offer.source(Source::BothSides).is_some() => {
                    settings.source = Source::BothSides;
                }
                (false, Source::BothSides) => settings.source = Source::Feeder,
                (_, Source::Glass) if !again.glass && !picked => {
                    if let Some(source) = feeder {
                        let mut from = settings.clone();
                        from.source = source;
                        settings = prefs::settle(offer, Some(&from), self.letter);
                    }
                }
                _ => {}
            }
        }
        let both_sides = settings.source == Source::BothSides;
        let name = shown_name(&self.devices[at]);
        // A sheet from the feeder is waited for, not looked for on the glass.
        let behind = || self.prefs.otherwise(&name, offer, self.letter, &settings);
        let mut otherwise = again.is_none().then(behind).flatten();
        // A scanner with no mode for black and white gives gray, shown as black and white.
        let lacks = |from: &Settings| {
            let source = offer.source(from.source);
            source.is_some_and(|s| !s.colors.contains(&Color::BlackWhite))
        };
        let black_white = settings.color == Color::BlackWhite
            && (lacks(&settings) || otherwise.as_ref().is_some_and(lacks));
        if black_white {
            settings.color = Color::Gray;
            if let Some(glass) = &mut otherwise {
                glass.color = Color::Gray;
            }
        }
        let device = &self.devices[at];
        let network = connection(device) == Some(Connection::Network);
        let feeder = self.prefs.arts.get(&shown_name(device)).copied();
        let job = ScanJob {
            device: device.clone(),
            settings,
            otherwise,
            waits: again.is_none() && prefs::waits_for_sheets(offer.feeder_only, network, feeder),
            one: again.is_some(),
            held,
            black_white,
        };
        let look = self.prefs.look(&shown_name(&self.devices[at]));
        self.broke = None;
        self.said = None;
        self.scanned = true;
        self.running = Some(Running {
            opening: true,
            both_sides,
            again,
            look: Some(look),
            heard: Some(Instant::now()),
            ..Running::default()
        });
        self.wrong = None;
        self.one_side = false;
        self.keep_choice();
        self.prefs.save(&self.file);
        Do::Scan(Box::new(job))
    }

    /// The scan the engine's news is about: scans run one after another.
    pub fn told_of(&mut self) -> Option<&mut Running> {
        self.ending.front_mut().or(self.running.as_mut())
    }

    /// Gives up every scan: what they still send is not taken. An error of the last one
    /// goes too.
    pub fn abandon(&mut self) -> Do {
        let any = self.running.is_some() || !self.ending.is_empty();
        self.ending.extend(self.running.take());
        self.ending.iter_mut().for_each(|r| r.dropped = true);
        self.one_side = false;
        if matches!(self.wrong, Some(Wrong::Scanning(_))) {
            self.wrong = None;
        }
        self.broke = None;
        if any { Do::Stop } else { Do::Nothing }
    }

    /// The engine's news is about a scan given up.
    pub fn dropped(&self) -> bool {
        self.ending.front().is_some_and(|r| r.dropped)
    }

    /// Time passes: a scan that has sent nothing since before `now` for long is silent.
    pub fn tick(&mut self, now: Instant) {
        let old = |at| now.saturating_duration_since(at) >= MOMENT;
        if self.said.is_some_and(old) {
            self.forget_try(false);
        }
        if let Some(r) = &mut self.running {
            let since = r.heard.map(|at| now.saturating_duration_since(at));
            r.silent = !r.waiting && since.is_some_and(|since| since >= SILENT_AFTER);
        }
    }

    /// Stops telling how the last try ended. A line saying that pages are missing stays,
    /// unless a new choice is made: `chosen`.
    fn forget_try(&mut self, chosen: bool) {
        if matches!(self.wrong, Some(Wrong::Scanning(kind)) if chosen || momentary(kind)) {
            self.wrong = None;
        }
        let gone = |e: Ended| e.pages == 0 && (chosen || momentary(e.error));
        if self.broke.is_some_and(gone) {
            self.broke = None;
        }
        self.said = None;
    }

    /// Whether something is shown that goes away by itself.
    pub fn telling(&self) -> bool {
        self.said.is_some()
    }

    /// Whether a scan has been started in this window.
    pub fn has_scanned(&self) -> bool {
        self.scanned
    }

    fn hear(running: &mut Running) {
        (running.heard, running.silent) = (Some(Instant::now()), false);
    }

    pub fn connected(&mut self) {
        if let Some(running) = self.told_of() {
            running.opening = false;
            Self::hear(running);
        }
    }

    /// Whether a press on the big button at `now` counts.
    pub fn press(&mut self, now: Instant) -> bool {
        first_press(&mut self.pressed, now)
    }

    /// A page may be on its way: a scan that is not waiting for the person.
    pub fn sheet_due(&self) -> bool {
        self.running.as_ref().is_some_and(|r| !r.waiting)
    }

    /// No scan is under way, nor one the window is done with still ending.
    pub fn idle(&self) -> bool {
        self.running.is_none() && self.ending.is_empty()
    }

    /// A scan the window is done with may still hand over a sheet. A canceled one is not
    /// waited for.
    pub fn unfinished(&self) -> bool {
        self.ending.iter().any(|r| !r.stopping)
    }

    /// Ends the wait for a next sheet, as Done does.
    pub fn end_wait(&mut self) -> Do {
        match &self.running {
            Some(r) if r.waiting => self.choice(Choice::Stop, 0),
            _ => Do::Nothing,
        }
    }

    pub fn arriving(&mut self, shown: Shown) {
        if let Some(running) = self.told_of()
            && shown.height > 0
        {
            Self::hear(running);
            (running.waiting, running.between) = (false, false);
            // What has not come yet is see-through.
            let rows = shown.rgba.chunks_exact(shown.width.max(1) as usize * 4);
            let come = rows.take_while(|row| row[3] == 255).count();
            let down = come as f32 / shown.height as f32;
            running.glide.come(down, Instant::now());
            running.preview = Some(Handle::from_rgba(shown.width, shown.height, shown.rgba));
        }
    }

    /// A page is whole.
    pub fn arrived(&mut self) {
        if let Some(running) = self.told_of() {
            Self::hear(running);
            running.pages += 1;
            (running.waiting, running.between) = (false, true);
            running.preview = None;
            running.glide = Glide::default();
        }
    }

    /// A sheet is going through: there is nothing to wait for, and it can be canceled.
    /// `true` when it went in as Done was pressed, which is then worth saying.
    pub fn sheet_started(&mut self) -> bool {
        if self.dropped() {
            return false;
        }
        let Some(running) = self.told_of() else {
            return false;
        };
        Self::hear(running);
        (running.waiting, running.between) = (false, false);
        let late = running.finishing;
        if late && self.running.is_none() {
            self.running = self.ending.pop_front();
        }
        late
    }

    pub fn next_sheet(&mut self) {
        if let Some(running) = self.told_of() {
            running.waiting = true;
            running.waited = true;
            running.preview = None;
        }
    }

    /// The pages the scan now ending had brought when it was canceled, when it had any.
    pub fn canceled_after(&self) -> Option<u32> {
        let running = self.ending.front()?;
        (running.stopping && running.pages > 0).then_some(running.pages)
    }

    /// The engine is done with a scan. For one that was to scan a page again: that page,
    /// and whether what arrived is to take its place.
    pub fn ended(&mut self, error: Option<ErrorKind>) -> Option<(PageId, bool)> {
        if let Some(done) = self.ending.pop_front() {
            // What went wrong with a scan given up is said when nothing has followed it.
            if self.running.is_none() && !done.dropped && error.is_some() {
                self.wrong = error.map(Wrong::Scanning);
                self.said = error.filter(|&e| momentary(e)).map(|_| Instant::now());
            }
            return done.again.map(|a| (a.page, false));
        }
        let again = self.running.as_ref().and_then(|r| {
            let put = error.is_none() && !r.stopping && r.pages > 0;
            r.again.map(|a| (a.page, put))
        });
        // One sheet taken out of a stack says nothing of the feeder.
        if again.is_none() {
            self.learn_feed();
        }
        // A sheet read on both sides gives two pages, blank ones too.
        self.one_side = error.is_none()
            && again.is_none()
            && self
                .running
                .as_ref()
                .is_some_and(|r| r.both_sides && !r.stopping && r.pages % 2 == 1);
        let pages = self.running.as_ref().map_or(0, |r| r.pages);
        self.broke = error.map(|error| Ended { error, pages });
        self.running = None;
        self.wrong = error.map(Wrong::Scanning);
        self.said = error.filter(|&e| momentary(e)).map(|_| Instant::now());
        again
    }

    /// Keeps whether a feeder without glass takes a stack or one sheet at a time, once a
    /// scan has shown it.
    fn learn_feed(&mut self) {
        let (Some(running), Some(offer)) = (&self.running, &self.offer) else {
            return;
        };
        if offer.source(Source::Glass).is_some() {
            return;
        }
        // A stack learned is not waited on again, so only sheets that were certainly more than
        // one make it.
        let art = match fewest_sheets(running.pages as usize, self.settings.source) {
            _ if running.waited => Art::Sheet,
            2.. => Art::Stack,
            _ => return,
        };
        let Some(name) = self.chosen_device().map(shown_name) else {
            return;
        };
        if self.prefs.arts.insert(name, art) != Some(art) {
            self.prefs.save(&self.file);
        }
    }

    /// The scanner was asked for both sides and may have read one.
    pub fn one_side(&self) -> bool {
        self.one_side
    }

    pub fn devices(&self) -> &[Device] {
        &self.devices
    }

    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    /// Several scanners and none chosen.
    pub fn must_choose(&self) -> bool {
        self.chosen.is_none() && self.devices.len() > 1
    }

    /// The scanner's name without what is said of it, and its picture.
    pub fn card_of(&self, at: usize) -> Option<(String, Art)> {
        let device = self.devices.get(at)?;
        let name = shown_name(device);
        let before = self.prefs.arts.get(&name).copied();
        let art = kind::art(&self.clues(at, device), before).or(before);
        Some((name, art.unwrap_or_else(|| Art::guess(&device.kind))))
    }

    /// Whether it says it reads both sides of a sheet.
    pub fn both_sides(&self, at: usize) -> bool {
        let device = self.devices.get(at);
        device.is_some_and(|d| self.clues(at, d).both_sides)
    }

    fn clues(&self, at: usize, device: &Device) -> Clues {
        let offer = self.offer.as_ref().filter(|_| self.chosen == Some(at));
        let usb = self.usb.get(&device.name).copied();
        kind::clues(device, offer, &self.announced, usb)
    }

    /// Writes down the picture of the chosen scanner, to show before it is opened again.
    fn keep_art(&mut self) {
        let (Some(at), true) = (self.chosen, self.offer.is_some()) else {
            return;
        };
        let Some(device) = self.devices.get(at) else {
            return;
        };
        let name = shown_name(device);
        let before = self.prefs.arts.get(&name).copied();
        let Some(art) = kind::art(&self.clues(at, device), before) else {
            return;
        };
        if self.prefs.arts.insert(name, art) != Some(art) {
            self.prefs.save(&self.file);
        }
    }

    /// What is announced on the network has been heard.
    pub fn announced(&mut self, all: Vec<Announced>) {
        self.announced = all;
        self.keep_art();
    }

    pub fn connection(&self, at: usize) -> Option<Connection> {
        self.devices.get(at).and_then(connection)
    }

    /// The page on its way, when a sheet is going through: its picture, as far as it has
    /// come.
    pub fn running_feed(&self) -> Option<Option<Handle>> {
        let running = self.running.as_ref().filter(|r| !r.waiting && !r.between)?;
        Some(running.preview.clone())
    }

    /// A sheet may be going through: the scanner is open.
    pub fn at_work(&self) -> bool {
        self.running.as_ref().is_some_and(|r| !r.opening)
    }

    /// The edge shown on the sheet on its way.
    pub fn glide(&self) -> Glide {
        self.running.as_ref().map(|r| r.glide).unwrap_or_default()
    }

    /// Whether the cleaning of pages is shown step by step.
    pub fn steps(&self) -> bool {
        self.steps_chosen() && !cosmic_ext_parts::motion::still()
    }

    pub fn steps_chosen(&self) -> bool {
        !self.prefs.hide_steps
    }

    pub fn set_steps(&mut self, on: bool) {
        self.prefs.hide_steps = !on;
        self.prefs.save(&self.file);
    }

    /// Pages this scan has brought, while it is not known whether another comes.
    pub fn so_far(&self) -> Option<u32> {
        let running = self.running.as_ref().filter(|r| !r.waiting && r.between)?;
        Some(running.pages)
    }

    /// The listed scanner that is not there.
    pub fn is_away(&self, at: usize) -> bool {
        self.is_gone(at) || self.away && self.chosen == Some(at)
    }

    /// The chosen scanner was not found, the app has just started and goes on looking: it may
    /// be waking up.
    fn waking(&self) -> bool {
        self.away
            && !self.given_up
            && self.started.is_some_and(|at| at.elapsed() < WAKES_WITHIN)
            && self.chosen_device().is_some_and(|d| self.may_sleep(d))
    }

    /// Whether the scanner at `at` is plugged in and does not answer.
    pub fn is_silent(&self, at: usize) -> bool {
        !self.is_gone(at) && self.devices.get(at).is_some_and(silent)
    }

    /// A search the person waits for is under way.
    pub fn searching(&self) -> bool {
        self.asked || self.probing == Some(true)
    }

    /// A network scanner is being looked for, which can take a while and be canceled.
    pub fn connecting(&self) -> bool {
        self.running.is_none()
            && (self.looking || self.waking())
            && self.chosen.and_then(|at| self.connection(at)) == Some(Connection::Network)
    }

    pub fn status(&self) -> Status {
        match (&self.running, self.wrong) {
            (Some(r), _) if r.waiting => Status::NextSheet,
            (Some(r), _) if r.opening => Status::Connecting,
            (Some(r), _) if r.silent => Status::Silence,
            (Some(_), _) => Status::Scanning,
            _ if self.ending.iter().any(|r| r.stopping && !r.dropped) => Status::Canceling,
            (None, Some(Wrong::Asking(kind) | Wrong::Scanning(kind))) => Status::Wrong(kind),
            _ if self.waking() => Status::Connecting,
            _ if self.away => Status::NotConnected,
            _ if self.chosen.is_some_and(|at| self.is_silent(at)) => Status::NotResponding,
            _ if self.offer.is_some() => Status::Ready,
            _ if self.given_up => Status::NotConnected,
            _ if self.chosen.is_some() => Status::Connecting,
            _ if self.must_choose() => Status::Choose,
            _ if self.looked => Status::NotFound,
            _ => Status::Looking,
        }
    }

    /// The big button, for a document of `held` pages: what it is and what a press asks
    /// for, or nothing while it cannot be pressed.
    pub fn button(&self, held: usize) -> (Button, Option<Choice>) {
        match &self.running {
            Some(r) if r.waiting && r.again.is_none() => {
                return (Button::Done, Some(Choice::Stop));
            }
            Some(_) => return (Button::Cancel, Some(Choice::Stop)),
            None => {}
        }
        if self.connecting() {
            return (Button::Cancel, Some(Choice::Stop));
        }
        if self.status() == Status::NotResponding {
            let again = (!self.asked).then_some(Choice::SearchAgain);
            return (Button::TryAgain, again);
        }
        let not_opened = self.wrong.is_some() && self.offer.is_none();
        if self.given_up || not_opened || matches!(self.wrong, Some(Wrong::Asking(_))) {
            return (Button::TryAgain, Some(Choice::TryAgain));
        }
        if matches!(self.status(), Status::NotConnected | Status::NotFound) {
            let again = (!self.searching()).then_some(Choice::SearchAgain);
            return (Button::SearchAgain, again);
        }
        let words = match held {
            0 => Button::Scan,
            _ => Button::NextPage,
        };
        (words, self.ready().then_some(Choice::Start))
    }

    pub fn kind(&self) -> Kind {
        self.prefs.kind
    }

    /// The look new pages of this scanner and kind start with.
    pub fn page_look(&self) -> Mode {
        let name = self.chosen_device().map(shown_name);
        self.prefs.look(name.as_deref().unwrap_or_default())
    }

    /// The lists of the settings, for the chosen source: the words and which is chosen.
    pub fn lists(&self) -> Option<Lists<'_>> {
        let (offer, from) = (self.offer.as_ref()?, self.from()?);
        let s = &self.settings;
        Some(Lists {
            // Both sides is a switch of its own, so the list names the feeder once.
            sources: (listed(offer).count() > 1).then(|| {
                let from = match s.source {
                    Source::BothSides if offer.source(Source::Feeder).is_some() => Source::Feeder,
                    other => other,
                };
                let picked = self
                    .chosen_device()
                    .is_some_and(|d| self.prefs.picked_source(&shown_name(d)));
                let at = match picked {
                    true => listed(offer).position(|x| x == from).map(|at| at + 1),
                    false => Some(0),
                };
                (&self.source_words[..], at)
            }),
            both_sides: (s.source != Source::Glass
                && offer.source(Source::BothSides).is_some()
                && offer.source(Source::Feeder).is_some())
            .then_some(s.source == Source::BothSides),
            colors: (
                &self.color_words[..],
                self.colors.iter().position(|&x| x == s.color),
            ),
            resolutions: (
                &self.resolution_words[..],
                self.resolutions.iter().position(|&x| x == s.dpi),
            ),
            papers: (from.papers.len() > 1).then(|| {
                let at = from.papers.iter().position(|&x| x == s.paper);
                (&self.paper_words[..], at)
            }),
        })
    }

    pub fn choice(&mut self, choice: Choice, held: usize) -> Do {
        let chosen = matches!(
            choice,
            Choice::Scanner(_)
                | Choice::Source(_)
                | Choice::BothSides(_)
                | Choice::Color(_)
                | Choice::Resolution(_)
                | Choice::Paper(_)
                | Choice::Kind(_)
                | Choice::PageLook(_)
        );
        if chosen {
            self.forget_try(true);
        }
        match choice {
            Choice::Scanner(at) => return self.pick(at),
            Choice::Source(0) => {
                let name = self.chosen_device().map(shown_name);
                let (Some(offer), Some(name)) = (&self.offer, name) else {
                    return Do::Nothing;
                };
                self.prefs.unpick_source(&name);
                let from = self.prefs.default_source(offer);
                self.take_from(from);
            }
            Choice::Source(at) => {
                let from = self.offer.as_ref().and_then(|o| listed(o).nth(at - 1));
                let Some(from) = from else {
                    return Do::Nothing;
                };
                self.take_from(from);
                self.pick_source();
            }
            Choice::BothSides(on) => {
                self.take_from(if on {
                    Source::BothSides
                } else {
                    Source::Feeder
                });
                self.pick_source();
            }
            Choice::Color(at) => {
                if let Some(&color) = self.colors.get(at) {
                    self.settings.color = color;
                }
            }
            Choice::Resolution(at) => {
                if let Some(&dpi) = self.resolutions.get(at) {
                    self.settings.dpi = dpi;
                }
            }
            Choice::Paper(at) => {
                if let Some(&paper) = self.from().and_then(|f| f.papers.get(at)) {
                    self.settings.paper = paper;
                }
            }
            Choice::Kind(kind) => {
                if self.prefs.kind != kind {
                    self.prefs.kind = kind;
                    if let (Some(offer), Some(name)) =
                        (&self.offer, self.chosen_device().map(shown_name))
                    {
                        self.settings = self.prefs.settle(&name, offer, self.letter);
                        self.words();
                    }
                    self.prefs.save(&self.file);
                }
                return Do::Nothing;
            }
            Choice::PageLook(mode) => {
                if let Some(name) = self.chosen_device().map(shown_name) {
                    self.keep_choice();
                    self.prefs.set_look(&name, mode);
                    self.prefs.save(&self.file);
                }
                return Do::Nothing;
            }
            Choice::Start => return self.start(held, None),
            Choice::Stop => {
                if self.connecting() {
                    (self.looking, self.given_up, self.probing) = (false, true, None);
                    return Do::StopLook;
                }
                if self.running.as_ref().is_some_and(|r| r.opening) {
                    // Nothing is on its way: the window is done with it at once.
                    self.ending.extend(self.running.take());
                    return Do::Stop;
                }
                // A page not yet scanned again stays as it is.
                if self
                    .running
                    .as_ref()
                    .is_some_and(|r| r.waiting && r.again.is_some())
                {
                    return self.abandon();
                }
                // Done: nothing is on its way, so the window is done with the wait at once.
                // A sheet that has just gone in brings the scan back.
                if self.running.as_ref().is_some_and(|r| r.waiting) {
                    self.learn_feed();
                    if let Some(mut running) = self.running.take() {
                        (running.waiting, running.finishing) = (false, true);
                        self.ending.push_back(running);
                    }
                    return Do::Finish;
                }
                if self.running.is_none() {
                    return Do::Nothing;
                }
                if self.running.as_ref().is_some_and(|r| r.again.is_none()) {
                    self.learn_feed();
                }
                // The window is free at once; the helper may take long to end.
                if let Some(mut running) = self.running.take() {
                    running.stopping = true;
                    self.ending.push_back(running);
                }
                return Do::Stop;
            }
            Choice::TryAgain => {
                self.wrong = None;
                return match self.chosen {
                    Some(at) => self.choose(at),
                    None => self.search_all(),
                };
            }
            Choice::SearchAgain => return self.search_all(),
            Choice::Watch => return self.look_again(Reach::Usual),
            Choice::Browse => return self.look_again(Reach::Network),
        }
        // A setting was changed.
        if let Some(name) = self.chosen_device().map(shown_name) {
            self.keep_choice();
            self.prefs.remember(&name, &self.settings);
            self.prefs.save(&self.file);
        }
        Do::Nothing
    }
}

#[cfg(test)]
mod tests;
