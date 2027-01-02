//! The work on pages, off the window's thread:
//!
//! - one thread opens the files asked for and makes a place for each of their pages, in order;
//! - a few threads at low priority clean the pages and keep their scans;
//! - one thread renders what is on screen from small proofs it holds, so a change of look shows
//!   at once, and reads ahead what is likely asked for next (`show.rs`);
//! - one thread at a time saves a document;
//! - one thread reads the words of the pages while the others have nothing to do (`text.rs`);
//! - one thread talks to the scanners' helper program (`scan.rs`).

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use cosmic::iced::futures::channel::oneshot;
use image::{DynamicImage, RgbImage};
use scan_core::edit::{Page as Scan, PageEdit, Shape};
use scan_core::export;
use scan_core::geom::Quad;
use scan_core::look::{Look, Mode, Picture};
use scan_core::ocr;
use scan_core::ocr::{Closer, Language, OcrError, Tesseract, Word};
use scan_core::pdf::{Meta, PdfPage, Writer};
use scan_core::plane;
use scan_core::reader::{External, Reader, WithFallback};
use scan_core::sizing::{Fit, Scale};
use scan_core::strip::Strip;
use scan_core::surround;
use scan_core::tint::Tint;
use scan_device::hotplug::Events;
use scan_device::usb::Roots;
use scan_device::{Device, ErrorKind, Offer};
use show::{ShowMessage, pixels, show_loop};

use crate::doc::{Document, PageId};
use crate::input::{self, Kind};
use crate::kind;
use crate::output::{self, Format, Staged};
use crate::store::{Full, Store, Text};
use cosmic_ext_log::{debug, error, info, warning};

mod scan;
mod search;
mod show;
mod text;
mod usb;
pub(crate) use scan::fewest_sheets;
pub use scan::{Connect, ScanJob, helper};
pub use search::Reach;
pub use show::neighbors;
pub use text::PageText;
pub use usb::{SILENT, roots as usb_roots};

/// Pages cleaned at once.
const CLEANERS: usize = 3;
const CLEANER_NICE: i32 = 10;
/// Longer side of the pictures of the list of pages, of the large view, and of the zoomed one.
pub const SMALL: u32 = 360;
pub const LARGE: u32 = 1600;
/// Of the picture of an added file as it came; the renderer takes one this small at once.
const CAME: u32 = 600;
/// Large and zoomed proofs held, counted apart from the small ones.
const LARGE_HELD: usize = 4;
const ZOOMED_HELD: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    Small,
    Large,
    /// Every pixel of the page.
    Zoomed,
    /// The page as small as in the list, in a look that may not be its own.
    Preview(Mode),
}

impl Size {
    fn side(self) -> u32 {
        match self {
            Size::Small | Size::Preview(_) => SMALL,
            Size::Large => LARGE,
            Size::Zoomed => u32::MAX,
        }
    }
}

/// A picture of a page as wanted on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub id: PageId,
    pub file: String,
    pub dpi: u32,
    pub size: Size,
    pub edit: PageEdit,
}

/// Pixels ready to be shown, four bytes each.
#[derive(Debug, Clone)]
pub struct Shown {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// What cleaning found out about a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Cleaned {
    pub file: String,
    pub dpi: u32,
    pub size: (u32, u32),
    pub found: Option<Quad>,
    pub suggested: Option<Quad>,
    /// The common size the sheet is made.
    pub fit: Option<Fit>,
    /// Columns the scanner left black.
    pub strip: Strip,
    /// The color around the sheet, and the cast taken off the scan.
    pub surround: Option<[u8; 3]>,
    pub tint: Tint,
    pub angle: f32,
    pub turn: u8,
    /// Which way up is told: `turn` sets the print upright.
    pub upright_known: bool,
    pub blank: bool,
    /// Something besides the paper is left in the picture.
    pub uncut: bool,
    /// The page was drawn from a PDF, where it looks as it is meant to.
    pub from_pdf: bool,
    /// The file does not say its resolution, so the paper's real size is not known.
    pub guessed: bool,
}

/// Why something could not be done. The words are the window's.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// A file that is no picture and no PDF, or that cannot be read.
    Unreadable(String),
    /// A picture file that stops before its end.
    Damaged(String),
    /// A PDF that could not be drawn.
    BadPdf(String),
    /// Only the first page of a TIFF is taken.
    FirstPageOnly(String),
    /// More pages than are held at once.
    TooManyPages,
    Store(Full),
}

/// A document that has been written.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub files: Vec<PathBuf>,
    /// Pages whose words could not be read; they are in the document as pictures.
    pub unread: usize,
    /// The chosen reader, when it failed and Tesseract read in its place.
    pub fell_back: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SaveFailure {
    /// A file of that name is there, and replacing was not asked for.
    Exists,
    /// Searchable text needs tesseract.
    NoTextReader,
    NoSpace,
    NotAllowed,
    Page,
    Other,
}

