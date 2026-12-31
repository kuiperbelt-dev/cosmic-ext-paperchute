//! A made-up scanner that speaks the helper's protocol, for tests and window checks. Its pages
//! are white with dark bars like lines of print, one bar more on each page.

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use crate::proto::{
    self, Color, Device, ErrorKind, Format, Frame, Offer, Paper, Reply, Request, Source,
    SourceOffer,
};

#[derive(Debug, Clone)]
pub struct Script {
    /// Sheets in the feeder.
    pub pages: u32,
    /// Fails in the middle of the page after this many.
    pub fail_after: Option<(u32, ErrorKind)>,
    /// Sheets go in one at a time: each follows after this many tries found none.
    pub one_sheet: Option<u32>,
    /// Tries answered with busy before each scan starts, as while a sheet is drawn in.
    pub busy: u32,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    /// Waited before each strip.
    pub delay: Duration,
    /// Waited between a sheet being taken and the first word of its page.
    pub feed: Duration,
    /// A feeder and no glass, read until it is empty like any other.
    pub feeder_only: bool,
    /// Waited before a scanner is opened, as one that answers late.
    pub open: Duration,
    /// How long a try that finds no sheet takes, for sheets that go in one at a time.
    pub try_for: Duration,
    /// Waited before a list is answered.
    pub search: Duration,
    /// A second scanner that only a search of all backends finds.
    pub more: bool,
    /// A second scanner that every search finds.
    pub two: bool,
    /// No scanner is found.
    pub none: bool,
    /// Offers no black and white of its own.
    pub gray_only: bool,
    /// Sheets that fill the upper left of the page, with the scanner's dark inside beside and
    /// below them and white rows added after that.
    pub small: bool,
}

impl Default for Script {
    fn default() -> Script {
        Script {
            pages: 3,
            fail_after: None,
            one_sheet: None,
            busy: 0,
            width: 850,
            height: 1100,
            dpi: 100,
            delay: Duration::ZERO,
            feed: Duration::ZERO,
            gray_only: false,
            small: false,
            feeder_only: false,
            open: Duration::ZERO,
            try_for: Duration::ZERO,
            search: Duration::ZERO,
            more: false,
            two: false,
            none: false,
        }
    }
}

impl Script {
    /// Read from words like `pages=10,jam-after=4,delay-ms=20,one-sheet=2,dpi=300`.
    pub fn parse(text: &str) -> Option<Script> {
        let mut script = Script::default();
        for word in text.split(',').filter(|w| !w.is_empty()) {
            let (name, value) = word.split_once('=')?;
            let number: u32 = value.parse().ok()?;
            match name {
                "pages" => script.pages = number,
                "jam-after" => script.fail_after = Some((number, ErrorKind::Jam)),
                "one-sheet" => script.one_sheet = Some(number),
                "busy" => script.busy = number,
                "feeder-only" => script.feeder_only = number != 0,
                "open-ms" => script.open = Duration::from_millis(number.into()),
                "try-ms" => script.try_for = Duration::from_millis(number.into()),
                "search-ms" => script.search = Duration::from_millis(number.into()),
                "more" => script.more = number != 0,
                "two" => script.two = number != 0,
                "none" => script.none = number != 0,
                "small" => script.small = number != 0,
                "gray-only" => script.gray_only = number != 0,
                "delay-ms" => script.delay = Duration::from_millis(number.into()),
                "feed-ms" => script.feed = Duration::from_millis(number.into()),
                "dpi" => {
                    script.dpi = number;
                    script.width = number * 17 / 2;
                    script.height = number * 11;
                }
                _ => return None,
            }
        }
        Some(script)
    }

