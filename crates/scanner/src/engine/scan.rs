//! The thread that talks to the scanners' helper program: asking what one offers, and scanning. A scanned page is written to disk as it comes, kept in the store when it
//! is whole, and then cleaned like any other. A small picture of it is handed out as it fills.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use scan_core::filler;
use scan_device::client::Stopper;
use scan_device::picture::{self, Incoming};
use scan_device::{Client, Device, ErrorKind, Failure, Format, Offer, Settings, Update, search};

use super::{Event, Job, Shared, Shown, Source, Trouble};
use crate::store::Full;
use cosmic_ext_log::{debug, error, warning};

/// Starts a helper.
pub type Connect = Arc<dyn Fn() -> io::Result<Client> + Send + Sync>;

/// How often a sheet-at-a-time scanner is tried while the next sheet is waited for.
const TRY_AGAIN: Duration = Duration::from_secs(1);
/// How long a scanner may say it is busy: some do while they draw a sheet in.
const BUSY_FOR: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });
/// A network scanner not scanned from for this long may sleep, and then says at first that its
/// feeder is empty when it is not.
const ASLEEP_AFTER: Duration = Duration::from_secs(3 * 60);
/// How long one gets to wake up.
const WAKING: Duration = Duration::from_secs(4);
/// A next sheet that has not come in this time ends the scan, which lets go of the scanner.
const WAIT_FOR: Duration = Duration::from_secs(if cfg!(test) { 4 } else { 120 });
/// Longer side of the picture of a page as it arrives, about.
const PREVIEW: u32 = 400;
const PREVIEW_EVERY: Duration = Duration::from_millis(100);
/// Many drivers hand over a page only when the scanner has read all of it, and then it comes at
/// once: in less than `AT_ONCE`, judged by how much is there after `JUDGED_AFTER`. Only a page that
/// takes longer is shown on its way.
const AT_ONCE: Duration = Duration::from_secs(1);
const JUDGED_AFTER: Duration = Duration::from_millis(300);

/// The helper beside this program, or where the package puts it, or the one `SCAN_DEVICE` names.
pub fn helper() -> Connect {
    Arc::new(|| {
        let path = match std::env::var_os("SCAN_DEVICE") {
            Some(path) => PathBuf::from(path),
            None => {
                let program = std::env::current_exe()?;
                let beside = program.with_file_name("scan-device");
                if beside.is_file() {
                    beside
                } else {
                    // /usr/bin to /usr/libexec.
                    program
                        .parent()
                        .and_then(|bin| bin.parent())
                        .unwrap_or(&program)
                        .join("libexec/cosmic-ext-paperchute/scan-device")
                }
            }
        };
        Client::start(&path)
    })
}

#[derive(Debug, Clone)]
pub struct ScanJob {
    /// The scanner as a search found it.
    pub device: Device,
    pub settings: Settings,
    /// What to scan with instead when the feeder turns out to hold nothing.
    pub otherwise: Option<Settings>,
    /// Sheets go in one at a time by hand: after a single sheet the next is waited for.
    pub waits: bool,
    /// One sheet is taken, and waited for: a page is scanned again.
    pub one: bool,
    /// How many pages there are now.
    pub held: usize,
    /// The scanner is asked for gray and the pages are shown in black and white.
    pub black_white: bool,
}

pub(super) enum Ask {
    Look(Box<Device>, Arc<Control>),
    Scan(Box<ScanJob>, Arc<Control>),
}

/// How the window stops a scan, or a look at a scanner. Each has its own, so that one
/// stopped stays stopped while the next is already asked for.
#[derive(Default)]
pub(super) struct Control {
    stopped: AtomicBool,
    /// Done: no sheet after the one going through.
    last: AtomicBool,
    running: Mutex<Option<Stopper>>,
}

impl Control {
    /// A sheet on its way is read to its end; a try for one that is not there is called
    /// off.
    pub(super) fn finish(&self) {
        self.last.store(true, Ordering::SeqCst);
        if let Ok(running) = self.running.lock()
            && let Some(stopper) = running.as_ref()
        {
            stopper.finish();
        }
    }

    fn last(&self) -> bool {
        self.last.load(Ordering::SeqCst)
    }