impl SaveFailure {
    /// Whether writing into another folder can succeed.
    pub fn folder_may_help(&self) -> bool {
        matches!(
            self,
            SaveFailure::NoSpace | SaveFailure::NotAllowed | SaveFailure::Other
        )
    }
}

#[derive(Debug)]
pub enum Event {
    /// Places for pages about to arrive, in their order.
    Waiting(Vec<PageId>),
    Cleaned(PageId, Box<Cleaned>),
    /// What a closer look at a page says of which way up it is.
    Looked(PageId, Closer),
    /// The page's place is given up.
    Failed(PageId),
    Trouble(Trouble),
    Shown(Box<Wanted>, Shown),
    Saving {
        done: usize,
        total: usize,
    },
    Saved(Result<Written, SaveFailure>),
    Canceled,
    /// The words of a page, read or found read.
    Text(Box<PageText>),
    /// The scanners found so far, or why none can be asked; `done` when the look is over.
    Scanners {
        found: Result<Vec<Device>, ErrorKind>,
        /// How those on USB are made.
        usb: BTreeMap<String, kind::Usb>,
        done: bool,
    },
    /// USB scanners were pulled out; their bus and device numbers. `none_left` when no other
    /// is plugged in.
    Unplugged {
        gone: Vec<(u32, u32)>,
        none_left: bool,
    },
    /// What scanners announce on the network.
    Announced(Vec<kind::Announced>),
    /// What the scanner of this name can be asked for.
    Offered(String, Result<Offer, ErrorKind>),
    /// The page being scanned, as far as it has come.
    Arriving(Shown),
    /// The last picture file of those added, as it is before cleaning.
    Came(PageId, Shown),
    /// The words of the page in this scan are being read; `None` when the reading is over.
    Reading(Option<String>),
    /// A scanned page is kept and will be cleaned.
    Scanned {
        id: PageId,
        file: String,
        dpi: u32,
        /// To be shown in black and white, which the scanner was asked for as gray.
        black_white: bool,
        /// Read from the glass rather than the feeder.
        glass: bool,
        /// From a Brother spoken to directly.
        brother: bool,
        /// From an ES-50.
        short: bool,
    },
    /// A sheet is going through.
    SheetStarted,
    /// The scanner of a scan is open.
    Connected,
    /// The sheet is through and the next is waited for.
    NextSheet,
    ScanEnded(Option<ErrorKind>),
}

type Send_ = Arc<dyn Fn(Event) + Send + Sync>;

enum Source {
    File(PathBuf),
    /// A scan already in the store.
    Kept {
        file: String,
        dpi: u32,
    },
    Pdf {
        bytes: Arc<Vec<u8>>,
        number: u32,
        dpi: u32,
    },
}

/// A page to be looked at again for which way up it is.
struct Closely {
    id: PageId,
    file: String,
    dpi: u32,
    edit: PageEdit,
}

/// Looks at one page after the other, each already on screen.
fn closer_loop(shared: Arc<Shared>, pages: Receiver<Closely>) {
    for page in pages {
        let started = Instant::now();
        let mut scan = scan_of(&shared.store, &page.file, page.dpi, page.edit);
        let closer = scan
            .as_mut()
            .and_then(|s| s.upright_closer(&shared.tesseract()).ok())
            .unwrap_or(Closer::Unsure);
        debug!(
            "page-turn-checked",
            "Page {} looked at again in {} ms: {closer:?}",
            page.id,
            started.elapsed().as_millis()
        );
        (shared.send)(Event::Looked(page.id, closer));
    }
}

struct Job {
    id: PageId,
    name: String,
    source: Source,
    /// Read by a feeder.
    fed: bool,
    brother: bool,
    /// Read by an ES-50, which makes sheets short.
    short: bool,
    /// The last of the files added, a picture: the window shows what is done to it.
    last: bool,
}

/// A page scanned and not cleaned yet.
pub struct Unclean {
    pub id: PageId,
    pub file: String,
    pub dpi: u32,
    pub fed: bool,
    pub brother: bool,
    pub short: bool,
}

/// One page to save.
#[derive(Debug, Clone)]
pub struct SavePage {
    pub file: String,
    pub dpi: u32,
    pub edit: PageEdit,
}

#[derive(Debug, Clone)]
pub struct SaveJob {
    pub pages: Vec<SavePage>,
    pub format: Format,
    pub name: String,
    pub folder: PathBuf,
    pub replace: bool,
    pub quality: u8,
    /// The add-on text reader chosen; Tesseract when none, or when it fails.
    pub reader: Option<External>,
}

struct Shared {
    store: Store,
    next: AtomicU64,
    send: Send_,
    /// Reading the desktop's languages and those added.
    tesseract: Mutex<Tesseract>,
    /// Reading the desktop's languages alone.
    usual: Tesseract,
    /// Installed languages that can be added.
    others: Vec<Language>,
    /// Of the scan asked for last, and of the look.
    scan: Mutex<Arc<scan::Control>>,
    look: Mutex<Arc<scan::Control>>,
    finder: search::Finder,
    /// Scans asked for and not yet ended: nothing is searched meanwhile.
    scanning: AtomicUsize,
    browsing: Arc<AtomicBool>,
    text: text::Queue,
}

