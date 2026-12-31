//! What lies beyond an outline. The scanner's inside is empty there but for dust and its own
//! marks, and so is a white lid. Print says that what lies there is paper or a page itself, and
//! the outline only that of a box or a picture on it.

use image::RgbImage;
use rayon::prelude::*;

use crate::find;
use crate::geom::{Quad, point};
use crate::inside::Learned;
use crate::plane;

/// Width of the copy that is looked at. A scan is mostly as wide as the scanner, so small print is
/// some pixels high on it.
const WIDTH: u32 = 800;
/// Pixels beside the outline that count as the sheet's own rim.
const RIM: f32 = 8.0;
/// The copy is looked at in squares of this many pixels.
const CELL: usize = 10;
/// Fewest pixels in a square that are not the inside's.
const FEW: u32 = 3;
/// A group of squares that reaches so far across or down is no dust: a few words of print do.
const WORDS: usize = 4;
/// Marks and streaks of the inside lie in a band that is at most this many squares wide and runs
/// along the whole picture: it shows in `ALONG` of `PARTS` parts of the height.
const BAND: usize = 5;
const PARTS: usize = 8;
const ALONG: usize = 6;
/// A feeder's own marks lie this near to a side of the picture, as a share of its width. There
/// the sheet may cover some of them.
const BESIDE: f32 = 0.1;

/// From this middle brightness on, what lies beyond is paper or a white lid.
const LIGHT: u8 = 170;
/// Print on light paper is this much darker, in one color at least, than the lightest near it.
const INKED: u8 = 36;
/// Fewest pixels of a mark that is no dust, and how far it must reach across or down.
const MARK: usize = 8;
const HIGH: usize = 6;
/// A mark that reaches along so much of the picture is an edge or a streak, not print.
const WHOLE_SIDE: f32 = 0.92;

/// Whether there is print, or anything else that is neither dust nor a mark of the inside, beyond
/// the outline. Always false where what lies there is neither dark nor light.
pub(crate) fn has_print(image: &RgbImage, outline: &Quad) -> bool {
    let factor = (WIDTH as f32 / image.width() as f32).min(1.0);
    let long = image.width().max(image.height()) as f32 * factor;
    let (w, h, factor) = plane::fit(image.width(), image.height(), long.round() as u32);
    let small = plane::shrink_rgb(image, w, h);
    let outline = outline.scaled(factor);
    let (w, h) = (w as usize, h as usize);
    let beyond: Vec<bool> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let p = point((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            find::outside(&outline, p) > RIM
        })
        .collect();
    if beyond.iter().filter(|b| **b).count() < CELL * CELL * WORDS {
        return false;
    }
    let dark = || small.pixels().zip(&beyond).filter(|p| *p.1).map(|p| p.0);
    let Some(inside) = Learned::of(dark) else {
        return is_light(&small, &beyond) && print_on_light(&small, &beyond, w, h);
    };
    let mut other: Vec<bool> = small.pixels().map(|p| inside.differs(p)).collect();
    without_the_sheet(&mut other, &beyond, w, h);

    let (across, down) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let mut counts = vec![0u32; across * down];
    for i in (0..w * h).filter(|&i| other[i]) {
        counts[i / w / CELL * across + i % w / CELL] += 1;
    }
    let mut cells: Vec<bool> = counts.iter().map(|&c| c >= FEW).collect();
    let seen = |x: usize, y: usize| {
        let (x, y) = (x * CELL + CELL / 2, y * CELL + CELL / 2);
        beyond[y.min(h - 1) * w + x.min(w - 1)]
    };
    without_marks(&mut cells, across, down, seen);
    widest_group(&mut cells, across, down) >= WORDS
}

fn is_light(small: &RgbImage, beyond: &[bool]) -> bool {
    let (mut counts, mut all) = ([0usize; 256], 0);
    for (p, _) in small.pixels().zip(beyond).filter(|p| *p.1) {
        counts[usize::from(plane::luma_of(p.0))] += 1;
        all += 1;
    }
    let mut below = 0;
    let middle = counts.iter().position(|&n| {
        below += n;
        2 * below >= all
    });
    middle.is_some_and(|level| level >= usize::from(LIGHT))
}

