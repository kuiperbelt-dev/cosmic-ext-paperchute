//! The helper as the asking program sees it. Everything it says is checked, and it is killed
//! when it does not answer.

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::proto::{self, Device, ErrorKind, Format, Frame, Offer, Reply, Request, Settings};
use crate::usb;

/// How long to wait for an answer before the helper is given up.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    pub list: Duration,
    pub open: Duration,
    /// Until the first rows of a page: a lamp warms up, and some drivers fetch a whole page
    /// before they say anything of it.
    pub first: Duration,
    /// Between two answers once a page's rows are coming.
    pub scan: Duration,
    /// For the sheet to stop after Cancel; a driver may need a while to tell the scanner.
    pub cancel: Duration,
}

impl Default for Patience {
    fn default() -> Patience {
        Patience {
            list: Duration::from_secs(60),
            open: Duration::from_secs(30),
            first: Duration::from_secs(180),
            scan: Duration::from_secs(90),
            cancel: Duration::from_secs(20),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The scanner or its driver said so.
    Scanner {
        kind: ErrorKind,
        status: i32,
    },
    /// The helper did not answer in time, ended, or said something that cannot be.
    NoAnswer,
    Ended,
    Nonsense(&'static str),
    Canceled,
}

impl Failure {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Failure::Scanner { kind, .. } => *kind,
            Failure::NoAnswer | Failure::Ended => ErrorKind::Gone,
            _ => ErrorKind::Other,
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Scanner { kind, status } => write!(f, "{kind:?} (SANE status {status})"),
            Failure::NoAnswer => f.write_str("the helper did not answer"),
            Failure::Ended => f.write_str("the helper ended"),
            Failure::Nonsense(what) => write!(f, "the helper sent {what}"),
            Failure::Canceled => f.write_str("canceled"),
        }
    }
}

/// What a scan hands over, in this order for each page: `Page`, strips, `PageDone`.
#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    /// A sheet is going through; its page comes when the driver has it.
    Started,
    Page {
        format: Format,
        width: u32,
        lines: Option<u32>,
        dpi: u32,
    },
    Strip(Vec<u8>),
    /// The page is whole; `lines` is how many rows it has.
    PageDone {
        lines: u32,
    },
    Done,
}

/// The page being received.
struct Page {
    row: usize,
    promised: Option<u32>,
    got: u64,
}

/// Lets another thread ask the running scan to stop.
#[derive(Clone)]
pub struct Stopper {
    to: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
    asked: Arc<Mutex<Option<Instant>>>,
    sheet: Arc<Mutex<Sheet>>,
}

/// What Finish goes by.
#[derive(Default)]
struct Sheet {
    /// One has gone in.
    started: bool,
    /// Finish was asked for with none in.
    finished: Option<Instant>,
}

impl Stopper {
    /// No sheet after the one going in. With none, the try for one is called off, and a
    /// driver that does not come back from it is given up as after Cancel.
    pub fn finish(&self) {
        if let Ok(mut sheet) = self.sheet.lock() {
            if !sheet.started {
                sheet.finished.get_or_insert_with(Instant::now);
            }
            let _ = request(&self.to, &Request::Finish);
        }
    }

    pub fn cancel(&self) {
        let Ok(mut asked) = self.asked.lock() else {
            return;
        };
        if asked.is_none() {
            *asked = Some(Instant::now());
            let _ = request(&self.to, &Request::Cancel);
        }
    }
}

fn request(to: &Mutex<Option<Box<dyn Write + Send>>>, request: &Request) -> io::Result<()> {
    let mut to = to.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
    let to = to.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
    proto::send(to, request)
}

pub struct Client {
    to: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
    from: Receiver<io::Result<Frame<Reply>>>,
    child: Option<Child>,
    asked: Arc<Mutex<Option<Instant>>>,
    sheet: Arc<Mutex<Sheet>>,
    page: Option<Page>,
    /// A scan was asked for and has not ended.
    scanning: bool,
    pub patience: Patience,
}

impl Client {
    /// Starts the helper program.
    pub fn start(program: &Path) -> io::Result<Client> {
        Client::spawn(Command::new(program))
    }

