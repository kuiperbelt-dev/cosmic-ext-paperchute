//! Points, four-cornered outlines and the projective maps between them.

/// A position in pixels, x to the right and y down.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

pub const fn point(x: f32, y: f32) -> Point {
    Point { x, y }
}

impl Point {
    pub fn distance(self, other: Point) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

/// Four corners: top left, top right, bottom right, bottom left.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Quad(pub [Point; 4]);

impl Quad {
    /// The outline of a whole picture.
    pub fn full(width: u32, height: u32) -> Quad {
        let (w, h) = (width as f32, height as f32);
        Quad([point(0., 0.), point(w, 0.), point(w, h), point(0., h)])
    }

    /// Area enclosed, positive when the corners run clockwise on screen.
    pub fn area(&self) -> f32 {
        (0..4)
            .map(|i| {
                let (a, b) = (self.0[i], self.0[(i + 1) % 4]);
                a.x * b.y - b.x * a.y
            })
            .sum::<f32>()
            / 2.0
    }

    /// Whether the corners form a clockwise outline with no dent and no crossing.
    pub fn is_convex(&self) -> bool {
        (0..4).all(|i| {
            let (a, b, c) = (self.0[i], self.0[(i + 1) % 4], self.0[(i + 2) % 4]);
            (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x) > 0.0
        })
    }

    /// Width and height of the flat page: the longer of each pair of opposite sides.
    pub fn flat_size(&self) -> (u32, u32) {
        let [a, b, c, d] = self.0;
        let w = a.distance(b).max(d.distance(c));
        let h = a.distance(d).max(b.distance(c));
        (w.round().max(1.0) as u32, h.round().max(1.0) as u32)
    }

    /// The turn of the top and bottom edges, in degrees, positive clockwise.
    pub fn angle(&self) -> f32 {
        let [a, b, c, d] = self.0;
        let top = (b.y - a.y).atan2(b.x - a.x);
        let bottom = (c.y - d.y).atan2(c.x - d.x);
        ((top + bottom) / 2.0).to_degrees()
    }

    pub fn scaled(&self, factor: f32) -> Quad {
        Quad(self.0.map(|p| point(p.x * factor, p.y * factor)))
    }
}

/// A projective map of the plane.
#[derive(Debug, Clone, Copy)]
pub struct Homography(pub [f64; 9]);

impl Homography {
    /// The map that carries each corner of `from` onto the same corner of `to`.
    /// `None` when three corners lie on a line.
    pub fn between(from: &Quad, to: &Quad) -> Option<Homography> {
        let mut m = [[0f64; 9]; 8];
        for i in 0..4 {
            let (x, y) = (from.0[i].x as f64, from.0[i].y as f64);
            let (u, v) = (to.0[i].x as f64, to.0[i].y as f64);
            m[2 * i] = [x, y, 1., 0., 0., 0., -u * x, -u * y, u];
            m[2 * i + 1] = [0., 0., 0., x, y, 1., -v * x, -v * y, v];
        }
        for col in 0..8 {
            let pivot = (col..8).max_by(|&a, &b| m[a][col].abs().total_cmp(&m[b][col].abs()))?;
            if m[pivot][col].abs() < 1e-9 {
                return None;
            }
            m.swap(col, pivot);
            for row in 0..8 {
                if row != col {
                    let f = m[row][col] / m[col][col];
                    let pivot_row = m[col];
                    for (value, pivot) in m[row].iter_mut().zip(pivot_row).skip(col) {
                        *value -= f * pivot;
                    }
                }
            }
        }
        let mut h = [1.0; 9];
        for i in 0..8 {
            h[i] = m[i][8] / m[i][i];
        }
        Some(Homography(h))
    }

    pub fn apply(&self, p: Point) -> Point {
        let h = &self.0;
        let (x, y) = (p.x as f64, p.y as f64);
        let w = h[6] * x + h[7] * y + h[8];
        point(
            ((h[0] * x + h[1] * y + h[2]) / w) as f32,
            ((h[3] * x + h[4] * y + h[5]) / w) as f32,
        )
    }
}

/// Where two lines cross, each given by two places on it.
pub(crate) fn crossing(a: (Point, Point), b: (Point, Point)) -> Option<Point> {
    let d = |l: (Point, Point)| point(l.1.x - l.0.x, l.1.y - l.0.y);
    let (r, s) = (d(a), d(b));
    let under = r.x * s.y - r.y * s.x;
    if under.abs() < 1e-6 {
        return None;
    }
    let t = ((b.0.x - a.0.x) * s.y - (b.0.y - a.0.y) * s.x) / under;
    Some(point(a.0.x + r.x * t, a.0.y + r.y * t))
}