    pub(super) fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Ok(running) = self.running.lock()
            && let Some(stopper) = running.as_ref()
        {
            stopper.cancel();
        }
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn hold(&self, stopper: Option<Stopper>) {
        if let Ok(mut running) = self.running.lock() {
            *running = stopper;
        }
    }
}

/// A small picture of a page filling in: each block of pixels becomes one.
struct Preview {
    format: Format,
    width: u32,
    row: usize,
    step: u32,
    /// Bytes of a row not yet whole.
    part: Vec<u8>,
    /// Sums over the rows of the block being read.
    sums: Vec<[u32; 3]>,
    rows: u32,
    shown: Shown,
    filled: u32,
}

/// What a page not yet read looks like.
const UNREAD: [u8; 4] = [128, 128, 128, 40];

impl Preview {
    /// Whether a page that has been coming for `so_far` takes longer than one that comes at once.
    fn slow(&self, so_far: Duration) -> bool {
        let share = self.filled.max(1) as f32 / self.shown.height.max(1) as f32;
        so_far >= JUDGED_AFTER && so_far.as_secs_f32() >= AT_ONCE.as_secs_f32() * share
    }

    fn new(format: Format, width: u32, lines: Option<u32>) -> Preview {
        let long = width.max(lines.unwrap_or(width));
        let step = long.div_ceil(PREVIEW).max(1);
        let small = width.div_ceil(step);
        let height = lines.map_or(0, |l| l.div_ceil(step));
        Preview {
            format,
            width,
            row: format.bytes_per_row(width),
            step,
            part: Vec::new(),
            sums: vec![[0; 3]; small as usize],
            rows: 0,
            shown: Shown {
                width: small,
                height,
                rgba: UNREAD.repeat((small * height) as usize),
            },
            filled: 0,
        }
    }

    /// All of the sheet, with the rows that came since the last whole line of the preview.
    fn finish(&mut self) -> Option<Shown> {
        if self.rows > 0 {
            self.block();
        }
        (self.filled > 0).then(|| self.shown.clone())
    }

    fn add(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let take = (self.row - self.part.len()).min(bytes.len());
            self.part.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.part.len() == self.row {
                self.line();
                self.part.clear();
            }
        }
    }

    fn line(&mut self) {
        for x in 0..self.width {
            let at = x as usize;
            let rgb = match self.format {
                Format::Rgb => [
                    self.part[3 * at],
                    self.part[3 * at + 1],
                    self.part[3 * at + 2],
                ],
                Format::Gray => [self.part[at]; 3],
                Format::Bits => {
                    let set = self.part[at / 8] & (0x80 >> (at % 8)) != 0;
                    [if set { 0 } else { 255 }; 3]
                }
            };
            let sum = &mut self.sums[(x / self.step) as usize];
            for (s, v) in sum.iter_mut().zip(rgb) {
                *s += v as u32;
            }
        }
        self.rows += 1;
        if self.rows == self.step {
            self.block();
        }
    }

    fn block(&mut self) {
        let start = (self.filled * self.shown.width * 4) as usize;
        let end = start + (self.shown.width * 4) as usize;
        if self.shown.rgba.len() < end {
            self.shown.rgba.resize(end, 255);
            self.shown.height = self.filled + 1;
        }
        for (x, (sum, pixel)) in self
            .sums
            .iter_mut()
            .zip(self.shown.rgba[start..end].chunks_exact_mut(4))
            .enumerate()
        {
            let across = self.step.min(self.width - x as u32 * self.step);
            let count = across * self.rows;
            pixel.copy_from_slice(&[
                (sum[0] / count) as u8,
                (sum[1] / count) as u8,
                (sum[2] / count) as u8,
                255,
            ]);
            *sum = [0; 3];
        }
        self.rows = 0;
        self.filled += 1;
    }
}

struct Arriving {
    incoming: Incoming,
    preview: Preview,
    /// When the window was last told of it.
    sent: Option<Instant>,
}

/// How one pass through the scanner ended.
enum Pass {
    /// The glass was read, or the feeder is empty.
    Through,
    Failed(ErrorKind),
    Stopped,
    /// The pages could not be taken.
    Full(Trouble),
}

/// Whether a driver reaches the scanner over the network.
fn driven_by_network(job: &ScanJob) -> bool {
    matches!(search::backend(&job.device.name), "airscan" | "escl")
}

