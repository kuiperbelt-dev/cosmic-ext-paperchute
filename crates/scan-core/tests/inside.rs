//! Sheets whose edges show no even step in brightness, told from the scanner's dark inside by
//! their colors.

use image::{Rgb, RgbImage};
use scan_core::edit::{Page, Shape};
use scan_core::geom::{Quad, point};
use scan_core::testpage::Rng;
use scan_core::turned::Motion;

/// The inside of a feeder, a little blue, with short bright marks down its left side.
fn inside(x: u32, y: u32, rng: &mut Rng) -> [f32; 3] {
    let mark = (40..60).contains(&x) && y % 95 < 24 && (y % 95 + 3 * (x - 40)) % 60 < 5;
    let level = if mark {
        120.0
    } else {
        (rng.unit() - 0.5) * 9.0
    };
    [17.0 + level, 24.0 + level, 31.0 + level]
}

/// A sheet 560 pixels wide from x = 200 on, which runs off the top and the bottom of the picture
/// and leans 10 pixels to the right on its way down.
fn scan(color: impl Fn(u32, u32) -> [f32; 3]) -> RgbImage {
    let mut rng = Rng::new(7);
    RgbImage::from_fn(1700, 1100, |x, y| {
        let left = 200.0 + y as f32 / 110.0;
        let across = x as f32 + 0.5 - left;
        let level = if (0.0..560.0).contains(&across) {
            color(across as u32, y)
        } else {
            inside(x, y, &mut rng)
        };
        Rgb(level.map(|v| v.clamp(0.0, 255.0) as u8))
    })
}

/// Bank note like: white, then small figures in many colors to the very edge, some as dark as
/// the inside.
fn colorful(x: u32, y: u32) -> [f32; 3] {
    const INKS: [[f32; 3]; 6] = [
        [96.0, 60.0, 92.0],
        [238.0, 120.0, 96.0],
        [130.0, 205.0, 200.0],
        [40.0, 34.0, 44.0],
        [236.0, 214.0, 160.0],
        [150.0, 70.0, 60.0],
    ];
    if y < 260 {
        return [246.0, 245.0, 242.0];
    }
    INKS[((x / 7 + 3 * (y / 9) + (x / 23) * (y / 31)) % 6) as usize]
}

fn cropped(scan: RgbImage) -> Option<Quad> {
    let mut page = Page::new(scan, 200);
    let judged = page.automatic(None);
    match page.edit().shape {
        Shape::Corners(quad) if judged.cropped => Some(quad),
        _ => None,
    }
}

/// The sides lie within 4 pixels of the sheet's own, at the top and the bottom of the picture.
fn assert_sides(name: &str, scan: RgbImage) {
    let quad = cropped(scan).unwrap_or_else(|| panic!("{name}: not cropped"));
    let [a, b, c, d] = quad.0;
    let at = |p: scan_core::geom::Point, q: scan_core::geom::Point, y: f32| {
        p.x + (q.x - p.x) * (y - p.y) / (q.y - p.y)
    };
    for (y, left) in [(0.0, 200.0), (1100.0, 210.0)] {
        let (l, r) = (at(a, d, y), at(b, c, y));
        assert!((l - left).abs() < 4.0, "{name}: left {l} at {y}, {quad:?}");
        assert!(
            (r - left - 560.0).abs() < 4.0,
            "{name}: right {r} at {y}, {quad:?}"
        );
    }
    // Nothing is cut off where the sheet leaves the picture.
    assert!(
        a.y.max(b.y) < 4.0 && c.y.min(d.y) > 1096.0,
        "{name}: {quad:?}"
    );
}

#[test]
fn a_colorful_sheet_that_runs_off_the_picture_is_cropped_to_its_sides() {
    assert_sides("colorful", scan(colorful));
}

/// Hardly brighter than the inside, but of another color.
#[test]
fn a_dark_blue_sheet_is_found_by_its_color() {
    assert_sides("dark blue", scan(|_, _| [18.0, 25.0, 74.0]));
}

#[test]
fn a_sheet_of_the_insides_own_color_is_left_whole() {
    let mut like = Rng::new(3);
    let noise: Vec<f32> = (0..560 * 1100).map(|_| (like.unit() - 0.5) * 9.0).collect();
    let sheet = |x: u32, y: u32| {
        let n = noise[(y * 560 + x) as usize];
        [24.0 + n, 30.0 + n, 37.0 + n]
    };
    assert_eq!(cropped(scan(sheet)), None);
}

/// Print as dark as the inside takes a third of the left side away: where the sheet ends there is
/// not known.
#[test]
fn a_side_that_is_seen_only_in_part_is_not_trusted() {
    let quad = cropped(scan(|x, y| {
        if x < 120 && (380..750).contains(&y) {
            [17.0, 24.0, 31.0]
        } else {
            colorful(x, y)
        }
    }));
    assert!(quad.is_none(), "{quad:?}");
}

/// Paper with a ragged side is no sheet with four sides.
#[test]
fn a_shape_without_straight_sides_is_left_whole() {
    let torn = scan(|x, y| {
        let deep = 60.0 + 55.0 * (y as f32 / 70.0).sin();
        if (x as f32) < deep {
            [17.0, 24.0, 31.0]
        } else {
            colorful(x, y)
        }
    });
    let quad = cropped(torn);
    assert!(quad.is_none(), "{quad:?}");
}

#[test]
fn the_sides_of_a_dark_blue_sheet_are_followed_as_it_slides() {
    // It slides 14 pixels to the right until row 550, and back.
    let mut rng = Rng::new(9);
    let left = |y: f32| 200.0 + 14.0 * (std::f32::consts::PI * y / 1100.0).sin();
    let picture = RgbImage::from_fn(1700, 1100, |x, y| {
        let across = x as f32 + 0.5 - left(y as f32 + 0.5);
        let level = if (0.0..560.0).contains(&across) {
            // Rows of print between dark blue borders of uneven width.
            let across = across as u32;
            let border = 20 + (y / 8 * 37) % 60;
            if across.min(559 - across) < border {
                [18.0, 25.0, 84.0]
            } else if y % 40 < 7 && across % 30 < 20 {
                [40.0; 3]
            } else {
                [240.0; 3]
            }
        } else {
            inside(x, y, &mut rng)
        };
        Rgb(level.map(|v| v.clamp(0.0, 255.0) as u8))
    });
    let quad = Quad([
        point(200.0, 0.0),
        point(760.0, 0.0),
        point(760.0, 1100.0),
        point(200.0, 1100.0),
    ]);
    let motion = Motion::of(&picture, &quad).expect("bent sides");
    let (w, h, place) = motion.places();
    for part in [0.1, 0.3, 0.5, 0.7, 0.9] {
        let y = (h as f32 * part) as u32;
        let (l, r) = (place(0, y), place(w - 1, y));
        assert!((l.x - left(l.y)).abs() < 3.0, "left {l:?}, {}", left(l.y));
        let truth = left(r.y) + 560.0;
        assert!((r.x - truth).abs() < 3.0, "right {r:?}, {truth}");
    }
}
