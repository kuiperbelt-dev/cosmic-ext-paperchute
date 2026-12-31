//! A page arriving, written to disk as it comes and made a picture file when it is whole:
//! JPEG for color and gray, PNG for black and white, each saying its resolution.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::proto::Format;

const JPEG_QUALITY: u8 = 92;

/// The part of a page that is kept: left, top, width and height in pixels.
pub type Part = [usize; 4];

/// Says which part to keep of gray or color pixels, from their width, height and bytes a pixel.
pub type Choose = fn(&[u8], usize, usize, usize) -> Part;

/// Keeps all of a page.
pub fn whole(_: &[u8], width: usize, height: usize, _: usize) -> Part {
    [0, 0, width, height]
}

pub struct Incoming {
    raw: PathBuf,
    file: BufWriter<File>,
    pub format: Format,
    pub width: u32,
    pub dpi: u32,
}

fn new_file(path: &Path) -> io::Result<File> {
    let _ = fs::remove_file(path);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// The ending of the picture file a page of this format becomes.
pub fn extension(format: Format) -> &'static str {
    match format {
        Format::Bits => "png",
        Format::Gray | Format::Rgb => "jpg",
    }
}

impl Incoming {
    /// `raw` is where the rows are kept until the page is whole.
    pub fn create(raw: PathBuf, format: Format, width: u32, dpi: u32) -> io::Result<Incoming> {
        let file = BufWriter::new(new_file(&raw)?);
        Ok(Incoming {
            raw,
            file,
            format,
            width,
            dpi,
        })
    }

    pub fn add(&mut self, strip: &[u8]) -> io::Result<()> {
        self.file.write_all(strip)
    }

    /// Writes the picture to `to`; `lines` is how many rows came. `keep` is asked about gray and
    /// color pages while they are as the driver gave them.
    pub fn finish(mut self, lines: u32, to: &Path, keep: Choose) -> io::Result<()> {
        self.file.flush()?;
        let done = self.encode(lines, to, keep);
        if done.is_err() {
            let _ = fs::remove_file(to);
        }
        done
    }

    fn encode(&self, lines: u32, to: &Path, keep: Choose) -> io::Result<()> {
        let row = self.format.bytes_per_row(self.width);
        let mut raw = File::open(&self.raw)?;
        let mut out = BufWriter::new(new_file(to)?);
        match self.format {
            Format::Bits => {
                let mut encoder = png::Encoder::new(&mut out, self.width, lines);
                encoder.set_color(png::ColorType::Grayscale);
                encoder.set_depth(png::BitDepth::One);
                let per_meter = (self.dpi as f32 / 0.0254).round() as u32;
                encoder.set_pixel_dims(Some(png::PixelDimensions {
                    xppu: per_meter,
                    yppu: per_meter,
                    unit: png::Unit::Meter,
                }));
                let mut writer = encoder.write_header()?;
                let mut stream = writer.stream_writer()?;
                let mut bytes = vec![0; row];
                for _ in 0..lines {
                    raw.read_exact(&mut bytes)?;
                    // A set bit is black in the scan and white in the file.
                    bytes.iter_mut().for_each(|b| *b = !*b);
                    stream.write_all(&bytes)?;
                }
                stream.finish()?;
            }
            Format::Gray | Format::Rgb => {
                let mut pixels = vec![0; row * lines as usize];
                raw.read_exact(&mut pixels)?;
                let bytes = self.format.bytes_per_row(1);
                let part = keep(&pixels, self.width as usize, lines as usize, bytes);
                let (width, height) = cut(&mut pixels, row, bytes, part);
                let (Ok(width), Ok(height)) = (u16::try_from(width), u16::try_from(height)) else {
                    return Err(io::Error::other("too large for a JPEG"));
                };
                let mut encoder = jpeg_encoder::Encoder::new(&mut out, JPEG_QUALITY);
                let dots = u16::try_from(self.dpi).unwrap_or(u16::MAX);
                encoder.set_density(jpeg_encoder::PixelDensity {
                    density: (dots, dots),
                    unit: jpeg_encoder::PixelDensityUnit::Inches,
                });
                let color = if self.format == Format::Gray {
                    jpeg_encoder::ColorType::Luma
                } else {
                    jpeg_encoder::ColorType::Rgb
                };
                encoder
                    .encode(&pixels, width, height, color)
                    // The kind of a failed write is kept: a full disk is told from the rest.
                    .map_err(|e| match e {
                        jpeg_encoder::EncodingError::IoError(e) => e,
                        e => io::Error::other(e),
                    })?;
            }
        }
        out.into_inner().map_err(|e| e.into_error())?.sync_all()
    }
}

/// Moves a part of the pixels to the front and drops the rest. The width and height left.
fn cut(pixels: &mut Vec<u8>, row: usize, bytes: usize, part: Part) -> (usize, usize) {
    let [left, top, width, height] = part;
    for y in 0..height {
        let from = (top + y) * row + left * bytes;
        pixels.copy_within(from..from + width * bytes, y * width * bytes);
    }
    pixels.truncate(width * height * bytes);
    (width, height)
}

impl Drop for Incoming {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(
        format: Format,
        width: u32,
        rows: &[u8],
        lines: u32,
        keep: Choose,
    ) -> image::DynamicImage {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("raw");
        let out = dir.path().join("page");
        let mut page = Incoming::create(raw.clone(), format, width, 300).unwrap();
        page.add(rows).unwrap();
        page.finish(lines, &out, keep).unwrap();
        assert!(!raw.exists(), "the rows are removed");
        image::load_from_memory(&fs::read(out).unwrap()).unwrap()
    }

    #[test]
    fn one_bit_pages_keep_their_bit_order_and_padding() {
        // Ten pixels wide: two bytes a row, six bits of padding.
        // Row 0: pixels 0 and 9 black. Row 1: pixel 1 black.
        let rows = [0b1000_0000, 0b0111_1111, 0b0100_0000, 0b0000_0000];
        let picture = made(Format::Bits, 10, &rows, 2, whole).into_luma8();
        assert_eq!(picture.dimensions(), (10, 2));
        for y in 0..2 {
            for x in 0..10 {
                let black = matches!((x, y), (0, 0) | (9, 0) | (1, 1));
                assert_eq!(
                    picture.get_pixel(x, y).0[0],
                    if black { 0 } else { 255 },
                    "{x},{y}"
                );
            }
        }
    }

    #[test]
    fn only_the_part_asked_for_is_written() {
        // Dark, but for a bright part of 16 x 24 pixels at (8, 16).
        let rows: Vec<u8> = (0..64 * 48)
            .map(|i| (i % 48, i / 48))
            .flat_map(|(x, y)| {
                let inside = (8..24).contains(&x) && (16..40).contains(&y);
                [if inside { 200 } else { 20 }; 3]
            })
            .collect();
        let keep: Choose = |data, width, height, bytes| {
            assert_eq!((data.len(), width, height, bytes), (64 * 48 * 3, 48, 64, 3));
            [8, 16, 16, 24]
        };
        let picture = made(Format::Rgb, 48, &rows, 64, keep).into_luma8();
        assert_eq!(picture.dimensions(), (16, 24));
        assert!(picture.pixels().all(|p| p.0[0].abs_diff(200) < 4));
    }
}
