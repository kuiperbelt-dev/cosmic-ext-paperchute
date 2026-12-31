//! Picture files and PDF pages coming in. What a file is, is told by its first
//! bytes. All of them are untrusted: pictures are decoded with limits, and PDF
//! pages are drawn by poppler in the sandbox.

use std::io::Cursor;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage};

use crate::sandbox::{self, PATIENCE, sandboxed};

/// A picture with a longer side than this is not decoded.
/// As long as a feeder is asked for.
const MAX_SIDE: u32 = scan_device::offer::MOST_ROWS;
const MAX_ALLOC: u64 = 768 * 1024 * 1024;
/// A file larger than this is not read.
pub const MAX_FILE: u64 = 512 * 1024 * 1024;
/// Pages taken from one PDF.
pub const MAX_PDF_PAGES: u32 = 500;
/// The resolution PDF pages are drawn at, lowered for very large pages.
const PDF_DPI: u32 = 300;
const PDF_MAX_SIDE: f32 = 6000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Png,
    Jpeg,
    Tiff,
    Webp,
}

impl Kind {
    pub fn of(bytes: &[u8]) -> Option<Kind> {
        let starts = |magic: &[u8]| bytes.starts_with(magic);
        if starts(b"%PDF-") {
            Some(Kind::Pdf)
        } else if starts(b"\x89PNG\r\n\x1a\n") {
            Some(Kind::Png)
        } else if starts(b"\xff\xd8\xff") {
            Some(Kind::Jpeg)
        } else if starts(b"II*\0") || starts(b"MM\0*") {
            Some(Kind::Tiff)
        } else if starts(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            Some(Kind::Webp)
        } else {
            None
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Kind::Pdf => "pdf",
            Kind::Png => "png",
            Kind::Jpeg => "jpg",
            Kind::Tiff => "tif",
            Kind::Webp => "webp",
        }
    }
}

/// The endings offered in the file chooser.
pub const EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "tif", "tiff", "webp", "pdf"];

