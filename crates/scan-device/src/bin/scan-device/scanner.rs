//! What an open scanner offers, how it is set up, and how its pages are read.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use scan_device::offer;
use scan_device::proto::{
    self, Color, ErrorKind, Format, Offer, Paper, Reply, Settings, Source, SourceOffer,
};

use crate::sane::{self, Constraint, Kind, Scanner, Unit};
use crate::sheet::Sheet;
use crate::trace;

/// Page data is sent on in strips of about this size.
const STRIP: usize = 64 * 1024;
const MM_PER_INCH: f64 = 25.4;

pub fn error(status: i32) -> Reply {
    let kind = match status {
        sane::JAMMED => ErrorKind::Jam,
        sane::COVER_OPEN => ErrorKind::CoverOpen,
        sane::NO_DOCS => ErrorKind::NoPaper,
        sane::BUSY => ErrorKind::Busy,
        sane::ACCESS_DENIED => ErrorKind::AccessDenied,
        sane::IO_ERROR => ErrorKind::Gone,
        _ => ErrorKind::Other,
    };
    Reply::Error { kind, status }
}

/// The options that choose whether both sides are read, for drivers where that is not a source.
const DUPLEX_OPTIONS: [(&str, &str, &str); 2] =
    [("adf-mode", "Duplex", "Simplex"), ("duplex", "yes", "no")];

fn words(o: &sane::Opt) -> &[String] {
    match &o.constraint {
        Constraint::Words(w) => w,
        _ => &[],
    }
}

/// The driver's sources and what each is.
fn sources(scanner: &Scanner) -> Vec<(String, Source)> {
    let Some(option) = scanner.find("source") else {
        return Vec::new();
    };
    words(&option)
        .iter()
        .filter_map(|w| Some((w.clone(), offer::source(w)?)))
        .collect()
}

/// The largest width and height of the area, in millimeters when the driver can say.
fn area(scanner: &Scanner, dpi: f64) -> Option<(f32, f32)> {
    let most = |name| {
        let o = scanner.find(name)?;
        let max = match &o.constraint {
            Constraint::Range { max, .. } => *max,
            Constraint::Numbers(n) => n.iter().copied().fold(0.0, f64::max),
            _ => return None,
        };
        match o.unit {
            Unit::Pixel => Some(max / dpi * MM_PER_INCH),
            _ => Some(max),
        }
    };
    Some((most("br-x")? as f32, most("br-y")? as f32))
}

/// What can be asked for as the driver is set now.
fn reach(scanner: &Scanner, source: Source) -> SourceOffer {
    let mut colors: Vec<Color> = Vec::new();
    if let Some(mode) = scanner.find("mode") {
        colors = words(&mode)
            .iter()
            .filter_map(|w| offer::color(w))
            .collect();
    }
    // A gray mode that goes down to one bit is black and white too.
    let one_bit = scanner
        .find("depth")
        .is_some_and(|d| matches!(&d.constraint, Constraint::Numbers(n) if n.contains(&1.0)));
    if one_bit && colors.contains(&Color::Gray) && !colors.contains(&Color::BlackWhite) {
        colors.push(Color::BlackWhite);
    }
    if colors.is_empty() {
        colors.push(Color::Color);
    }
    let resolutions = match scanner.find("resolution").map(|o| o.constraint) {
        Some(Constraint::Range { min, max }) => offer::resolutions(min.ceil() as u32, max as u32),
        Some(Constraint::Numbers(n)) => n.iter().map(|&d| d as u32).filter(|&d| d > 0).collect(),
        _ => Vec::new(),
    };
    let papers = match area(scanner, 300.0) {
        Some((w, h)) => offer::papers(w, h),
        None => vec![Paper::Full],
    };
    SourceOffer {
        source,
        colors,
        resolutions,
        papers,
    }
}