fn kind_of(failure: &Failure) -> ErrorKind {
    match failure.kind() {
        // An empty feeder ends a stack, and a busy scanner is tried again.
        ErrorKind::NoPaper | ErrorKind::Busy => debug!("scanner-answered", "Scanner: {failure}"),
        _ => warning!("scanner-error", "Scanner: {failure}"),
    }
    failure.kind()
}

fn not_started(error: &io::Error) -> ErrorKind {
    error!(
        "helper-not-started",
        "The scanner helper could not be started: {}",
        error.kind()
    );
    ErrorKind::NoSupport
}

/// The page without the rows a feeder's driver added. They are cut off for good, so they are
/// looked for before a JPEG blurs where they start.
fn without_filler(data: &[u8], width: usize, height: usize, channels: usize) -> picture::Part {
    part_kept(data, width, height, channels, false)
}

/// As `without_filler`, for a driver whose pages came over the network as JPEGs.
fn without_blurred_filler(
    data: &[u8],
    width: usize,
    height: usize,
    channels: usize,
) -> picture::Part {
    part_kept(data, width, height, channels, true)
}

fn part_kept(
    data: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    blurred: bool,
) -> picture::Part {
    let kept = filler::kept(filler::Pixels {
        data,
        width,
        height,
        channels,
        blurred,
    });
    [kept.left, kept.top, kept.width, kept.height]
}

/// Reads one scan's pages, keeping each as it is finished.
fn pass(
    shared: &Shared,
    control: &Control,
    client: &mut Client,
    job: &ScanJob,
    asked: &Settings,
    taken: &mut usize,
    jobs: &Sender<Job>,
) -> Pass {
    debug!(
        "scan-asked",
        "Scan asked: {:?} {:?} at {} dpi", asked.source, asked.color, asked.dpi
    );
    if let Err(failure) = client.scan(asked) {
        return Pass::Failed(kind_of(&failure));
    }
    // The glass is read as far as asked, and all of it is there.
    let keep = match asked.source {
        scan_device::Source::Glass => picture::whole,
        _ if driven_by_network(job) => without_blurred_filler,
        _ => without_filler as picture::Choose,
    };
    let stopper = client.stopper();
    control.hold(Some(stopper.clone()));
    // Cancel may have come before there was anything to tell.
    if control.stopped() {
        stopper.cancel();
    }
    if control.last() {
        stopper.finish();
    }
    let mut arriving: Option<Arriving> = None;
    let mut failed = None;
    let mut started = Instant::now();
    let sides = sides(asked.source);
    let brother = search::backend(&job.device.name) == scan_device::brother::BACKEND;
    let short = job.device.model.contains("ES-50");
    let end = loop {
        let update = match client.update() {
            Ok(update) => update,
            Err(Failure::Canceled) => break Pass::Stopped,
            Err(_) if control.stopped() => break Pass::Stopped,
            Err(failure) => break Pass::Failed(kind_of(&failure)),
        };
        match update {
            Update::Page {
                format,
                width,
                lines,
                dpi,
            } => {
                started = Instant::now();
                if job.held + *taken >= shared.store.limits.pages {
                    failed = Some(Trouble::TooManyPages);
                    stopper.cancel();
                    continue;
                }
                match Incoming::create(shared.store.incoming("rows"), format, width, dpi) {
                    Ok(incoming) => {
                        arriving = Some(Arriving {
                            incoming,
                            preview: Preview::new(format, width, lines),
                            sent: None,
                        });
                    }
                    Err(e) => {
                        failed = Some(Trouble::Store(full(&e)));
                        stopper.cancel();
                    }
                }
            }
            Update::Strip(strip) => {
                let Some(page) = &mut arriving else { continue };
                if let Err(e) = page.incoming.add(&strip) {
                    failed = Some(Trouble::Store(full(&e)));
                    arriving = None;
                    stopper.cancel();
                    continue;
                }
                page.preview.add(&strip);
                let due = match page.sent {
                    Some(sent) => sent.elapsed() >= PREVIEW_EVERY,
                    None => page.preview.slow(started.elapsed()),
                };
                if due && page.preview.filled > 0 {
                    page.sent = Some(Instant::now());
                    (shared.send)(Event::Arriving(page.preview.shown.clone()));
                }
            }
            Update::PageDone { lines } => {
                let Some(page) = arriving.take() else {
                    continue;
                };
                let id = shared.next.fetch_add(1, Ordering::Relaxed);
                let mut preview = page.preview;
                if let Some(all) = preview.finish() {
                    (shared.send)(Event::Arriving(all));
                }
                let extension = picture::extension(page.incoming.format);
                let dpi = page.incoming.dpi;
                let whole = shared.store.incoming("page");
                let kept = page
                    .incoming
                    .finish(lines, &whole, keep)
                    .map_err(|e| full(&e))
                    .and_then(|()| shared.store.take(id, extension, &whole));
                match kept {
                    Ok(file) => {
                        *taken += 1;
                        debug!(
                            "page-scanned",
                            "Page {id} scanned in {} ms",
                            started.elapsed().as_millis()
                        );
                        (shared.send)(Event::Scanned {
                            id,
                            file: file.clone(),
                            dpi,
                            black_white: job.black_white,
                            glass: asked.source == scan_device::Source::Glass,
                            brother,
                            short,
                        });
                        let _ = jobs.send(Job {
                            id,
                            name: file.clone(),
                            source: Source::Kept { file, dpi },
                            fed: asked.source != scan_device::Source::Glass,
                            brother,
                            short,
                            last: false,
                        });
                        // The rest of a stack stays in the feeder.
                        if job.one && *taken >= sides {
                            stopper.cancel();
                        }
                    }
                    Err(e) => {
                        failed = Some(Trouble::Store(e));
                        stopper.cancel();
                    }
                }
            }
            Update::Started => (shared.send)(Event::SheetStarted),
            Update::Done => break Pass::Through,
        }
    };
    control.hold(None);
    failed.map_or(end, Pass::Full)
}

