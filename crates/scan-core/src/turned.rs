//! Sheets that turned, slid or changed speed while they were fed.
//!
//! Each row of such a scan shows one straight line across the sheet, taken at one moment, but the
//! lines are not parallel: the sides come out bent and the print wavy. The two sides, followed row
//! by row, tell how far the sheet lay to one side. That it turned and that it slid can bend them
//! alike, so the print decides which it was: the one under which it falls into the sharpest rows
//! and columns.

use image::{GrayImage, RgbImage};
use rayon::prelude::*;

use crate::curve::Curve;
use crate::find::{self, EDGE, NEAR, View};
use crate::geom::{Homography, Point, Quad, point};
use crate::{inside, plane, skew, warp};

/// How far a side may stray from a straight line, as a share of its length.
const WIDEST: f32 = 0.03;
/// A side that strays less than this many pixels of the searched copy is straight.
const BENT: f32 = 1.0;
/// Without print that shows it, a sheet counts as turned when a side strays this much.
const BENT_ALONE: f32 = 2.5;
/// Share of the lines whose first step must lie on a bent side.
const SUPPORT: f32 = 0.55;
/// Share of all lines that must show the side: what is not seen of it is not made up.
const SEEN: f32 = 0.5;
/// Rows that are measured on the full picture.
const ROWS: usize = 400;
/// Parts of the sheet's length in which rows of print are looked for, each half over the next.
const BANDS: usize = 9;
/// Farthest that rows of print are looked for from where the sides say they run, in degrees.
const ASTRAY: f32 = 3.0;
/// Rows of print are that many times as sharp as marks at other angles are.
const CLEARLY: f32 = 1.7;
/// Fewest marks in a part of the sheet that can show a row.
const FEW: usize = 150;
/// Rows of print are followed when that makes the print at least so many times as sharp.
const SHARPER: f32 = 1.02;
/// Farthest that a row of print is from level compared with those before and after it, in degrees.
const JUMP: f32 = 1.0;
/// The print must stay as sharp as with the outline laid flat, but for chance.
const NO_WORSE: f32 = 0.98;
/// Columns whose way through the scan is worked out exactly; the others lie between them.
const COLUMNS: usize = 32;

/// The left and right side of a sheet in a picture, as distances from its left edge.
#[derive(Debug)]
pub(crate) struct Sides {
    left: Option<Curve>,
    right: Option<Curve>,
}

impl Sides {
    /// The sides that the first steps from the left and the right lie on, when one is bent.
    /// `lines` were looked at on each side.
    pub(crate) fn bent(
        left: &[Point],
        right: &[Point],
        lines: usize,
        size: (u32, u32),
    ) -> Option<Sides> {
        let (left, right) = (inside(left, size.0), inside(right, size.0));
        let fit = |steps: &[(f32, f32)]| {
            let wide = size.1 as f32 * WIDEST;
            let line = find::fit_line(steps, size.1 as f32, wide / 2.0)?;
            let base = |u: f32| line.slope * u + line.start;
            let curve = Curve::fit(steps, base, wide, NEAR)?;
            let support = curve.support(steps, NEAR);
            (support >= SUPPORT).then_some((curve, support))
        };
        let seen = |f: &(Curve, f32), steps: &[(f32, f32)]| {
            f.1 * steps.len() as f32 / lines as f32 >= SEEN
        };
        let mut one = fit(&left).filter(|f| seen(f, &left));
        let mut other = fit(&right).filter(|f| seen(f, &right));
        if let (Some(l), Some(r)) = (&one, &other) {
            // Both sides of a sheet bend alike, but for its being wider across the more it is askew.
            let apart = l.0.bow_apart(&r.0);
            let width = (r.0.line().1 - l.0.line().1).abs();
            let (least, most) = l.0.steepness();
            if apart > NEAR + width * (most * most - least * least) / 2.0 {
                if l.1 < r.1 {
                    one = None;
                } else {
                    other = None;
                }
            }
        }
        // A sheet nearly as wide as the picture shows a part of each side: together they are one
        // curve, the sheet's width apart.
        if (one.is_none() || other.is_none())
            && let Some(width) = width_apart(&left, &right)
        {
            let shifted = right.iter().map(|p| (p.0, p.1 - width));
            let both: Vec<(f32, f32)> = left.iter().copied().chain(shifted).collect();
            if let Some((curve, support)) = fit(&both)
                && support * both.len() as f32 / lines as f32 >= 2.0 * SEEN
            {
                other = Some((curve.moved(width), support));
                one = Some((curve, support));
            }
        }
        let (left, right) = (one, other);
        let sides = Sides {
            left: left.map(|l| l.0),
            right: right.map(|r| r.0),
        };
        (sides.bow() >= BENT).then_some(sides)
    }

