//! The turn of a page's lines of text.
//!
//! Ink pixels are projected onto an axis at many angles. Where the axis lies
//! across the lines of text, the counts fall into sharp rows and gaps.

use image::{GrayImage, RgbImage};
use rayon::prelude::*;

use crate::plane::{self, Sums};

/// From this confidence on, the angle is used.
pub const SURE: f32 = 0.5;

/// Longer side of the copy that is measured.
const SEARCH: u32 = 1400;
/// Widest turn that is looked for, in degrees. Rows and columns together then
/// cover every way a page can lie, up to a quarter turn.
const WIDEST: f32 = 45.0;
/// Step between the angles tried first, in degrees.
const COARSE: f32 = 0.5;
/// A feeder turns a sheet by a few degrees and a hand by a little more. A wider
/// turn than this needs more evidence.
const LIKELY: f32 = 15.0;
/// How many times sharper than anything within `LIKELY` a wider turn must be.
const CLEARLY: f32 = 3.0;
/// The other direction bears an angle out when it is this much sharper there
/// than usual. Chance gives up to about 1.25, the upright strokes of print 1.45
/// and more.
const BORNE_OUT: f32 = 1.35;
/// Width of a single stroke in pixels of the measured copy, 2.5 mm on A4.
const STROKE: f32 = 12.0;
/// Fewer ink pixels than this say nothing.
pub(crate) const FEWEST: usize = 400;
const MOST: usize = 30_000;

#[derive(Debug, Clone, Copy)]
pub struct Skew {
    /// Degrees, positive clockwise.
    pub angle: f32,
    /// 0 to 1.
    pub confidence: f32,
}

/// Small dark marks of a picture and the size of the copy they are measured on, as a share of
/// the picture's: pixels well below their surroundings, outside dark areas.
pub(crate) fn ink_points(gray: &GrayImage) -> (Vec<(f32, f32)>, f32) {
    let (w, h, factor) = plane::fit(gray.width(), gray.height(), SEARCH);
    let gray = plane::shrink_gray(gray, w, h);
    let sums = Sums::new(&gray);
    let r = (w.max(h) / 100).max(4) as usize;
    let dark: Vec<u8> = (0..h as usize)
        .flat_map(|y| (0..w as usize).map(move |x| (x, y)))
        .map(|(x, y)| {
            let v = gray.as_raw()[y * w as usize + x] as f32;
            if v < sums.mean(x, y, r) * 0.82 {
                255
            } else {
                0
            }
        })
        .collect();
    let dark = GrayImage::from_raw(w, h, dark).expect("one byte a pixel");
    let density = Sums::new(&dark);
    // A margin keeps the sheet's own outline and shadow out.
    let margin = (w.max(h) / 60) as usize;
    let mut points = Vec::new();
    for y in margin..(h as usize).saturating_sub(margin) {
        for x in margin..(w as usize).saturating_sub(margin) {
            // Photos and filled areas are dense with marks and have no rows.
            if dark.as_raw()[y * w as usize + x] == 255 && density.mean(x, y, r * 2) < 0.45 * 255.0
            {
                points.push((x as f32, y as f32));
            }
        }
    }
    let stride = points.len() / MOST + 1;
    // Which pixel is kept of every few, and where a point lies within its pixel,
    // is left to chance: any regular choice falls into slanted rows of its own
    // on a page with a repeating pattern.
    let mut chance = Chance(1);
    let points = points
        .chunks_exact(stride)
        .map(|few| {
            let (x, y) = few[(chance.unit() * stride as f32) as usize];
            (x + chance.unit() - 0.5, y + chance.unit() - 0.5)
        })
        .collect();
    (points, factor)
}

/// Repeatable random numbers.
struct Chance(u64);

impl Chance {
    /// Uniform in 0..1.
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Where a point falls when the rows run at an angle, given its sine and cosine.
/// `sideways` looks for columns instead.
fn across((x, y): (f32, f32), (sin, cos): (f32, f32), sideways: bool) -> f32 {
    let at = if sideways {
        x * cos + y * sin
    } else {
        y * cos - x * sin
    };
    (at + SEARCH as f32).max(0.0)
}

/// How many points fall at each place across rows that run at `angle`.
fn profile(points: &[(f32, f32)], angle: f32, sideways: bool) -> Vec<f32> {
    let turn = angle.to_radians().sin_cos();
    let mut bins = vec![0f32; 3 * SEARCH as usize];
    for &point in points {
        let at = across(point, turn, sideways);
        let i = at as usize;
        let part = at - i as f32;
        if i + 1 < bins.len() {
            bins[i] += 1.0 - part;
            bins[i + 1] += part;
        }
    }
    bins
}

/// How sharply the points fall into rows when the rows run at `angle`.
fn sharpness(points: &[(f32, f32)], angle: f32, sideways: bool) -> f32 {
    // Differences between neighbors reward narrow rows with clear gaps.
    profile(points, angle, sideways)
        .windows(2)
        .map(|w| (w[1] - w[0]) * (w[1] - w[0]))
        .sum()
}

/// The sharpness at every angle, as a multiple of the middle one.
struct Direction {
    sideways: bool,
    usual: f32,
    at: Vec<(f32, f32)>,
}

impl Direction {
    fn measure(points: &[(f32, f32)], sideways: bool) -> Direction {
        let mut at: Vec<(f32, f32)> = (0..=(2.0 * WIDEST / COARSE) as usize)
            .into_par_iter()
            .map(|i| {
                let angle = -WIDEST + i as f32 * COARSE;
                (angle, sharpness(points, angle, sideways))
            })
            .collect();
        let mut all: Vec<f32> = at.iter().map(|a| a.1).collect();
        all.sort_by(f32::total_cmp);
        let usual = all[all.len() / 2].max(1.0);
        at.iter_mut().for_each(|a| a.1 /= usual);
        Direction {
            sideways,
            usual,
            at,
        }
    }