impl Shared {
    fn tesseract(&self) -> Tesseract {
        let now = self.tesseract.lock().unwrap_or_else(|e| e.into_inner());
        now.clone()
    }
}

#[derive(Clone)]
pub struct Engine {
    shared: Arc<Shared>,
    open: Sender<(Vec<PathBuf>, usize, usize)>,
    show: Sender<ShowMessage>,
    cancel: Arc<Mutex<Arc<AtomicBool>>>,
    keep: Sender<KeepMessage>,
    jobs: Sender<Job>,
    closer: Sender<Closely>,
    scanner: Sender<scan::Ask>,
    connect: Connect,
    /// The backends asked each on their own.
    backends: Arc<[String]>,
    /// A search also listens for what scanners announce.
    listens: bool,
}

type Controlled = Mutex<Arc<scan::Control>>;

fn lock(of: &Controlled) -> std::sync::MutexGuard<'_, Arc<scan::Control>> {
    // Only ever replaced whole.
    of.lock().unwrap_or_else(|e| e.into_inner())
}

fn current(of: &Controlled) -> Arc<scan::Control> {
    lock(of).clone()
}

/// A control for what is asked next; what was asked before is given up.
fn next(of: &Controlled) -> Arc<scan::Control> {
    let mut now = lock(of);
    now.stop();
    *now = Arc::default();
    now.clone()
}

enum KeepMessage {
    Keep(Box<Document>),
    Flush(Sender<()>),
}

