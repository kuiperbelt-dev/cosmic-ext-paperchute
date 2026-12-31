//! A sheet that went through a feeder: the scanner's inside around it, and rows the driver adds
//! below to make up the length that was asked for.

use super::{Lid, Rng, Spec};
use crate::geom::{Point, Quad, point};

/// Where a sheet went through a feeder, and what is around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Feed {
    /// Width and length asked for, in millimeters.
    pub area_mm: (f32, f32),
    /// 0 for a sheet at the left side, 1 for one at the right.
    pub across: f32,
    /// Inside seen before the sheet, in millimeters; below 0 the sheet starts above the picture.
    pub lead_mm: f32,
    /// Inside seen after the sheet, in millimeters.
    pub trail_mm: f32,
    /// The value of every pixel after that, or `None` where the inside goes on to the end.
    pub filler: Option<u8>,
    /// How the sheet moves off its straight way.
    pub slip: Slip,
    /// The inside has a row of short bright marks near its left side.
    pub marks: bool,
}

/// What happens to a sheet while it is fed, between two moments of its passage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slip {
    /// Degrees that it turns, positive clockwise.
    pub turn: f32,
    /// The place across the picture that it turns around, 0 at the left and 1 at the right.
    pub around: f32,
    /// How far it slides to the right, in millimeters.
    pub aside_mm: f32,
    /// How much faster it is fed halfway between the two moments, as a share.
    pub faster: f32,
    /// The two moments, 0 when the sheet's start is scanned and 1 at its end.
    pub from: f32,
    pub to: f32,
}

impl Default for Slip {
    /// None.
    fn default() -> Slip {
        Slip {
            turn: 0.0,
            around: 0.5,
            aside_mm: 0.0,
            faster: 0.0,
            from: 0.0,
            to: 1.0,
        }
    }
}

impl Slip {
    fn any(&self) -> bool {
        self.turn != 0.0 || self.aside_mm != 0.0 || self.faster != 0.0
    }
}

/// Which line of the sheet each row of the picture shows.
pub(super) struct Path {
    /// Rows before the picture's first.
    before: f64,
    /// The place on the sheet of the row's left end, and the sheet's turn in radians.
    rows: Vec<(f64, f64, f64)>,
}

impl Path {
    /// The path of a sheet that would lie at `corners`, turned by `angle` degrees, if it were only
    /// fed. It turns around the column `around`. `None` when nothing else happens to it.
    pub(super) fn new(
        slip: &Slip,
        corners: &Quad,
        angle: f32,
        around: f32,
        mm: f32,
    ) -> Option<Path> {
        if !slip.any() {
            return None;
        }
        let ys = corners.0.map(|p| p.y as f64);
        let first = ys.into_iter().fold(f64::MAX, f64::min);
        let long = ys.into_iter().fold(f64::MIN, f64::max) - first;
        let (from, span) = (
            first + long * slip.from as f64,
            long * (slip.to - slip.from) as f64,
        );
        // Every step is that small a part of a row.
        const PARTS: usize = 4;
        let before = (-first).max(0.0).ceil() + 8.0;
        let count = (before + first + long * 1.5) as usize + 8;
        let mut turn = (angle as f64).to_radians();
        // The place on the sheet of the picture's left end, a row at a time from far above it.
        let origin = corners.0[0];
        let (dx, dy) = (-origin.x as f64, -before + 0.5 - origin.y as f64);
        let (mut s, mut t) = (
            dx * turn.cos() + dy * turn.sin(),
            -dx * turn.sin() + dy * turn.cos(),
        );
        let mut rows = Vec::with_capacity(count);
        for row in 0..count {
            rows.push((s, t, turn));
            for part in 0..PARTS {
                let y = row as f64 - before + 0.5 + (part as f64 + 0.5) / PARTS as f64;
                let at = (y - from) / span;
                // Slow at both ends and twice the mean between them.
                let pace = if (0.0..1.0).contains(&at) {
                    1.0 - (std::f64::consts::TAU * at).cos()
                } else {
                    0.0
                };
                let step = 1.0 / PARTS as f64;
                let turning = (slip.turn as f64).to_radians() * pace / span * step;
                let aside = (slip.aside_mm * mm) as f64 * pace / span * step;
                let fed = step * (1.0 + slip.faster as f64 * pace / 2.0);
                // What the left end passes over, as the sheet slides, is fed and turns.
                let (dx, dy) = (-aside, fed + turning * around as f64);
                s += dx * turn.cos() + dy * turn.sin();
                t += -dx * turn.sin() + dy * turn.cos();
                turn += turning;
            }
        }
        Some(Path { before, rows })
    }