    /// How far the sides stray from straight at most.
    pub(crate) fn bow(&self) -> f32 {
        self.each().map(Curve::bow).fold(0.0, f32::max)
    }

    /// Whether they stray so far that nothing else needs to show it. For sides in the searched
    /// copy.
    fn clearly(&self) -> bool {
        self.bow() >= BENT_ALONE
    }

    fn each(&self) -> impl Iterator<Item = &Curve> {
        self.left.iter().chain(&self.right)
    }

    pub(crate) fn scaled(&self, factor: f32) -> Sides {
        Sides {
            left: self.left.as_ref().map(|c| c.scaled(factor)),
            right: self.right.as_ref().map(|c| c.scaled(factor)),
        }
    }

    /// For the row at `y`: where a place that lies at `x` with straight sides is seen, as a
    /// factor and an offset.
    fn row(&self, y: f32) -> (f32, f32) {
        let ends = |c: &Curve| {
            let (slope, start) = c.line();
            (slope * y + start, c.v(y))
        };
        match (self.left.as_ref().map(ends), self.right.as_ref().map(ends)) {
            (Some(l), Some(r)) if (r.0 - l.0).abs() > 16.0 => {
                let factor = (r.1 - l.1) / (r.0 - l.0);
                (factor, l.1 - l.0 * factor)
            }
            (Some(one), _) | (_, Some(one)) => (1.0, one.1 - one.0),
            _ => (1.0, 0.0),
        }
    }

    /// An outline found in the straightened picture, as it lies in the picture. A side that is not
    /// `seen` is a guess: at the top and bottom it followed the middle turn of the sheet, and is
    /// moved to follow the turn at that end; left and right it must not cut into the picture.
    pub(crate) fn bend(&self, quad: &Quad, seen: [bool; 4], (width, height): (u32, u32)) -> Quad {
        let (width, height) = (width as f32, height as f32);
        let mut corners = quad.0;
        for (one, other, end, seen) in [(0, 1, 0.0, seen[0]), (3, 2, height, seen[2])] {
            let (a, b) = (corners[one], corners[other]);
            // How far out of the picture.
            let out = |p: Point| if end == 0.0 { -p.y } else { p.y - end };
            if seen || (out(a) > 2.0) == (out(b) > 2.0) {
                continue;
            }
            let inward = if end == 0.0 { 30.0 } else { -30.0 };
            let runs = |c: &Curve| (c.v(end) - c.v(end + inward)) / inward;
            let count = self.each().count().max(1) as f32;
            let rise = (b.x - a.x) * self.each().map(runs).sum::<f32>() / count;
            let outward = |y: f32| if end == 0.0 { y.min(0.0) } else { y.max(end) };
            if out(a) > 2.0 {
                corners[one].y = outward(b.y - rise);
            } else {
                corners[other].y = outward(a.y + rise);
            }
        }
        for (top, bottom, end, seen) in [(0, 3, 0.0, seen[3]), (1, 2, width, seen[1])] {
            if seen {
                continue;
            }
            let (a, b) = (corners[top], corners[bottom]);
            // How far the side comes into the picture at most.
            let into = (0..=40).map(|i| {
                let y = height * i as f32 / 40.0;
                let x = a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y).max(1.0);
                let x = self.seen_at(point(x, y));
                if end == 0.0 { x } else { end - x }
            });
            let into = into.fold(0.0, f32::max);
            let by = if end == 0.0 { -into } else { into };
            corners[top].x += by;
            corners[bottom].x += by;
        }
        // The rows run level, so only the place across changes.
        Quad(corners.map(|p| point(self.seen_at(p), p.y)))
    }

    /// Where a place of the straightened picture is seen across the picture.
    fn seen_at(&self, p: Point) -> f32 {
        let (factor, offset) = self.row(p.y);
        p.x * factor + offset
    }

    /// Where a place seen in the picture lies across the straightened one.
    pub(crate) fn straight_at(&self, p: Point) -> f32 {
        let (factor, offset) = self.row(p.y);
        (p.x - offset) / factor
    }

    /// The picture with its rows moved so that the sides are straight.
    pub(crate) fn straighten(&self, gray: &GrayImage) -> GrayImage {
        let w = gray.width() as usize;
        let mut out = vec![0u8; gray.as_raw().len()];
        out.par_chunks_mut(w)
            .zip(gray.as_raw().par_chunks(w))
            .enumerate()
            .for_each(|(y, (out, row))| {
                let (factor, offset) = self.row(y as f32 + 0.5);
                for (x, out) in out.iter_mut().enumerate() {
                    let at = (x as f32 + 0.5) * factor + offset - 0.5;
                    let at = at.clamp(0.0, w as f32 - 1.0);
                    let (i, part) = (at as usize, at.fract());
                    let (a, b) = (row[i] as f32, row[(i + 1).min(w - 1)] as f32);
                    *out = (a + (b - a) * part + 0.5) as u8;
                }
            });
        GrayImage::from_raw(gray.width(), gray.height(), out).expect("as many pixels")
    }
}

