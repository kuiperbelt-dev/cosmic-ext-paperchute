//! Finds the sheet on the scanner glass.
//!
//! Each of the four sides is looked for from outside in: along many lines the
//! first step in brightness is noted, a straight line is fitted through those
//! steps, and the corners are where the lines cross. A side that shows no step
//! because the sheet touches the glass edge takes that edge.

use image::{GrayImage, RgbImage};

use crate::beyond;
use crate::geom::{Point, Quad, crossing, point};
use crate::inside;
use crate::plane;
use crate::turned::Sides;

/// From this confidence on, the outline is used without asking.
pub const SURE: f32 = 0.5;
/// Confidence left for an outline with print beyond it.
const DOUBTED: f32 = 0.4;

/// Longer side of the copy that is searched. A picture more than twice as long as wide is
/// searched on a longer copy, so that it keeps its width.
pub(crate) const SEARCH: u32 = 1100;
/// Smallest step in levels that counts as an edge.
const STEP: f32 = 3.5;
/// A side closer to the picture's edge than this many pixels of the searched copy is not seen
/// there, for want of room to compare both sides of it.
pub(crate) const EDGE: f32 = 5.0;
/// Darker than this is taken for a dark lid or the inside of a feeder.
pub(crate) const DARK: f32 = 60.0;
/// Smallest step that leaves the dark, which has streaks and ragged parts of its own.
const OUT_OF_DARK: f32 = 12.0;
/// A straightened sheet must be found with that much more confidence than the sheet as it is.
const CLEARER: f32 = 0.06;
/// On a white lid a side is taken for bent when it strays this many pixels of the searched copy.
const MUCH_BENT: f32 = 5.0;
/// Wider than this many pixels of the searched copy is no speck in the dark.
const SPECK: usize = 5;
/// Scan lines per side.
const LINES: usize = 160;
/// Share of the lines from which a side is plain to see.
const CLEAR: f32 = 0.8;
/// Distance in pixels of the searched copy within which a step lies on a line.
pub(crate) const NEAR: f32 = 1.5;
/// Steepest side that is still a page's side, as a slope.
const STEEPEST: f32 = 0.45;

#[derive(Debug, Clone, Copy)]
pub struct Found {
    pub corners: Quad,
    /// 0 to 1.
    pub confidence: f32,
    /// Print lies beyond an outline that was otherwise sure: a crop to it would lose it.
    pub print_beyond: bool,
}

/// Pixels read from one side inward: `u` runs along the side, `v` away from it.
pub(crate) struct View<'a> {
    pub(crate) image: &'a GrayImage,
    pub(crate) side: usize,
}

impl View<'_> {
    /// Sides are numbered top, right, bottom, left.
    fn size(&self) -> (usize, usize) {
        let (w, h) = (self.image.width() as usize, self.image.height() as usize);
        if self.side.is_multiple_of(2) {
            (w, h)
        } else {
            (h, w)
        }
    }

    fn place(&self, u: f32, v: f32) -> Point {
        let (w, h) = (self.image.width() as f32, self.image.height() as f32);
        match self.side {
            0 => point(u, v),
            1 => point(w - v, u),
            2 => point(u, h - v),
            _ => point(v, u),
        }
    }

    fn at(&self, u: usize, v: usize) -> f32 {
        let (w, h) = (self.image.width() as usize, self.image.height() as usize);
        let (x, y) = match self.side {
            0 => (u, v),
            1 => (w - 1 - v, u),
            2 => (u, h - 1 - v),
            _ => (v, u),
        };
        self.image.as_raw()[y * w + x] as f32
    }

    /// Where the first edge lies on the line through `u`, in pixels from the side.
    fn first_step(&self, u: usize) -> Option<f32> {
        let (along, deep) = self.size();
        let across = |v: usize| {
            let (a, b) = (u.saturating_sub(1), (u + 1).min(along - 1));
            (self.at(a, v) + self.at(u, v) + self.at(b, v)) / 3.0
        };
        // The step between the means of the two pixels before and after `v`.
        let step = |v: usize| (across(v) + across(v + 1) - across(v - 1) - across(v - 2)) / 2.0;
        // The last level of the dark, once some is seen.
        let mut dark = None;
        let first = (2..deep * 3 / 4).find(|&v| {
            let before = across(v - 1);
            if before < DARK {
                dark = Some(before);
            }
            let Some(dark) = dark else {
                return step(v).abs() > STEP;
            };
            // Behind dust, and the marks that some scanners have inside, the dark comes back.
            step(v).abs() > OUT_OF_DARK
                && (v + SPECK..v + SPECK + 3)
                    .any(|v| v < deep && (across(v) - dark).abs() > OUT_OF_DARK)
        })?;
        // A sheet on a white lid casts a soft shadow before its edge: take the
        // sharpest step close behind the first one.
        let reach = (first + deep / 200 + 3).min(deep - 1);
        let best = (first..reach).max_by(|&a, &b| step(a).abs().total_cmp(&step(b).abs()))?;
        // A shadow is a step down and the sheet then a step up: the sheet starts
        // at the second.
        let best = if step(best) < 0.0 {
            (best + 1..(best + deep / 200 + 3).min(deep - 1))
                .filter(|&v| step(v) > STEP)
                .max_by(|&a, &b| step(a).total_cmp(&step(b)))
                .unwrap_or(best)
        } else {
            best
        };
        let (l, m, r) = (
            step((best - 1).max(2)).abs(),
            step(best).abs(),
            step((best + 1).min(deep - 2)).abs(),
        );
        let bend = l - 2.0 * m + r;
        let fine = if bend < 0.0 {
            (0.5 * (l - r) / bend).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        Some(best as f32 + fine)
    }
}

