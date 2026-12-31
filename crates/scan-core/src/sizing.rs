//! A cropped sheet that is nearly a common size is made exactly that size. The picture is not
//! stretched: what is too much comes off both sides evenly, and what is missing is filled with
//! the paper's color. Only for a scanner whose scale is known to be off is it resampled.

use image::{Rgb, RgbImage, imageops};

pub use scan_paper::Size;

/// The size a sheet is made, in pixels of the flattened sheet before any quarter turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Fit {
    pub size: Size,
    pub width: u32,
    pub height: u32,
    /// The scanner's scale is off, so the picture is resampled to this size.
    #[cfg_attr(feature = "serde", serde(default))]
    pub resample: bool,
}

/// How a scanner measures: the least and most a sheet's length in the scan is of its real one,
/// across the scanner and along the way of the sheet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    pub across: (f32, f32),
    pub along: (f32, f32),
}

impl Scale {
    /// Brother's network feeder scanners, as spoken to directly (`docs/BROTHER.md`). A4
    /// sheets measure 0.996 to 1.002 of their width and 0.944 to 0.985 of their length, the
    /// length different from sheet to sheet.
    pub const BROTHER: Scale = Scale {
        across: (0.985, 1.005),
        along: (0.94, 1.0),
    };

    /// Epson's ES-50, a feeder for single sheets. An A4 sheet measures 0.999 of its width, and
    /// 0.968 and 0.972 of its length.
    pub const ES_50: Scale = Scale {
        across: (0.985, 1.005),
        along: (0.955, 1.0),
    };
}

/// The size a sheet of these sides, as measured by a scanner of this scale, can only be. Both
/// sides must agree; with two sizes possible there is none.
pub fn fit_scaled(sheet: (f32, f32), dpi: u32, scale: Scale) -> Option<Fit> {
    let within = |length: f32, side: f32, (low, high): (f32, f32)| {
        length >= side * low && length <= side * high
    };
    let mut found = Size::ALL
        .into_iter()
        .flat_map(|size| {
            let (a, b) = size.millimeters();
            [(size, a, b), (size, b, a)]
        })
        .filter(|&(_, w, h)| within(sheet.0, w, scale.across) && within(sheet.1, h, scale.along));
    let (size, w, h) = found.next()?;
    found.next().is_none().then(|| Fit {
        size,
        width: pixels(w, dpi),
        height: pixels(h, dpi),
        resample: true,
    })
}

const MM_PER_INCH: f32 = 25.4;
/// How far a side may be from a size's, as a share of it, and the most in millimeters. A sheet
/// of 127 x 175 mm is 1.6 % short of a 5x7 photo, and no 5x7.
const SHARE: f32 = 0.012;
const MOST: f32 = 2.5;
/// The most for a side shorter than `SHORT` millimeters.
const MOST_SHORT: f32 = 1.5;
const SHORT: f32 = 160.0;

/// Millimeters as whole pixels.
pub fn pixels(mm: f32, dpi: u32) -> u32 {
    (mm * dpi as f32 / MM_PER_INCH).round() as u32
}

/// How far a length may be from this side of a size.
fn allowance(side: f32) -> f32 {
    let most = if side < SHORT { MOST_SHORT } else { MOST };
    (side * SHARE).min(most)
}

/// Whether a length is close enough to this side of a size.
fn close(length: f32, side: f32) -> bool {
    (length - side).abs() <= allowance(side)
}

/// The size a sheet of these sides in millimeters is close to, the nearest when two are.
pub fn fit(sheet: (f32, f32), dpi: u32) -> Option<Fit> {
    Size::ALL
        .into_iter()
        .flat_map(|size| {
            let (a, b) = size.millimeters();
            [(size, a, b), (size, b, a)]
        })
        .filter(|&(_, w, h)| close(sheet.0, w) && close(sheet.1, h))
        .min_by(|a, b| {
            let off = |s: &(Size, f32, f32)| (sheet.0 - s.1).hypot(sheet.1 - s.2);
            off(a).total_cmp(&off(b))
        })
        .map(|(size, w, h)| Fit {
            size,
            width: pixels(w, dpi),
            height: pixels(h, dpi),
            resample: false,
        })
}

/// The sheets that fill a feeder's width, or nearly.
const WIDE: [Size; 3] = [Size::Letter, Size::A4, Size::Legal];
/// The least share of the picture's width such a sheet has.
const NARROWEST: f32 = 0.94;
/// How much of a sheet's length a feeder may draw in before it reads, in millimeters.
const DRAWN_IN: f32 = 4.0;

/// The size of a sheet that a feeder read to its end and whose sides do not show, white on
/// white: its length can be that of one size only. Also how far from the left the sheet lies:
/// against the side, or in the middle, that leaves out what looks least like its paper. With a
/// `scale`, the length is what that scanner makes of it.
pub fn fit_length(image: &RgbImage, dpi: u32, scale: Option<Scale>) -> Option<(Fit, u32)> {
    let (width, height) = image.dimensions();
    let mm = |v: u32| v as f32 * MM_PER_INCH / dpi.max(1) as f32;
    let (across, along) = (mm(width), mm(height));
    let size = WIDE.into_iter().find(|size| {
        let (w, h) = size.millimeters();
        let short = scale.map_or(DRAWN_IN, |s| h * (1.0 - s.along.0));
        w <= across + 1.0 && w >= across * NARROWEST && (-1.0..=short).contains(&(h - along))
    })?;
    let (w, h) = size.millimeters();
    let fit = Fit {
        size,
        width: pixels(w, dpi),
        height: pixels(h, dpi),
        resample: scale.is_some(),
    };
    let spare = width.saturating_sub(fit.width);
    let paper = paper_value(image.pixels().step_by(7).map(luma).collect());
    let odd: Vec<u64> = (0..width)
        .map(|x| {
            let column = (0..height).step_by(8).map(|y| image.get_pixel(x, y));
            column.map(|p| luma(p).abs_diff(paper) as u64).sum()
        })
        .collect();
    let left_out = |left: u32| {
        let inside = left..left + fit.width.min(width);
        let outside = (0..width).filter(|x| !inside.contains(x));
        outside.map(|x| odd[x as usize]).sum::<u64>()
    };
    let left = [spare / 2, 0, spare]
        .into_iter()
        .max_by_key(|&l| left_out(l))?;
    Some((fit, left))
}