/// Whether there is a mark beyond the outline, on light paper, that is neither dust, nor the
/// sheet's own edge, nor a strip or streak along a whole side.
fn print_on_light(small: &RgbImage, beyond: &[bool], w: usize, h: usize) -> bool {
    // The lightest of each color in every square and those around it.
    let (across, down) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let mut lightest = vec![[0u8; 3]; across * down];
    for (i, p) in small.pixels().enumerate() {
        let cell = &mut lightest[i / w / CELL * across + i % w / CELL];
        *cell = std::array::from_fn(|c| cell[c].max(p.0[c]));
    }
    let near: Vec<[u8; 3]> = (0..across * down)
        .map(|i| {
            let (x, y) = (i % across, i / across);
            let mut most = [0u8; 3];
            for y in y.saturating_sub(1)..(y + 2).min(down) {
                for x in x.saturating_sub(1)..(x + 2).min(across) {
                    most = std::array::from_fn(|c| most[c].max(lightest[y * across + x][c]));
                }
            }
            most
        })
        .collect();
    let mut ink: Vec<bool> = small
        .pixels()
        .enumerate()
        .map(|(i, p)| {
            let most = near[i / w / CELL * across + i % w / CELL];
            (0..3).any(|c| most[c] - p.0[c] > INKED)
        })
        .collect();
    without_the_sheet(&mut ink, beyond, w, h);
    let mut open = Vec::new();
    for first in 0..w * h {
        if !std::mem::take(&mut ink[first]) {
            continue;
        }
        open.push(first);
        let (mut left, mut right, mut top, mut bottom, mut count) = (w, 0, h, 0, 0);
        while let Some(i) = open.pop() {
            let (x, y) = (i % w, i / w);
            (left, right) = (left.min(x), right.max(x));
            (top, bottom) = (top.min(y), bottom.max(y));
            count += 1;
            take_near(&mut ink, w, h, i, 1, &mut open);
        }
        let (wide, high) = (right - left + 1, bottom - top + 1);
        let along = wide as f32 >= w as f32 * WHOLE_SIDE || high as f32 >= h as f32 * WHOLE_SIDE;
        if count >= MARK && wide.max(high) >= HIGH && !along {
            return true;
        }
    }
    false
}

/// Takes out what lies within the outline and all that hangs together with it: where the sheet
/// turned on its way, its sides reach beyond their straight lines.
fn without_the_sheet(other: &mut [bool], beyond: &[bool], w: usize, h: usize) {
    let mut open: Vec<usize> = (0..w * h).filter(|&i| !beyond[i] && other[i]).collect();
    for &i in &open {
        other[i] = false;
    }
    while let Some(i) = open.pop() {
        take_near(other, w, h, i, 1, &mut open);
    }
}

/// Moves what is set at most `reach` from place `i` in a grid over to `open`.
fn take_near(grid: &mut [bool], w: usize, h: usize, i: usize, reach: usize, open: &mut Vec<usize>) {
    let (x, y) = (i % w, i / w);
    for y in y.saturating_sub(reach)..(y + reach + 1).min(h) {
        for x in x.saturating_sub(reach)..(x + reach + 1).min(w) {
            if std::mem::take(&mut grid[y * w + x]) {
                open.push(y * w + x);
            }
        }
    }
}

/// Takes out the narrow bands that run along the whole height, or near a side along all of it
/// that is `seen` beyond the sheet.
fn without_marks(
    cells: &mut [bool],
    across: usize,
    down: usize,
    seen: impl Fn(usize, usize) -> bool,
) {
    let side = (across as f32 * BESIDE) as usize;
    let along: Vec<bool> = (0..across)
        .map(|x| {
            let parts = |has: &dyn Fn(usize) -> bool| {
                let part = |k: usize| k * down / PARTS..(k + 1) * down / PARTS;
                (0..PARTS).filter(|&k| part(k).any(has)).count()
            };
            let marked = parts(&|y| cells[y * across + x]);
            let shown = if x.min(across - 1 - x) < side {
                parts(&|y| seen(x, y))
            } else {
                PARTS
            };
            marked > 0 && marked * PARTS >= shown * ALONG
        })
        .collect();
    let mut x = 0;
    while x < across {
        let wide = along[x..].iter().take_while(|a| **a).count();
        if (1..=BAND).contains(&wide) {
            // Its edges reach a little into the squares beside it.
            for x in x.saturating_sub(1)..(x + wide + 1).min(across) {
                (0..down).for_each(|y| cells[y * across + x] = false);
            }
        }
        x += wide + 1;
    }
}

/// How many squares the largest group reaches across or down. Squares with one between them still
/// hang together, as words do.
fn widest_group(cells: &mut [bool], across: usize, down: usize) -> usize {
    let mut widest = 0;
    for first in 0..cells.len() {
        if !std::mem::take(&mut cells[first]) {
            continue;
        }
        let mut open = vec![first];
        let (mut left, mut right, mut top, mut bottom) = (across, 0, down, 0);
        while let Some(i) = open.pop() {
            let (x, y) = (i % across, i / across);
            (left, right) = (left.min(x), right.max(x));
            (top, bottom) = (top.min(y), bottom.max(y));
            take_near(cells, across, down, i, 2, &mut open);
        }
        widest = widest.max(right - left + 1).max(bottom - top + 1);
    }
    widest
}
