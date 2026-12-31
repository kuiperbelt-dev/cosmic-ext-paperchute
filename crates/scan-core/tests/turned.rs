//! Sheets that turn, slide or change speed while a feeder pulls them through.

use image::{GrayImage, RgbImage, imageops};
use scan_core::edit::{Page, PageEdit, Shape};
use scan_core::export;
use scan_core::geom::{Quad, point};
use scan_core::look::{Look, Mode, Picture};
use scan_core::ocr::Tesseract;
use scan_core::testpage::{Feed, Lid, Made, Ruled, Slip, Spec, make};
use scan_core::{turned, warp};

/// Writing paper 120 x 170 mm, near no common size, in the middle of a dark inside at 200 dpi.
fn lined() -> Spec {
    Spec {
        dpi: 200,
        lid: Lid::Dark,
        paper_mm: (120.0, 170.0),
        shading: 0.02,
        ruled: Some(Ruled::Lined),
        feed: Some(Feed {
            across: 0.5,
            lead_mm: 4.0,
            trail_mm: 3.0,
            ..Feed::default()
        }),
        ..Spec::default()
    }
}

fn moving(slip: Slip, change: impl Fn(&mut Spec, &mut Feed)) -> Spec {
    let mut spec = lined();
    let mut feed = Feed {
        slip,
        ..spec.feed.unwrap()
    };
    change(&mut spec, &mut feed);
    spec.feed = Some(feed);
    spec
}

/// A turn by so many degrees over the middle of the sheet's length.
fn turning(degrees: f32) -> Slip {
    Slip {
        turn: degrees,
        from: 0.2,
        to: 0.8,
        ..Slip::default()
    }
}

/// The page as it is kept: scans are stored as JPEG.
fn scanned(made: &Made, dpi: u32) -> Page {
    let bytes = export::jpeg(&Picture::Color(made.image.clone()), dpi, 92).unwrap();
    let kept = image::load_from_memory(&bytes).unwrap().into_rgb8();
    Page::new(kept, dpi)
}

fn corners(page: &Page) -> Quad {
    match page.edit().shape {
        Shape::Corners(quad) => quad,
        other => panic!("no outline: {other:?}"),
    }
}

/// How far the rules of a sheet of writing paper stray from level, in pixels: each is followed
/// from the middle of the page to both sides. The worst rule counts, from its highest to its
/// lowest place.
fn stray(page: &RgbImage) -> f32 {
    let gray: GrayImage = imageops::grayscale(page);
    let (w, h) = (gray.width() as i32, gray.height() as i32);
    let level = |x: i32, y: i32| -> i32 {
        (-2..=2)
            .map(|d| gray.get_pixel((x + d) as u32, y as u32).0[0] as i32)
            .sum()
    };
    let darkest = |x: i32, near: i32, reach: i32| {
        (near - reach..=near + reach)
            .filter(|y| (0..h).contains(y))
            .min_by_key(|&y| level(x, y))
            .unwrap()
    };
    let mut worst = 0;
    let mut rules = 0;
    let mut y = h / 10;
    while y < h * 9 / 10 {
        let at = darkest(w / 2, y, 12);
        let paper = level(w / 2, (at + 12).min(h - 1));
        if at.abs_diff(y) == 12 || paper - level(w / 2, at) < 60 {
            y += 6;
            continue;
        }
        let (mut least, mut most) = (at, at);
        for step in [-6, 6] {
            let (mut x, mut last) = (w / 2, at);
            while (w / 10..w * 9 / 10).contains(&x) {
                last = darkest(x, last, 2);
                (least, most) = (least.min(last), most.max(last));
                x += step;
            }
        }
        worst = worst.max(most - least);
        rules += 1;
        y = at + 20;
    }
    assert!(rules >= 8, "{rules} rules seen");
    worst as f32
}

/// The page comes out with its rules level and as large as the sheet, though laid flat by its
/// corners alone it does not.
fn assert_undone(name: &str, spec: &Spec) {
    let made = make(spec);
    let mut page = scanned(&made, spec.dpi);
    assert!(page.automatic(None).cropped, "{name}: not cropped");
    let crop = corners(&page);
    let flat = warp::flatten(page.original(), &crop).unwrap();
    let before = stray(&flat);
    assert!(before >= 7.0, "{name}: only {before} without undoing");
    page.change(PageEdit {
        look: Look {
            mode: Mode::Color,
            ..Look::default()
        },
        ..page.edit()
    });
    let Picture::Color(out) = page.picture() else {
        panic!("{name}: no color");
    };
    let after = stray(&out);
    assert!(after <= 4.0, "{name}: {after}, {before} without undoing");
    let mm = spec.dpi as f32 / 25.4;
    let (w, h) = (out.width() as f32, out.height() as f32);
    let (paper_w, paper_h) = (spec.paper_mm.0 * mm, spec.paper_mm.1 * mm);
    assert!(
        (w - paper_w).abs() < 8.0 && (h - paper_h).abs() < paper_h * 0.015,
        "{name}: {w} x {h} for {paper_w} x {paper_h}"
    );
}

