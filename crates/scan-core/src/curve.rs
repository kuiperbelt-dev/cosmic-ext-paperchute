//! Smooth curves through scattered steps, for the sides of a sheet that turned on its way.

/// Nodes of a curve. Between them it runs straight.
const NODES: usize = 49;
/// How stiff a curve is: bends shorter than about a third of its length are smoothed away.
const STIFF: f64 = 25.0;

/// A side of a sheet: how far `v` it lies at every place `u` along it.
#[derive(Debug, Clone)]
pub(crate) struct Curve {
    from: f32,
    /// Distance between two nodes.
    step: f32,
    at: Vec<f32>,
}

impl Curve {
    /// The smooth curve through the `points` near the line `base`. Those farther from it than
    /// `wide` are left out, and in the end those farther than `near` from the curve.
    pub(crate) fn fit(
        points: &[(f32, f32)],
        base: impl Fn(f32) -> f32,
        wide: f32,
        near: f32,
    ) -> Option<Curve> {
        let close: Vec<(f32, f32)> = points
            .iter()
            .map(|&(u, v)| (u, v - base(u)))
            .filter(|p| p.1.abs() < wide)
            .collect();
        if close.len() < 12 {
            return None;
        }
        let from = close.iter().fold(f32::MAX, |m, p| m.min(p.0));
        let to = close.iter().fold(f32::MIN, |m, p| m.max(p.0));
        let mut curve = Curve {
            from,
            step: ((to - from) / (NODES - 1) as f32).max(1e-3),
            at: vec![0.0; NODES],
        };
        for reach in [wide, wide, wide / 2.0, near * 2.0, near, near, near] {
            curve = curve.bent_to(&close, reach)?;
        }
        for (i, v) in curve.at.iter_mut().enumerate() {
            *v += base(curve.from + i as f32 * curve.step);
        }
        Some(curve)
    }

    /// The stiff curve nearest to the points, each counting less the farther it is from this one
    /// and not at all beyond `reach`.
    fn bent_to(&self, points: &[(f32, f32)], reach: f32) -> Option<Curve> {
        let n = self.at.len();
        let mut m = vec![vec![0f64; n + 1]; n];
        let mut total = 0.0;
        for &(u, v) in points {
            let off = (v - self.v(u)) / reach;
            if off.abs() >= 1.0 {
                continue;
            }
            let weight = ((1.0 - off * off) * (1.0 - off * off)) as f64;
            let at = ((u - self.from) / self.step).clamp(0.0, n as f32 - 1.001);
            let (i, part) = (at as usize, at.fract() as f64);
            for (a, share) in [(i, 1.0 - part), (i + 1, part)] {
                for (b, other) in [(i, 1.0 - part), (i + 1, part)] {
                    m[a][b] += weight * share * other;
                }
                m[a][n] += weight * share * v as f64;
            }
            total += weight;
        }
        if total < 6.0 {
            return None;
        }
        let stiff = STIFF * total / n as f64;
        for i in 1..n - 1 {
            for (a, x) in [(i - 1, 1.0), (i, -2.0), (i + 1, 1.0)] {
                for (b, y) in [(i - 1, 1.0), (i, -2.0), (i + 1, 1.0)] {
                    m[a][b] += stiff * x * y;
                }
            }
        }
        // Only neighbors two apart are tied together.
        for i in 0..n {
            if m[i][i].abs() < 1e-9 {
                return None;
            }
            for k in i + 1..(i + 3).min(n) {
                let share = m[k][i] / m[i][i];
                for c in (i..(i + 3).min(n)).chain([n]) {
                    m[k][c] -= share * m[i][c];
                }
            }
        }
        let mut at = vec![0f32; n];
        for i in (0..n).rev() {
            let known: f64 = (i + 1..(i + 3).min(n))
                .map(|k| m[i][k] * at[k] as f64)
                .sum();
            at[i] = ((m[i][n] - known) / m[i][i]) as f32;
        }
        Some(Curve { at, ..*self })
    }

    /// Where the curve lies at `u`. Beyond its ends it runs on straight.
    pub(crate) fn v(&self, u: f32) -> f32 {
        let at = (u - self.from) / self.step;
        let i = (at.max(0.0) as usize).min(self.at.len() - 2);
        self.at[i] + (self.at[i + 1] - self.at[i]) * (at - i as f32)
    }

    /// The straight line nearest to it, as slope and start.
    pub(crate) fn line(&self) -> (f32, f32) {
        let n = self.at.len() as f32;
        let mid = (n - 1.0) / 2.0;
        let mean = self.at.iter().sum::<f32>() / n;
        let (mut top, mut under) = (0.0, 0.0);
        for (i, v) in self.at.iter().enumerate() {
            top += (i as f32 - mid) * (v - mean);
            under += (i as f32 - mid) * (i as f32 - mid);
        }
        let slope = top / under / self.step;
        (slope, mean - slope * (self.from + mid * self.step))
    }

    /// The least and the most that it runs aside, as slopes without their sign.
    pub(crate) fn steepness(&self) -> (f32, f32) {
        let slopes = self
            .at
            .windows(2)
            .map(|v| ((v[1] - v[0]) / self.step).abs());
        slopes.fold((f32::MAX, 0.0), |m, s| (m.0.min(s), m.1.max(s)))
    }

    /// How far it strays from that line at most.
    pub(crate) fn bow(&self) -> f32 {
        let (slope, start) = self.line();
        (0..self.at.len())
            .map(|i| (self.at[i] - slope * (self.from + i as f32 * self.step) - start).abs())
            .fold(0.0, f32::max)
    }

    /// How far the ways the two stray from their lines differ at most.
    pub(crate) fn bow_apart(&self, other: &Curve) -> f32 {
        let from = self.from.max(other.from);
        let to = self.end().min(other.end());
        let ((s, a), (t, b)) = (self.line(), other.line());
        (0..=20)
            .map(|i| from + (to - from) * i as f32 / 20.0)
            .map(|u| (self.v(u) - s * u - a - (other.v(u) - t * u - b)).abs())
            .fold(0.0, f32::max)
    }

    fn end(&self) -> f32 {
        self.from + (self.at.len() - 1) as f32 * self.step
    }

    /// Share of the points that lie on it.
    pub(crate) fn support(&self, points: &[(f32, f32)], near: f32) -> f32 {
        let on = points.iter().filter(|p| (p.1 - self.v(p.0)).abs() < near);
        on.count() as f32 / points.len().max(1) as f32
    }

    pub(crate) fn moved(&self, by: f32) -> Curve {
        Curve {
            at: self.at.iter().map(|v| v + by).collect(),
            ..*self
        }
    }

    /// The same curve in a picture `factor` times as large.
    pub(crate) fn scaled(&self, factor: f32) -> Curve {
        Curve {
            from: self.from * factor,
            step: self.step * factor,
            at: self.at.iter().map(|v| v * factor).collect(),
        }
    }
}