/// Steps as heights and places across. Where the sheet passes the picture's side, that side is
/// seen and not the sheet's.
fn inside(steps: &[Point], width: u32) -> Vec<(f32, f32)> {
    let inside = 2.0 * EDGE..width as f32 - 2.0 * EDGE;
    let steps = steps.iter().filter(|p| inside.contains(&p.x));
    steps.map(|p| (p.y, p.x)).collect()
}

/// The distance between left and right that most rows agree on, when enough of them do.
fn width_apart(left: &[(f32, f32)], right: &[(f32, f32)]) -> Option<f32> {
    let mut widths: Vec<f32> = Vec::new();
    let mut rest = right.iter().peekable();
    for l in left {
        while rest.next_if(|r| r.0 < l.0).is_some() {}
        if let Some(r) = rest.peek().filter(|r| r.0 == l.0) {
            widths.push(r.1 - l.1);
        }
    }
    widths.sort_by(f32::total_cmp);
    let within = |i: usize| widths[i..].partition_point(|w| *w <= widths[i] + 2.0 * NEAR);
    let (count, first) = (0..widths.len()).map(|i| (within(i), i)).max()?;
    (count >= 12).then(|| widths[first + count / 2])
}

/// What is known of a row of the scan.
#[derive(Debug, Clone, Copy, Default)]
struct Row {
    left: f32,
    right: f32,
    /// The sheet's turn, in radians.
    turn: f32,
}

/// The way of a sheet through the scanner, row by row.
#[derive(Debug)]
pub struct Motion {
    /// Left and right side at the middle of every row, from `first` on.
    rows: Vec<Row>,
    first: f32,
    /// Size of the flat page, and the part of the sheet's length that it shows.
    size: (u32, u32),
    from: f32,
    to: f32,
    /// How far along the sheet its middle is at every row.
    along: Vec<f32>,
}

impl Motion {
    /// The way of the sheet with these corners in the scan. `None` when its sides are straight,
    /// do not end at the corners, or when undoing the way would not make the page better.
    pub fn of(image: &RgbImage, corners: &Quad) -> Option<Motion> {
        if !corners.is_convex() {
            return None;
        }
        let (w, h) = (image.width() as f32, image.height() as f32);
        let ([left, right], [top, bottom]) = bounds(corners);
        let around = (bottom - top).max(right - left) * WIDEST + 16.0;
        let x0 = (left - around).clamp(0.0, w);
        let y0 = (top - around).clamp(0.0, h);
        let size = (
            ((right + around).min(w) - x0) as u32,
            ((bottom + around).min(h) - y0) as u32,
        );
        if size.0 < 64 || size.1 < 64 {
            return None;
        }
        let (x0, y0) = (x0.floor(), y0.floor());
        let part = image::imageops::crop_imm(image, x0 as u32, y0 as u32, size.0, size.1);
        let part = part.to_image();
        let quad = Quad(corners.0.map(|p| point(p.x - x0, p.y - y0)));
        let mut motion = Motion::within(&part, &quad)?;
        motion.first += y0;
        for row in &mut motion.rows {
            row.left += x0;
            row.right += x0;
        }
        Some(motion)
    }

