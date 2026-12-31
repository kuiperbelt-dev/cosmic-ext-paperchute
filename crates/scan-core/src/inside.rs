//! A sheet told from the scanner's dark inside by what the inside looks like: its color, and how
//! much that varies, are learned beside the sheet, and the sheet is whatever clearly differs.
//! Colorful sheets, and dark ones in a color of their own, show their edges this way though no
//! single step in brightness runs along them.

use image::{GrayImage, Rgb, RgbImage};
use rayon::prelude::*;

use crate::find::{self, Side};
use crate::geom::{Point, Quad, crossing, point};
use crate::plane::{self, Sums};
use crate::turned::Sides;

/// Pixels around each one that say whether it lies on the sheet, so that dust, marks of the
/// inside and small print count for nothing.
const AROUND: usize = 15;
/// A strip at the side of the picture that is taken for the inside is this wide, as a share.
const STRIP: f32 = 0.02;
/// Its pixels differ from its own color by no more than this in the middle.
const EVEN: f32 = 6.0;
/// Levels by which the sheet differs from the inside in one color at least, and how much more for
/// every level that the inside varies.
const APART: f32 = 12.0;
const VARIES: f32 = 4.0;
/// How near to its side the edge must be, in pixels of the copy.
const NEAR: f32 = 5.0;
/// Share of a side's length along which the edge must be there.
const ALIKE: f32 = 0.85;
/// Farthest that opposite sides may be from parallel, and neighbors from square, as slopes.
const PARALLEL: f32 = 0.027;
const SQUARE: f32 = 0.05;
/// Narrowest sheet, as a share of the picture.
const NARROWEST: f32 = 0.05;
/// Deepest that the sheet begins below the picture's top, as a share of the picture's width. A
/// feeder begins to scan where the sheet does. Farther down, a colored panel on a black page looks
/// the same as a sheet.
const DEEPEST: f32 = 0.1;

/// Where the sheet begins, seen from every side of a small copy of a picture.
pub(crate) struct Edges {
    /// For the lines across each side that meet the sheet: the place along the side, and how far
    /// in the sheet begins. In the order top, right, bottom, left.
    steps: [Vec<(f32, f32)>; 4],
    pub(crate) size: (u32, u32),
    /// The size of the copy as a share of the picture's.
    pub(crate) factor: f32,
    learned: Learned,
}

/// What the inside looks like: its color, and how far a pixel is from that at least that is not
/// the inside.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Learned {
    color: [f32; 3],
    least: f32,
}

/// An outline in pixels of the copy, and which of its sides are seen. A side that is not seen
/// lies on the picture's edge.
pub(crate) struct Outline {
    pub(crate) corners: Quad,
    pub(crate) seen: [bool; 4],
    /// Share of the least certain side along which its edge is there.
    pub(crate) support: f32,
}

/// The edges of what stands out from the dark inside. `None` when no side of the picture shows it.
pub(crate) fn edges(image: &RgbImage) -> Option<Edges> {
    let (w, h, factor) = plane::fit(image.width(), image.height(), find::SEARCH);
    if w.min(h) < 4 * AROUND as u32 {
        return None;
    }
    let small = plane::shrink_rgb(image, w, h);
    let learned = learned(&small)?;
    let sheet = on_the_sheet(&small, learned);
    let on = |x: usize, y: usize| sheet.mean(x, y, AROUND) > 127.0;
    let size = (w, h);
    let (w, h) = (w as usize, h as usize);
    let steps = |side: usize| -> Vec<(f32, f32)> {
        let (along, deep) = if side.is_multiple_of(2) {
            (w, h)
        } else {
            (h, w)
        };
        (0..along)
            .filter_map(|u| {
                let v = (0..deep).find(|&v| match side {
                    0 => on(u, v),
                    1 => on(w - 1 - v, u),
                    2 => on(u, h - 1 - v),
                    _ => on(v, u),
                })?;
                Some((u as f32 + 0.5, v as f32))
            })
            .collect()
    };
    Some(Edges {
        steps: std::array::from_fn(steps),
        size,
        factor,
        learned,
    })
}