    /// The sharpest of the angles that `wanted` allows.
    fn best(&self, wanted: impl Fn(f32) -> bool) -> (f32, f32) {
        self.at
            .iter()
            .copied()
            .filter(|a| wanted(a.0))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .expect("angles")
    }

    /// The angle around `coarse` to a twentieth of a degree.
    fn refine(&self, points: &[(f32, f32)], coarse: f32) -> (f32, f32) {
        (0..=24)
            .into_par_iter()
            .map(|i| {
                let angle = coarse - 0.6 + i as f32 * 0.05;
                (angle, sharpness(points, angle, self.sideways) / self.usual)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .expect("angles")
    }
}

/// The place of the one stroke that most of the sharpness comes from, if any.
fn lone_stroke(points: &[(f32, f32)], angle: f32, sideways: bool) -> Option<f32> {
    let squares: Vec<f32> = profile(points, angle, sideways)
        .iter()
        .map(|b| b * b)
        .collect();
    let all: f32 = squares.iter().sum();
    let (start, most) = squares
        .windows(STROKE as usize)
        .map(|w| w.iter().sum::<f32>())
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    (most > all / 2.0).then_some(start as f32 + STROKE / 2.0)
}

/// An angle that stands out in one direction.
struct Peak {
    sideways: bool,
    angle: f32,
    /// Times the usual sharpness.
    height: f32,
    /// The direction square to it has something at the same angle.
    borne_out: bool,
}

/// The highest peak of both directions among the angles that `wanted` allows.
fn peak(
    points: &[(f32, f32)],
    rows: &Direction,
    columns: &Direction,
    wanted: impl Fn(f32) -> bool,
) -> Peak {
    let (r, c) = (rows.best(&wanted), columns.best(&wanted));
    let (main, other, coarse) = if c.1 > r.1 {
        (columns, rows, c.0)
    } else {
        (rows, columns, r.0)
    };
    let (angle, height) = main.refine(points, coarse);
    Peak {
        sideways: main.sideways,
        angle,
        height,
        borne_out: other.best(|a| (a - angle).abs() <= 1.5).1 >= BORNE_OUT,
    }
}

/// The turn of the content, or `None` when there is too little of it to tell.
pub fn content_angle(image: &RgbImage) -> Option<Skew> {
    let (mut points, _) = ink_points(&plane::luma(image));
    while points.len() >= FEWEST {
        let rows = Direction::measure(&points, false);
        let columns = Direction::measure(&points, true);
        let mut found = peak(&points, &rows, &columns, |_| true);

        // One stroke can be drawn at any slope. Unless something square to it
        // agrees, the rest of the page is asked.
        if !found.borne_out
            && let Some(place) = lone_stroke(&points, found.angle, found.sideways)
        {
            let turn = found.angle.to_radians().sin_cos();
            points.retain(|&p| (across(p, turn, found.sideways) - place).abs() > STROKE);
            continue;
        }
        let likely = |a: f32| a.abs() <= LIKELY;
        let mut sure = true;
        if !likely(found.angle) {
            let near = peak(&points, &rows, &columns, likely);
            if found.borne_out {
                // A grid of dots has rows at several angles.
                sure = found.height >= CLEARLY * near.height;
            } else {
                // Strokes that all lean one way, such as hatching, on a page
                // that may have rows of its own.
                sure = near.borne_out;
                found = near;
            }
        }
        // A peak as high as the middle value says nothing; twice as high is sure.
        let confidence = ((found.height - 1.15) / 0.7).clamp(0.0, 1.0);
        return Some(Skew {
            angle: found.angle,
            confidence: if !sure || found.angle.abs() >= WIDEST - 0.25 {
                0.0
            } else {
                confidence
            },
        });
    }
    None
}