    pub fn spawn(mut command: Command) -> io::Result<Client> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        let mut client = Client::connect(output, input);
        client.child = Some(child);
        Ok(client)
    }

    /// Talks to a helper over these two ends.
    pub fn connect(from: impl Read + Send + 'static, to: impl Write + Send + 'static) -> Client {
        // Short, so that pages wait in the helper and not here when they come faster than
        // they are taken.
        let (send, receive) = mpsc::sync_channel(4);
        thread::spawn(move || {
            let mut from = BufReader::new(from);
            loop {
                let next = match proto::receive::<Reply>(&mut from) {
                    Ok(Some(frame)) => Ok(frame),
                    Ok(None) => return,
                    Err(e) => Err(e),
                };
                let last = next.is_err();
                if send.send(next).is_err() || last {
                    return;
                }
            }
        });
        let to: Box<dyn Write + Send> = Box::new(BufWriter::new(to));
        Client {
            to: Arc::new(Mutex::new(Some(to))),
            from: receive,
            child: None,
            asked: Arc::default(),
            sheet: Arc::default(),
            page: None,
            scanning: false,
            patience: Patience::default(),
        }
    }

    /// The helper's process id.
    pub fn id(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    pub fn stopper(&self) -> Stopper {
        Stopper {
            to: self.to.clone(),
            asked: self.asked.clone(),
            sheet: self.sheet.clone(),
        }
    }

    fn give_up(&mut self) {
        if let Ok(mut to) = self.to.lock() {
            *to = None;
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn fail(&mut self, failure: Failure) -> Failure {
        self.give_up();
        failure
    }

    fn ask(&mut self, what: &Request) -> Result<(), Failure> {
        request(&self.to, what).map_err(|_| self.fail(Failure::Ended))
    }

    /// The next frame, waiting at most `patience`, or less once Cancel was asked.
    fn next(&mut self, patience: Duration) -> Result<Frame<Reply>, Failure> {
        let started = Instant::now();
        loop {
            let asked = self.asked.lock().ok().and_then(|a| *a);
            let finished = self.sheet.lock().ok().and_then(|s| s.finished);
            let asked = asked.or(finished);
            let until = match asked {
                Some(at) => (at + self.patience.cancel).min(started + patience),
                None => started + patience,
            };
            let left = until.saturating_duration_since(Instant::now());
            // In short waits, so that a Cancel made meanwhile is seen.
            match self.from.recv_timeout(left.min(Duration::from_millis(200))) {
                Ok(Ok(frame)) => return Ok(frame),
                Ok(Err(e)) if e.kind() == io::ErrorKind::InvalidData => {
                    return Err(self.fail(Failure::Nonsense("a frame that cannot be")));
                }
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                    return Err(self.fail(Failure::Ended));
                }
                Err(RecvTimeoutError::Timeout) if left.is_zero() => {
                    return Err(self.fail(Failure::NoAnswer));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Every scanner, asking all backends.
    pub fn list(&mut self) -> Result<Vec<Device>, Failure> {
        self.listed(None)
    }

    /// Has the helper reset the USB scanner at these numbers.
    pub fn reset(&mut self, bus: u32, device: u32) -> Result<usb::Reset, Failure> {
        self.ask(&Request::Reset { bus, device })?;
        match self.next(self.patience.open)? {
            Frame::Message(Reply::WasReset(done)) => Ok(done),
            _ => Err(self.fail(Failure::Nonsense("something else than an answer"))),
        }
    }

    /// The scanners of one backend.
    pub fn list_of(&mut self, backend: &str) -> Result<Vec<Device>, Failure> {
        self.listed(Some(backend.into()))
    }

    fn listed(&mut self, backend: Option<String>) -> Result<Vec<Device>, Failure> {
        self.ask(&Request::List { backend })?;
        match self.next(self.patience.list)? {
            Frame::Message(Reply::Devices(devices)) => Ok(devices),
            Frame::Message(Reply::Error { kind, status }) => Err(Failure::Scanner { kind, status }),
            _ => Err(self.fail(Failure::Nonsense("something else than a list"))),
        }
    }

    pub fn open(&mut self, name: &str) -> Result<Offer, Failure> {
        self.open_device(&Device {
            name: name.into(),
            ..Device::default()
        })
    }

    /// As `open`, for a scanner an earlier search found, which may have another name by now.
    pub fn open_device(&mut self, device: &Device) -> Result<Offer, Failure> {
        let device = device.clone();
        self.ask(&Request::Open { device })?;
        match self.next(self.patience.open)? {
            Frame::Message(Reply::Opened(offer)) => Ok(offer),
            Frame::Message(Reply::Canceled) => Err(Failure::Canceled),
            Frame::Message(Reply::Error { kind, status }) => Err(Failure::Scanner { kind, status }),
            _ => Err(self.fail(Failure::Nonsense("something else than an answer"))),
        }
    }

    /// Begins a scan; `update` is then called until it says `Done` or fails.
    pub fn scan(&mut self, settings: &Settings) -> Result<(), Failure> {
        if let Ok(mut asked) = self.asked.lock() {
            *asked = None;
        }
        if let Ok(mut sheet) = self.sheet.lock() {
            *sheet = Sheet::default();
        }
        self.page = None;
        self.scanning = true;
        self.ask(&Request::Start(settings.clone()))
    }

    pub fn update(&mut self) -> Result<Update, Failure> {
        // Nothing but silence until a page's first rows, then they keep coming.
        let patience = match &self.page {
            Some(page) if page.got > 0 => self.patience.scan,
            _ => self.patience.first,
        };
        let frame = self.next(patience)?;
        match self.check(frame) {
            Ok(update) => {
                self.scanning = update != Update::Done;
                Ok(update)
            }
            // These leave the helper ready for the next request.
            Err(failure @ (Failure::Scanner { .. } | Failure::Canceled)) => {
                self.page = None;
                self.scanning = false;
                Err(failure)
            }
            Err(failure) => Err(self.fail(failure)),
        }
    }

    fn check(&mut self, frame: Frame<Reply>) -> Result<Update, Failure> {
        let nonsense = |what| Err(Failure::Nonsense(what));
        match frame {
            Frame::Strip(bytes) => {
                let Some(page) = &mut self.page else {
                    return nonsense("page data with no page");
                };
                page.got += bytes.len() as u64;
                let most = page
                    .promised
                    .map_or(proto::MAX_PAGE, |l| l as u64 * page.row as u64);
                if page.got > most.min(proto::MAX_PAGE) {
                    return nonsense("more page data than the page holds");
                }
                Ok(Update::Strip(bytes))
            }
            Frame::Message(Reply::Started) if self.page.is_none() => {
                // The sheet is read to its end however long that takes.
                if let Ok(mut sheet) = self.sheet.lock() {
                    *sheet = Sheet {
                        started: true,
                        finished: None,
                    };
                }
                Ok(Update::Started)
            }
            Frame::Message(Reply::Page {
                format,
                width,
                lines,
                dpi,
            }) => {
                if self.page.is_some() {
                    return nonsense("a page inside a page");
                }
                if width == 0
                    || width > proto::MAX_WIDTH
                    || lines.is_some_and(|l| l == 0 || l > proto::MAX_LINES)
                    || dpi == 0
                    || dpi > 10_000
                {
                    return nonsense("a page of a size that cannot be");
                }
                let row = format.bytes_per_row(width);
                if lines.is_some_and(|l| l as u64 * row as u64 > proto::MAX_PAGE) {
                    return nonsense("a page too large");
                }
                self.page = Some(Page {
                    row,
                    promised: lines,
                    got: 0,
                });
                Ok(Update::Page {
                    format,
                    width,
                    lines,
                    dpi,
                })
            }
            Frame::Message(Reply::PageDone) => {
                let Some(page) = self.page.take() else {
                    return nonsense("the end of no page");
                };
                let row = page.row as u64;
                let lines = page.got / row;
                if lines == 0 || page.got % row != 0 || lines > proto::MAX_LINES as u64 {
                    return nonsense("a page with a row cut short");
                }
                Ok(Update::PageDone {
                    lines: lines as u32,
                })
            }
            // A page begun with nothing in it was no page.
            Frame::Message(Reply::NoMore) if self.page.as_ref().is_none_or(|p| p.got == 0) => {
                self.page = None;
                Ok(Update::Done)
            }
            Frame::Message(Reply::Canceled) => Err(Failure::Canceled),
            Frame::Message(Reply::Error { kind, status }) => Err(Failure::Scanner { kind, status }),
            _ => nonsense("an answer out of turn"),
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // Closing its input tells the helper to stop the sheet and end; it gets a moment, and
        // longer when a scanner has to be told to stop.
        if let Ok(mut to) = self.to.lock() {
            *to = None;
        }
        if let Some(mut child) = self.child.take() {
            let moment = if self.scanning {
                self.patience.cancel
            } else {
                Duration::from_secs(2)
            };
            let until = Instant::now() + moment;
            while Instant::now() < until {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                // Page data still on the way would keep it writing.
                while self.from.try_recv().is_ok() {}
                thread::sleep(Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
