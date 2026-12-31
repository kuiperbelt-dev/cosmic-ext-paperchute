//! A scan over the network: connecting, asking, and turning what comes into the helper's
//! replies, a page at a time.

use std::fmt::Arguments;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::jpeg::{self, Jpeg};
use super::order::{Order, Refused, Step};
use super::wire::{self, Bad, Block};
use crate::offer;
use crate::proto::{
    self, Color, ErrorKind, Format, Offer, Paper, Reply, Settings, Source, SourceOffer,
};

/// What the area reaches, in millimeters: its width about, and the longest sheet.
const AREA: (f32, f32) = (215.9, 355.6);
const LENGTH_INCHES: u32 = 14;
const RESOLUTIONS: [u32; 4] = [100, 200, 300, 600];
const MM_PER_INCH: f32 = 25.4;
/// The resolution the scanner is asked about when it is only opened.
const ASKED_AT: u32 = 300;
/// How often Cancel is looked for while nothing arrives.
const LOOK: Duration = Duration::from_millis(100);
/// How long the scanner gets to close once it is told to stop.
const CLOSING: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy)]
pub struct Patience {
    pub connect: Duration,
    /// The longest silence from the scanner.
    pub stall: Duration,
}

impl Default for Patience {
    fn default() -> Patience {
        Patience {
            connect: Duration::from_secs(5),
            stall: Duration::from_secs(60),
        }
    }
}

impl Patience {
    /// For opening, where the one who asked waits half a minute.
    pub fn opening() -> Patience {
        Patience {
            stall: Duration::from_secs(5),
            ..Patience::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// Nothing that speaks the protocol answers there.
    Unreachable,
    Busy,
    /// The connection stopped or was closed in the middle.
    Gone,
    Canceled,
    Unreadable(Bad),
    Picture(jpeg::Bad),
    TooMuch,
    NoPaper,
    /// What was asked for is not offered.
    Unsupported,
}

impl Failed {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Failed::Unreachable | Failed::Gone => ErrorKind::Gone,
            Failed::Busy => ErrorKind::Busy,
            Failed::NoPaper => ErrorKind::NoPaper,
            _ => ErrorKind::Other,
        }
    }

    /// Whether a scanner that would not open so is to be tried through its driver. One that
    /// is busy is busy by every road; any other answer may be a model that speaks otherwise.
    pub fn falls_back(&self) -> bool {
        *self != Failed::Busy
    }

    fn reply(&self) -> Reply {
        match self {
            Failed::Canceled => Reply::Canceled,
            other => Reply::Error {
                kind: other.kind(),
                status: 0,
            },
        }
    }
}

/// What a Brother feeder scanner can be asked for.
pub fn offer() -> Offer {
    let source = |source| SourceOffer {
        source,
        colors: vec![Color::Color, Color::Gray],
        resolutions: RESOLUTIONS.to_vec(),
        papers: offer::papers(AREA.0, AREA.1),
    };
    Offer {
        sources: vec![source(Source::Feeder), source(Source::BothSides)],
        feeder_only: true,
        options: Vec::new(),
    }
}

/// The area to ask for: the paper in the middle of the feeder's width.
fn area(paper: Paper, dpi: u32, width: u32) -> [u32; 4] {
    let longest = LENGTH_INCHES * dpi;
    let Some((w, h)) = paper.millimeters() else {
        return [0, 0, width, longest];
    };
    let pixels = |mm: f32| (mm / MM_PER_INCH * dpi as f32).round() as u32;
    let wide = pixels(w).min(width);
    let left = (width - wide) / 2;
    [left, 0, left + wide, pixels(h).min(longest)]
}

/// Where `host` is: an address, a name, or either with a port.
pub fn addresses(host: &str) -> io::Result<Vec<SocketAddr>> {
    if let Ok(whole) = host.parse::<SocketAddr>() {
        return Ok(vec![whole]);
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, wire::PORT)]);
    }
    let found = if host.contains(':') {
        host.to_socket_addrs()?.collect()
    } else {
        (host, wire::PORT).to_socket_addrs()?.collect()
    };
    Ok(found)
}

struct Link<'a> {
    stream: TcpStream,
    held: Vec<u8>,
    patience: Patience,
    cancel: &'a AtomicBool,
    /// A scan was started, and the scanner is told to stop when this is let go.
    scanning: bool,
    /// When the scan was asked for, until the scanner sends something.
    asked: Option<Instant>,
    /// How long it took to.
    answered: Option<Duration>,
}

impl Drop for Link<'_> {
    fn drop(&mut self) {
        if !self.scanning || self.stream.write_all(wire::RESET).is_err() {
            return;
        }
        // Closing with data unread breaks the connection off, and the request to stop may be
        // lost with it: what still comes is read until the scanner closes.
        let _ = self.stream.shutdown(Shutdown::Write);
        let until = Instant::now() + CLOSING;
        let mut buffer = [0; 16 * 1024];
        while Instant::now() < until {
            match self.stream.read(&mut buffer) {
                Ok(0) => break,
                Err(e) if !waiting(&e) => break,
                _ => {}
            }
        }
    }
}