/// What the scanner offers. A driver may offer other things from each source, so each is
/// chosen in turn, and the first again at the end.
pub fn offered(scanner: &Scanner) -> Offer {
    let named = sources(scanner);
    let mut list: Vec<SourceOffer> = Vec::new();
    for (word, source) in &named {
        if list.iter().all(|s| s.source != *source) {
            let status = scanner.set("source", word);
            trace(format_args!("look at {source:?}: status {status}"));
            list.push(reach(scanner, *source));
        }
    }
    if let Some((word, _)) = named.first() {
        scanner.set("source", word);
    }
    if list.is_empty() {
        list.push(reach(scanner, Source::Glass));
    }
    let both = DUPLEX_OPTIONS.iter().any(|(name, on, _)| {
        scanner
            .options()
            .iter()
            .any(|o| o.name == *name && (o.kind == Kind::Bool || words(o).iter().any(|w| w == on)))
    });
    let feeder = list.iter().find(|s| s.source == Source::Feeder).cloned();
    if let Some(feeder) = feeder
        && both
        && list.iter().all(|s| s.source != Source::BothSides)
    {
        list.push(SourceOffer {
            source: Source::BothSides,
            ..feeder
        });
    }
    let options = scanner.options();
    Offer {
        feeder_only: list.iter().all(|s| s.source != Source::Glass),
        sources: list,
        options: options
            .iter()
            .filter(|o| !o.name.is_empty())
            .map(|o| {
                let now = if o.active { "" } else { " (inactive)" };
                format!("{} {:?} {:?}{now}", o.name, o.kind, o.constraint)
            })
            .collect(),
    }
}

/// Sets the driver up. Only what it has is set; what it has and refuses is an error.
pub fn set_up(scanner: &Scanner, settings: &Settings) -> Result<(), i32> {
    let set = |name: &str, value: &str| {
        let status = scanner.set(name, value);
        trace(format_args!("set {name}: status {status}"));
        if status == sane::GOOD {
            Ok(())
        } else {
            Err(status)
        }
    };
    let named = sources(scanner);
    if !named.is_empty() {
        let wanted = named
            .iter()
            .find(|(_, s)| *s == settings.source)
            .or_else(|| {
                // Both sides chosen by another option.
                named
                    .iter()
                    .find(|(_, s)| settings.source == Source::BothSides && *s == Source::Feeder)
            });
        let Some((word, _)) = wanted else {
            return Err(sane::INVAL);
        };
        set("source", word)?;
    }
    for (name, on, off) in DUPLEX_OPTIONS {
        if scanner.find(name).is_some() {
            let both = settings.source == Source::BothSides;
            set(name, if both { on } else { off })?;
        }
    }
    let mode_for = |color: Color| {
        let mode = scanner.find("mode")?;
        words(&mode)
            .iter()
            .find(|w| offer::color(w) == Some(color))
            .cloned()
    };
    let mut depth = settings.depth;
    if let Some(mode) = mode_for(settings.color) {
        set("mode", &mode)?;
        if settings.color != Color::BlackWhite {
            depth = depth.or(Some(8));
        }
    } else if settings.color == Color::BlackWhite
        && let Some(gray) = mode_for(Color::Gray)
    {
        set("mode", &gray)?;
        depth = Some(1);
    } else if scanner.find("mode").is_some() {
        return Err(sane::INVAL);
    }
    if let Some(depth) = depth
        && scanner.find("depth").is_some()
    {
        set("depth", &depth.to_string())?;
    }
    if scanner.find("resolution").is_some() {
        set("resolution", &settings.dpi.to_string())?;
    }
    if let Some((width, height)) = area(scanner, settings.dpi as f64) {
        let (w, h) = settings
            .paper
            .millimeters()
            .map_or((width, height), |(w, h)| (w.min(width), h.min(height)));
        let h = offer::length(h, settings.dpi);
        // The far corner after the near one, or a driver may refuse a corner past it.
        for (name, mm) in [("tl-x", 0.0), ("tl-y", 0.0), ("br-x", w), ("br-y", h)] {
            if let Some(o) = scanner.find(name) {
                let value = match o.unit {
                    Unit::Pixel => mm as f64 / MM_PER_INCH * settings.dpi as f64,
                    _ => mm as f64,
                };
                let status = scanner.set_number(&o, value);
                trace(format_args!("set {name}: status {status}"));
            }
        }
        for (name, mm) in [("page-width", w), ("page-height", h)] {
            if let Some(o) = scanner.find(name) {
                scanner.set_number(&o, mm as f64);
            }
        }
    }
    for (name, value) in &settings.set {
        set(name, value)?;
    }
    Ok(())
}

