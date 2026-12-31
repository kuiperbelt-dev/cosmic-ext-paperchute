//! The sheet's edges in a scan whose surroundings have one flat color, as a Brother feeder's
//! do (`docs/BROTHER.md`): blue behind a front, gray behind a back, paper far brighter than
//! either. Along many rows and columns the place where their color ends is noted from outside in,
//! and a straight line is fitted through those places, so print, torn corners, folds and dirt
//! count for little. A side that shows no surroundings is where the picture ends: a Letter sheet is as
//! wide as the scan, and has them below it alone.

use image::{Rgb, RgbImage};

use crate::geom::{Point, Quad, crossing, point};
use crate::strip::Strip;

/// The sheet and the color around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sheet {
    pub corners: Quad,
    pub surround: [u8; 3],
}

/// Levels by which a pixel of the surroundings may differ from their color, in each channel.
const LIKE: u8 = 30;
/// The surroundings are neither black nor white.
const DIM: std::ops::Range<u32> = 50..200;
/// What lies behind a front and behind a back. Below a sheet only these count: a dark bar can be
/// printed there.
const BEHIND: [[u8; 3]; 2] = [[105, 128, 198], [115, 120, 122]];
/// Pixels of the sheet in a row from where it begins; fewer are a speck.
const RUN: usize = 10;
/// Pixels of the surroundings before the sheet for its edge to be seen.
const BEFORE: usize = 4;
/// Rows and columns looked along: every one of this many.
const STEP: u32 = 4;
/// A side is seen when this share of the lines that reach the paper pass surroundings first,
/// and no fewer than `FEWEST` do.
const SEEN: f32 = 0.5;
const FEWEST: usize = 24;
/// Share of the places seen that the fitted line runs through, within `OFF` pixels.
const THROUGH: f32 = 0.5;
const OFF: f32 = 4.0;
/// The steepest side, as a slope.
const STEEPEST: f32 = 0.08;
/// A row of filler is at least this bright from end to end.
const FILLER: u32 = 246;

fn luma(p: &Rgb<u8>) -> u32 {
    (77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32) >> 8
}

fn like(p: &Rgb<u8>, color: [u8; 3]) -> bool {
    p.0.iter().zip(color).all(|(&a, b)| a.abs_diff(b) <= LIKE)
}

fn median(mut values: Vec<u8>) -> u8 {
    let at = values.len() / 2;
    *values.select_nth_unstable(at).1
}

fn color_of(pixels: &[Rgb<u8>]) -> [u8; 3] {
    std::array::from_fn(|c| median(pixels.iter().map(|p| p[c]).collect()))
}

/// The color around the sheet, from the outermost columns of the sides that have no strip.
fn surround(image: &RgbImage, strip: Strip, height: u32) -> Option<[u8; 3]> {
    let w = image.width();
    let columns = |from: u32| {
        let pixels: Vec<Rgb<u8>> = (0..height)
            .step_by(STEP as usize)
            .flat_map(|y| (from..from + 6).map(move |x| *image.get_pixel(x, y)))
            .collect();
        let color = color_of(&pixels);
        let alike = pixels.iter().filter(|p| like(p, color)).count();
        (DIM.contains(&luma(&Rgb(color))) && alike * 5 >= pixels.len() * 2)
            .then_some((alike, color))
    };
    let left = (strip.left == 0).then(|| columns(2)).flatten();
    let right = (strip.right == 0).then(|| columns(w - 8)).flatten();
    left.into_iter()
        .chain(right)
        .max_by_key(|&(alike, _)| alike)
        .map(|(_, color)| color)
}

/// The color below a sheet as wide as the scan, from the last rows scanned.
fn below(image: &RgbImage, columns: std::ops::Range<u32>, height: u32) -> Option<[u8; 3]> {
    let pixels: Vec<Rgb<u8>> = (height - 14..height - 6)
        .flat_map(|y| columns.clone().step_by(STEP as usize).map(move |x| (x, y)))
        .map(|(x, y)| *image.get_pixel(x, y))
        .collect();
    let color = color_of(&pixels);
    let alike = pixels.iter().filter(|p| like(p, color)).count();
    let known = BEHIND.iter().any(|&b| like(&Rgb(color), b));
    (known && alike * 10 >= pixels.len() * 9).then_some(color)
}

/// The rows that were scanned: without the white ones a driver adds below.
fn scanned(image: &RgbImage) -> u32 {
    let filler = |y: u32| {
        (0..image.width())
            .step_by(3)
            .all(|x| luma(image.get_pixel(x, y)) >= FILLER)
    };
    let mut height = image.height();
    while height > 0 && filler(height - 1) {
        height -= 1;
    }
    height
}

/// How many pixels in from the start of a line the sheet begins, and whether surroundings
/// came before it. The sheet is whatever is not their color: paper, or print to its edge.
fn sheet_begins(line: impl Iterator<Item = Rgb<u8>>, around: [u8; 3]) -> Option<(usize, bool)> {
    let (mut run, mut before) = (0, 0);
    for (i, p) in line.enumerate() {
        if like(&p, around) {
            before += 1;
            run = 0;
        } else {
            run += 1;
            if run == RUN {
                return Some((i + 1 - RUN, before >= BEFORE));
            }
        }
    }
    None
}