    pub fn offer(&self) -> Offer {
        let one = self.one_sheet.is_some();
        let from: &[Source] = if one || self.feeder_only {
            &[Source::Feeder]
        } else {
            &[Source::Glass, Source::Feeder, Source::BothSides]
        };
        let sources = from.iter().map(|&source| SourceOffer {
            source,
            // The feeder reaches less finely than the glass.
            colors: if self.gray_only {
                vec![Color::Color, Color::Gray]
            } else {
                vec![Color::Color, Color::Gray, Color::BlackWhite]
            },
            resolutions: if source == Source::Glass {
                vec![100, 200, 300, 600]
            } else {
                vec![100, 200, 300]
            },
            papers: vec![Paper::Full, Paper::Letter, Paper::A4],
        });
        Offer {
            sources: sources.collect(),
            feeder_only: one || self.feeder_only,
            options: Vec::new(),
        }
    }

    /// One row of page `number`, counted from 1.
    fn row(&self, format: Format, number: u32, y: u32) -> Vec<u8> {
        let (width, height) = (self.width, self.height);
        let line = (height / 24).max(8);
        let bar = y / line;
        // Lines at uneven places and of uneven lengths, or the page would look slanted.
        let down = (bar * 7919) % (line / 2);
        let at = y % line;
        let inked = bar >= 2 && bar < 2 + number.min(18) && at >= down && at < down + line / 4;
        let end = width * (50 + (bar * 37) % 40) / 100;
        // Three fifths of the width and height, and a hundredth of the height of the inside.
        let (right, bottom) = (width * 3 / 5, height * 3 / 5);
        let beside =
            |x: u32| self.small && y < bottom + height / 100 && (x >= right || y >= bottom);
        let filler = self.small && y >= bottom + height / 100;
        let dark = |x: u32| inked && x > width / 10 && x < end;
        match format {
            Format::Bits => {
                let mut row = vec![0; format.bytes_per_row(width)];
                for x in (0..width).filter(|&x| dark(x)) {
                    row[(x / 8) as usize] |= 0x80 >> (x % 8);
                }
                row
            }
            _ => (0..width)
                .flat_map(|x| {
                    let v = if beside(x) {
                        24 + ((x * 7 + y * 5) % 4) as u8
                    } else if filler {
                        255
                    } else if dark(x) {
                        30
                    } else {
                        245
                    };
                    std::iter::repeat_n(v, format.bytes_per_row(1))
                })
                .collect(),
        }
    }
}