/// Turns the driver's rows into the protocol's and sends them on.
struct Rows {
    per_row: usize,
    used: usize,
    wide: bool,
    part: Vec<u8>,
    strip: Vec<u8>,
    sent: u64,
}

impl Rows {
    fn add(&mut self, mut bytes: &[u8], out: &mut impl Write) -> io::Result<()> {
        while !bytes.is_empty() {
            let take = (self.per_row - self.part.len()).min(bytes.len());
            self.part.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.part.len() == self.per_row {
                self.row(out)?;
            }
        }
        Ok(())
    }

    fn row(&mut self, out: &mut impl Write) -> io::Result<()> {
        if self.wide {
            // 16 bits a sample in the machine's own order: the upper half is kept.
            let samples = self.part.chunks_exact(2).take(self.used);
            self.strip
                .extend(samples.map(|s| (u16::from_ne_bytes([s[0], s[1]]) >> 8) as u8));
        } else {
            self.strip.extend_from_slice(&self.part[..self.used]);
        }
        self.part.clear();
        if self.strip.len() >= STRIP {
            self.flush(out)?;
        }
        Ok(())
    }

    fn flush(&mut self, out: &mut impl Write) -> io::Result<()> {
        if !self.strip.is_empty() {
            self.sent += self.strip.len() as u64;
            proto::send_strip(out, &self.strip)?;
            self.strip.clear();
        }
        Ok(())
    }
}

enum Stop {
    Status(i32),
    /// The driver found no paper for a sheet it had already started on.
    NoSheet,
    Canceled,
}

/// What a frame's parameters mean, or `None` when this is not read.
fn layout(p: &sane::Parameters) -> Option<(Format, usize, bool)> {
    let width = u32::try_from(p.pixels_per_line).ok()?;
    if width == 0 || width > proto::MAX_WIDTH || p.last_frame == 0 {
        return None;
    }
    let format = match (p.format, p.depth) {
        (0, 1) => Format::Bits,
        (0, 8 | 16) => Format::Gray,
        (1, 8 | 16) => Format::Rgb,
        _ => return None,
    };
    let wide = p.depth == 16;
    let used = format.bytes_per_row(width);
    let per_row = usize::try_from(p.bytes_per_line).ok()?;
    (per_row >= used * (1 + wide as usize) && per_row <= 4 * proto::MAX_WIDTH as usize * 2)
        .then_some((format, per_row, wide))
}

/// One page, after `sane_start` has said it is there.
fn page(
    scanner: &Scanner,
    dpi: u32,
    cancel: &AtomicBool,
    out: &mut impl Write,
) -> io::Result<Result<(), Stop>> {
    let parameters = match scanner.parameters() {
        Ok(p) => p,
        Err(sane::NO_DOCS) => return Ok(Err(Stop::NoSheet)),
        Err(status) => return Ok(Err(Stop::Status(status))),
    };
    trace(format_args!(
        "frame format {} depth {} width {} lines {} bytes a line {}",
        parameters.format,
        parameters.depth,
        parameters.pixels_per_line,
        parameters.lines,
        parameters.bytes_per_line
    ));
    let Some((format, per_row, wide)) = layout(&parameters) else {
        return Ok(Err(Stop::Status(sane::UNSUPPORTED)));
    };
    let width = parameters.pixels_per_line as u32;
    let lines = u32::try_from(parameters.lines).ok().filter(|&l| l > 0);
    proto::send(
        out,
        &Reply::Page {
            format,
            width,
            lines,
            dpi,
        },
    )?;
    let used = format.bytes_per_row(width);
    let mut rows = Rows {
        per_row,
        used,
        wide,
        part: Vec::with_capacity(per_row),
        strip: Vec::new(),
        sent: 0,
    };
    let mut buffer = vec![0; STRIP];
    let end = loop {
        if cancel.load(Ordering::SeqCst) {
            break Err(Stop::Canceled);
        }
        let (status, got) = scanner.read(&mut buffer);
        match status {
            sane::GOOD => {
                rows.add(&buffer[..got], out)?;
                // Sent as it comes, however slowly: the asking side gives up on silence.
                rows.flush(out)?;
            }
            // A driver told to stop may end the page short and call that its end.
            sane::EOF if cancel.load(Ordering::SeqCst) => break Err(Stop::Canceled),
            sane::EOF => break Ok(()),
            sane::CANCELLED => break Err(Stop::Canceled),
            sane::NO_DOCS if rows.sent == 0 && rows.strip.is_empty() && rows.part.is_empty() => {
                break Err(Stop::NoSheet);
            }
            status => break Err(Stop::Status(status)),
        }
    };
    rows.flush(out)?;
    trace(format_args!("page ends after {} bytes", rows.sent));
    Ok(match end {
        // A page that ends with nothing on it or in the middle of a row did not arrive.
        Ok(()) if rows.sent == 0 || !rows.part.is_empty() => Err(Stop::Status(sane::IO_ERROR)),
        end => end,
    })
}

