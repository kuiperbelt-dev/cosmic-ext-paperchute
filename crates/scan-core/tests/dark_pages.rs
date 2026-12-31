//! Pages as black as the scanner's inside are not cut down to the picture on them, and sheets in
//! the dark are still cropped whatever dust and marks lie beside them.

use image::{Rgb, RgbImage};
use scan_core::edit::{Page, Shape};
use scan_core::geom::Quad;
use scan_core::testpage::Rng;

const WIDTH: u32 = 1700;
const HEIGHT: u32 = 2200;
const BLACK: [f32; 3] = [17.0, 20.0, 24.0];
const LIGHT: [f32; 3] = [235.0; 3];
const BLUE: [f32; 3] = [18.0, 25.0, 80.0];

fn scan(color: impl Fn(u32, u32) -> [f32; 3]) -> RgbImage {
    let mut rng = Rng::new(11);
    RgbImage::from_fn(WIDTH, HEIGHT, |x, y| {
        let noise = (rng.unit() - 0.5) * 7.0;
        Rgb(color(x, y).map(|v| (v + noise).clamp(0.0, 255.0) as u8))
    })
}

fn cropped(scan: RgbImage) -> Option<Quad> {
    let mut page = Page::new(scan, 200);
    let judged = page.automatic(None);
    match page.edit().shape {
        Shape::Corners(quad) if judged.cropped => Some(quad),
        _ => None,
    }
}

fn assert_whole(name: &str, scan: RgbImage) {
    let quad = cropped(scan);
    assert!(quad.is_none(), "{name}: {quad:?}");
}

fn assert_cropped(name: &str, scan: RgbImage, [left, top, right, bottom]: [f32; 4]) {
    let quad = cropped(scan).unwrap_or_else(|| panic!("{name}: not cropped"));
    let truth = [(left, top), (right, top), (right, bottom), (left, bottom)];
    for (p, (x, y)) in quad.0.iter().zip(truth) {
        let near = (p.x - x).abs() < 5.0 && (p.y - y).abs() < 5.0;
        assert!(near, "{name}: {quad:?}");
    }
}

/// Patches in the colors of a photo, some of them dark.
fn photo(x: u32, y: u32) -> [f32; 3] {
    const COLORS: [[f32; 3]; 6] = [
        [96.0, 60.0, 92.0],
        [238.0, 120.0, 96.0],
        [130.0, 205.0, 200.0],
        [60.0, 34.0, 64.0],
        [236.0, 214.0, 160.0],
        [150.0, 70.0, 60.0],
    ];
    COLORS[((x / 40 + 3 * (y / 50) + (x / 130) * (y / 170)) % 6) as usize]
}

fn white(_: u32, _: u32) -> [f32; 3] {
    [240.0; 3]
}

fn blue(_: u32, _: u32) -> [f32; 3] {
    BLUE
}

type Color = fn(u32, u32) -> [f32; 3];
const PANELS: [(&str, Color); 3] = [("photo", photo), ("white", white), ("blue", blue)];

/// Small letters in rows 40 pixels apart: strokes 3 pixels wide and 14 high.
fn letters(x: u32, y: u32) -> bool {
    y % 40 < 14 && x % 12 < 3 && !(x / 12 * 7 + y / 40 * 5).is_multiple_of(9)
}

fn within(x: u32, y: u32, [left, top, right, bottom]: [u32; 4]) -> bool {
    (left..right).contains(&x) && (top..bottom).contains(&y)
}

const PANEL: [u32; 4] = [300, 250, 1400, 1300];

/// A black page over the whole scan with a panel on it, and light print in `print`.
fn black_page(panel: Color, print: [u32; 4]) -> RgbImage {
    scan(|x, y| {
        if within(x, y, PANEL) {
            panel(x, y)
        } else if within(x, y, print) && letters(x, y) {
            LIGHT
        } else {
            BLACK
        }
    })
}