/// Writes the list of pages, only the newest of those waiting.
fn keep_loop(shared: Arc<Shared>, messages: Receiver<KeepMessage>) {
    let mut failing = false;
    while let Ok(first) = messages.recv() {
        let mut newest = None;
        let mut flushed = Vec::new();
        for message in std::iter::once(first).chain(messages.try_iter()) {
            match message {
                KeepMessage::Keep(document) => newest = Some(document),
                KeepMessage::Flush(done) => flushed.push(done),
            }
        }
        if let Some(document) = newest {
            let saved = shared.store.save(&document);
            match &saved {
                Err(e) if !failing => {
                    error!(
                        "unsaved-not-kept",
                        "The unsaved pages could not be kept: {}",
                        e.kind()
                    );
                    (shared.send)(Event::Trouble(Trouble::Store(Full::Write)));
                }
                Ok(_) if failing => info!("unsaved-kept", "The unsaved pages are kept again"),
                _ => {}
            }
            failing = saved.is_err();
        }
        for done in flushed {
            let _ = done.send(());
        }
    }
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// The file's bytes, when it is a file of a reasonable size.
fn read(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > input::MAX_FILE {
        return None;
    }
    fs::read(path).ok()
}

fn kind_of(path: &Path) -> Option<Kind> {
    let meta = fs::metadata(path).ok()?;
    let mut head = [0; 16];
    if !meta.is_file() {
        return None;
    }
    let got = File::open(path).ok()?.read(&mut head).ok()?;
    Kind::of(&head[..got])
}

/// Turns the files asked for into one job for each of their pages.
fn expand(shared: &Shared, paths: Vec<PathBuf>, held: usize) -> Vec<Job> {
    let mut jobs = Vec::new();
    let limit = shared.store.limits.pages;
    let mut full = false;
    for path in paths {
        let name = name_of(&path);
        let mut add = |source| {
            if held + jobs.len() >= limit {
                full = true;
                return;
            }
            let id = shared.next.fetch_add(1, Ordering::Relaxed);
            jobs.push(Job {
                id,
                name: name.clone(),
                source,
                fed: false,
                brother: false,
                short: false,
                last: false,
            });
        };
        match kind_of(&path) {
            None => {
                error!(
                    "page-not-added",
                    "A file was not added: of no kind that is taken"
                );
                (shared.send)(Event::Trouble(Trouble::Unreadable(name.clone())));
            }
            Some(Kind::Pdf) => {
                let bytes = read(&path).map(Arc::new);
                let sizes = bytes.as_deref().and_then(|b| input::pdf_pages(b));
                let (Some(bytes), Some(sizes)) = (bytes, sizes) else {
                    error!(
                        "page-not-added",
                        "A file was not added: a PDF that cannot be read"
                    );
                    (shared.send)(Event::Trouble(Trouble::BadPdf(name.clone())));
                    continue;
                };
                for (number, size) in (1..).zip(sizes) {
                    add(Source::Pdf {
                        bytes: bytes.clone(),
                        number,
                        dpi: input::pdf_dpi(size),
                    });
                }
            }
            Some(_) => add(Source::File(path)),
        }
    }
    if let Some(job) = jobs.last_mut() {
        job.last = matches!(job.source, Source::File(_));
    }
    if full {
        error!("page-not-added", "Not all files were added: too many pages");
        (shared.send)(Event::Trouble(Trouble::TooManyPages));
    }
    jobs
}

/// Cleans one page: keeps its scan, runs the automatic steps and makes its first picture.
fn clean(shared: &Shared, job: &Job, show: &Sender<ShowMessage>) -> Result<(), Trouble> {
    let started = Instant::now();
    let unreadable = || Trouble::Unreadable(job.name.clone());
    let (bytes, stated) = match &job.source {
        Source::File(path) => {
            let bytes = read(path).ok_or_else(unreadable)?;
            if input::ends_early(&bytes) {
                return Err(Trouble::Damaged(job.name.clone()));
            }
            let stated = input::stated_dpi(&bytes);
            (bytes, stated)
        }
        Source::Pdf { bytes, number, dpi } => {
            let png = input::pdf_page(bytes, *number, *dpi)
                .ok_or_else(|| Trouble::BadPdf(job.name.clone()))?;
            (png, Some(*dpi))
        }
        Source::Kept { file, .. } => {
            let bytes = read(&shared.store.path(file)).ok_or_else(unreadable)?;
            let stated = input::stated_dpi(&bytes);
            (bytes, stated)
        }
    };
    let kind = Kind::of(&bytes).ok_or_else(unreadable)?;
    let picture = input::decode(&bytes).ok_or_else(unreadable)?;
    let size = picture.dimensions();
    let dpi = match job.source {
        // The page's size is known, so its resolution is too.
        Source::Pdf { dpi, .. } | Source::Kept { dpi, .. } => dpi,
        Source::File(_) => input::dpi_for(stated, size.0, size.1),
    };
    let file = match &job.source {
        Source::Kept { file, .. } => file.clone(),
        _ => shared
            .store
            .add(job.id, kind.extension(), &bytes)
            .map_err(Trouble::Store)?,
    };
    if input::more_pages(&bytes) {
        (shared.send)(Event::Trouble(Trouble::FirstPageOnly(job.name.clone())));
    }
    drop(bytes);

    let mut scan = Scan::new(picture, dpi);
    if stated != Some(dpi) {
        scan.dpi_guessed();
    }
    if job.fed {
        scan.fed();
    }
    if job.short {
        scan.fed_short(Scale::ES_50);
    }
    if job.brother {
        scan.scanner(Scale::BROTHER);
        scan.learned(shared.store.tint());
    }
    let judged = scan.automatic(Some(&shared.tesseract()));
    if job.last {
        let picture = scan.original();
        let (w, h, _) = plane::fit(picture.width(), picture.height(), CAME);
        let small = Picture::Color(plane::shrink_rgb(picture, w, h));
        (shared.send)(Event::Came(job.id, pixels(&small, 0)));
    }
    let edit = scan.edit();
    let (found, angle) = match edit.shape {
        Shape::Corners(q) => (Some(q), q.angle()),
        Shape::Straightened(angle) => (None, angle),
        Shape::AsScanned => (None, 0.0),
    };
    let cleaned = Cleaned {
        file: file.clone(),
        dpi,
        size,
        found,
        suggested: judged.suggested,
        fit: edit.fit,
        strip: edit.strip,
        surround: judged.surround,
        tint: edit.tint,
        angle,
        turn: edit.turn,
        upright_known: judged.upright_known,
        blank: judged.blank,
        uncut: false,
        from_pdf: matches!(job.source, Source::Pdf { .. }),
        guessed: stated != Some(dpi),
    };
    let proof = Arc::new(scan.proof(SMALL));
    // A page cropped to its sheet has nothing around it.
    let as_scanned = Look {
        mode: Mode::Color,
        ..Look::default()
    };
    let shaped = match proof.render(&as_scanned) {
        Picture::Color(picture) => picture,
        Picture::Gray(gray) | Picture::BlackWhite(gray) => DynamicImage::from(gray).into_rgb8(),
    };
    let cleaned = Cleaned {
        uncut: !judged.cropped && (judged.print_beyond || surround::left_around(&shaped)),
        ..cleaned
    };
    let shown = pixels(&proof.render(&edit.look), 0);
    let _ = show.send(ShowMessage::Made(job.id, edit, proof));
    (shared.send)(Event::Cleaned(job.id, Box::new(cleaned)));
    let wanted = Wanted {
        id: job.id,
        file,
        dpi,
        size: Size::Small,
        edit,
    };
    (shared.send)(Event::Shown(Box::new(wanted), shown));
    debug!(
        "page-cleaned",
        "Page {} cleaned in {} ms",
        job.id,
        started.elapsed().as_millis()
    );
    Ok(())
}

fn scan_of(store: &Store, file: &str, dpi: u32, edit: PageEdit) -> Option<Scan> {
    let picture: RgbImage = input::decode(&read(&store.path(file))?)?;
    let mut scan = Scan::new(picture, dpi);
    scan.change(edit);
    Some(scan)
}

/// Why a page was not taken in, without the file's name.
fn reason(trouble: &Trouble) -> &'static str {
    match trouble {
        Trouble::Unreadable(_) => "it cannot be read",
        Trouble::Damaged(_) => "the file is cut short",
        Trouble::BadPdf(_) => "the PDF cannot be drawn",
        Trouble::FirstPageOnly(_) => "only its first page is taken",
        Trouble::TooManyPages => "too many pages",
        Trouble::Store(Full::Limit) => "no more is held",
        Trouble::Store(Full::Disk) => "the disk is full",
        Trouble::Store(Full::Write) => "it could not be written",
    }
}