/// Answers requests until the input closes.
pub fn serve(
    input: impl Read + Send + 'static,
    output: impl Write,
    script: Script,
) -> io::Result<()> {
    let (send, requests) = mpsc::channel();
    thread::spawn(move || {
        let mut input = BufReader::new(input);
        while let Ok(Some(Frame::Message(request))) = proto::receive::<Request>(&mut input) {
            if send.send(request).is_err() {
                return;
            }
        }
    });
    let mut out = BufWriter::new(output);
    let mut left = script.pages;
    let mut tries = 0;
    let mut busy = 0;
    let mut scanned = 0;
    for request in requests.iter() {
        if let Request::List { .. } = request {
            thread::sleep(script.search);
        }
        match request {
            // Found by the backend `test`, as far as a search by backend goes.
            Request::List { backend }
                if !script.none
                    && backend
                        .as_deref()
                        .is_none_or(|b| b == "test" || b == "fake") =>
            {
                let device = Device {
                    name: "fake:0".into(),
                    vendor: "Example".into(),
                    model: "Paper Mill 3".into(),
                    kind: "made-up scanner".into(),
                };
                let mut found = vec![device];
                if script.two || (script.more && backend.is_none()) {
                    found.push(Device {
                        name: "fake:1".into(),
                        vendor: "Example".into(),
                        model: "Far Away 1".into(),
                        kind: "made-up scanner".into(),
                    });
                }
                proto::send(&mut out, &Reply::Devices(found))?;
            }
            Request::List { .. } => proto::send(&mut out, &Reply::Devices(Vec::new()))?,
            Request::Open { device } if device.name.starts_with("fake:") => {
                let reply = match waited(&requests, script.open, false) {
                    Some(true) => Reply::Canceled,
                    Some(false) => Reply::Opened(script.offer()),
                    None => return Ok(()),
                };
                proto::send(&mut out, &reply)?;
            }
            Request::Open { .. } => proto::send(&mut out, &error(ErrorKind::Gone))?,
            Request::Start(settings) => {
                if let Some(wait) = script.one_sheet {
                    // The first sheet is in; each later one is waited for.
                    if left == 0 || (scanned > 0 && tries < wait) {
                        tries += 1;
                        let reply = match waited(&requests, script.try_for, true) {
                            Some(true) => Reply::Canceled,
                            Some(false) => error(ErrorKind::NoPaper),
                            None => return Ok(()),
                        };
                        proto::send(&mut out, &reply)?;
                        continue;
                    }
                } else if settings.source != Source::Glass && left == 0 {
                    proto::send(&mut out, &error(ErrorKind::NoPaper))?;
                    continue;
                }
                if busy < script.busy {
                    busy += 1;
                    proto::send(&mut out, &error(ErrorKind::Busy))?;
                    continue;
                }
                busy = 0;
                tries = 0;
                let format = match settings.color {
                    Color::Color => Format::Rgb,
                    Color::Gray => Format::Gray,
                    Color::BlackWhite => Format::Bits,
                };
                let sheets = match (settings.source, script.one_sheet) {
                    (Source::Glass, _) | (_, Some(_)) => 1,
                    _ => left,
                };
                let mut end = Reply::NoMore;
                'sheets: for _ in 0..sheets {
                    scanned += 1;
                    proto::send(&mut out, &Reply::Started)?;
                    match waited(&requests, script.feed, false) {
                        Some(true) => {
                            end = Reply::Canceled;
                            break;
                        }
                        Some(false) => {}
                        None => return Ok(()),
                    }
                    proto::send(
                        &mut out,
                        &Reply::Page {
                            format,
                            width: script.width,
                            lines: Some(script.height),
                            dpi: script.dpi,
                        },
                    )?;
                    let fails = script.fail_after.filter(|&(after, _)| scanned == after + 1);
                    let mut y = 0;
                    while y < script.height {
                        match requests.try_recv() {
                            Ok(Request::Cancel) => {
                                end = Reply::Canceled;
                                break 'sheets;
                            }
                            Err(TryRecvError::Disconnected) => return Ok(()),
                            _ => {}
                        }
                        if fails.is_some() && y >= script.height / 2 {
                            break;
                        }
                        thread::sleep(script.delay);
                        let next = (y + 50).min(script.height);
                        let strip: Vec<u8> = (y..next)
                            .flat_map(|y| script.row(format, scanned, y))
                            .collect();
                        proto::send_strip(&mut out, &strip)?;
                        y = next;
                    }
                    if let Some((_, kind)) = fails {
                        end = error(kind);
                        break;
                    }
                    if settings.source != Source::Glass {
                        left = left.saturating_sub(1);
                    }
                    proto::send(&mut out, &Reply::PageDone)?;
                }
                proto::send(&mut out, &end)?;
            }
            Request::Reset { .. } => {
                proto::send(&mut out, &Reply::WasReset(crate::usb::Reset::Refused))?
            }
            Request::Cancel | Request::Finish => {}
        }
    }
    Ok(())
}

/// Waits this long, or until Cancel, which is `true`, as is Finish while no sheet is in;
/// `None` when nobody listens any more.
fn waited(requests: &Receiver<Request>, long: Duration, no_sheet: bool) -> Option<bool> {
    let started = Instant::now();
    while started.elapsed() < long {
        match requests.try_recv() {
            Ok(Request::Cancel) => return Some(true),
            Ok(Request::Finish) if no_sheet => return Some(true),
            Err(TryRecvError::Disconnected) => return None,
            _ => thread::sleep(Duration::from_millis(5)),
        }
    }
    Some(false)
}

fn error(kind: ErrorKind) -> Reply {
    Reply::Error { kind, status: 0 }
}