/// Reads the glass once, or the feeder until it is empty.
pub fn scan(
    scanner: &Scanner,
    settings: &Settings,
    cancel: &AtomicBool,
    sheet: &Sheet,
    out: &mut impl Write,
) -> io::Result<()> {
    let outcome = pages(scanner, settings, cancel, sheet, out);
    // Ends the batch, however it went.
    scanner.cancel();
    let reply = match outcome? {
        // Whatever a driver told to stop says, it stopped.
        Err(_) if cancel.load(Ordering::SeqCst) => Reply::Canceled,
        Ok(()) => Reply::NoMore,
        Err(Stop::Canceled) => Reply::Canceled,
        // With no sheet before it, the feeder was empty.
        Err(Stop::NoSheet) => error(sane::NO_DOCS),
        Err(Stop::Status(sane::CANCELLED)) => Reply::Canceled,
        Err(Stop::Status(status)) => error(status),
    };
    trace(format_args!("scan ends: {reply:?}"));
    proto::send(out, &reply)
}

fn pages(
    scanner: &Scanner,
    settings: &Settings,
    cancel: &AtomicBool,
    sheet: &Sheet,
    out: &mut impl Write,
) -> io::Result<Result<(), Stop>> {
    if let Err(status) = set_up(scanner, settings) {
        return Ok(Err(Stop::Status(status)));
    }
    // The driver may round the resolution asked for.
    let dpi = scanner
        .find("resolution")
        .and_then(|o| scanner.number(&o))
        .map_or(settings.dpi, |d| d.round() as u32);
    for number in 0u32.. {
        if cancel.load(Ordering::SeqCst) || sheet.over() {
            return Ok(Err(Stop::Canceled));
        }
        let status = scanner.start();
        trace(format_args!("start page {}: status {status}", number + 1));
        match status {
            // Even if Finish came meanwhile: the sheet is going in.
            sane::GOOD => sheet.start(),
            // Whatever a try for a sheet says once it is called off.
            _ if sheet.over() => return Ok(Err(Stop::Canceled)),
            sane::NO_DOCS if number > 0 => break,
            status => return Ok(Err(Stop::Status(status))),
        }
        // A cancel made while the driver was starting may have been lost on it.
        if cancel.load(Ordering::SeqCst) {
            return Ok(Err(Stop::Canceled));
        }
        // Said before anything that may block for the whole sheet.
        proto::send(out, &Reply::Started)?;
        match page(scanner, dpi, cancel, out)? {
            Ok(()) => {}
            // How some drivers say that the feeder is empty.
            Err(Stop::NoSheet) if number > 0 => break,
            Err(stop) => return Ok(Err(stop)),
        }
        proto::send(out, &Reply::PageDone)?;
        if settings.source == Source::Glass {
            break;
        }
    }
    Ok(Ok(()))
}