impl Edges {
    /// The picture with the inside dark and all that clearly differs from it bright, whatever its
    /// colors: across the edge of the sheet the step is alike everywhere.
    pub(crate) fn lit(&self, image: &RgbImage) -> GrayImage {
        let most = 2.0 * self.learned.least;
        let of = |p: &Rgb<u8>| (apart(p, self.learned.color) / most * 255.0).min(255.0) as u8;
        let levels = image.as_raw().par_chunks_exact(3);
        let levels = levels.map(|p| of(&Rgb([p[0], p[1], p[2]]))).collect();
        GrayImage::from_raw(image.width(), image.height(), levels).expect("one byte a pixel")
    }

    /// The left and right side of a sheet that turned on its way.
    pub(crate) fn bent(&self, rows: std::ops::Range<f32>) -> Option<Sides> {
        let wide = self.size.0 as f32;
        let within = |side: usize| {
            let steps = self.steps[side].iter().filter(|s| rows.contains(&s.0));
            steps.map(move |&(y, v)| point(if side == 1 { wide - v } else { v }, y))
        };
        let (left, right): (Vec<Point>, Vec<Point>) = (within(3).collect(), within(1).collect());
        let lines = rows.end.min(self.size.1 as f32) - rows.start.max(0.0);
        Sides::bent(&left, &right, lines.max(1.0) as usize, self.size)
    }

    /// The same edges with the rows moved so that these sides are straight.
    pub(crate) fn straightened(mut self, sides: &Sides) -> Edges {
        let wide = self.size.0 as f32;
        for (y, v) in &mut self.steps[3] {
            *v = sides.straight_at(point(*v, *y));
        }
        for (y, v) in &mut self.steps[1] {
            *v = wide - sides.straight_at(point(wide - *v, *y));
        }
        self
    }

    /// The sheet, when two of its sides or more stand out along their whole length.
    pub(crate) fn outline(&self) -> Option<Outline> {
        let steps = &self.steps;
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let sides: [Option<Side>; 4] = std::array::from_fn(|i| {
            // Where the sheet runs out of the picture, its edge is not there.
            let within: Vec<(f32, f32)> = steps[i].iter().copied().filter(|s| s.1 > 2.0).collect();
            let along = if i.is_multiple_of(2) { w } else { h };
            find::fit_line(&within, along as f32, NEAR)
        });
        let quad = corners(&sides, w as f32, h as f32)?;

        // How much of each side, between its corners, has the edge on it.
        let support = |i: usize| -> Option<f32> {
            let side = sides[i]?;
            let (a, b) = (quad.0[i], quad.0[(i + 1) % 4]);
            let (from, to) = if i.is_multiple_of(2) {
                (a.x.min(b.x), a.x.max(b.x))
            } else {
                (a.y.min(b.y), a.y.max(b.y))
            };
            // The corners themselves are rounded off.
            let (from, to) = (from + AROUND as f32, to - AROUND as f32);
            let lies = |u: f32| side.slope * u + side.start;
            let along = if i.is_multiple_of(2) { w } else { h };
            let part = (0..along).map(|u| u as f32 + 0.5);
            let part = part
                .filter(|&u| (from..to).contains(&u) && lies(u) > 2.0)
                .count();
            let there = steps[i]
                .iter()
                .filter(|s| (from..to).contains(&s.0) && lies(s.0) > 2.0)
                .filter(|s| (s.1 - lies(s.0)).abs() < NEAR)
                .count();
            (part >= 2 * AROUND).then(|| there as f32 / part as f32)
        };
        let mut seen = sides;
        let mut least = 1.0f32;
        for (i, side) in seen.iter_mut().enumerate() {
            match support(i) {
                Some(share) if share >= ALIKE => least = least.min(share),
                // An edge that is there and not straight, or not all along, is no side of a sheet.
                Some(_) => return None,
                None => *side = None,
            }
        }
        let runs = |i: usize| seen[i].map(|s| if i == 0 || i == 3 { s.slope } else { -s.slope });
        let off = |a: Option<f32>, b: Option<f32>| match (a, b) {
            (Some(a), Some(b)) => (a - b).abs(),
            _ => 0.0,
        };
        // A slope to the right going down is one to the left going across.
        let turned = |i: usize| runs(i).map(|s| -s);
        if seen.iter().flatten().count() < 2
            || off(runs(0), runs(2)) > PARALLEL
            || off(runs(1), runs(3)) > PARALLEL
            || [(0, 1), (0, 3), (2, 1), (2, 3)]
                .into_iter()
                .any(|(level, upright)| off(runs(level), turned(upright)) > SQUARE)
        {
            return None;
        }
        let quad = corners(&seen, w as f32, h as f32)?;
        let [a, b, c, d] = quad.0;
        let wide = a.distance(b).min(d.distance(c)) / w as f32;
        let high = a.distance(d).min(b.distance(c)) / h as f32;
        if a.y.min(b.y) > DEEPEST * w as f32 {
            return None;
        }
        (quad.is_convex() && wide > NARROWEST && high > NARROWEST).then(|| Outline {
            corners: quad,
            seen: seen.map(|s| s.is_some()),
            support: least,
        })
    }
}