/// One side as a line `v = slope * u + start` in its view.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Side {
    pub(crate) slope: f32,
    pub(crate) start: f32,
    /// Share of the lines that cross this side whose step lies on it.
    pub(crate) support: f32,
}

/// The straight line that most steps lie on, no farther from it than `near`.
pub(crate) fn fit_line(steps: &[(f32, f32)], span: f32, near: f32) -> Option<Side> {
    if steps.len() < 12 {
        return None;
    }
    let mut best = (0, 0.0, 0.0);
    let stride = steps.len() / 40 + 1;
    for (i, a) in steps.iter().enumerate().step_by(stride) {
        for b in steps.iter().skip(i + 1).step_by(stride) {
            if b.0 - a.0 < span * 0.15 {
                continue;
            }
            let slope = (b.1 - a.1) / (b.0 - a.0);
            if slope.abs() > STEEPEST {
                continue;
            }
            let start = a.1 - slope * a.0;
            let count = steps
                .iter()
                .filter(|p| (p.1 - slope * p.0 - start).abs() < near)
                .count();
            if count > best.0 {
                best = (count, slope, start);
            }
        }
    }
    let (_, mut slope, mut start) = best;
    if best.0 < 12 {
        return None;
    }
    // Least squares over the steps near the best pair, twice.
    for _ in 0..2 {
        let close: Vec<_> = steps
            .iter()
            .filter(|p| (p.1 - slope * p.0 - start).abs() < near)
            .collect();
        let n = close.len() as f32;
        let (mu, mv) = close
            .iter()
            .fold((0.0, 0.0), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
        let (top, under) = close.iter().fold((0.0, 0.0), |s, p| {
            (s.0 + (p.0 - mu) * (p.1 - mv), s.1 + (p.0 - mu) * (p.0 - mu))
        });
        if under <= 0.0 {
            return None;
        }
        slope = top / under;
        start = mv - slope * mu;
    }
    let count = steps
        .iter()
        .filter(|p| (p.1 - slope * p.0 - start).abs() < near)
        .count();
    Some(Side {
        slope,
        start,
        support: count as f32 / steps.len() as f32,
    })
}

pub(crate) struct Looked {
    side: Option<Side>,
    /// The first step of every line that had one.
    pub(crate) steps: Vec<Point>,
    pub(crate) lines: usize,
}

pub(crate) fn look(view: &View) -> Looked {
    let (along, _) = view.size();
    let stride = (along / LINES).max(1);
    let mut steps = Vec::new();
    let mut lines = 0;
    for u in (along / 50..along - along / 50).step_by(stride) {
        lines += 1;
        if let Some(v) = view.first_step(u) {
            // The step found between two pixels lies on their shared border.
            steps.push((u as f32 + 0.5, v));
        }
    }
    let side = fit_line(&steps, along as f32, NEAR);
    Looked {
        side,
        steps: steps.iter().map(|&(u, v)| view.place(u, v)).collect(),
        lines,
    }
}

/// Distance of `p` outside the outline; negative inside.
pub(crate) fn outside(quad: &Quad, p: Point) -> f32 {
    (0..4)
        .map(|i| {
            let (a, b) = (quad.0[i], quad.0[(i + 1) % 4]);
            let len = a.distance(b).max(1e-3);
            -((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)) / len
        })
        .fold(f32::MIN, f32::max)
}

/// The middle brightness of the pixels a little inside (`inward` positive) or
/// outside the outline's side from `a` to `b`.
fn level_beside(image: &GrayImage, a: Point, b: Point, inward: f32) -> Option<u8> {
    let len = a.distance(b).max(1.0);
    // For a clockwise outline this normal points inward.
    let (nx, ny) = (-(b.y - a.y) / len, (b.x - a.x) / len);
    let mut values: Vec<u8> = (5..96)
        .filter_map(|i| {
            let t = i as f32 / 100.0;
            let x = a.x + (b.x - a.x) * t + nx * inward;
            let y = a.y + (b.y - a.y) * t + ny * inward;
            (x >= 0.0 && y >= 0.0 && x < image.width() as f32 && y < image.height() as f32)
                .then(|| image.get_pixel(x as u32, y as u32).0[0])
        })
        .collect();
    if values.len() < 10 {
        return None;
    }
    let mid = values.len() / 2;
    Some(*values.select_nth_unstable(mid).1)
}

/// What a line shows that makes it a border of the sheet.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Border {
    /// Lid and paper differ in brightness across it.
    Levels,
    /// The same brightness on both sides and a faint dark line between: the
    /// shadow of a sheet on a lid of its own color, or a faint printed rule.
    Shadow,
}