/// The outermost millimeters of a crop, where a sliver of what lay around the sheet may show.
const SLIVER: f32 = 0.35;
/// How deep the paper's color is looked at beside an edge, in millimeters.
const BESIDE: f32 = 2.0;
/// Print is this much darker than the sheet's paper, or darker than `INK` anyway.
const FAINTEST: u8 = 40;
const INK: u8 = 140;
/// The smallest mark that counts, in millimeters each way; less is dust.
const DUST: f32 = 0.3;

/// Pixels cut from the start and from the end of a side of length `have` made `want`.
fn surplus(have: u32, want: u32) -> (u32, u32) {
    let more = have.saturating_sub(want);
    (more / 2, more - more / 2)
}

fn luma(p: &Rgb<u8>) -> u8 {
    ((77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32) >> 8) as u8
}

/// The value three quarters up, which on paper with print is the paper's.
fn paper_value(mut values: Vec<u8>) -> u8 {
    let at = values.len() * 3 / 4;
    *values.select_nth_unstable(at).1
}

/// Whether the parts that making `flat` this size would cut off have anything printed on them.
pub fn cuts_ink(flat: &RgbImage, fit: Fit, dpi: u32) -> bool {
    let (w, h) = flat.dimensions();
    let (left, right) = surplus(w, fit.width);
    let (top, bottom) = surplus(h, fit.height);
    if left + right + top + bottom == 0 {
        return false;
    }
    let skip = pixels(SLIVER, dpi).max(2);
    let paper = paper_value(flat.pixels().step_by(7).map(luma).collect());
    let ink = paper.saturating_sub(FAINTEST).max(INK);
    let least = pixels(DUST, dpi).pow(2).max(4);
    let inner = |x: u32, y: u32| x >= skip && y >= skip && x + skip < w && y + skip < h;
    let cut = |x: u32, y: u32| x < left || x + right >= w || y < top || y + bottom >= h;
    let marks = flat
        .enumerate_pixels()
        .filter(|&(x, y, p)| inner(x, y) && cut(x, y) && luma(p) < ink)
        .take(least as usize + 1)
        .count();
    marks > least as usize
}

/// The paper's color just inside the top, right, bottom or left edge.
fn beside(flat: &RgbImage, side: usize, dpi: u32) -> Rgb<u8> {
    let (w, h) = flat.dimensions();
    let (along, deep) = if side.is_multiple_of(2) {
        (w, h)
    } else {
        (h, w)
    };
    let start = pixels(SLIVER, dpi).min(deep - 1);
    let end = (start + pixels(BESIDE, dpi).max(1)).min(deep);
    let mut channels: [Vec<u8>; 3] = Default::default();
    for v in start..end {
        for u in 0..along {
            let (x, y) = match side {
                0 => (u, v),
                1 => (w - 1 - v, u),
                2 => (u, h - 1 - v),
                _ => (v, u),
            };
            for (value, channel) in flat.get_pixel(x, y).0.into_iter().zip(&mut channels) {
                channel.push(value);
            }
        }
    }
    Rgb(channels.map(paper_value))
}

/// `flat` made this size, cut or filled evenly on both sides.
pub fn resize(flat: &RgbImage, fit: Fit, dpi: u32) -> RgbImage {
    if fit.resample {
        return imageops::resize(
            flat,
            fit.width,
            fit.height,
            imageops::FilterType::CatmullRom,
        );
    }
    let (w, h) = flat.dimensions();
    // Where the sheet's first pixel goes; below 0 it is cut off.
    let start = |have: u32, want: u32| {
        if want >= have {
            ((want - have) / 2) as i64
        } else {
            -(surplus(have, want).0 as i64)
        }
    };
    let (ox, oy) = (start(w, fit.width), start(h, fit.height));
    let fill: [Rgb<u8>; 4] = std::array::from_fn(|side| beside(flat, side, dpi));
    let mut out = RgbImage::from_fn(fit.width, fit.height, |x, y| {
        let (x, y) = (x as i64 - ox, y as i64 - oy);
        if y < 0 {
            fill[0]
        } else if y >= h as i64 {
            fill[2]
        } else if x < 0 {
            fill[3]
        } else {
            fill[1]
        }
    });
    imageops::replace(&mut out, flat, ox, oy);
    out
}

/// The page size in points of a picture whose pixels are exactly a common size at this
/// resolution.
pub fn points(width: u32, height: u32, dpi: u32) -> Option<(f32, f32)> {
    let exact = |mm: f32| (mm as f64 * 72.0 / MM_PER_INCH as f64) as f32;
    Size::ALL.into_iter().find_map(|size| {
        let (a, b) = size.millimeters();
        [(a, b), (b, a)]
            .into_iter()
            .find(|&(a, b)| (width, height) == (pixels(a, dpi), pixels(b, dpi)))
            .map(|(a, b)| (exact(a), exact(b)))
    })
}

#[cfg(test)]
mod tests;