    fn within(part: &RgbImage, quad: &Quad) -> Option<Motion> {
        let gray = &plane::luma(part);
        let [a, b, c, d] = quad.0;
        let (small, factor) = find::searched(gray);
        let steps = |side: usize, from: f32, to: f32| -> (Vec<Point>, usize) {
            let looked = find::look(&View {
                image: &small,
                side,
            });
            let rows = from * factor..to * factor;
            let mut steps = looked.steps;
            steps.retain(|p| rows.contains(&p.y));
            let high = small.height() as f32;
            let share = (rows.end.min(high) - rows.start.max(0.0)) / high;
            (steps, (looked.lines as f32 * share) as usize)
        };
        let (left, right) = (steps(3, a.y, d.y), steps(1, b.y, c.y));
        let lines = left.1.max(right.1).max(1);
        let by_steps = Sides::bent(&left.0, &right.0, lines, small.dimensions());
        // Where no even step runs along the sides, by their difference from the inside.
        let lit;
        let (sides, seen_in) = match by_steps {
            Some(sides) => (sides, gray),
            None => {
                let edges = inside::edges(part)?;
                let sides = edges.bent(a.y.min(b.y) * factor..c.y.max(d.y) * factor)?;
                lit = edges.lit(part);
                (sides, &lit)
            }
        };
        let clearly = sides.clearly();
        let sides = sides.scaled(1.0 / factor);
        let sides = Sides {
            left: sides.left.and_then(|s| closer(seen_in, &s, 1.0, factor)),
            right: sides.right.and_then(|s| closer(seen_in, &s, -1.0, factor)),
        };
        // The outline lies a hair inside the sheet, and may have been moved by hand.
        let ends_at = |curve: &Curve, p: Point| {
            let inside = p.y >= 0.0 && p.y < gray.height() as f32;
            !inside || (curve.v(p.y) - p.x).abs() <= 3.0 + 0.003 * gray.height() as f32
        };
        let (left, right) = (sides.left.as_ref(), sides.right.as_ref());
        if left.is_none() && right.is_none()
            || left.is_some_and(|s| !ends_at(s, a) || !ends_at(s, d))
            || right.is_some_and(|s| !ends_at(s, b) || !ends_at(s, c))
        {
            return None;
        }
        // The outline's own distance from the edges, where it can be seen.
        let gap = |curve: Option<&Curve>, ends: [Point; 2]| {
            let seen = ends
                .iter()
                .filter(|p| p.y >= 0.0 && p.y < gray.height() as f32);
            let gaps: Vec<f32> = seen.filter_map(|p| curve.map(|s| p.x - s.v(p.y))).collect();
            gaps.iter().sum::<f32>() / gaps.len().max(1) as f32
        };
        let (gap_left, gap_right) = (gap(left, [a, d]), gap(right, [b, c]));
        let width = (a.distance(b) + d.distance(c)) / 2.0;
        let (first, last) = (a.y.min(b.y) - 4.0, c.y.max(d.y) + 4.0);
        let mut rows: Vec<Row> = (0..(last - first).ceil() as usize)
            .map(|i| {
                let y = first + i as f32 + 0.5;
                let runs = |c: &Curve| c.v(y - 8.0) - c.v(y + 8.0);
                let both: Vec<f32> = sides.each().map(runs).collect();
                let turn = (both.iter().sum::<f32>() / both.len() as f32 / 16.0).atan();
                let l = left.map(|s| s.v(y) + gap_left);
                let r = right.map(|s| s.v(y) + gap_right);
                let across = width / turn.cos();
                let (left, right) = match (l, r) {
                    (Some(l), Some(r)) => (l, r),
                    (Some(l), None) => (l, l + across),
                    (None, Some(r)) => (r - across, r),
                    (None, None) => (0.0, across),
                };
                Row { left, right, turn }
            })
            .collect();
        one_way(&mut rows);
        let mut motion = Motion {
            rows,
            first,
            size: quad.flat_size(),
            from: 0.0,
            to: 0.0,
            along: Vec::new(),
        };
        motion.follow(quad);
        motion.agree(gray, quad, clearly)
    }