/// The picture upright as its camera meant it, on white where it was clear.
pub fn decode(bytes: &[u8]) -> Option<RgbImage> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    if !picture.color().has_alpha() {
        return Some(picture.into_rgb8());
    }
    let clear = picture.into_rgba8();
    Some(RgbImage::from_fn(clear.width(), clear.height(), |x, y| {
        let [r, g, b, a] = clear.get_pixel(x, y).0;
        let on_white = |v: u8| ((v as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8;
        image::Rgb([on_white(r), on_white(g), on_white(b)])
    }))
}

/// Whether a JPEG stops before its end. Its decoder fills what is missing with gray, so such a
/// file would pass for a picture, or for an empty page.
pub fn ends_early(bytes: &[u8]) -> bool {
    if Kind::of(bytes) != Some(Kind::Jpeg) {
        return false;
    }
    // The segments before the picture's data may hold a small picture with an end of its own.
    let mut at = 2;
    while let Some(&[0xff, marker]) = bytes.get(at..at + 2) {
        match marker {
            0xff => at += 1,
            0x01 | 0xd0..=0xd8 => at += 2,
            0xd9 => return false,
            _ => {
                let Some(&[high, low]) = bytes.get(at + 2..at + 4) else {
                    return true;
                };
                let next = at + 2 + usize::from(u16::from_be_bytes([high, low]));
                if marker == 0xda {
                    let data = bytes.get(next..).unwrap_or_default();
                    return !data.windows(2).any(|two| two == [0xff, 0xd9]);
                }
                at = next;
            }
        }
    }
    at + 2 > bytes.len()
}

/// The files of this computer that a dropped `text/uri-list` names.
pub fn paths_of_uri_list(data: &[u8]) -> Vec<PathBuf> {
    data.split(|&b| b == b'\n')
        .filter_map(|line| line.trim_ascii().strip_prefix(b"file://"))
        .map(|p| p.strip_prefix(b"localhost").unwrap_or(p))
        .filter(|p| p.starts_with(b"/"))
        .map(|p| PathBuf::from(std::ffi::OsString::from_vec(percent_decode(p))))
        .collect()
}

fn percent_decode(text: &[u8]) -> Vec<u8> {
    let hex = |at: usize| text.get(at).and_then(|&c| (c as char).to_digit(16));
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        match (text[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Dots per inch from dots per unit, `inches` long.
fn per_inch(dots: f32, inches: f32) -> Option<u32> {
    let dpi = (dots / inches).round();
    (1.0..=4800.0).contains(&dpi).then_some(dpi as u32)
}

fn jfif_dpi(bytes: &[u8]) -> Option<u32> {
    // The JFIF segment, when there is one, is the first after the start marker.
    let segment = bytes.get(2..18)?;
    if segment[..2] != [0xff, 0xe0] || segment[4..9] != *b"JFIF\0" {
        return None;
    }
    let dots = u16::from_be_bytes([segment[12], segment[13]]) as f32;
    match segment[11] {
        1 => per_inch(dots, 1.0),
        2 => per_inch(dots, 1.0 / 2.54),
        _ => None,
    }
}

fn png_dpi(bytes: &[u8]) -> Option<u32> {
    let reader = png::Decoder::new(Cursor::new(bytes)).read_info().ok()?;
    let size = reader.info().pixel_dims?;
    // Given per meter.
    matches!(size.unit, png::Unit::Meter)
        .then(|| per_inch(size.xppu as f32, 1.0 / 0.0254))
        .flatten()
}

fn tiff_dpi(bytes: &[u8]) -> Option<u32> {
    use tiff::decoder::Decoder;
    use tiff::decoder::ifd::Value;
    use tiff::tags::Tag;
    let mut decoder = Decoder::new(Cursor::new(bytes)).ok()?;
    let unit = decoder.get_tag_u32(Tag::ResolutionUnit).unwrap_or(2);
    let Value::Rational(n, d) = decoder.get_tag(Tag::XResolution).ok()? else {
        return None;
    };
    let dots = n as f32 / d.max(1) as f32;
    match unit {
        2 => per_inch(dots, 1.0),
        3 => per_inch(dots, 1.0 / 2.54),
        _ => None,
    }
}

/// The resolution the file states.
pub fn stated_dpi(bytes: &[u8]) -> Option<u32> {
    match Kind::of(bytes)? {
        Kind::Jpeg => jfif_dpi(bytes),
        Kind::Png => png_dpi(bytes),
        Kind::Tiff => tiff_dpi(bytes),
        _ => None,
    }
}

/// Whether a TIFF holds further pages after the first.
pub fn more_pages(bytes: &[u8]) -> bool {
    Kind::of(bytes) == Some(Kind::Tiff)
        && tiff::decoder::Decoder::new(Cursor::new(bytes)).is_ok_and(|d| d.more_images())
}

/// The resolution of a scan of `w` by `h` pixels. What the file states is
/// believed unless it is a screen's (72 or 96, written by cameras) or makes a
/// sheet longer than 20 inches. Then the longer side is taken for that of an A4
/// sheet, and the usual scanning resolution nearest to it is used.
pub fn dpi_for(stated: Option<u32>, w: u32, h: u32) -> u32 {
    let long = w.max(h) as f32;
    if let Some(dpi) = stated
        && dpi != 72
        && dpi != 96
        && long / dpi as f32 <= 20.0
    {
        return dpi;
    }
    let guess = long / 11.69;
    [75u32, 100, 150, 200, 300, 400, 600]
        .into_iter()
        .min_by(|a, b| {
            let off = |d: u32| (guess / d as f32).ln().abs();
            off(*a).total_cmp(&off(*b))
        })
        .expect("not empty")
}

/// The sizes in points that `pdfinfo` reports, one line for each page.
fn page_sizes(info: &str) -> Vec<(f32, f32)> {
    let sizes = info.lines().filter_map(|line| {
        let rest = line.strip_prefix("Page")?;
        let (_, rest) = rest.split_once("size:")?;
        let mut words = rest.split_whitespace();
        let w = words.next()?.parse().ok()?;
        let h = words.nth(1)?.parse().ok()?;
        Some((w, h))
    });
    sizes.collect()
}

/// The size in points of each page of a PDF, at most `MAX_PDF_PAGES` of them.
pub fn pdf_pages(bytes: &[u8]) -> Option<Vec<(f32, f32)>> {
    let last = MAX_PDF_PAGES.to_string();
    let info = sandbox::run(
        sandboxed("pdfinfo", &["-f", "1", "-l", &last, "-"]),
        bytes,
        PATIENCE,
    )?;
    let sizes = page_sizes(&String::from_utf8_lossy(&info));
    (!sizes.is_empty()).then_some(sizes)
}

/// The resolution a page of this size is drawn at.
pub fn pdf_dpi((w, h): (f32, f32)) -> u32 {
    let most = PDF_MAX_SIDE * 72.0 / w.max(h).max(1.0);
    PDF_DPI.min(most as u32).max(10)
}

/// Page `number`, counted from 1, as a PNG.
pub fn pdf_page(bytes: &[u8], number: u32, dpi: u32) -> Option<Vec<u8>> {
    let (number, dpi) = (number.to_string(), dpi.to_string());
    let args = [
        "-png",
        "-f",
        &number,
        "-l",
        &number,
        "-singlefile",
        "-r",
        &dpi,
        "-",
    ];
    let png = sandbox::run(sandboxed("pdftoppm", &args), bytes, PATIENCE)?;
    (Kind::of(&png) == Some(Kind::Png)).then_some(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Luma, Rgb};

    fn encoded(picture: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Vec::new();
        picture
            .write_to(&mut Cursor::new(&mut bytes), format)
            .unwrap();
        bytes
    }

    #[test]
    fn every_kind_is_told_by_its_bytes_and_decoded() {
        let picture = DynamicImage::ImageRgb8(RgbImage::from_pixel(40, 20, Rgb([200, 100, 50])));
        for (format, kind) in [
            (ImageFormat::Png, Kind::Png),
            (ImageFormat::Jpeg, Kind::Jpeg),
            (ImageFormat::Tiff, Kind::Tiff),
            (ImageFormat::WebP, Kind::Webp),
        ] {
            let bytes = encoded(&picture, format);
            assert_eq!(Kind::of(&bytes), Some(kind));
            let decoded = decode(&bytes).unwrap();
            assert_eq!(decoded.dimensions(), (40, 20), "{kind:?}");
            assert!(decoded.get_pixel(5, 5).0[0].abs_diff(200) < 6, "{kind:?}");
        }
        assert_eq!(Kind::of(b"GIF89a"), None);
        assert_eq!(decode(b"\x89PNG\r\n\x1a\nnot really"), None);
    }

    #[test]
    fn a_picture_cut_off_is_told_from_a_whole_one() {
        let noisy = RgbImage::from_fn(64, 64, |x, y| Rgb([(x * 37 + y * 91) as u8; 3]));
        let whole = encoded(&DynamicImage::ImageRgb8(noisy), ImageFormat::Jpeg);
        assert!(!ends_early(&whole));
        for keep in [3, 100, whole.len() / 2, whole.len() - 2] {
            assert!(ends_early(&whole[..keep]), "{keep}");
        }
        // Some cameras write more after the end.
        let mut longer = whole.clone();
        longer.extend_from_slice(b"more");
        assert!(!ends_early(&longer));
        // The end of a small picture among the segments is not the file's.
        let mut with_small = vec![0xff, 0xd8, 0xff, 0xe1, 0x00, 0x04, 0xff, 0xd9];
        with_small.extend_from_slice(&whole[2..whole.len() / 2]);
        assert!(ends_early(&with_small));
    }

    #[test]
    fn a_dropped_list_names_the_files_of_this_computer() {
        let data = b"# comment\r\nfile:///home/a/My%20page.png\r\nhttps://example.org/x.png\r\n\
                     file://localhost/tmp/b%.jpg\r\nfile://elsewhere/c.png\r\n";
        assert_eq!(
            paths_of_uri_list(data),
            ["/home/a/My page.png", "/tmp/b%.jpg"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_picture_too_large_is_not_decoded() {
        let picture =
            DynamicImage::ImageLuma8(image::GrayImage::from_pixel(MAX_SIDE + 1, 1, Luma([0])));
        assert_eq!(decode(&encoded(&picture, ImageFormat::Png)), None);
    }

    #[test]
    fn the_stated_resolution_is_read() {
        let gray = scan_core::look::Picture::Gray(image::GrayImage::new(30, 30));
        let jpeg = scan_core::export::jpeg(&gray, 200, 80).unwrap();
        assert_eq!(stated_dpi(&jpeg), Some(200));
        let png = scan_core::export::png(&gray, 300).unwrap();
        assert_eq!(stated_dpi(&png), Some(300));
    }

    #[test]
    fn the_resolution_is_guessed_when_the_file_is_silent_or_absurd() {
        assert_eq!(dpi_for(Some(300), 2480, 3508), 300);
        // A4 at 300 and at 150 dpi.
        assert_eq!(dpi_for(None, 2480, 3508), 300);
        assert_eq!(dpi_for(None, 1754, 1240), 150);
        // A camera's 72 on a picture 4000 px long.
        assert_eq!(dpi_for(Some(72), 3000, 4000), 300);
        // A receipt stated at 200 dpi keeps it.
        assert_eq!(dpi_for(Some(200), 640, 1440), 200);
    }

    #[test]
    fn the_pages_of_a_pdf_are_drawn() {
        let page =
            scan_core::look::Picture::Gray(image::GrayImage::from_pixel(300, 600, Luma([255])));
        let pages = [(); 2].map(|_| scan_core::pdf::PdfPage {
            picture: &page,
            dpi: 150,
            words: &[],
        });
        let meta = scan_core::pdf::Meta {
            title: String::new(),
            created: None,
        };
        let pdf = scan_core::pdf::write(&pages, &meta, 80).unwrap();
        // 2 x 4 inches.
        assert_eq!(pdf_pages(&pdf), Some(vec![(144.0, 288.0); 2]));
        let drawn = decode(&pdf_page(&pdf, 2, 100).unwrap()).unwrap();
        assert_eq!(drawn.dimensions(), (200, 400));
        assert_eq!(pdf_page(&pdf, 3, 100), None);
        assert_eq!(pdf_pages(b"%PDF-1.4\nnot really"), None);
    }
}