fn log_saved(event: &Event, pages: usize, started: Instant) {
    let ms = started.elapsed().as_millis();
    match event {
        Event::Saved(Ok(written)) => {
            debug!("saved", "Saved {pages} pages in {ms} ms");
            if written.unread > 0 {
                warning!(
                    "text-not-read",
                    "{} of {pages} pages were saved without their text",
                    written.unread
                );
            }
            if written.fell_back.is_some() {
                warning!(
                    "reader-failed",
                    "The added text reader failed while saving, Tesseract read instead"
                );
            }
        }
        // The window asks what to do.
        Event::Saved(Err(SaveFailure::Exists)) => {
            debug!("save-name-taken", "A file of that name is there")
        }
        Event::Saved(Err(why)) => {
            error!(
                "save-failed",
                "Saving {pages} pages failed after {ms} ms: {why:?}"
            );
        }
        _ => debug!(
            "save-canceled",
            "Saving {pages} pages was canceled after {ms} ms"
        ),
    }
}

fn save_failure(error: &std::io::Error) -> SaveFailure {
    use std::io::ErrorKind::*;
    match error.kind() {
        AlreadyExists => SaveFailure::Exists,
        StorageFull | QuotaExceeded => SaveFailure::NoSpace,
        PermissionDenied | ReadOnlyFilesystem => SaveFailure::NotAllowed,
        _ => SaveFailure::Other,
    }
}

/// Keeps what saving read, unless the reading was stopped half way.
fn keep_words(
    shared: &Shared,
    file: &str,
    key: String,
    reader: &WithFallback,
    cancel: &AtomicBool,
    words: &[Word],
) {
    if !cancel.load(Ordering::Relaxed) {
        let text = Text {
            key,
            fell_back: reader.failed().is_some(),
            words: words.to_vec(),
        };
        // Not kept, it is read again.
        let _ = shared.store.keep_text(file, &text);
    }
}