/// What a failed write is to the person.
fn full(error: &io::Error) -> Full {
    match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Full::Disk,
        _ => Full::Write,
    }
}

/// The pages one sheet gives.
fn sides(source: scan_device::Source) -> usize {
    match source {
        scan_device::Source::BothSides => 2,
        _ => 1,
    }
}

/// The fewest sheets that can have given this many pages. Asked for both sides, a scanner may
/// send only fronts and not say so, so the pages do not tell how many sheets there were.
pub(crate) fn fewest_sheets(pages: usize, source: scan_device::Source) -> usize {
    match source {
        scan_device::Source::BothSides => pages.div_ceil(2),
        _ => pages,
    }
}

/// Waits a while, or less when the scan is stopped.
fn pause(control: &Control, long: Duration) {
    let until = Instant::now() + long;
    while Instant::now() < until && !control.stopped() && !control.last() {
        thread::sleep(Duration::from_millis(50));
    }
}

/// Opens the scanner, which Cancel ends while it is looked for.
fn open(control: &Control, client: &mut Client, device: &Device) -> Result<Offer, Failure> {
    control.hold(Some(client.stopper()));
    let opened = match control.stopped() {
        true => Err(Failure::Canceled),
        false => client.open_device(device),
    };
    control.hold(None);
    match control.stopped() {
        true => Err(Failure::Canceled),
        false => opened,
    }
}