/// What kind of border a line looks like, if any. A column of print has paper
/// on both sides and nothing between.
fn border_of(image: &GrayImage, (a, b): (Point, Point)) -> Option<Border> {
    let at = |inward| level_beside(image, a, b, inward).map(f32::from);
    let (out, within) = (at(-4.0)?, at(4.0)?);
    // Behind a line of print the paper comes back.
    let least = if out < DARK { OUT_OF_DARK } else { 3.0 };
    let differs = |inward| at(inward).is_none_or(|v| (out - v).abs() >= least);
    if differs(4.0) {
        return [7.0, 10.0, 13.0, 16.0]
            .into_iter()
            .all(differs)
            .then_some(Border::Levels);
    }
    let dip = [-2.0, -1.0, 0.0]
        .iter()
        .filter_map(|&d| at(d))
        .fold(f32::MAX, f32::min);
    let depth = out.min(within) - dip;
    (4.0..40.0).contains(&depth).then_some(Border::Shadow)
}

/// A side that cannot be the sheet's while another has the dark outside it: a line printed on the
/// sheet, with paper beyond it, or with more than the dark.
fn not_from_the_dark(image: &GrayImage, quad: &Quad, sides: &[Option<Side>; 4]) -> Option<usize> {
    let out: [Option<f32>; 4] = std::array::from_fn(|i| {
        sides[i]?;
        level_beside(image, quad.0[i], quad.0[(i + 1) % 4], -4.0).map(f32::from)
    });
    let of = |dark: bool| {
        (0..4)
            .filter(move |&i| out[i].is_some_and(|v| (v < DARK) == dark))
            .filter_map(|i| Some((i, sides[i]?)))
    };
    let least = |a: &(usize, Side), b: &(usize, Side)| a.1.support.total_cmp(&b.1.support);
    let sum = |dark: bool| of(dark).map(|s| s.1.support).sum::<f32>();
    if let Some((i, _)) = of(true).find(|&(i, side)| !beside_the_dark(image, i, side)) {
        return Some(i);
    }
    let plain = of(true).any(|s| s.1.support >= CLEAR) && of(false).count() < 3;
    (plain || sum(true) >= sum(false))
        .then(|| of(false).min_by(least))
        .flatten()
        .map(|(i, _)| i)
}

/// Whether there is nothing but the dark outside a side, all the way to the picture's edge. Dark
/// print with anything on it is not empty.
fn beside_the_dark(image: &GrayImage, i: usize, side: Side) -> bool {
    let view = View { image, side: i };
    let (along, deep) = view.size();
    let bright = |u: usize, v: usize| view.at(u, v) >= DARK;
    let (mut all, mut specks, mut solid) = (0u32, 0u32, 0u32);
    for u in (0..along).step_by(2) {
        let end = side.start + side.slope * u as f32 - 3.0;
        for v in 0..(end.max(0.0) as usize).min(deep) {
            all += 1;
            if bright(u, v) {
                specks += 1;
                let (a, b) = (u.saturating_sub(2), (u + 2).min(along - 1));
                solid += (bright(a, v)
                    && bright(b, v)
                    && bright(u, v.saturating_sub(2))
                    && bright(u, (v + 2).min(deep - 1))) as u32;
            }
        }
    }
    // Dust shows as a few bright specks, the inside's own marks as more and thin ones. In a narrow
    // wedge the sheet's edge itself would pass for them.
    let few = |count: u32, share: f32| count as f32 <= all as f32 * share;
    let wide = 2.0 * all as f32 >= along as f32 * EDGE;
    all > 0 && (few(specks, 0.002) || wide && few(specks, 0.04) && few(solid, 0.002))
}