/// `v = at + slope * t`.
#[derive(Debug, Clone, Copy)]
struct Line {
    at: f32,
    slope: f32,
}

/// The line most of the places lie on.
fn fitted(places: &[(f32, f32)]) -> Option<Line> {
    let half = places.len() / 2;
    let middle = |mut v: Vec<f32>| {
        let at = v.len() / 2;
        *v.select_nth_unstable_by(at, f32::total_cmp).1
    };
    let slopes = (0..half).map(|i| {
        let (a, b) = (places[i], places[i + half]);
        (b.1 - a.1) / (b.0 - a.0)
    });
    let mut line = Line {
        slope: middle(slopes.collect()),
        at: 0.0,
    };
    line.at = middle(places.iter().map(|p| p.1 - line.slope * p.0).collect());
    for _ in 0..2 {
        let near: Vec<_> = places
            .iter()
            .filter(|p| (p.1 - line.at - line.slope * p.0).abs() <= OFF)
            .collect();
        if (near.len() as f32) < places.len() as f32 * THROUGH {
            return None;
        }
        let n = near.len() as f32;
        let (t, v) = near
            .iter()
            .fold((0.0, 0.0), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
        let (over, under) = near.iter().fold((0.0, 0.0), |s, p| {
            (s.0 + (p.0 - t) * (p.1 - v), s.1 + (p.0 - t) * (p.0 - t))
        });
        let slope = if under > 0.0 { over / under } else { 0.0 };
        line = Line {
            at: v - slope * t,
            slope,
        };
    }
    (line.slope.abs() <= STEEPEST).then_some(line)
}

/// What one side shows: its line, or that the picture ends there. `None` when there are
/// surroundings and no straight edge in them.
fn side(
    lines: impl Iterator<Item = (u32, Option<(usize, bool)>)>,
    border: f32,
    inward: f32,
) -> Option<(Line, bool)> {
    let mut reached = 0;
    let mut places = Vec::new();
    for (t, found) in lines {
        let Some((i, seen)) = found else { continue };
        reached += 1;
        if seen {
            places.push((t as f32 + 0.5, border + inward * i as f32));
        }
    }
    if places.len() < FEWEST || (places.len() as f32) < reached as f32 * SEEN {
        let flat = Line {
            at: border,
            slope: 0.0,
        };
        return Some((flat, false));
    }
    fitted(&places).map(|line| (line, true))
}

/// The sheet in a scan with flat surroundings, or `None` when they are not there to go by.
pub fn find(image: &RgbImage, strip: Strip) -> Option<Sheet> {
    let (w, h) = image.dimensions();
    if w < 64 || h < 64 {
        return None;
    }
    let height = scanned(image);
    let (from, to) = (strip.left, w.saturating_sub(strip.right));
    if height < 64 || to < from + 64 {
        return None;
    }
    let around = surround(image, strip, height).or_else(|| below(image, from..to, height))?;
    let rows = || (0..height).step_by(STEP as usize);
    let columns = || (from..to).step_by(STEP as usize);
    let at = |x: u32, y: u32| *image.get_pixel(x, y);
    let none = Line {
        at: 0.0,
        slope: 0.0,
    };
    let left = if strip.left > 0 {
        let line = Line {
            at: from as f32,
            ..none
        };
        (line, false)
    } else {
        side(
            rows().map(|y| (y, sheet_begins((from..to).map(|x| at(x, y)), around))),
            from as f32,
            1.0,
        )?
    };
    let right = if strip.right > 0 {
        let line = Line {
            at: to as f32,
            ..none
        };
        (line, false)
    } else {
        side(
            rows().map(|y| (y, sheet_begins((from..to).rev().map(|x| at(x, y)), around))),
            to as f32,
            -1.0,
        )?
    };
    let top = side(
        columns().map(|x| (x, sheet_begins((0..height).map(|y| at(x, y)), around))),
        0.0,
        1.0,
    )?;
    let bottom = side(
        columns().map(|x| (x, sheet_begins((0..height).rev().map(|y| at(x, y)), around))),
        height as f32,
        -1.0,
    )?;
    let (mut left, mut right) = (left, right);
    if !left.1 && !right.1 {
        if !bottom.1 {
            return None;
        }
        // The sheet fills the width: its sides stand square on the edge below.
        let slope = -bottom.0.slope;
        for side in [&mut left.0, &mut right.0] {
            side.at -= slope * height as f32 / 2.0;
            side.slope = slope;
        }
    }
    let across =
        |l: Line| -> (Point, Point) { (point(0.0, l.at), point(1000.0, l.at + l.slope * 1000.0)) };
    let down =
        |l: Line| -> (Point, Point) { (point(l.at, 0.0), point(l.at + l.slope * 1000.0, 1000.0)) };
    let corner = |a: Line, b: Line| crossing(across(a), down(b));
    let corners = Quad([
        corner(top.0, left.0)?,
        corner(top.0, right.0)?,
        corner(bottom.0, right.0)?,
        corner(bottom.0, left.0)?,
    ]);
    let (wide, high) = corners.flat_size();
    (corners.is_convex() && wide >= w / 4 && high >= 64).then_some(Sheet {
        corners,
        surround: around,
    })
}

#[cfg(test)]
mod tests;
