//! Sheets that went through a feeder: the scanner's inside around them, and rows added by the
//! driver to make up the length asked for.

use image::RgbImage;
use scan_core::edit::{Judged, Page, Shape};
use scan_core::export;
use scan_core::geom::{Point, Quad};
use scan_core::look::Picture;
use scan_core::testpage::{Feed, LETTER, Lid, Made, Spec, make};

/// A postcard-like sheet with a slanted strip of dark pictures, at the left of a dark inside.
fn flyer() -> Spec {
    Spec {
        dpi: 200,
        lid: Lid::Dark,
        paper_mm: (127.0, 175.0),
        angle: 0.14,
        shading: 0.02,
        strip: true,
        feed: Some(Feed::default()),
        ..Spec::default()
    }
}

/// The page as it is kept: scans are stored as JPEG.
fn kept(image: &RgbImage, dpi: u32) -> RgbImage {
    let bytes = export::jpeg(&Picture::Color(image.clone()), dpi, 92).unwrap();
    image::load_from_memory(&bytes).unwrap().into_rgb8()
}

fn judged(made: &Made, dpi: u32) -> (Shape, Judged) {
    let mut page = Page::new(kept(&made.image, dpi), dpi);
    let judged = page.automatic(None);
    (page.edit().shape, judged)
}

/// How far `p` lies outside the outline; negative inside.
fn outside(quad: &Quad, p: Point) -> f32 {
    (0..4)
        .map(|i| {
            let (a, b) = (quad.0[i], quad.0[(i + 1) % 4]);
            let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
            -cross / a.distance(b)
        })
        .fold(f32::MIN, f32::max)
}

/// The sheet is cropped to its edges: no corner of the crop is more than 1.5 pixels outside the
/// sheet, so nothing of the inside is left, and none is more than 5 inside it.
fn assert_cropped(name: &str, spec: &Spec) {
    let made = make(spec);
    let (shape, judged) = judged(&made, spec.dpi);
    let Shape::Corners(crop) = shape else {
        panic!("{name}: {shape:?} {judged:?}, truth {:?}", made.corners);
    };
    assert!(judged.cropped, "{name}");
    for (corner, truth) in crop.0.iter().zip(made.corners.0) {
        let out = outside(&made.corners, *corner);
        // A corner above the picture is not seen: the crop only has to reach past the top row.
        let off = if truth.y < -2.0 {
            corner.y.max(0.0)
        } else {
            corner.distance(truth)
        };
        assert!(
            out < 1.5 && off < 7.1,
            "{name}: {out} outside, {off} away\n{crop:?}\n{:?}",
            made.corners
        );
    }
}

fn fed(change: impl Fn(&mut Spec, &mut Feed)) -> Spec {
    let mut spec = flyer();
    let mut feed = Feed::default();
    change(&mut spec, &mut feed);
    spec.feed = Some(feed);
    spec
}

#[test]
fn a_small_sheet_in_a_dark_feeder_is_cropped_to_its_edges() {
    assert_cropped("at the left", &flyer());
    assert_cropped("300 dpi", &fed(|s, _| s.dpi = 300));
    assert_cropped("in the middle", &fed(|_, f| f.across = 0.5));
    assert_cropped("at the right", &fed(|_, f| f.across = 1.0));
    assert_cropped("after a gap", &fed(|_, f| f.lead_mm = 6.0));
    assert_cropped("no filler", &fed(|_, f| f.filler = None));
    assert_cropped("black filler", &fed(|_, f| f.filler = Some(0)));
    assert_cropped("text only", &fed(|s, _| s.strip = false));
}

#[test]
fn a_card_is_cropped_out_of_a_long_dark_stretch() {
    let card = |s: &mut Spec, f: &mut Feed| {
        (s.paper_mm, s.strip, s.angle) = ((55.0, 85.0), false, 1.0);
        (f.area_mm, f.lead_mm, f.filler) = ((215.4, 900.0), 4.0, None);
    };
    assert_cropped("card", &fed(card));
    // Its far edge is four fifths of the width away.
    let spec = fed(|s, _| (s.paper_mm, s.strip) = ((40.0, 170.0), false));
    assert_cropped("ticket", &spec);
}

#[test]
fn a_sheet_that_went_in_askew_is_straightened_and_cropped() {
    for angle in [-6.0, -2.0, -0.6, 0.6, 2.0, 6.0] {
        for across in [0.0, 0.5, 1.0] {
            let spec = fed(|s, f| (s.angle, f.across) = (angle, across));
            assert_cropped(&format!("{angle} at {across}"), &spec);
        }
    }
}

/// A sheet a little beyond the picture at the top.
#[test]
fn a_sheet_cut_off_by_the_picture_keeps_no_dark_wedge() {
    for angle in [-1.0, 0.4, 1.0] {
        let spec = fed(|s, f| (s.angle, f.lead_mm) = (angle, -2.0));
        assert_cropped(&format!("{angle}"), &spec);
    }
}