    /// Works out how far along the sheet each row is.
    fn follow(&mut self, quad: &Quad) {
        self.along.clear();
        let mut at = 0.0;
        for row in &self.rows {
            let step = 1.0 / row.turn.cos();
            self.along.push(at + step / 2.0);
            at += step;
        }
        let t = |i: usize| self.on_sheet(quad.0[i]).y;
        (self.from, self.to) = ((t(0) + t(1)) / 2.0, (t(2) + t(3)) / 2.0);
    }

    /// The row at a height in the scan, and how far along the sheet its middle is.
    fn row(&self, y: f32) -> (Row, f32) {
        let at = (y - self.first - 0.5).clamp(0.0, self.rows.len() as f32 - 1.001);
        let (i, part) = (at as usize, at.fract());
        let mix = |a: f32, b: f32| a + (b - a) * part;
        let (a, b) = (self.rows[i], self.rows[i + 1]);
        let row = Row {
            left: mix(a.left, b.left),
            right: mix(a.right, b.right),
            turn: mix(a.turn, b.turn),
        };
        (row, mix(self.along[i], self.along[i + 1]))
    }

    /// The place on the sheet seen at `p` of the scan: its share of the way from the left side to
    /// the right one, and how far along the sheet it is in pixels.
    fn on_sheet(&self, p: Point) -> Point {
        let (row, along) = self.row(p.y);
        let share = (p.x - row.left) / (row.right - row.left);
        let from_middle = p.x - (row.left + row.right) / 2.0;
        point(share, along - from_middle * row.turn.sin())
    }

    /// Turns the rows so that the sheet's first and last edge, where they are seen, come out level,
    /// and rows of print too. `None` when the print is not as sharp as when the outline is laid
    /// flat, or when nothing but sides that are not `clearly` bent shows a turn.
    fn agree(&self, gray: &GrayImage, quad: &Quad, clearly: bool) -> Option<Motion> {
        let flat = Homography::between(quad, &Quad::full(self.size.0, self.size.1))?;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let [a, b, c, d] = quad.0;
        let ends = [ends_seen(gray, a, b, 1.0), ends_seen(gray, d, c, -1.0)];
        let (marks, factor) = skew::ink_points(gray);
        let margin = w.min(h) * 0.02;
        let marks: Vec<Point> = marks
            .into_iter()
            .map(|(x, y)| point((x + 0.5) / factor, (y + 0.5) / factor))
            .filter(|&p| {
                let p = flat.apply(p);
                p.x > margin && p.y > margin && p.x < w - margin && p.y < h - margin
            })
            .collect();
        let sharp = |place: &dyn Fn(Point) -> Point| {
            let of =
                |pick: fn(Point) -> f32| sharpness(marks.iter().map(|&p| pick(place(p)) * factor));
            of(|p| p.x) + of(|p| p.y)
        };
        let undone = |rows: &[Row]| {
            let motion = self.with(rows, quad);
            let stretch = h / (motion.to - motion.from).max(1.0);
            sharp(&|p| {
                let on = motion.on_sheet(p);
                point(on.x * w, (on.y - motion.from) * stretch)
            })
        };
        // The edges alone, and with the print, which counts only when it gets sharper by it.
        let by_ends = self.leveled(quad, &ends, None);
        let by_print = self.leveled(quad, &ends, Some((&marks, factor)));
        let best = match (by_ends, by_print) {
            (Some(ends), Some(print)) if undone(&print) < undone(&ends) * SHARPER => {
                clearly.then_some(ends)?
            }
            (_, Some(print)) => print,
            (ends, None) => ends.filter(|_| clearly)?,
        };
        let good = undone(&best) >= sharp(&|p| flat.apply(p)) * NO_WORSE;
        good.then(|| {
            let mut motion = self.with(&best, quad);
            // The corners alone show a sheet that turned as longer than it is.
            motion.size.1 = (motion.to - motion.from).round().max(16.0) as u32;
            motion
        })
    }

