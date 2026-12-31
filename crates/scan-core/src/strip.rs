//! A dead strip: columns at one side of a scan that the scanner leaves black in every row, over
//! the paper. It ends in one razor-sharp edge, at the same column from top to bottom, with paper
//! or the scanner's inside beside it. A dark lid beside a sheet, a dark photo or a black page do
//! not look so.

use image::{Rgb, RgbImage};

/// Columns taken from the left and the right of a scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Strip {
    pub left: u32,
    pub right: u32,
}

/// Columns narrower than this are no strip, and the widest is this share of the picture.
const NARROWEST: u32 = 16;
const WIDEST: u32 = 5;
/// Most columns of the strip are this black.
const BLACK: u32 = 12;
/// The others may show the paper's edge or some light faintly.
const FAINT: u32 = 64;
/// Paper and the scanner's inside are brighter than this.
const LIT: u32 = 90;
/// Columns past the edge that are lit in most places, whatever is printed there.
const BEYOND: u32 = 40;

fn luma(p: &Rgb<u8>) -> u32 {
    (77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32) >> 8
}

/// The share of a column's pixels for which `test` holds.
fn share(image: &RgbImage, x: u32, test: impl Fn(u32) -> bool) -> f32 {
    let n = (0..image.height())
        .filter(|&y| test(luma(image.get_pixel(x, y))))
        .count();
    n as f32 / image.height() as f32
}

/// The width of the strip along one side; `at` gives the column `v` places in from it.
fn width(image: &RgbImage, at: impl Fn(u32) -> u32) -> u32 {
    let most = image.width() / WIDEST;
    let black = |v: &u32| share(image, at(*v), |l| l < BLACK) >= 0.98;
    let dark = |v| share(image, at(v), |l| l < FAINT) >= 0.99;
    if most < NARROWEST || !(0..8).all(dark) {
        return 0;
    }
    let Some(end) = (8..most).find(|&v| !dark(v)) else {
        return 0;
    };
    if (0..end).filter(black).count() * 4 < end as usize * 3 {
        return 0;
    }
    // In many rows the black ends in light within a column or two.
    let jumps = (0..image.height())
        .filter(|&y| {
            let at = |v| luma(image.get_pixel(at(v), y));
            at(end - 1) < FAINT && (end..end + 3).any(|v| at(v) >= LIT)
        })
        .count();
    // And behind the edge lies paper or the scanner's inside, printed lines or not.
    let beyond: f32 = (end + 2..end + 2 + BEYOND)
        .map(|v| share(image, at(v), |l| l >= LIT))
        .sum();
    if end < NARROWEST || jumps * 4 < image.height() as usize * 3 || beyond < BEYOND as f32 * 0.75 {
        return 0;
    }
    // The column of the edge itself is half of each.
    end + 1
}

impl Strip {
    pub fn find(image: &RgbImage) -> Strip {
        let w = image.width();
        Strip {
            left: width(image, |v| v),
            right: width(image, |v| w - 1 - v),
        }
    }

    pub fn is_none(&self) -> bool {
        *self == Strip::default()
    }

    /// The scan with the strip painted in the color of the paper beside it.
    pub fn filled(&self, image: &RgbImage) -> RgbImage {
        let (w, h) = image.dimensions();
        let mut out = image.clone();
        for (from, to) in [(0, self.left), (w.saturating_sub(self.right), w)] {
            if from >= to {
                continue;
            }
            let beside = if from == 0 {
                to + 2..(to + 60).min(w)
            } else {
                from.saturating_sub(60)..from.saturating_sub(2)
            };
            let mut channels: [Vec<u8>; 3] = Default::default();
            for y in (0..h).step_by(4) {
                for x in beside.clone() {
                    for (value, channel) in image.get_pixel(x, y).0.into_iter().zip(&mut channels) {
                        channel.push(value);
                    }
                }
            }
            if channels[0].is_empty() {
                continue;
            }
            // Three quarters up is the paper's value, under print too.
            let color = Rgb(channels.map(|mut c| {
                let at = c.len() * 3 / 4;
                *c.select_nth_unstable(at).1
            }));
            for y in 0..h {
                for x in from..to {
                    out.put_pixel(x, y, color);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white sheet with its first 100 columns black.
    fn stripped() -> RgbImage {
        RgbImage::from_fn(600, 400, |x, _| Rgb([if x < 100 { 0 } else { 245 }; 3]))
    }

    #[test]
    fn a_printed_line_right_beside_the_strip_does_not_hide_it() {
        let mut image = stripped();
        for y in 0..400 {
            // Broken here and there, as a printed line is.
            if y % 8 != 0 {
                for x in 102..106 {
                    image.put_pixel(x, y, Rgb([20; 3]));
                }
            }
        }
        // The line leaves most rows lit at the edge's first column.
        assert_eq!(Strip::find(&image).left, 101);
        // A table beside it, which darkens a fifth of every column further on.
        for y in (0..400).filter(|y| y % 5 == 0) {
            for x in 110..180 {
                image.put_pixel(x, y, Rgb([20; 3]));
            }
        }
        assert_eq!(Strip::find(&image).left, 101);
    }
}