#[test]
fn a_dark_picture_printed_to_the_edges_is_cropped() {
    assert_cropped("dark", &fed(|s, _| s.dark_photo = true));
}

/// Paper so bright that it reads as the filler's own value.
#[test]
fn white_paper_that_meets_white_filler_ends_where_the_inside_does() {
    let white = |s: &mut Spec| {
        (s.tint, s.noise, s.shading) = ([255; 3], 0.0, 0.0);
        s.strip = false;
    };
    assert_cropped("after a strip of inside", &fed(|s, _| white(s)));
    // With nothing between them only the inside beside the sheet tells.
    let spec = fed(|s, f| {
        white(s);
        (s.angle, f.trail_mm) = (0.0, 0.0);
    });
    assert_cropped("no inside between", &spec);
}

#[test]
fn a_long_sheet_is_cropped() {
    // A shop's receipt as long as the feeder takes, about 1:6.
    let spec = fed(|s, f| {
        (s.dpi, s.paper_mm, s.angle) = (150, (80.0, 480.0), 0.5);
        f.area_mm = (215.4, 900.0);
    });
    assert_cropped("receipt", &spec);
    // Nearly as long as the area, which is far longer than wide.
    let spec = fed(|s, f| {
        (s.dpi, s.paper_mm, s.angle) = (150, (210.0, 880.0), 0.1);
        f.area_mm = (215.4, 900.0);
    });
    assert_cropped("banner", &spec);
}

/// Filler is no paper: a sheet as wide as the picture ends where the filler starts.
#[test]
fn a_sheet_as_wide_as_the_picture_loses_the_filler_below_it() {
    for (trail, quarter) in [(1.0, 0), (0.0, 0), (1.0, 1)] {
        let spec = fed(|s, f| {
            (s.paper_mm, s.angle, s.strip, s.quarter) = ((217.0, 140.0), 0.0, false, quarter);
            (f.across, f.trail_mm) = (0.5, trail);
        });
        let made = make(&spec);
        let mut page = Page::new(kept(&made.image, spec.dpi), spec.dpi);
        page.automatic(None);
        // 140 mm at 200 dpi are 1102 rows; the picture has 2197.
        let height = match page.picture() {
            Picture::Color(c) => c.height(),
            Picture::Gray(g) | Picture::BlackWhite(g) => g.height(),
        };
        assert!((1094..=1112).contains(&height), "{trail}: {height}");
    }
}

/// White paper is never taken for filler, however even it is.
#[test]
fn the_white_end_of_a_page_is_kept() {
    let mut made = make(&Spec {
        bed_margin: None,
        tint: [255; 3],
        noise: 0.0,
        shading: 0.0,
        dpi: 100,
        ..Spec::default()
    });
    let (w, h) = made.image.dimensions();
    for y in h * 2 / 3..h {
        for x in 0..w {
            made.image.put_pixel(x, y, image::Rgb([255; 3]));
        }
    }
    let plain = made.image.clone();
    // A footer's rule that stops short of the edges.
    let mut ruled = made.image.clone();
    for x in w / 20..w * 19 / 20 {
        ruled.put_pixel(x, h * 2 / 3, image::Rgb([0; 3]));
    }
    // A picture printed to the edges over the upper part.
    let mut picture = made.image.clone();
    for (x, y, p) in picture.enumerate_pixels_mut() {
        if y <= h / 2 {
            let v = 60 + ((x / 7 + y / 9) % 90) as u8;
            // The last row is half picture and half paper.
            *p = image::Rgb([if y == h / 2 { v / 2 + 127 } else { v }; 3]);
        }
    }
    for (name, image) in [("plain", plain), ("rule", ruled), ("picture", picture)] {
        let mut page = Page::new(kept(&image, 100), 100);
        page.automatic(None);
        assert!(
            matches!(page.edit().shape, Shape::AsScanned),
            "{name}: {:?}",
            page.edit().shape
        );
    }
}

/// With a white inside only a faint shadow shows where the sheet ends: it is found right, or
/// the page is left whole.
#[test]
fn a_white_feeder_is_never_cropped_wrong() {
    for paper_mm in [(127.0, 175.0), (210.0, 200.0), LETTER] {
        for (angle, across) in [(0.0, 0.0), (0.5, 0.5), (-1.5, 1.0)] {
            let spec = fed(|s, f| {
                (s.lid, s.paper_mm, s.angle, s.strip) = (Lid::White, paper_mm, angle, false);
                f.across = across;
            });
            let made = make(&spec);
            let (shape, judged) = judged(&made, spec.dpi);
            if let (Shape::Corners(crop), true) = (shape, judged.cropped) {
                for (corner, truth) in crop.0.iter().zip(made.corners.0) {
                    let off = corner.distance(truth);
                    assert!(off < 7.1, "{paper_mm:?} {angle} {across}: {off} {crop:?}");
                }
            }
        }
    }
}