    /// The same way with other turns.
    fn with(&self, rows: &[Row], quad: &Quad) -> Motion {
        let mut motion = Motion {
            rows: rows.to_vec(),
            along: Vec::new(),
            ..*self
        };
        motion.follow(quad);
        motion
    }

    /// The rows, turned until the sheet's ends and rows of print come out level. `None` when
    /// neither is seen.
    fn leveled(
        &self,
        quad: &Quad,
        ends: &[Vec<Point>],
        print: Option<(&[Point], f32)>,
    ) -> Option<Vec<Row>> {
        let mut motion = self.with(&self.rows, quad);
        for _ in 0..2 {
            let seen = ends.iter().filter(|e| !e.is_empty());
            let mut known: Vec<(f32, f32)> = seen.map(|e| (middle(e), motion.slant(e))).collect();
            if let Some((marks, factor)) = print {
                let rows = motion.rows_of_print(marks, factor);
                known.extend(likely(&rows));
            }
            if known.is_empty() {
                return None;
            }
            known.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (i, row) in motion.rows.iter_mut().enumerate() {
                row.turn += between(&known, self.first + i as f32 + 0.5);
            }
            one_way(&mut motion.rows);
            motion.follow(quad);
        }
        Some(motion.rows)
    }

    /// The heights at which rows of print are seen, and how far from level each is.
    fn rows_of_print(&self, marks: &[Point], factor: f32) -> Vec<(f32, f32)> {
        let part = (self.to - self.from) / (BANDS + 1) as f32;
        (0..BANDS)
            .into_par_iter()
            .filter_map(|band| {
                let from = self.from + part * band as f32;
                let within: Vec<Point> = marks
                    .iter()
                    .copied()
                    .filter(|&p| (from..from + 2.0 * part).contains(&self.on_sheet(p).y))
                    .collect();
                Some((middle(&within), self.level_of_print(&within, factor)?))
            })
            .collect()
    }

    /// How far a line on the sheet, seen at these places, is from level, in radians.
    fn slant(&self, line: &[Point]) -> f32 {
        slope(line.iter().map(|&p| (p.x, self.on_sheet(p).y))).atan()
    }

    /// How far from level rows of print run that these marks belong to, in radians, when they do.
    fn level_of_print(&self, marks: &[Point], factor: f32) -> Option<f32> {
        if marks.len() < FEW {
            return None;
        }
        let places: Vec<Point> = marks
            .iter()
            .map(|&p| point(p.x, self.on_sheet(p).y))
            .collect();
        let sharp = |degrees: f32| {
            let slope = degrees.to_radians().tan();
            // Far enough from zero that nothing falls below it.
            let lift = places[0].x.max(1.0) * 4.0;
            sharpness(
                places
                    .iter()
                    .map(|p| (p.y - self.from - p.x * slope + lift) * factor),
            )
        };
        let count = (ASTRAY / 0.1) as i32;
        let all: Vec<(f32, f32)> = (-count..=count)
            .into_par_iter()
            .map(|i| (i as f32 * 0.1, sharp(i as f32 * 0.1)))
            .collect();
        let most = |a: &(f32, f32), b: &(f32, f32)| a.1.total_cmp(&b.1);
        let best = all.iter().copied().max_by(most)?;
        let mut others: Vec<f32> = all.iter().map(|a| a.1).collect();
        others.sort_by(f32::total_cmp);
        let next = all
            .iter()
            .filter(|a| (a.0 - best.0).abs() > 1.0)
            .map(|a| a.1);
        let next = next.fold(0.0, f32::max);
        if best.1 < others[others.len() / 2] * CLEARLY
            || best.1 < next * 1.3
            || best.0.abs() > ASTRAY - 0.3
        {
            return None;
        }
        let fine = (-5..=5).map(|i| best.0 + i as f32 * 0.02);
        let fine = fine.map(|d| (d, sharp(d))).max_by(most)?;
        Some(fine.0.to_radians())
    }

