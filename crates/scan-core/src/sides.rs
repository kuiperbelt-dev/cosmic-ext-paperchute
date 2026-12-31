//! The two sides of one sheet, read in one pass: they have one size, and the back shows the
//! sheet mirrored. So a side whose edges are not all seen takes them from the other.

use crate::geom::{Point, Quad, point};
use crate::strip::Strip;

/// How far a side's own edge may lie from where the other side puts it, in pixels at 300 dpi.
const NEAR: f32 = 100.0;

/// An edge closer than this to the side of the scan is not seen: the picture ends there.
const BORDER: f32 = 4.0;

/// Where the sheet lies on the weak side, from where it lies on the good one. `width` is the
/// width of both scans. `own` is what was seen of the weak side, with the columns `strip` took:
/// its edges away from the strip and its top say where the sheet is, the good side how large.
pub fn borrow(good: Quad, width: u32, own: Option<Quad>, strip: Strip) -> Quad {
    let w = width as f32;
    let flip = |p: Point| point(w - p.x, p.y);
    let [tl, tr, br, bl] = good.0;
    let mirrored = [flip(tr), flip(tl), flip(bl), flip(br)];
    let Some(own) = own else {
        return Quad(mirrored);
    };
    let mid = |a: f32, b: f32| (a + b) / 2.0;
    let right = |q: &[Point; 4]| mid(q[1].x, q[2].x);
    let left = |q: &[Point; 4]| mid(q[0].x, q[3].x);
    let top = |q: &[Point; 4]| mid(q[0].y, q[1].y);
    let near = |d: f32| if d.abs() <= NEAR { d } else { 0.0 };
    let seen = |x: f32| x > BORDER && x < w - BORDER;
    let [a, b, c, d] = own.0;
    let dx = match (strip.left > 0, strip.right > 0) {
        (true, false) if seen(b.x) && seen(c.x) => right(&own.0) - right(&mirrored),
        (false, true) if seen(a.x) && seen(d.x) => left(&own.0) - left(&mirrored),
        _ => 0.0,
    };
    let (dx, dy) = (near(dx), near(top(&own.0) - top(&mirrored)));
    Quad(mirrored.map(|p| point(p.x + dx, p.y + dy)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(c: [(f32, f32); 4]) -> Quad {
        Quad(c.map(|(x, y)| point(x, y)))
    }

    #[test]
    fn the_back_mirrored_gives_the_front() {
        let back = quad([(40.0, 0.0), (2500.0, 2.0), (2510.0, 3360.0), (50.0, 3358.0)]);
        let front = borrow(back, 2539, None, Strip::default());
        assert_eq!(
            front,
            quad([(39.0, 2.0), (2499.0, 0.0), (2489.0, 3358.0), (29.0, 3360.0)])
        );
    }

    #[test]
    fn a_side_that_ends_where_the_picture_does_places_nothing() {
        let back = quad([(36.0, 0.0), (2503.0, 0.0), (2503.0, 3380.0), (36.0, 3380.0)]);
        let own = quad([
            (192.0, 0.0),
            (2538.0, 0.0),
            (2538.0, 3400.0),
            (192.0, 3400.0),
        ]);
        let strip = Strip {
            left: 192,
            right: 0,
        };
        let front = borrow(back, 2539, Some(own), strip);
        assert_eq!((front.0[0].x, front.0[1].x), (36.0, 2503.0));
    }

    #[test]
    fn a_stripped_side_is_placed_by_the_edges_it_shows() {
        let back = quad([(39.0, 0.0), (2509.0, 0.0), (2509.0, 3360.0), (39.0, 3360.0)]);
        // Seen on the front: cut at the strip, its right edge at 2505 and its top at 8.
        let own = quad([
            (192.0, 8.0),
            (2505.0, 8.0),
            (2505.0, 3300.0),
            (192.0, 3300.0),
        ]);
        let strip = Strip {
            left: 191,
            right: 0,
        };
        let front = borrow(back, 2539, Some(own), strip);
        assert_eq!(
            front,
            quad([(35.0, 8.0), (2505.0, 8.0), (2505.0, 3368.0), (35.0, 3368.0)])
        );
        // An edge far from where the back has it is not the sheet's.
        let wild = quad([
            (192.0, 0.0),
            (1500.0, 0.0),
            (1500.0, 3360.0),
            (192.0, 3360.0),
        ]);
        let front = borrow(back, 2539, Some(wild), strip);
        assert_eq!(front.0[1].x, 2500.0);
    }
}