impl Learned {
    /// From pixels that show the inside, or most of which do. `None` when they are not dark, or
    /// too uneven for it.
    pub(crate) fn of<'a, P: Iterator<Item = &'a Rgb<u8>>>(
        pixels: impl Fn() -> P,
    ) -> Option<Learned> {
        let color = [0, 1, 2].map(|c| middle(pixels().map(|p| p.0[c] as f32)));
        let varies = middle(pixels().map(|p| apart(p, color)));
        let learned = Learned {
            color,
            least: APART + VARIES * varies,
        };
        (learned.level() < find::DARK && varies <= EVEN).then_some(learned)
    }

    fn level(&self) -> f32 {
        plane::luma_of(self.color.map(|c| c as u8)) as f32
    }

    /// Whether the pixel is clearly not the inside.
    pub(crate) fn differs(&self, pixel: &Rgb<u8>) -> bool {
        apart(pixel, self.color) > self.least
    }
}

/// What the inside looks like, from the darkest even strip at the left or right of the picture.
fn learned(small: &RgbImage) -> Option<Learned> {
    let (w, h) = small.dimensions();
    let wide = ((w as f32 * STRIP) as u32).max(4);
    [2, w - 2 - wide]
        .into_iter()
        .filter_map(|x0| {
            Learned::of(|| {
                (0..h).flat_map(move |y| (x0..x0 + wide).map(move |x| small.get_pixel(x, y)))
            })
        })
        .min_by(|a, b| a.level().total_cmp(&b.level()))
}

/// 255 for every pixel that is clearly not the inside.
fn on_the_sheet(small: &RgbImage, inside: Learned) -> Sums {
    let (w, h) = small.dimensions();
    Sums::new(&GrayImage::from_fn(w, h, |x, y| {
        let sheet = inside.differs(small.get_pixel(x, y));
        image::Luma([if sheet { 255 } else { 0 }])
    }))
}

/// The most that a pixel differs from a color in red, green or blue.
pub(crate) fn apart(&Rgb(pixel): &Rgb<u8>, color: [f32; 3]) -> f32 {
    let each = pixel.iter().zip(color).map(|(&p, c)| (p as f32 - c).abs());
    each.fold(0.0, f32::max)
}

fn middle(values: impl Iterator<Item = f32>) -> f32 {
    let mut values: Vec<f32> = values.collect();
    let at = values.len() / 2;
    *values.select_nth_unstable_by(at, f32::total_cmp).1
}

/// Where the sides cross, taking the picture's edge for a missing one.
fn corners(sides: &[Option<Side>; 4], w: f32, h: f32) -> Option<Quad> {
    let line = |i: usize| -> (Point, Point) {
        let (slope, start) = sides[i].map_or((0.0, 0.0), |s| (s.slope, s.start));
        let at = |u: f32| start + slope * u;
        match i {
            0 => (point(0.0, at(0.0)), point(w, at(w))),
            1 => (point(w - at(0.0), 0.0), point(w - at(h), h)),
            2 => (point(0.0, h - at(0.0)), point(w, h - at(w))),
            _ => (point(at(0.0), 0.0), point(at(h), h)),
        }
    };
    Some(Quad([
        crossing(line(0), line(3))?,
        crossing(line(0), line(1))?,
        crossing(line(2), line(1))?,
        crossing(line(2), line(3))?,
    ]))
}