    /// Where in the scan each pixel of a column of the flat page is seen, `share` of the way from
    /// the left side to the right one: the height of each.
    fn column(&self, share: f32) -> Vec<f32> {
        let height = self.size.1 as usize;
        let stretch = (self.to - self.from) / height as f32;
        let along = |i: usize| {
            let row = self.rows[i];
            let from_middle = (share - 0.5) * (row.right - row.left);
            self.along[i] - from_middle * row.turn.sin()
        };
        let (mut i, mut a, mut b) = (0, along(0), along(1));
        (0..height)
            .map(|y| {
                let wanted = self.from + (y as f32 + 0.5) * stretch;
                while b < wanted && i + 2 < self.rows.len() {
                    i += 1;
                    (a, b) = (b, along(i + 1));
                }
                self.first + 0.5 + i as f32 + (wanted - a) / (b - a).max(0.05)
            })
            .collect()
    }

    /// The heights of all columns that are worked out.
    fn columns(&self) -> Vec<Vec<f32>> {
        (0..=COLUMNS)
            .into_par_iter()
            .map(|k| self.column(k as f32 / COLUMNS as f32))
            .collect()
    }

    fn place(&self, columns: &[Vec<f32>], x: usize, y: usize) -> Point {
        let share = (x as f32 + 0.5) / self.size.0 as f32;
        let k = (share * COLUMNS as f32) as usize;
        let part = share * COLUMNS as f32 - k as f32;
        let (a, b) = (columns[k][y], columns[k + 1][y]);
        let at = a + (b - a) * part;
        let (row, _) = self.row(at);
        point(row.left + share * (row.right - row.left), at)
    }

    /// The places of the scan that the pixels of the flat page are taken from.
    pub fn places(&self) -> (u32, u32, impl Fn(u32, u32) -> Point) {
        let columns = self.columns();
        let place = move |x: u32, y: u32| self.place(&columns, x as usize, y as usize);
        (self.size.0, self.size.1, place)
    }

    fn flatten(&self, image: &RgbImage) -> RgbImage {
        let columns = self.columns();
        warp::resample_rows(image, self.size, [255; 3], |y| {
            let columns = &columns;
            move |x| {
                let p = self.place(columns, x, y);
                (p.x - 0.5, p.y - 0.5)
            }
        })
    }
}

fn bounds(quad: &Quad) -> ([f32; 2], [f32; 2]) {
    let of = |pick: fn(Point) -> f32| {
        let v = quad.0.map(pick);
        [
            v.into_iter().fold(f32::MAX, f32::min),
            v.into_iter().fold(f32::MIN, f32::max),
        ]
    };
    (of(|p| p.x), of(|p| p.y))
}

/// A bent side measured again on the full picture, where an edge is sharp.
fn closer(gray: &GrayImage, side: &Curve, inward: f32, factor: f32) -> Option<Curve> {
    let reach = (2.5 / factor).ceil() as i32 + 3;
    let steps: Vec<(f32, f32)> = (0..ROWS)
        .filter_map(|i| {
            let y = gray.height() as f32 * (i as f32 + 0.5) / ROWS as f32;
            let x = side.v(y);
            let off = find::edge_at(gray, point(x, y), point(inward, 0.0), reach, false)?;
            Some((y, x + off * inward))
        })
        .collect();
    // Beyond what is seen it runs on as it did.
    let (first, last) = (steps.first()?.0, steps.last()?.0);
    let rows = (0..ROWS).map(|i| gray.height() as f32 * (i as f32 + 0.5) / ROWS as f32);
    let unseen = rows.filter(|y| *y < first || *y > last);
    let all: Vec<(f32, f32)> = steps
        .iter()
        .copied()
        .chain(unseen.map(|y| (y, side.v(y))))
        .collect();
    let curve = Curve::fit(&all, |y| side.v(y), reach as f32, NEAR + 1.0)?;
    (curve.support(&steps, NEAR + 1.0) >= 0.5).then_some(curve)
}