/// A whole scan: one pass, or for sheets pushed in one at a time a pass for each.
/// The error it ended with, if any.
fn run(
    shared: &Shared,
    control: &Control,
    connect: &Connect,
    job: &ScanJob,
    jobs: &Sender<Job>,
    taken: &mut usize,
    mut asleep: bool,
) -> Option<ErrorKind> {
    // A search left to finish may be talking to this very scanner.
    while shared.finder.asking(search::backend(&job.device.name)) && !control.stopped() {
        thread::sleep(Duration::from_millis(50));
    }
    let mut client = match connect() {
        Ok(client) => client,
        Err(e) => return Some(not_started(&e)),
    };
    match open(control, &mut client, &job.device) {
        Ok(_) => (shared.send)(Event::Connected),
        Err(Failure::Canceled) => return None,
        Err(failure) => return Some(kind_of(&failure)),
    }
    // Since when a next sheet is waited for.
    let mut waiting: Option<Instant> = None;
    let mut busy: Option<Instant> = None;
    let mut asked = &job.settings;
    let mut otherwise = job.otherwise.as_ref();
    loop {
        if control.stopped() || (waiting.is_some() && control.last()) {
            return None;
        }
        let before = *taken;
        let end = pass(shared, control, &mut client, job, asked, taken, jobs);
        if matches!(end, Pass::Failed(ErrorKind::Busy))
            && *taken == before
            && busy.get_or_insert_with(Instant::now).elapsed() < BUSY_FOR
        {
            pause(control, TRY_AGAIN);
            continue;
        }
        busy = None;
        // The sheet to scan again is whole: what became of the one after it, which the driver
        // may have begun to draw in, is nothing to this scan.
        if job.one && *taken >= sides(asked.source) {
            return None;
        }
        match end {
            Pass::Failed(ErrorKind::NoPaper) if *taken == 0 && std::mem::take(&mut asleep) => {
                pause(control, WAKING);
                continue;
            }
            // A scanner that takes sheets by hand has given one: the next is waited for. A
            // stack read to its end is done.
            Pass::Through | Pass::Failed(ErrorKind::NoPaper)
                if job.waits && fewest_sheets(*taken - before, job.settings.source) == 1 => {}
            // An empty feeder, and the person chose no source: what lies on the glass.
            Pass::Failed(ErrorKind::NoPaper) if *taken == 0 && otherwise.is_some() => {
                asked = otherwise.take().unwrap_or(asked);
                continue;
            }
            // The sheet of a page to scan again is waited for like a next one.
            Pass::Failed(ErrorKind::NoPaper) if job.one && *taken == 0 => {}
            Pass::Through | Pass::Failed(ErrorKind::NoPaper)
                if waiting.is_some() && *taken == before => {}
            Pass::Through => return None,
            Pass::Stopped => return None,
            Pass::Failed(kind) => return Some(kind),
            Pass::Full(trouble) => {
                warning!(
                    "scan-ended-early",
                    "The scan was stopped after {taken} pages: {}",
                    super::reason(&trouble)
                );
                (shared.send)(Event::Trouble(trouble));
                return None;
            }
        }
        if control.last() {
            return None;
        }
        if waiting.is_none() || *taken > before {
            (shared.send)(Event::NextSheet);
            waiting = Some(Instant::now());
        }
        if waiting.is_some_and(|since| since.elapsed() >= WAIT_FOR) {
            return None;
        }
        pause(control, TRY_AGAIN);
    }
}

pub(super) fn scan_loop(
    shared: Arc<Shared>,
    connect: Connect,
    asks: Receiver<Ask>,
    jobs: Sender<Job>,
) {
    let mut scanned: Option<Instant> = None;
    for ask in asks {
        match ask {
            Ask::Look(device, control) => {
                // One given up is not looked at, and nothing is said of it.
                if control.stopped() {
                    continue;
                }
                let offer = match connect() {
                    Ok(mut client) => open(&control, &mut client, &device).map_err(|f| kind_of(&f)),
                    Err(e) => Err(not_started(&e)),
                };
                if control.stopped() {
                    continue;
                }
                debug!("scanner-offer", "Scanner offered: {}", offer.is_ok());
                (shared.send)(Event::Offered(device.name, offer));
            }
            Ask::Scan(job, control) => {
                debug!("scan-started", "Scan started");
                let (started, mut pages) = (Instant::now(), 0);
                let asleep = driven_by_network(&job)
                    && scanned.is_none_or(|at| at.elapsed() >= ASLEEP_AFTER);
                let error = run(&shared, &control, &connect, &job, &jobs, &mut pages, asleep);
                scanned = Some(Instant::now());
                let took = started.elapsed().as_secs_f32();
                match error {
                    None => debug!(
                        "scan-over",
                        "The scan is over without an error: {pages} pages, {took:.1} s"
                    ),
                    Some(ErrorKind::NoPaper) => debug!(
                        "scan-over",
                        "The scan is over, the feeder is empty: {pages} pages, {took:.1} s"
                    ),
                    Some(why) if pages == 0 => {
                        error!(
                            "scan-failed",
                            "Nothing was scanned: {why:?} after {took:.1} s"
                        );
                    }
                    Some(why) => warning!(
                        "scan-ended-early",
                        "The scan ended early: {why:?}, {pages} pages, {took:.1} s"
                    ),
                }
                shared.scanning.fetch_sub(1, Ordering::SeqCst);
                (shared.send)(Event::ScanEnded(error));
            }
        }
    }
}

#[cfg(test)]
mod tests;
