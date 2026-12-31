//! What goes between a program and the helper. Each frame is its length (four bytes, least
//! significant first), one byte that says what it is, and that many bytes. Requests and replies
//! are JSON; page data comes raw, in strips.

use scan_paper::Size;
use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

/// The longest message that is not page data.
pub const MAX_MESSAGE: usize = 256 * 1024;
/// The longest strip of page data.
pub const MAX_STRIP: usize = 1024 * 1024;
/// The widest and the longest page taken, in pixels.
pub const MAX_WIDTH: u32 = 40_000;
pub const MAX_LINES: u32 = 100_000;
/// The most bytes one page may come to.
pub const MAX_PAGE: u64 = 600 * 1024 * 1024;

const MESSAGE: u8 = 1;
const STRIP: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Glass,
    Feeder,
    BothSides,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    Color,
    Gray,
    BlackWhite,
}

/// A size of paper, or all that the scanner reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Paper {
    Letter,
    Legal,
    A4,
    A5,
    Full,
}

impl Paper {
    /// Width and height in millimeters; `None` for the whole area.
    pub fn millimeters(self) -> Option<(f32, f32)> {
        match self {
            Paper::Letter => Some(Size::Letter.millimeters()),
            Paper::Legal => Some(Size::Legal.millimeters()),
            Paper::A4 => Some(Size::A4.millimeters()),
            Paper::A5 => Some(Size::A5.millimeters()),
            Paper::Full => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// SANE's name for it, to open it by.
    pub name: String,
    pub vendor: String,
    pub model: String,
    pub kind: String,
}

/// What can be asked for when scanning from one source; a feeder may reach less far and less
/// finely than the glass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceOffer {
    pub source: Source,
    pub colors: Vec<Color>,
    pub resolutions: Vec<u32>,
    pub papers: Vec<Paper>,
}

/// What a scanner can be asked for.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Offer {
    /// Never empty.
    pub sources: Vec<SourceOffer>,
    /// A feeder and no glass. Such a scanner may take its sheets one at a time, and nothing
    /// it says tells whether it does.
    pub feeder_only: bool,
    /// The options as the driver names them, for a person looking into a scanner.
    pub options: Vec<String>,
}

impl Offer {
    pub fn source(&self, source: Source) -> Option<&SourceOffer> {
        self.sources.iter().find(|s| s.source == source)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub source: Source,
    pub color: Color,
    pub dpi: u32,
    pub paper: Paper,
    /// Bits a sample, when not the usual.
    #[serde(default)]
    pub depth: Option<u8>,
    /// Further options of the driver, by name, set last.
    #[serde(default)]
    pub set: Vec<(String, String)>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            source: Source::Glass,
            color: Color::Color,
            dpi: 300,
            paper: Paper::Full,
            depth: None,
            set: Vec::new(),
        }
    }
}

/// How the pixels of a page are laid out. Rows follow each other with nothing between.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    /// One bit a pixel, the leftmost in the highest bit, set for black. A row ends on a whole byte.
    Bits,
    Gray,
    Rgb,
}

impl Format {
    pub fn bytes_per_row(self, width: u32) -> usize {
        match self {
            Format::Bits => width.div_ceil(8) as usize,
            Format::Gray => width as usize,
            Format::Rgb => width as usize * 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorKind {
    Jam,
    CoverOpen,
    NoPaper,
    Busy,
    AccessDenied,
    /// The scanner is not there or stopped answering.
    Gone,
    /// libsane is not installed.
    NoSupport,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Asks every backend, which takes long, or only the one named.
    List {
        backend: Option<String>,
    },
    /// Stays open until another is opened or the helper ends. A network scanner is found in
    /// the list first, which may take some seconds, and opened under the name it has there.
    Open {
        device: Device,
    },
    /// Scans from the open scanner: one sheet from the glass, or all the feeder holds.
    Start(Settings),
    Cancel,
    /// No sheet after the one going in: with none, the try for one is called off.
    Finish,
    /// Reset the USB scanner at these numbers, which does not answer.
    Reset {
        bus: u32,
        device: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Devices(Vec<Device>),
    Opened(Offer),
    /// A sheet is going through: the driver has started on it. Its page follows when the driver
    /// has something to say about it, which may be long after.
    Started,
    /// A page begins. Some scanners do not know how long it will be.
    Page {
        format: Format,
        width: u32,
        lines: Option<u32>,
        dpi: u32,
    },
    PageDone,
    /// The scan is over and all its pages are here.
    NoMore,
    Canceled,
    Error {
        kind: ErrorKind,
        /// SANE's status, 0 when it is not from SANE.
        status: i32,
    },
    WasReset(crate::usb::Reset),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Frame<T> {
    Message(T),
    Strip(Vec<u8>),
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

fn write(to: &mut impl Write, kind: u8, bytes: &[u8]) -> io::Result<()> {
    let mut head = [0; 5];
    head[..4].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    head[4] = kind;
    to.write_all(&head)?;
    to.write_all(bytes)?;
    to.flush()
}

pub fn send(to: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    write(to, MESSAGE, &serde_json::to_vec(message)?)
}

pub fn send_strip(to: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    bytes
        .chunks(MAX_STRIP)
        .try_for_each(|c| write(to, STRIP, c))
}

/// The next frame, or `None` when the other side has closed between two frames. A length is
/// checked before anything is set aside for it.
pub fn receive<T: for<'a> Deserialize<'a>>(from: &mut impl Read) -> io::Result<Option<Frame<T>>> {
    let mut head = [0; 5];
    let mut got = 0;
    while got < head.len() {
        match from.read(&mut head[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let length = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
    let most = match head[4] {
        MESSAGE => MAX_MESSAGE,
        STRIP => MAX_STRIP,
        _ => return Err(bad("unknown frame")),
    };
    if length > most {
        return Err(bad("frame too long"));
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    Ok(Some(match head[4] {
        MESSAGE => {
            Frame::Message(serde_json::from_slice(&bytes).map_err(|_| bad("not a message"))?)
        }
        _ => Frame::Strip(bytes),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_come_back_as_sent() {
        let mut bytes = Vec::new();
        send(&mut bytes, &Request::List { backend: None }).unwrap();
        send_strip(&mut bytes, &[7, 8, 9]).unwrap();
        let mut from = &bytes[..];
        assert_eq!(
            receive::<Request>(&mut from).unwrap(),
            Some(Frame::Message(Request::List { backend: None }))
        );
        assert_eq!(
            receive::<Request>(&mut from).unwrap(),
            Some(Frame::Strip(vec![7, 8, 9]))
        );
        assert_eq!(receive::<Request>(&mut from).unwrap(), None);
    }
}