#[test]
fn a_black_page_with_a_picture_and_print_is_left_whole() {
    for (name, panel) in PANELS {
        let below = [200, 1450, 1500, 2000];
        assert_whole(&format!("{name}, print below"), black_page(panel, below));
        // One line, 25 millimeters long.
        let line = [900, 1400, 1100, 1420];
        assert_whole(&format!("{name}, one line"), black_page(panel, line));
        // A narrow column beside the picture, 15 millimeters wide.
        let column = [1450, 300, 1570, 1200];
        assert_whole(&format!("{name}, a column"), black_page(panel, column));
    }
}

/// Nothing but its place tells it from a sheet: a feeder begins to scan where the sheet begins.
#[test]
fn a_black_page_with_a_colored_panel_far_down_is_left_whole() {
    assert_whole("blue", black_page(blue, [0; 4]));
}

#[test]
fn a_blue_sheet_that_begins_where_the_scan_does_is_cropped() {
    let sheet = scan(|x, y| {
        if within(x, y, [300, 40, 1400, 1300]) {
            BLUE
        } else {
            BLACK
        }
    });
    assert_cropped("blue", sheet, [300.0, 40.0, 1400.0, 1300.0]);
}

#[test]
fn a_sheet_with_a_black_foot_and_print_on_it_is_left_whole() {
    for (name, panel) in PANELS {
        let sheet = scan(|x, y| {
            if within(x, y, [200, 40, 1450, 1500]) {
                panel(x, y)
            } else if within(x, y, [300, 1550, 1350, 1850]) && letters(x, y) {
                LIGHT
            } else {
                BLACK
            }
        });
        assert_whole(name, sheet);
    }
}

/// Its own black is hardly another one than the inside's.
#[test]
fn a_black_page_smaller_than_the_bed_keeps_its_print() {
    for (name, panel) in PANELS {
        let page = scan(|x, y| {
            if !within(x, y, [150, 30, 1300, 1800]) {
                BLACK
            } else if within(x, y, [300, 250, 1150, 1100]) {
                panel(x, y)
            } else if within(x, y, [300, 1300, 1150, 1600]) && letters(x, y) {
                LIGHT
            } else {
                [22.0, 25.0, 29.0]
            }
        });
        assert_whole(name, page);
    }
}

/// Marks along the left side that come again every 180 pixels, a streak, and dust all over.
#[test]
fn marks_streaks_and_dust_of_the_inside_are_no_print() {
    let mut rng = Rng::new(5);
    let dust: Vec<(u32, u32)> = (0..60)
        .map(|_| {
            let at = |to: u32, rng: &mut Rng| rng.below(to as usize) as u32;
            (at(WIDTH, &mut rng), at(HEIGHT, &mut rng))
        })
        .collect();
    for (name, panel) in PANELS {
        let sheet = scan(|x, y| {
            let mark = within(x, y % 180, [20, 60, 90, 76]) && (x + 2 * (y % 180)) % 12 < 4;
            let speck = dust
                .iter()
                .any(|d| within(x, y, [d.0, d.1, d.0 + 5, d.1 + 5]));
            if within(x, y, [300, 40, 1400, 1300]) {
                panel(x, y)
            } else if mark || speck || (1500..1504).contains(&x) {
                [140.0; 3]
            } else {
                BLACK
            }
        });
        assert_cropped(name, sheet, [300.0, 40.0, 1400.0, 1300.0]);
    }
}

/// It slides 50 pixels to the right until the middle, and back: its right side reaches that far
/// beyond the straight line between its corners.
#[test]
fn the_bent_side_of_a_sheet_is_no_print() {
    let sheet = scan(|x, y| {
        let part = (y as f32 - 40.0) / 1200.0;
        let slid = 50.0 * (std::f32::consts::PI * part).sin();
        if (0.0..1.0).contains(&part) && (300.0..1300.0).contains(&(x as f32 - slid)) {
            white(x, y)
        } else {
            BLACK
        }
    });
    assert_cropped("bent", sheet, [300.0, 40.0, 1300.0, 1240.0]);
}