/// Writes the document, or nothing. `None` when canceled.
fn save(
    shared: &Shared,
    job: &SaveJob,
    cancel: &AtomicBool,
    progress: &dyn Fn(usize),
) -> Result<Option<Written>, SaveFailure> {
    let total = job.pages.len();
    if total == 0 {
        return Err(SaveFailure::Other);
    }
    // Looked for here: the folder may be on a network.
    let name = if job.replace {
        job.name.clone()
    } else {
        output::free_name(&job.folder, &job.name, job.format, total)
    };
    let targets = output::targets(&job.folder, &name, job.format, total);
    fs::create_dir_all(&job.folder).map_err(|e| save_failure(&e))?;
    let meta = Meta {
        title: name,
        created: Some(now()),
    };
    let mut pdf = job.format.is_pdf().then(|| Writer::new(&meta, job.quality));
    let mut staged = Staged::default();
    let mut unread = 0;
    // What a text file holds, page by page.
    let mut all = Vec::new();
    let tesseract = shared.tesseract();
    let reader = WithFallback::new(job.reader.as_ref(), &tesseract).until(cancel);
    for (n, page) in job.pages.iter().enumerate() {
        progress(n);
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let mut scan =
            scan_of(&shared.store, &page.file, page.dpi, page.edit).ok_or(SaveFailure::Page)?;
        let key = text::key(page, job.reader.as_ref(), &reader.languages());
        // What a reader that fell short left behind is read again.
        let read = shared.store.text(&page.file);
        let read = read.filter(|t| t.key == key && !t.fell_back);
        let words = match job.format {
            Format::SearchablePdf | Format::Text => match read.map_or_else(
                || {
                    let words = scan.words(&reader)?;
                    keep_words(shared, &page.file, key, &reader, cancel, &words);
                    Ok(words)
                },
                |read| Ok(read.words),
            ) {
                Ok(words) => words,
                Err(OcrError::Unavailable) => return Err(SaveFailure::NoTextReader),
                Err(OcrError::Canceled) => return Ok(None),
                Err(e) => {
                    debug!(
                        "page-text-not-read",
                        "The text of a page was not read: {e:?}"
                    );
                    unread += 1;
                    Vec::new()
                }
            },
            _ => Vec::new(),
        };
        if job.format == Format::Text {
            all.extend((!words.is_empty()).then(|| ocr::text(&words)));
        } else if let Some(pdf) = &mut pdf {
            let page = PdfPage {
                picture: &scan.picture(),
                dpi: page.dpi,
                words: &words,
            };
            pdf.add(&page).map_err(|_| SaveFailure::Page)?;
        } else {
            let picture = scan.picture();
            let bytes = match job.format {
                Format::Png => export::png(&picture, page.dpi),
                _ => export::jpeg(&picture, page.dpi, job.quality),
            }
            .map_err(|_| SaveFailure::Page)?;
            staged
                .write(targets[n].clone(), &bytes)
                .map_err(|e| save_failure(&e))?;
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    if job.format == Format::Text {
        let mut bytes = all.join("\n\n").into_bytes();
        bytes.push(b'\n');
        staged
            .write(targets[0].clone(), &bytes)
            .map_err(|e| save_failure(&e))?;
    }
    if let Some(pdf) = pdf {
        let bytes = pdf.finish().map_err(|_| SaveFailure::Other)?;
        staged
            .write(targets[0].clone(), &bytes)
            .map_err(|e| save_failure(&e))?;
    }
    progress(total);
    staged.commit(job.replace).map_err(|e| save_failure(&e))?;
    Ok(Some(Written {
        files: targets,
        unread,
        fell_back: reader.failed().map(str::to_string),
    }))
}

/// The local time for the document's own record.
fn now() -> (u16, u8, u8, u8, u8) {
    use chrono::{Datelike, Timelike};
    let t = chrono::Local::now();
    (
        t.year() as u16,
        t.month() as u8,
        t.day() as u8,
        t.hour() as u8,
        t.minute() as u8,
    )
}

fn lower(nice: i32) {
    // Failing to is harmless.
    let _ = rustix::process::nice(nice);
}

impl Engine {
    /// `next` is above every page number in use. `send` is called from the engine's threads.
    pub fn start(
        store: Store,
        next: PageId,
        send: impl Fn(Event) + std::marker::Send + Sync + 'static,
    ) -> Engine {
        let mut engine = Engine::start_reading(
            store,
            next,
            helper(),
            scan_device::search::usual(),
            Tesseract::for_desktop(),
            send,
        );
        engine.listens = true;
        engine.ask_about_usb(scan_device::usb::denied);
        engine
    }

    /// `denied` says whether a scanner is plugged in that may not be opened; it is asked when
    /// a search finds nothing.
    fn ask_about_usb(&self, denied: fn() -> bool) {
        self.shared.finder.ask_about_usb(denied);
    }

    /// As `start`, with the scanners reached through `connect`.
    pub fn start_with(
        store: Store,
        next: PageId,
        connect: Connect,
        backends: Vec<String>,
        send: impl Fn(Event) + std::marker::Send + Sync + 'static,
    ) -> Engine {
        let tesseract = (Tesseract::default(), Vec::new());
        Engine::start_reading(store, next, connect, backends, tesseract, send)
    }

    fn start_reading(
        store: Store,
        next: PageId,
        connect: Connect,
        backends: Vec<String>,
        (usual, others): (Tesseract, Vec<Language>),
        send: impl Fn(Event) + std::marker::Send + Sync + 'static,
    ) -> Engine {
        let shared = Arc::new(Shared {
            store,
            next: AtomicU64::new(next),
            send: Arc::new(send),
            tesseract: Mutex::new(usual.clone()),
            usual,
            others,
            scan: Mutex::default(),
            look: Mutex::default(),
            finder: search::Finder::default(),
            scanning: AtomicUsize::new(0),
            browsing: Arc::default(),
            text: text::Queue::default(),
        });
        let (show, show_messages) = mpsc::channel();
        let (jobs, job_queue) = mpsc::channel::<Job>();
        let job_queue = Arc::new(Mutex::new(job_queue));
        for _ in 0..CLEANERS {
            let (shared, show, queue) = (shared.clone(), show.clone(), job_queue.clone());
            thread::spawn(move || {
                lower(CLEANER_NICE);
                loop {
                    // The lock is let go before the page is worked on.
                    let job = queue.lock().map(|q| q.recv());
                    let Ok(Ok(job)) = job else { return };
                    if let Err(trouble) = clean(&shared, &job, &show) {
                        error!(
                            "page-not-added",
                            "Page {} was not taken in: {}",
                            job.id,
                            reason(&trouble)
                        );
                        (shared.send)(Event::Failed(job.id));
                        (shared.send)(Event::Trouble(trouble));
                    }
                }
            });
        }
        let (open, requests) = mpsc::channel::<(Vec<PathBuf>, usize, usize)>();
        let opener = shared.clone();
        let cleaning = jobs.clone();
        thread::spawn(move || {
            lower(CLEANER_NICE);
            // Places made for pages of files, in all.
            let mut made = 0;
            for (paths, held, heard) in requests {
                // Those the window had not heard of when it asked are not among `held`.
                let found = expand(&opener, paths, held + (made - heard));
                made += found.len();
                (opener.send)(Event::Waiting(found.iter().map(|j| j.id).collect()));
                for job in found {
                    let _ = cleaning.send(job);
                }
            }
        });
        let (keep, keeps) = mpsc::channel();
        let keeper = shared.clone();
        thread::spawn(move || keep_loop(keeper, keeps));
        let reading = shared.clone();
        thread::spawn(move || {
            // Before the reading makes its own thread, which takes this priority.
            lower(CLEANER_NICE);
            text::read_loop(reading);
        });
        let shower = shared.clone();
        thread::spawn(move || show_loop(shower, show_messages));
        let (closer, closely) = mpsc::channel();
        let looker = shared.clone();
        thread::spawn(move || {
            lower(CLEANER_NICE);
            closer_loop(looker, closely);
        });
        let (scanner, asks) = mpsc::channel();
        let (scanning, cleaning) = (shared.clone(), jobs.clone());
        let connecting = connect.clone();
        thread::spawn(move || scan::scan_loop(scanning, connecting, asks, cleaning));
        Engine {
            shared,
            jobs,
            closer,
            scanner,
            connect,
            backends: backends.into(),
            open,
            show,
            cancel: Arc::default(),
            keep,
            listens: false,
        }
    }

    /// Looks for scanners; answered with `Event::Scanners` as they are found.
    pub fn find_scanners(&self, reach: Reach) {
        search::look(
            self.shared.clone(),
            self.connect.clone(),
            self.backends.clone(),
            reach,
        );
        self.browse();
    }

    /// Follows USB scanners plugged in and pulled out on this machine, or the made-up one.
    pub fn watch_usb(&self, roots: Roots, events: Box<dyn Events + Send>) {
        search::watch(
            self.shared.clone(),
            self.connect.clone(),
            self.backends.clone(),
            roots,
            events,
        );
    }

    /// A scan has ended: searches put off meanwhile are made.
    pub fn resume_search(&self) {
        search::resume(
            self.shared.clone(),
            self.connect.clone(),
            self.backends.clone(),
        );
    }

    /// Listens for what scanners announce, beside any search; answered with `Event::Announced`.
    fn browse(&self) {
        if !self.listens {
            return;
        }
        let send = self.shared.send.clone();
        // It can outlast the time between two searches.
        unless_running(&self.shared.browsing, move || {
            send(Event::Announced(kind::browse()));
        });
    }

    /// Asks what a scanner offers; answered with `Event::Offered`.
    pub fn look_at(&self, device: Device) {
        let control = next(&self.shared.look);
        let _ = self
            .scanner
            .send(scan::Ask::Look(Box::new(device), control));
    }

    /// Gives up the look under way: nothing more is said of it.
    pub fn stop_look(&self) {
        current(&self.shared.look).stop();
    }

    /// Scans; the pages arrive until `Event::ScanEnded`.
    pub fn scan(&self, job: ScanJob) {
        self.shared.scanning.fetch_add(1, Ordering::SeqCst);
        self.shared.finder.stop();
        self.shared.text.scanning();
        let control = Arc::default();
        *lock(&self.shared.scan) = Arc::clone(&control);
        let _ = self.scanner.send(scan::Ask::Scan(Box::new(job), control));
    }

    /// Stops the sheet being scanned, or the wait for the next. Finished pages are kept.
    pub fn stop_scan(&self) {
        current(&self.shared.scan).stop();
    }

    /// No sheet after the one going through, if any: that one is finished and kept.
    pub fn finish_scan(&self) {
        current(&self.shared.scan).finish();
    }

    /// Cleans pages whose scans are kept but were not cleaned when the app last ended.
    pub fn clean_kept(&self, pages: impl IntoIterator<Item = Unclean>) {
        for Unclean {
            id,
            file,
            dpi,
            fed,
            brother,
            short,
        } in pages
        {
            let _ = self.jobs.send(Job {
                id,
                name: file.clone(),
                source: Source::Kept { file, dpi },
                fed,
                brother,
                short,
                last: false,
            });
        }
    }

    /// Reads a page in all four directions, when those asked for before it are done;
    /// answered with `Event::Looked`.
    pub fn look_closer(&self, id: PageId, file: String, dpi: u32, edit: PageEdit) {
        let _ = self.closer.send(Closely {
            id,
            file,
            dpi,
            edit,
        });
    }

    pub fn store(&self) -> &Store {
        &self.shared.store
    }

    /// Reads the words on these pages when there is time.
    pub fn read_text(&self, document: &Document) {
        self.shared.text.document(document);
    }

    /// What the words of a page are told under, as it is now.
    pub fn text_key(&self, page: &SavePage) -> String {
        self.shared
            .text
            .key(page, &self.shared.tesseract().languages())
    }

    /// The add-on text reader chosen; Tesseract when none.
    pub fn read_with(&self, reader: Option<External>) {
        self.shared.text.reader(reader);
    }

    /// The installed languages that can be read besides the desktop's.
    pub fn other_languages(&self) -> &[Language] {
        &self.shared.others
    }

    /// Reads those of them in `codes` too; told again and again, and mostly the same.
    pub fn also_read(&self, codes: &BTreeSet<String>) {
        let others = self.shared.others.iter().map(|o| o.0);
        let added = self
            .shared
            .usual
            .also(others.filter(|c| codes.contains(*c)));
        let mut now = self
            .shared
            .tesseract
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if now.language != added.language {
            *now = added;
            drop(now);
            self.shared.text.languages_changed();
        }
    }

    /// Stops reading text, for good.
    pub fn stop_reading(&self) {
        self.shared.text.end();
    }

    /// Writes down the pages as they are now, and reads what is new on them.
    pub fn keep(&self, document: Document) {
        self.read_text(&document);
        let _ = self.keep.send(KeepMessage::Keep(Box::new(document)));
    }

    /// Waits until everything asked to be kept is on disk.
    pub fn flush(&self) {
        let (done, wait) = mpsc::channel();
        if self.keep.send(KeepMessage::Flush(done)).is_ok() {
            let _ = wait.recv_timeout(std::time::Duration::from_secs(10));
        }
    }

    /// Opens these files. `held` is how many pages there are now, `heard` how many places
    /// `Event::Waiting` has named so far.
    pub fn open(&self, paths: Vec<PathBuf>, held: usize, heard: usize) {
        // Fails only once the threads are gone.
        let _ = self.open.send((paths, held, heard));
    }

    pub fn want(&self, wanted: Wanted) {
        let _ = self.show.send(ShowMessage::Want(Box::new(wanted), false));
    }

    /// A picture likely to be asked for next: made when nothing else is waiting.
    pub fn want_ahead(&self, wanted: Wanted) {
        let _ = self.show.send(ShowMessage::Want(Box::new(wanted), true));
    }

    /// Lets go of what is held for showing pages that are gone.
    pub fn forget(&self, ids: Vec<PageId>) {
        let _ = self.show.send(ShowMessage::Forget(ids));
    }

    pub fn save(&self, job: SaveJob) {
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut current) = self.cancel.lock() {
            *current = cancel.clone();
        }
        let shared = self.shared.clone();
        shared.text.saving(true);
        thread::spawn(move || {
            lower(CLEANER_NICE);
            let started = Instant::now();
            let total = job.pages.len();
            let progress = |done| (shared.send)(Event::Saving { done, total });
            let event = match save(&shared, &job, &cancel, &progress) {
                Ok(Some(written)) => Event::Saved(Ok(written)),
                Ok(None) => Event::Canceled,
                Err(e) => Event::Saved(Err(e)),
            };
            log_saved(&event, job.pages.len(), started);
            (shared.send)(event);
            shared.text.saving(false);
        });
    }

    /// Writes each job into a new private folder, for a drag out of the window: the files of
    /// each, or `None` when it was canceled.
    pub fn drag_out(
        &self,
        jobs: Vec<SaveJob>,
        serial: u64,
        cancel: Arc<AtomicBool>,
    ) -> oneshot::Receiver<Result<Option<Vec<Vec<PathBuf>>>, SaveFailure>> {
        let (done, written) = oneshot::channel();
        let shared = self.shared.clone();
        thread::spawn(move || {
            let folder = shared.store.drag_folder(serial);
            let files = folder.map_err(|e| save_failure(&e)).and_then(|folder| {
                jobs.into_iter()
                    .map(|mut job| {
                        job.folder.clone_from(&folder);
                        let written = save(&shared, &job, &cancel, &|_| {})?;
                        Ok(written.map(|w| w.files))
                    })
                    .collect()
            });
            if let Err(why) = &files {
                error!(
                    "drag-not-written",
                    "Pages to drag were not written: {why:?}"
                );
            }
            let _ = done.send(files);
        });
        written
    }

    pub fn cancel_save(&self) {
        if let Ok(current) = self.cancel.lock() {
            current.store(true, Ordering::Relaxed);
        }
    }
}

/// Runs `work` on a thread of its own, unless the work `busy` stands for still runs.
fn unless_running(busy: &Arc<AtomicBool>, work: impl FnOnce() + Send + 'static) {
    if busy.swap(true, Ordering::Relaxed) {
        return;
    }
    let busy = busy.clone();
    thread::spawn(move || {
        work();
        busy.store(false, Ordering::Relaxed);
    });
}

/// The corners editor shows the scan itself.
pub fn as_scanned() -> PageEdit {
    PageEdit {
        look: Look {
            mode: Mode::Color,
            ..Look::default()
        },
        ..PageEdit::default()
    }
}

#[cfg(test)]
mod tests;