/// A read that only found nothing yet.
fn waiting(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

impl<'a> Link<'a> {
    /// Connects and hears the greeting.
    fn new(host: &str, patience: Patience, cancel: &'a AtomicBool) -> Result<Link<'a>, Failed> {
        let stream = addresses(host)
            .ok()
            .and_then(|all| {
                all.iter()
                    .find_map(|a| TcpStream::connect_timeout(a, patience.connect).ok())
            })
            .ok_or(Failed::Unreachable)?;
        let set = stream
            .set_read_timeout(Some(LOOK))
            .and_then(|()| stream.set_write_timeout(Some(patience.connect)));
        set.map_err(|_| Failed::Unreachable)?;
        let mut link = Link {
            stream,
            held: Vec::new(),
            patience,
            cancel,
            scanning: false,
            asked: None,
            answered: None,
        };
        match link.receive(wire::greeting) {
            Ok((true, _)) => Ok(link),
            Ok((false, _)) => Err(Failed::Busy),
            Err(Failed::Canceled) => Err(Failed::Canceled),
            Err(_) => Err(Failed::Unreachable),
        }
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), Failed> {
        self.stream.write_all(bytes).map_err(|_| Failed::Gone)
    }

    fn canceled(&self) -> Result<(), Failed> {
        if self.cancel.load(Ordering::SeqCst) {
            Err(Failed::Canceled)
        } else {
            Ok(())
        }
    }

    /// Waits for what `parse` reads, and hands out with it the bytes it took.
    fn receive<T>(
        &mut self,
        parse: impl Fn(&[u8]) -> wire::Read<T>,
    ) -> Result<(T, Vec<u8>), Failed> {
        let mut heard = Instant::now();
        let mut buffer = [0; 16 * 1024];
        loop {
            self.canceled()?;
            if let Some((value, used)) = parse(&self.held).map_err(Failed::Unreadable)? {
                let taken = self.held.drain(..used).collect();
                return Ok((value, taken));
            }
            match self.stream.read(&mut buffer) {
                Ok(0) => return Err(Failed::Gone),
                Ok(n) => {
                    self.held.extend_from_slice(&buffer[..n]);
                    heard = Instant::now();
                    if let Some(at) = self.asked.take() {
                        self.answered = Some(at.elapsed());
                    }
                }
                Err(e) if waiting(&e) => {
                    if heard.elapsed() >= self.patience.stall {
                        return Err(Failed::Gone);
                    }
                }
                Err(_) => return Err(Failed::Gone),
            }
        }
    }

    fn width(&mut self, dpi: u32) -> Result<u32, Failed> {
        self.send(&wire::ask(dpi))?;
        Ok(self.receive(wire::width)?.0)
    }
}

/// Whether a scanner answers at `host`, and what it offers.
pub fn open(host: &str, patience: Patience) -> Result<Offer, Failed> {
    let never = AtomicBool::new(false);
    let mut link = Link::new(host, patience, &never)?;
    link.width(ASKED_AT)?;
    Ok(offer())
}

/// The page being handed out.
struct Page {
    jpeg: Jpeg,
    /// Its `Page` reply has gone.
    told: bool,
}

struct Pages {
    order: Order,
    now: Option<Page>,
    /// The columns asked for.
    width: usize,
    gray: bool,
    dpi: u32,
    handed: u32,
}

/// What ends the handing out: the pipe, or the data.
enum Trouble {
    Pipe(io::Error),
    Scan(Failed),
}

impl From<io::Error> for Trouble {
    fn from(error: io::Error) -> Trouble {
        Trouble::Pipe(error)
    }
}

impl Pages {
    fn hand_out(
        &mut self,
        out: &mut impl Write,
        note: &mut dyn FnMut(Arguments),
    ) -> Result<(), Trouble> {
        while let Some(step) = self.order.step() {
            match step {
                Step::Begin { front } => {
                    if front {
                        proto::send(out, &Reply::Started)?;
                    }
                    self.now = Some(Page {
                        jpeg: Jpeg::default(),
                        told: false,
                    });
                }
                Step::Bytes(bytes) => {
                    let Some(page) = &mut self.now else { continue };
                    page.jpeg.push(&bytes);
                    loop {
                        let mut rows = Vec::new();
                        let lines = page
                            .jpeg
                            .rows(self.width, self.gray, &mut rows)
                            .map_err(|bad| Trouble::Scan(Failed::Picture(bad)))?;
                        if lines == 0 {
                            break;
                        }
                        if !page.told {
                            let width = page.jpeg.size().map_or(0, |(w, _)| w.min(self.width));
                            proto::send(
                                out,
                                &Reply::Page {
                                    format: if self.gray { Format::Gray } else { Format::Rgb },
                                    width: width as u32,
                                    lines: None,
                                    dpi: self.dpi,
                                },
                            )?;
                            page.told = true;
                        }
                        proto::send_strip(out, &rows)?;
                    }
                }
                Step::Finish => {
                    if self.now.take().is_some_and(|p| p.told) {
                        proto::send(out, &Reply::PageDone)?;
                        self.handed += 1;
                    } else {
                        note(format_args!("a page with no whole row"));
                    }
                }
            }
        }
        Ok(())
    }
}

fn pages(
    link: &mut Link,
    settings: &Settings,
    out: &mut impl Write,
    note: &mut dyn FnMut(Arguments),
) -> Result<(), Trouble> {
    let both = match settings.source {
        Source::Feeder => false,
        Source::BothSides => true,
        Source::Glass => return Err(Trouble::Scan(Failed::Unsupported)),
    };
    if !RESOLUTIONS.contains(&settings.dpi) || settings.color == Color::BlackWhite {
        return Err(Trouble::Scan(Failed::Unsupported));
    }
    let width = link.width(settings.dpi).map_err(Trouble::Scan)?;
    let area = area(settings.paper, settings.dpi, width);
    note(format_args!("width {width}, area {area:?}"));
    link.scanning = true;
    link.send(&wire::start(settings.dpi, area, both))
        .map_err(Trouble::Scan)?;
    link.asked = Some(Instant::now());
    let mut pages = Pages {
        order: Order::new(both),
        now: None,
        width: (area[2] - area[0]) as usize,
        gray: settings.color == Color::Gray,
        dpi: settings.dpi,
        handed: 0,
    };
    let mut seen = false;
    loop {
        let (block, bytes) = link.receive(wire::block).map_err(Trouble::Scan)?;
        match block {
            Block::Data { header, data } => {
                if !seen {
                    note(format_args!(
                        "first block, header {:02x?}",
                        &bytes[header.clone()]
                    ));
                    seen = true;
                }
                pages
                    .order
                    .data(bytes[header.start], &bytes[data])
                    .map_err(|refused| {
                        Trouble::Scan(match refused {
                            Refused::TooMuch => Failed::TooMuch,
                            Refused::Again => Failed::Unreadable(Bad::Form("page number")),
                        })
                    })?;
            }
            Block::PageDone { header } => {
                note(format_args!(
                    "page complete, header {:02x?}",
                    &bytes[header.clone()]
                ));
                if !pages.order.done(bytes[header.start]) {
                    note(format_args!("no such page was arriving"));
                }
            }
            // The feeder was empty, or said so instead of ending after the last sheet.
            Block::NoPaper if !seen => return Err(Trouble::Scan(Failed::NoPaper)),
            Block::End | Block::NoPaper => break,
        }
        pages.hand_out(out, note)?;
    }
    if pages.order.unfinished() {
        note(format_args!("the scan ended in the middle of a page"));
        return Err(Trouble::Scan(Failed::Gone));
    }
    loop {
        pages.hand_out(out, note)?;
        if !pages.order.skip() {
            break;
        }
    }
    if pages.handed == 0 {
        return Err(Trouble::Scan(Failed::Unreadable(Bad::Form("no page"))));
    }
    Ok(())
}

/// Logs what broke a scan. A jam has no code of its own here, so the byte the scanner sent is kept.
fn report(failed: &Failed) {
    match failed {
        // These are answers, not faults.
        Failed::Canceled | Failed::NoPaper | Failed::Busy => {}
        Failed::Unreadable(Bad::Byte(byte)) => cosmic_ext_log::warning!(
            "scanner-byte",
            "The scanner sent the unknown status byte 0x{byte:02x}"
        ),
        other => cosmic_ext_log::warning!("scan-broke", "The network scan broke off: {other:?}"),
    }
}

/// Scans all the feeder holds and writes the replies, the last one too. `note` is told what
/// happens: numbers and states, nothing of the pages. Gives how long after the request to
/// scan the scanner's first byte came, when one did.
pub fn scan(
    host: &str,
    settings: &Settings,
    patience: Patience,
    cancel: &AtomicBool,
    out: &mut impl Write,
    note: &mut dyn FnMut(Arguments),
) -> io::Result<Option<Duration>> {
    let mut answered = None;
    let outcome = match Link::new(host, patience, cancel) {
        // The scanner is let go before the answer, so that it is free once the answer is read.
        Ok(mut link) => {
            let outcome = pages(&mut link, settings, out, note);
            answered = link.answered;
            outcome
        }
        Err(failed) => Err(Trouble::Scan(failed)),
    };
    let reply = match outcome {
        Ok(()) => Reply::NoMore,
        Err(Trouble::Pipe(error)) => return Err(error),
        Err(Trouble::Scan(failed)) => {
            note(format_args!("scan failed: {failed:?}"));
            report(&failed);
            failed.reply()
        }
    };
    proto::send(out, &reply)?;
    Ok(answered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_failure_to_open_but_busy_goes_to_the_driver() {
        assert!(!Failed::Busy.falls_back());
        for failed in [
            Failed::Unreachable,
            Failed::Gone,
            Failed::Unreadable(Bad::Byte(1)),
        ] {
            assert!(failed.falls_back(), "{failed:?}");
        }
        assert_eq!(Patience::opening().stall, Duration::from_secs(5));
    }

    #[test]
    fn paper_lies_in_the_middle_of_the_width() {
        assert_eq!(area(Paper::A5, 300, 2539), [395, 0, 2143, 2480]);
    }
}