    /// The place on the sheet that the picture shows at `p`.
    pub(super) fn at(&self, p: Point) -> Point {
        let row = (p.y as f64 - 0.5 + self.before).clamp(0.0, self.rows.len() as f64 - 1.001);
        let (i, part) = (row as usize, row.fract());
        let of = |(s, t, turn): (f64, f64, f64)| {
            let x = p.x as f64;
            (s + x * turn.cos(), t - x * turn.sin())
        };
        let (a, b) = (of(self.rows[i]), of(self.rows[i + 1]));
        point(
            (a.0 + (b.0 - a.0) * part) as f32,
            (a.1 + (b.1 - a.1) * part) as f32,
        )
    }

    /// Where the picture shows the place `wanted` of the sheet, which may be outside of it.
    pub(super) fn shows(&self, wanted: Point) -> Point {
        // The row whose line passes nearest.
        let away = |&(s, t, turn): &(f64, f64, f64)| {
            let (ds, dt) = (wanted.x as f64 - s, wanted.y as f64 - t);
            (
                ds * turn.sin() + dt * turn.cos(),
                ds * turn.cos() - dt * turn.sin(),
            )
        };
        let i = (0..self.rows.len() - 1)
            .min_by(|&a, &b| {
                away(&self.rows[a])
                    .0
                    .abs()
                    .total_cmp(&away(&self.rows[b]).0.abs())
            })
            .expect("rows");
        let (off, x) = away(&self.rows[i]);
        point(x as f32, (i as f64 - self.before + 0.5 + off) as f32)
    }
}

impl Default for Feed {
    /// Letter was asked for and a smaller sheet put in at the left.
    fn default() -> Feed {
        Feed {
            area_mm: (215.4, 279.0),
            across: 0.0,
            lead_mm: 0.0,
            trail_mm: 1.0,
            filler: Some(255),
            slip: Slip::default(),
            marks: false,
        }
    }
}

impl Feed {
    /// Where the middle of a sheet goes whose upright bounds are `half` wide and high from there,
    /// all in pixels.
    pub(super) fn middle(&self, half: (f32, f32), width: f32, mm: f32) -> (f32, f32) {
        (
            half.0 + self.across * (width - 2.0 * half.0),
            self.lead_mm * mm + half.1,
        )
    }
}

/// The scanner's inside: how bright each place of it is.
pub(super) struct Inside {
    columns: Vec<f32>,
    rows: Vec<f32>,
    /// Bright specks of dust, a sixth of a millimeter wide.
    dust: Vec<(u32, u32, f32)>,
    speck: u32,
    /// Pixels in a millimeter, when there are marks.
    marks: Option<f32>,
}

impl Inside {
    pub(super) fn new(spec: &Spec, w: u32, h: u32) -> Inside {
        let mut rng = Rng::new(spec.seed ^ 0xfeed);
        if spec.lid == Lid::White {
            return Inside {
                columns: vec![250.0; w as usize],
                rows: vec![0.0; h as usize],
                dust: Vec::new(),
                speck: 0,
                marks: None,
            };
        }
        let ragged = w as f32 * 0.93;
        let columns = (0..w)
            .map(|x| {
                let x = x as f32;
                let streaks = 2.0 * (x * 0.031).sin() + 1.5 * (x * 0.27).sin();
                24.0 + streaks + if x > ragged { 9.0 } else { 0.0 }
            })
            .collect();
        let rows = (0..h).map(|_| rng.normal() * 1.5).collect();
        let dust = (0..40)
            .map(|_| {
                let (x, y) = (rng.below(w as usize) as u32, rng.below(h as usize) as u32);
                (x, y, 60.0 + rng.unit() * 90.0)
            })
            .collect();
        Inside {
            columns,
            rows,
            dust,
            speck: (spec.dpi / 150).max(1),
            marks: spec
                .feed
                .is_some_and(|f| f.marks)
                .then_some(spec.dpi as f32 / 25.4),
        }
    }

    pub(super) fn at(&self, x: u32, y: u32) -> f32 {
        let speck = self
            .dust
            .iter()
            .find(|d| (d.0..d.0 + self.speck).contains(&x) && (d.1..d.1 + self.speck).contains(&y))
            .map_or(0.0, |d| d.2);
        let mark = self.marks.is_some_and(|mm| {
            // Slanted strokes 2.5 mm long, every 8 mm, in two columns.
            let (x, y) = (x as f32 / mm, y as f32 / mm);
            let (at, down) = (y % 8.0, (y % 8.0) * 0.4);
            at < 2.5
                && [3.0, 6.0]
                    .iter()
                    .any(|c| (c + down..c + down + 0.4).contains(&x))
        });
        let mark = if mark { 130.0 } else { 0.0 };
        self.columns[x as usize] + self.rows[y as usize] + speck + mark
    }
}
