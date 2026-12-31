//! The bytes a Brother scanner and its client exchange. Nothing here does any I/O: requests
//! are made, and answers are read from what has arrived so far.

use std::ops::Range;

use crate::proto::MAX_WIDTH;

pub const PORT: u16 = 54921;
/// Stops what the scanner is doing.
pub const RESET: &[u8] = b"\x1bR";

/// The longest answer to a question, and the longest header of a block.
const MOST_INFO: usize = 256;
const MOST_HEADER: usize = 64;

const ANSWER: u8 = 0x00;
const DATA: u8 = 0x64;
const PAGE_DONE: u8 = 0x82;
const END: u8 = 0x80;
const NO_PAPER: u8 = 0xc2;

/// Something that cannot be read as the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bad {
    /// A first byte whose meaning is not known.
    Byte(u8),
    /// A length or a number that cannot be.
    Form(&'static str),
}

/// What was read and how many bytes of the input it took; `None` when more must arrive.
pub type Read<T> = Result<Option<(T, usize)>, Bad>;

fn request(letter: u8, fields: &[(&str, &str)]) -> Vec<u8> {
    let mut bytes = vec![0x1b, letter, b'\n'];
    for (key, value) in fields {
        bytes.extend_from_slice(format!("{key}={value}\n").as_bytes());
    }
    bytes.push(0x80);
    bytes
}

/// Asks what the scanner can do at a resolution.
pub fn ask(dpi: u32) -> Vec<u8> {
    request(b'I', &[("R", &format!("{dpi},{dpi}")), ("M", "CGRAY")])
}

/// Starts a scan of the area left, top, right, bottom, in pixels, as color JPEG.
pub fn start(dpi: u32, area: [u32; 4], both_sides: bool) -> Vec<u8> {
    let [left, top, right, bottom] = area;
    request(
        b'X',
        &[
            ("R", &format!("{dpi},{dpi}")),
            ("M", "CGRAY"),
            ("C", "JPEG"),
            ("J", "MID"),
            ("B", "50"),
            ("N", "50"),
            ("A", &format!("{left},{top},{right},{bottom}")),
            ("D", if both_sides { "DUP" } else { "SIN" }),
            ("S", "NORMAL_SCAN"),
            ("P", "0"),
            ("E", "1"),
        ],
    )
}

/// The line the scanner says on connecting: whether it is ready.
pub fn greeting(bytes: &[u8]) -> Read<bool> {
    const LENGTH: usize = 9;
    let start = &bytes[..bytes.len().min(3)];
    if !b"+OK".starts_with(start) && !b"-NG".starts_with(start) {
        return Err(Bad::Form("greeting"));
    }
    let Some(line) = bytes.get(..LENGTH) else {
        return Ok(None);
    };
    if !line.ends_with(b"\r\n") {
        return Err(Bad::Form("greeting"));
    }
    Ok(Some((line == b"+OK 200\r\n", LENGTH)))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    let two = bytes.get(at..at + 2)?;
    Some(u16::from_le_bytes([two[0], two[1]]) as usize)
}

/// The answer to `ask`: the width of the area in pixels.
pub fn width(bytes: &[u8]) -> Read<u32> {
    match bytes.first() {
        None => return Ok(None),
        Some(&ANSWER) => {}
        Some(&other) => return Err(Bad::Byte(other)),
    }
    let Some(length) = u16_at(bytes, 1) else {
        return Ok(None);
    };
    if length > MOST_INFO {
        return Err(Bad::Form("answer too long"));
    }
    let Some(text) = bytes.get(3..3 + length) else {
        return Ok(None);
    };
    // Resolution across and down, one unknown, width in millimeters, width in pixels.
    let width = text
        .split(|&b| b == b',')
        .nth(4)
        .and_then(|w| std::str::from_utf8(w).ok()?.parse::<u32>().ok())
        .filter(|&w| w > 0 && w <= MAX_WIDTH)
        .ok_or(Bad::Form("answer without a width"))?;
    Ok(Some((width, 3 + length)))
}

/// One piece of what follows `start`. Ranges point into the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// Part of a page's JPEG. The header's first byte is the page.
    Data {
        header: Range<usize>,
        data: Range<usize>,
    },
    PageDone {
        header: Range<usize>,
    },
    End,
    NoPaper,
}

pub fn block(bytes: &[u8]) -> Read<Block> {
    let Some(&kind) = bytes.first() else {
        return Ok(None);
    };
    match kind {
        END => return Ok(Some((Block::End, 1))),
        NO_PAPER => return Ok(Some((Block::NoPaper, 1))),
        DATA | PAGE_DONE => {}
        other => return Err(Bad::Byte(other)),
    }
    let Some(length) = u16_at(bytes, 1) else {
        return Ok(None);
    };
    if length == 0 || length > MOST_HEADER {
        return Err(Bad::Form("header length"));
    }
    let header = 3..3 + length;
    if kind == PAGE_DONE {
        let whole = bytes.len() >= header.end;
        return Ok(whole.then(|| {
            let used = header.end;
            (Block::PageDone { header }, used)
        }));
    }
    let Some(data) = u16_at(bytes, header.end) else {
        return Ok(None);
    };
    let data = header.end + 2..header.end + 2 + data;
    if bytes.len() < data.end {
        return Ok(None);
    }
    let used = data.end;
    Ok(Some((Block::Data { header, data }, used)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_written_as_the_scanner_takes_them() {
        assert_eq!(ask(300), b"\x1bI\nR=300,300\nM=CGRAY\n\x80");
        assert_eq!(
            start(300, [0, 0, 2539, 4200], true),
            b"\x1bX\nR=300,300\nM=CGRAY\nC=JPEG\nJ=MID\nB=50\nN=50\nA=0,0,2539,4200\nD=DUP\nS=NORMAL_SCAN\nP=0\nE=1\n\x80"
        );
        let one_side = start(100, [1, 2, 3, 4], false);
        assert!(one_side.windows(7).any(|w| w == b"\nD=SIN\n"));
    }

    #[test]
    fn blocks_are_read_whole_or_not_at_all() {
        let data = [0x64, 3, 0, 2, 9, 9, 4, 0, 1, 2, 3, 4, 0x80];
        assert_eq!(
            block(&data),
            Ok(Some((
                Block::Data {
                    header: 3..6,
                    data: 8..12
                },
                12
            )))
        );
        for cut in 0..12 {
            assert_eq!(block(&data[..cut]), Ok(None), "{cut}");
        }
        let done = [0x82, 2, 0, 1, 0];
        assert_eq!(
            block(&done),
            Ok(Some((Block::PageDone { header: 3..5 }, 5)))
        );
        assert_eq!(block(&done[..4]), Ok(None));
        assert_eq!(block(&[0x80]), Ok(Some((Block::End, 1))));
        assert_eq!(block(&[0xc2]), Ok(Some((Block::NoPaper, 1))));
        assert_eq!(block(&[0xc3, 0]), Err(Bad::Byte(0xc3)));
        assert!(block(&[0x64, 0, 0]).is_err());
        assert!(block(&[0x82, 0xff, 0xff]).is_err());
    }
}