/// The places on the first or last edge of the sheet, near the line from `a` to `b`, that are in
/// the picture. None when they do not make up an edge.
fn ends_seen(gray: &GrayImage, a: Point, b: Point, inward: f32) -> Vec<Point> {
    let reach = (a.distance(b) * 0.01) as i32 + 6;
    let steps: Vec<(f32, f32)> = (0..ROWS / 2)
        .filter_map(|i| {
            let part = 0.02 + 0.96 * i as f32 / (ROWS / 2) as f32;
            let at = point(a.x + (b.x - a.x) * part, a.y + (b.y - a.y) * part);
            let off = find::edge_at(gray, at, point(0.0, inward), reach, true)?;
            Some((at.x, at.y + off * inward))
        })
        .collect();
    let near = reach as f32 / 3.0;
    let line = find::fit_line(&steps, b.x - a.x, near).filter(|l| l.support >= 0.7);
    let Some(line) = line else {
        return Vec::new();
    };
    let on = |p: &&(f32, f32)| (p.1 - line.slope * p.0 - line.start).abs() < near;
    let seen: Vec<Point> = steps.iter().filter(on).map(|p| point(p.0, p.1)).collect();
    if seen.len() < ROWS / 8 {
        Vec::new()
    } else {
        seen
    }
}

/// The middle height of some places.
fn middle(places: &[Point]) -> f32 {
    places.iter().map(|p| p.y).sum::<f32>() / places.len().max(1) as f32
}

/// The rows of print that agree with the one before or after them, where there is one.
fn likely(rows: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let agree = |a: usize, b: usize| {
        let other = rows.get(b);
        other.is_some_and(|b| (rows[a].1 - b.1).abs() < JUMP.to_radians())
    };
    (0..rows.len())
        .filter(|&i| agree(i, i + 1) || agree(i, i.wrapping_sub(1)))
        .map(|i| rows[i])
        .collect()
}

/// The value at `at` between the nearest of `known`, which are in order.
fn between(known: &[(f32, f32)], at: f32) -> f32 {
    let i = known.partition_point(|k| k.0 <= at);
    match (i.checked_sub(1).map(|i| known[i]), known.get(i)) {
        (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (at - a.0) / (b.0 - a.0).max(1.0),
        (Some(a), None) => a.1,
        (None, Some(b)) => b.1,
        (None, None) => 0.0,
    }
}

/// Takes for sliding what would be a turn to and fro: a sheet turns from what it is at its first
/// row to what it is at its last.
fn one_way(rows: &mut [Row]) {
    let share = rows.len() / 25 + 1;
    let mean = |rows: &[Row]| rows.iter().map(|r| r.turn).sum::<f32>() / rows.len() as f32;
    let (start, end) = (mean(&rows[..share]), mean(&rows[rows.len() - share..]));
    for row in rows {
        row.turn = row.turn.clamp(start.min(end), start.max(end));
    }
}

/// The slope of the straight line nearest to all points.
fn slope(points: impl Iterator<Item = (f32, f32)> + Clone) -> f32 {
    let count = points.clone().count().max(1) as f32;
    let sum = points
        .clone()
        .fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
    let (x, y) = (sum.0 / count, sum.1 / count);
    let (top, under) = points.fold((0.0, 1e-3), |s, p| {
        (s.0 + (p.0 - x) * (p.1 - y), s.1 + (p.0 - x) * (p.0 - x))
    });
    top / under
}

/// How sharply marks at these places across them fall into rows.
fn sharpness(places: impl Iterator<Item = f32>) -> f32 {
    let mut bins: Vec<f32> = Vec::new();
    for at in places {
        let at = at.max(0.0);
        let (i, part) = (at as usize, at.fract());
        if bins.len() < i + 2 {
            bins.resize(i + 2, 0.0);
        }
        bins[i] += 1.0 - part;
        bins[i + 1] += part;
    }
    bins.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum()
}

/// The part of `image` inside `corners`, laid flat, with a turn on the way undone. `None` for
/// corners that do not outline a page.
pub fn flatten(image: &RgbImage, corners: &Quad) -> Option<RgbImage> {
    let (w, h) = corners.flat_size();
    let fits = w >= 16 && h >= 16 && w <= warp::MOST && h <= warp::MOST;
    let motion = if fits {
        Motion::of(image, corners)
    } else {
        None
    };
    match motion {
        Some(motion) => Some(motion.flatten(image)),
        None => warp::flatten(image, corners),
    }
}