#[test]
fn a_sheet_that_turns_comes_out_straight() {
    for degrees in [2.5, -2.5, 3.5] {
        assert_undone(
            &format!("in the middle, {degrees}"),
            &moving(turning(degrees), |_, _| {}),
        );
    }
    assert_undone(
        "at the left side",
        &moving(turning(-2.5), |_, f| f.across = 0.0),
    );
    assert_undone(
        "at the right side",
        &moving(turning(2.5), |_, f| f.across = 1.0),
    );
    assert_undone(
        "short",
        &moving(turning(3.0), |s, _| s.paper_mm = (148.0, 105.0)),
    );
}

/// The sides bend as they do for a turn; only the rules tell that it is none.
#[test]
fn a_sheet_that_slides_aside_keeps_its_rules_level() {
    let slip = Slip {
        aside_mm: 3.0,
        from: 0.2,
        to: 0.8,
        ..Slip::default()
    };
    let spec = moving(slip, |_, _| {});
    let mut page = scanned(&make(&spec), spec.dpi);
    assert!(page.automatic(None).cropped);
    let crop = corners(&page);
    let out = turned::flatten(page.original(), &crop).unwrap();
    assert!(stray(&out) <= 4.0, "{}", stray(&out));
    // The left side of the page is the sheet's: 600 pixels down, halfway through, too.
    for y in [200, 600, 1100] {
        let edge = out.get_pixel(4, y).0[0];
        assert!(edge > 150, "{edge} at {y}");
    }
}

/// 127 x 175 mm is no 5x7 photo, though the corners of a sheet that turned lie 2 % farther apart
/// than it is long.
#[test]
fn a_turn_does_not_make_a_sheet_another_size() {
    let spec = moving(turning(2.5), |s, _| s.paper_mm = (127.0, 175.0));
    let mut page = scanned(&make(&spec), spec.dpi);
    assert!(page.automatic(None).cropped);
    assert_eq!(page.edit().fit, None);
}

/// Corners that were moved off the sheet's own are taken as they are.
#[test]
fn corners_moved_by_hand_win() {
    let spec = moving(turning(2.5), |_, _| {});
    let mut page = scanned(&make(&spec), spec.dpi);
    page.automatic(None);
    let mut moved = corners(&page);
    assert!(turned::flatten(page.original(), &moved) != warp::flatten(page.original(), &moved));
    moved.0[0] = point(moved.0[0].x + 60.0, moved.0[0].y + 40.0);
    assert!(turned::flatten(page.original(), &moved) == warp::flatten(page.original(), &moved));
}

#[test]
fn a_sheet_that_turned_is_set_upright() {
    let spec = moving(turning(2.5), |s, _| {
        (s.ruled, s.quarter, s.dpi) = (None, 1, 300);
    });
    let mut page = scanned(&make(&spec), spec.dpi);
    let judged = page.automatic(Some(&Tesseract::default()));
    assert!(judged.cropped && judged.upright_known, "{judged:?}");
    // It lies a quarter clockwise and needs three more.
    assert_eq!(page.edit().turn, 3);
}

/// In the dark, a shape without four sides is not a page, and the slant of its rim no angle of
/// print.
#[test]
fn no_outline_in_the_dark_is_no_reason_to_turn_the_scan() {
    let scan = RgbImage::from_fn(1600, 2000, |x, y| {
        let (x, y) = (x as f32, y as f32);
        // A bright piece with a slanted top and a torn right side, and rows of print 3 degrees
        // from level.
        let torn = 1200.0 + 160.0 * (y / 90.0).sin() - y * 0.3;
        let on = x > 200.0 + y * 0.25 && x < torn && y > 300.0 + x * 0.3 && y < 1700.0;
        let row = (y - x * 0.0524).rem_euclid(50.0) < 9.0 && x.rem_euclid(60.0) < 45.0;
        let level = if !on {
            22
        } else if row {
            60
        } else {
            235
        };
        image::Rgb([level; 3])
    });
    let mut page = Page::new(scan, 200);
    let judged = page.automatic(None);
    assert!(!judged.cropped, "{judged:?}");
    assert_eq!(page.edit().shape, Shape::AsScanned);
}