/// Where the edge lies across one point of a side, as a distance inward from it,
/// looking `reach` pixels both ways. With `rim`, also where the picture ends less far out, in the
/// dark.
pub(crate) fn edge_at(
    gray: &GrayImage,
    at: Point,
    inward: Point,
    reach: i32,
    rim: bool,
) -> Option<f32> {
    let (w, h) = (gray.width() as f32, gray.height() as f32);
    let tangent = point(inward.y, -inward.x);
    let mean = |d: i32| -> Option<f32> {
        let mut sum = 0.0;
        for side in [-2.0, -1.0, 0.0, 1.0, 2.0] {
            let x = at.x + inward.x * d as f32 + tangent.x * side;
            let y = at.y + inward.y * d as f32 + tangent.y * side;
            if x < 0.0 || y < 0.0 || x >= w || y >= h {
                return None;
            }
            sum += gray.get_pixel(x as u32, y as u32).0[0] as f32;
        }
        Some(sum / 5.0)
    };
    let outmost = (-reach..=if rim { -3 } else { -reach }).find(|&d| mean(d).is_some())?;
    let values: Vec<f32> = (outmost..=reach).map(mean).collect::<Option<_>>()?;
    if outmost > -reach && values[0] >= DARK {
        return None;
    }
    let steps: Vec<f32> = values.windows(2).map(|v| v[1] - v[0]).collect();
    // The sheet is brighter than its shadow and than a dark lid: take the
    // strongest rise, or the strongest fall for a sheet darker than the lid.
    let strongest = |sign: f32| {
        (0..steps.len()).max_by(|&a, &b| (steps[a] * sign).total_cmp(&(steps[b] * sign)))
    };
    let mut best = strongest(1.0)?;
    if steps[best] < STEP {
        best = strongest(-1.0)?;
    }
    if steps[best].abs() < STEP || best == 0 || best + 1 == steps.len() {
        return None;
    }
    let (l, m, r) = (
        steps[best - 1].abs(),
        steps[best].abs(),
        steps[best + 1].abs(),
    );
    let bend = l - 2.0 * m + r;
    let fine = if bend < 0.0 {
        (0.5 * (l - r) / bend).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    // A step between two pixel centers lies on their shared border.
    Some((best as i32 + outmost) as f32 + fine + 0.5)
}

/// A side of the outline in full pixels: a point on it, and how it runs and faces.
struct Run {
    from: Point,
    along: Point,
    inward: Point,
    len: f32,
}

impl Run {
    fn new((a, b): (Point, Point)) -> Run {
        let len = a.distance(b).max(1.0);
        let along = point((b.x - a.x) / len, (b.y - a.y) / len);
        Run {
            from: a,
            along,
            inward: point(-along.y, along.x),
            len,
        }
    }

    /// The place `s` along the side and `d` inward from it.
    fn at(&self, s: f32, d: f32) -> Point {
        point(
            self.from.x + self.along.x * s + self.inward.x * d,
            self.from.y + self.along.y * s + self.inward.y * d,
        )
    }

    /// The line that lies `start` inward at the side's start and goes in by `slope`.
    fn line(&self, start: f32, slope: f32) -> (Point, Point) {
        (
            self.at(0.0, start),
            self.at(self.len, start + slope * self.len),
        )
    }

    /// How far the dark reaches in at `s`, when it is there at all and ends within `reach`.
    fn dark_until(&self, gray: &GrayImage, s: f32, reach: usize, lid: f32) -> Option<f32> {
        let bright = |d: usize| {
            let p = self.at(s, d as f32 + 0.5);
            (p.x >= 0.0 && p.y >= 0.0)
                .then(|| gray.get_pixel_checked(p.x as u32, p.y as u32))
                .flatten()
                .map(|p| p.0[0] as f32)
        };
        if bright(0)? > lid + OUT_OF_DARK {
            return None;
        }
        let paper = (0..reach).filter_map(&bright).fold(0.0, f32::max);
        if paper < lid + 4.0 * OUT_OF_DARK {
            return None;
        }
        (1..reach)
            .find(|&d| bright(d).is_some_and(|v| v > (lid + paper) / 2.0))
            .map(|d| d as f32)
    }
}

/// Where the sheet ends at a side where it touches or passes the picture's edge: it runs like
/// the sides that are seen. A sheet askew leaves a wedge of the dark there, which gives the
/// place, and where the sheet turned (`bent`) also the slope. Without one the line stays outside,
/// so that nothing is cut off. `unsearched` is how close to the picture's edge a side is not
/// looked for on the small copy. Also says whether there was a wedge.
fn touching(
    gray: &GrayImage,
    run: &Run,
    slope: f32,
    unsearched: i32,
    lid: f32,
    bent: bool,
) -> ((Point, Point), bool) {
    let rise = slope * run.len;
    let reach = (rise.abs() as i32 + unsearched) as usize;
    let dark: Vec<(f32, f32)> = if lid < DARK {
        (0..2 * LINES)
            .filter_map(|k| {
                let s = run.len * (k as f32 + 0.5) / (2 * LINES) as f32;
                run.dark_until(gray, s, reach, lid).map(|d| (s, d))
            })
            .collect()
    } else {
        Vec::new()
    };
    // A sheet that turned does not end quite like its other sides run. The picture's own edge is
    // not that of the sheet.
    let deep: Vec<(f32, f32)> = dark.iter().copied().filter(|p| p.1 >= 4.0).collect();
    if bent
        && deep.len() > LINES / 4
        && let Some(side) = fit_line(&deep, run.len, NEAR)
        && side.support >= 0.7
        && (side.slope - slope).abs() < 0.06
    {
        return (run.line(side.start, side.slope), true);
    }
    let starts: Vec<f32> = dark.iter().map(|(s, d)| d - slope * s).collect();
    let agree = |start: f32| starts.iter().filter(|s| (*s - start).abs() < NEAR).count();
    let best = starts
        .iter()
        .map(|&s| (agree(s), s))
        .max_by_key(|(count, _)| *count)
        .filter(|(count, _)| *count >= 8);
    let start = best.map_or(-rise.max(0.0), |(_, start)| start);
    (run.line(start, slope), best.is_some())
}

/// Fits the seen sides again on the full picture, where an edge is sharp, and the others to them.
/// Also says of which sides anything is seen.
fn refine(
    gray: &GrayImage,
    quad: Quad,
    seen: [bool; 4],
    factor: f32,
    lid: f32,
    bent: bool,
) -> (Quad, [bool; 4]) {
    let reach = (2.5 / factor).ceil() as i32 + 3;
    let side = |i: usize| (quad.0[i], quad.0[(i + 1) % 4]);
    let mut lines: [(Point, Point); 4] = std::array::from_fn(|i| {
        if !seen[i] {
            return side(i);
        }
        let run = Run::new(side(i));
        let steps: Vec<(f32, f32)> = (0..LINES)
            .filter_map(|k| {
                let s = run.len * (0.04 + 0.92 * k as f32 / LINES as f32);
                edge_at(gray, run.at(s, 0.0), run.inward, reach, bent).map(|d| (s, d))
            })
            .collect();
        match fit_line(&steps, run.len, NEAR) {
            Some(found) if found.support >= 0.5 => run.line(found.start, found.slope),
            _ => side(i),
        }
    });
    let fitted = lines;
    let mut known = seen;
    for i in (0..4).filter(|&i| !seen[i]) {
        // The way the opposite side runs, or a neighbor, turned to run like this one.
        let like = |k: usize| Run::new(fitted[k]);
        let along = if seen[(i + 2) % 4] {
            let o = like((i + 2) % 4).along;
            point(-o.x, -o.y)
        } else if seen[(i + 1) % 4] {
            let n = like((i + 1) % 4).along;
            point(n.y, -n.x)
        } else {
            like((i + 3) % 4).inward
        };
        // The small copy's edge is not quite the picture's.
        let (w, h) = (gray.width() as f32, gray.height() as f32);
        let at_edge = |p: Point| match i {
            0 => point(p.x, 0.0),
            1 => point(w, p.y),
            2 => point(p.x, h),
            _ => point(0.0, p.y),
        };
        let run = Run::new((at_edge(side(i).0), at_edge(side(i).1)));
        let across = along.x * run.inward.x + along.y * run.inward.y;
        let ahead = along.x * run.along.x + along.y * run.along.y;
        let unsearched = (EDGE / factor).ceil() as i32 + 3;
        (lines[i], known[i]) = touching(gray, &run, across / ahead.max(0.5), unsearched, lid, bent);
    }
    let mut corners = quad.0;
    for (corner, (a, b)) in corners.iter_mut().zip([(3, 0), (0, 1), (1, 2), (2, 3)]) {
        if let Some(p) = crossing(lines[a], lines[b]) {
            *corner = p;
        }
    }
    (Quad(corners), known)
}

/// Whether a side of the picture shows a dark lid or the inside of a feeder.
fn dark_at(image: &GrayImage, side: usize) -> bool {
    let view = View { image, side };
    let along = view.size().0;
    let sum: f32 = (0..along).map(|u| view.at(u, 2)).sum();
    sum / (along as f32) < DARK
}

/// Whether the dark is seen around the sheet, at one side of the picture or more.
pub fn in_the_dark(image: &RgbImage) -> bool {
    if image.width() < 64 || image.height() < 64 {
        return false;
    }
    let (small, _) = searched(&plane::luma(image));
    (0..4).any(|side| dark_at(&small, side))
}

/// The part of the picture that is worth a closer look: left, top, width, height. A small sheet
/// in a long stretch of a feeder's dark inside is cut out of it with some of the dark around it.
/// `small` is a copy `factor` as large.
fn lit(gray: &GrayImage, small: &GrayImage, factor: f32) -> (u32, u32, u32, u32) {
    let whole = (0, 0, gray.width(), gray.height());
    let (w, h) = small.dimensions();
    // Such a stretch reaches at least one side of the picture.
    if !(0..4).any(|side| dark_at(small, side)) {
        return whole;
    }
    let (mut across, mut down) = (vec![0u32; w as usize], vec![0u32; h as usize]);
    for (x, y, p) in small.enumerate_pixels() {
        let bright = p.0[0] as f32 >= DARK;
        across[x as usize] += bright as u32;
        down[y as usize] += bright as u32;
    }
    // From the first to the last line with more on it than dust.
    let span = |counts: &[u32], full: u32| -> Option<(u32, u32)> {
        let more = |&c: &u32| c > 2 + full / 50;
        let first = counts.iter().position(more)? as u32;
        let last = counts.iter().rposition(more)? as u32 + 1;
        let around = (last - first) / 20 + 12;
        Some((
            first.saturating_sub(around),
            (last + around).min(counts.len() as u32),
        ))
    };
    let (Some((l, r)), Some((t, b))) = (span(&across, h), span(&down, w)) else {
        return whole;
    };
    if (r - l) * (b - t) > w * h / 2 {
        return whole;
    }
    let at = |v: u32| (v as f32 / factor) as u32;
    let (x, y) = (at(l), at(t));
    let to = |v: u32, end: u32, most: u32| if v == end { most } else { at(v) };
    (x, y, to(r, w, whole.2) - x, to(b, h, whole.3) - y)
}

/// The sheet's outline, or `None` when no edges are seen.
pub fn find_page(image: &RgbImage) -> Option<Found> {
    if image.width() < 64 || image.height() < 64 {
        return None;
    }
    let gray = plane::luma(image);
    let found = by_steps(&gray);
    // With print beyond it, the outline is that of a picture on a dark page.
    let whole = |f: &Found| !beyond::has_print(image, &f.corners);
    let sure = found.filter(|f| f.confidence >= SURE);
    if sure.is_some_and(|f| whole(&f)) {
        return found;
    }
    let doubted = found.map(|f| Found {
        confidence: f.confidence.min(DOUBTED),
        print_beyond: sure.is_some(),
        ..f
    });
    apart_from_the_inside(image).filter(whole).or(doubted)
}

/// The outline of a sheet whose edges do not show as steps, by its difference from the dark inside.
fn apart_from_the_inside(image: &RgbImage) -> Option<Found> {
    let mut edges = inside::edges(image)?;
    let bent = edges.bent(0.0..edges.size.1 as f32);
    let factor = edges.factor;
    let mut gray = edges.lit(image);
    if let Some(sides) = &bent {
        edges = edges.straightened(sides);
        gray = sides.scaled(1.0 / factor).straighten(&gray);
    }
    let outline = edges.outline()?;
    let quad = outline.corners.scaled(1.0 / factor);
    // The level right outside a side that is seen.
    let lid = (0..4).filter(|&i| outline.seen[i]).find_map(|i| {
        let (a, b) = (quad.0[i], quad.0[(i + 1) % 4]);
        level_beside(&gray, a, b, -6.0 / factor)
    })?;
    let (corners, seen) = refine(
        &gray,
        quad,
        outline.seen,
        factor,
        lid as f32,
        bent.is_some(),
    );
    let corners = match bent {
        Some(sides) => sides
            .scaled(1.0 / factor)
            .bend(&corners, seen, gray.dimensions()),
        None => corners,
    };
    Some(Found {
        corners,
        confidence: outline.support,
        print_beyond: false,
    })
}

fn by_steps(gray: &GrayImage) -> Option<Found> {
    let (small, factor) = searched(gray);
    let (x, y, w, h) = lit(gray, &small, factor);
    if (w, h) == gray.dimensions() {
        return either_way(gray, &small, factor);
    }
    let gray = image::imageops::crop_imm(gray, x, y, w, h).to_image();
    let (small, factor) = searched(&gray);
    let mut found = either_way(&gray, &small, factor)?;
    for p in &mut found.corners.0 {
        *p = point(p.x + x as f32, p.y + y as f32);
    }
    Some(found)
}

/// The copy that is searched, and its size as a share of the picture's.
pub(crate) fn searched(gray: &GrayImage) -> (GrayImage, f32) {
    let (width, height) = gray.dimensions();
    let (w, h, factor) = plane::fit(width, height, SEARCH);
    (plane::shrink_gray(gray, w, h), factor)
}

/// The outline of the sheet in `gray`. The sides of a sheet that turned on its way are bent: it is
/// looked for with its rows moved so that they are straight.
fn either_way(gray: &GrayImage, small: &GrayImage, factor: f32) -> Option<Found> {
    if small.width() < 64 || small.height() < 64 {
        return None;
    }
    let looked = look_around(small);
    let bent = Sides::bent(
        &looked[3].steps,
        &looked[1].steps,
        looked[3].lines,
        small.dimensions(),
    );
    let plain = outlined(gray, small, factor, looked, false).map(|f| f.0);
    if let Some(sides) = bent {
        let much = sides.bow() >= MUCH_BENT;
        let sides = sides.scaled(1.0 / factor);
        let gray = sides.straighten(gray);
        let (small, factor) = searched(&gray);
        let straightened = outlined(&gray, &small, factor, look_around(&small), true);
        let sure = straightened.filter(|f| f.0.confidence >= SURE);
        // On a white lid edges are faint: a doubtful outline is mostly not the sheet's, and a side
        // that seems a little bent mostly straight.
        let dark = (0..4).any(|side| dark_at(&small, side));
        let better = |found: &Found| match &plain {
            Some(p) if p.confidence < SURE => dark,
            Some(p) => (dark || much) && p.confidence + CLEARER < found.confidence,
            None => true,
        };
        if let Some((mut found, seen)) = sure
            && better(&found)
        {
            found.corners = sides.bend(&found.corners, seen, gray.dimensions());
            return Some(found);
        }
    }
    plain
}

fn look_around(small: &GrayImage) -> [Looked; 4] {
    std::array::from_fn(|side| look(&View { image: small, side }))
}

/// The outline, and of which of its sides anything is seen. `bent` for a sheet that turned, whose
/// sides have been straightened.
fn outlined(
    gray: &GrayImage,
    small: &GrayImage,
    factor: f32,
    looked: [Looked; 4],
    bent: bool,
) -> Option<(Found, [bool; 4])> {
    let (w, h) = small.dimensions();

    let border = Side {
        slope: 0.0,
        start: 0.0,
        support: 0.0,
    };
    // The outline that four sides make, taking the glass edge for a missing one.
    let outline = |sides: &[Option<Side>; 4]| -> Option<Quad> {
        let line = |i: usize| -> (Point, Point) {
            let view = View {
                image: small,
                side: i,
            };
            let along = view.size().0 as f32;
            let side = sides[i].unwrap_or(border);
            (
                view.place(0.0, side.start),
                view.place(along, side.start + side.slope * along),
            )
        };
        // Corners: top/left, top/right, bottom/right, bottom/left.
        let mut corners = [Point::default(); 4];
        for (corner, (a, b)) in corners.iter_mut().zip([(0, 3), (0, 1), (2, 1), (2, 3)]) {
            *corner = crossing(line(a), line(b))?;
        }
        Some(Quad(corners))
    };
    // A side is taken from its line when enough scan lines agree with it and the
    // line, between the corners, looks like the sheet's border.
    let mut fitted: [Option<Side>; 4] =
        std::array::from_fn(|i| looked[i].side.filter(|s| s.support >= 0.45));
    // Looking from opposite sides can end on the same line, the far edge of a
    // sheet that touches the near side of the glass: keep the better of the two.
    for (a, b, depth) in [(0, 2, h), (3, 1, w)] {
        if let (Some(x), Some(y)) = (fitted[a], fitted[b])
            && (depth as f32 - x.start - y.start).abs() < depth as f32 * 0.08
        {
            fitted[if x.support < y.support { a } else { b }] = None;
        }
    }
    loop {
        let quad = outline(&fitted)?;
        let failing = (0..4)
            .find(|&i| {
                fitted[i].is_some() && border_of(small, (quad.0[i], quad.0[(i + 1) % 4])).is_none()
            })
            .or_else(|| not_from_the_dark(small, &quad, &fitted));
        match failing {
            Some(i) => fitted[i] = None,
            None => break,
        }
    }
    let seen = fitted.iter().flatten().count();
    let quad = outline(&fitted)?;
    // One side is enough beside a feeder's dark inside: the sheet fills the picture otherwise.
    let lone = || {
        (0..4)
            .any(|i| fitted[i].is_some_and(|s| s.support >= CLEAR && beside_the_dark(small, i, s)))
    };
    if seen == 0 || (seen == 1 && !lone()) {
        return None;
    }
    let beside = |inward: f32| -> Option<f32> {
        let seen = (0..4).filter(|&i| fitted[i].is_some());
        let levels: Vec<f32> = seen
            .filter_map(|i| level_beside(small, quad.0[i], quad.0[(i + 1) % 4], inward))
            .map(f32::from)
            .collect();
        (!levels.is_empty()).then(|| levels.iter().sum::<f32>() / levels.len() as f32)
    };
    let (lid, inside) = (beside(-5.0)?, beside(5.0)?);
    // A card is a small part of the length that a feeder takes.
    let least = if lid < DARK { 0.01 } else { 0.08 };
    if !quad.is_convex() || quad.area() < least * (w * h) as f32 {
        return None;
    }
    // Opposite sides of a sheet run nearly alike, neighbors nearly square. Where a side is not
    // seen, there is only the picture's edge, which says nothing.
    let runs: [Option<f32>; 4] = std::array::from_fn(|i| {
        fitted[i]?;
        let (p, q) = (quad.0[i], quad.0[(i + 1) % 4]);
        // Turned back by the quarters that lie between the sides.
        Some((q.y - p.y).atan2(q.x - p.x).to_degrees() - 90.0 * i as f32)
    });
    let apart = |i: usize, k: usize| {
        let (Some(x), Some(y)) = (runs[i], runs[k]) else {
            return 0.0;
        };
        ((x - y + 540.0).rem_euclid(360.0) - 180.0).abs()
    };
    if apart(0, 2) > 6.0 || apart(1, 3) > 6.0 || (0..4).any(|i| apart(i, (i + 1) % 4) > 8.0) {
        return None;
    }

    let mut confidence = fitted.iter().flatten().map(|s| s.support).sum::<f32>() / seen as f32;
    // Every side without a line must be where the sheet touches the glass edge:
    // paper on the inside, and nothing like the lid seen beyond the other sides.
    for i in (0..4).filter(|&i| fitted[i].is_none()) {
        // A line of a dark lid narrower than is searched may show there, which `refine` finds.
        let within = if lid < DARK { EDGE + 1.0 } else { 2.0 };
        let rim = level_beside(small, quad.0[i], quad.0[(i + 1) % 4], within)? as f32;
        // Nothing of a dark lid is as bright as even a dark picture on the sheet.
        let lifted = lid < DARK && rim > lid + OUT_OF_DARK;
        if !lifted && (rim - inside).abs() + 2.0 >= (rim - lid).abs() {
            return None;
        }
        confidence *= 0.9;
    }

    // A shadow alone cannot be told from a faint printed frame: offer such an
    // outline, and leave the choice to a person.
    let shadow_only = (0..4).any(|i| {
        fitted[i].is_some()
            && border_of(small, (quad.0[i], quad.0[(i + 1) % 4])) == Some(Border::Shadow)
    });
    if shadow_only {
        confidence = confidence.min(SURE * 0.9);
    }

    // Nothing may stand outside the outline: a step out there means the lines
    // found are print on the sheet and not its edges.
    let beyond = NEAR.max(w.max(h) as f32 * 0.006);
    for (i, l) in looked.iter().enumerate() {
        // What lies in the dark there has been looked at: it is dust.
        if lid < DARK && fitted[i].is_some_and(|s| beside_the_dark(small, i, s)) {
            continue;
        }
        let out = l
            .steps
            .iter()
            .filter(|&&p| outside(&quad, p) > beyond)
            .count();
        let share = out as f32 / l.lines.max(1) as f32;
        if share > 0.12 {
            confidence *= (1.0 - share * 2.0).max(0.0);
        }
    }

    let seen = fitted.map(|s| s.is_some());
    let (corners, seen) = refine(gray, quad.scaled(1.0 / factor), seen, factor, lid, bent);
    Some((
        Found {
            corners,
            confidence,
            print_beyond: false,
        },
        seen,
    ))
}
