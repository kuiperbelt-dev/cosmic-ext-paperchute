use scan_core::find::{self, find_page};
use scan_core::skew::{self, content_angle};
use scan_core::testpage::{Lid, Spec, label, make};
use scan_core::warp::flatten;

/// The worst distance between found and true corners, in pixels at 150 dpi.
fn corner_error(spec: &Spec) -> f32 {
    let made = make(spec);
    let found = find_page(&made.image).unwrap_or_else(|| panic!("no page: {spec:?}"));
    assert!(
        found.confidence >= find::SURE,
        "{}: {spec:?}",
        found.confidence
    );
    (0..4)
        .map(|i| found.corners.0[i].distance(made.corners.0[i]))
        .fold(0.0, f32::max)
}

#[test]
fn corners_are_found_on_a_white_and_a_dark_lid() {
    for lid in [Lid::White, Lid::Dark] {
        for angle in [0.0, 2.5, -4.0] {
            let spec = Spec {
                lid,
                angle,
                photo: true,
                ..Spec::default()
            };
            let error = corner_error(&spec);
            assert!(error < 3.0, "{error} {lid:?} {angle}");
        }
    }
}

#[test]
fn corners_of_a_page_out_of_square_are_found() {
    for lid in [Lid::White, Lid::Dark] {
        let spec = Spec {
            lid,
            angle: 1.5,
            keystone: 0.015,
            ..Spec::default()
        };
        let error = corner_error(&spec);
        assert!(error < 3.0, "{error} {lid:?}");
    }
}

#[test]
fn a_small_page_on_a_large_glass_is_found() {
    let spec = Spec {
        paper_mm: (80.0, 140.0),
        glass_mm: Some((216.0, 297.0)),
        angle: 6.0,
        ..Spec::default()
    };
    let error = corner_error(&spec);
    assert!(error < 3.0, "{error}");
}

#[test]
fn a_page_in_the_corner_of_the_glass_is_found() {
    let spec = Spec {
        paper_mm: (148.0, 210.0),
        glass_mm: Some((216.0, 297.0)),
        in_corner: true,
        lid: Lid::Dark,
        ..Spec::default()
    };
    let error = corner_error(&spec);
    assert!(error < 3.0, "{error}");
}

/// Indented text and a table give straight lines that are not the sheet's edge.
#[test]
fn a_page_without_a_visible_edge_is_not_cropped() {
    for angle in [0.0, 3.0] {
        let made = make(&Spec {
            bed_margin: None,
            table: true,
            angle,
            ..Spec::default()
        });
        let found = find_page(&made.image);
        assert!(found.is_none_or(|f| f.confidence < find::SURE), "{found:?}");
    }
}

#[test]
fn the_turn_of_the_text_is_measured() {
    for angle in [-8.0, -2.3, 0.0, 1.1, 6.0] {
        let made = make(&Spec {
            bed_margin: None,
            angle,
            photo: true,
            ..Spec::default()
        });
        let skew = content_angle(&made.image).expect("text");
        assert!(skew.confidence >= skew::SURE, "{skew:?} {angle}");
        assert!((skew.angle - angle).abs() < 0.2, "{skew:?} {angle}");
    }
}

#[test]
fn flattening_the_true_corners_gives_back_the_sheet() {
    // A4 at 150 dpi is 1240 x 1754 px.
    let made = make(&Spec {
        lid: Lid::Dark,
        angle: 4.0,
        keystone: 0.02,
        ..Spec::default()
    });
    let flat = flatten(&made.image, &made.corners).expect("a page");
    assert!(flat.width().abs_diff(1240) < 80 && flat.height().abs_diff(1754) < 80);
    // No lid is left in it: just inside every edge is paper.
    for (x, y) in [
        (4, 900),
        (flat.width() - 5, 900),
        (600, 4),
        (600, flat.height() - 5),
    ] {
        assert!(flat.get_pixel(x, y).0[1] > 200, "{x},{y}");
    }
    assert!(skew::content_angle(&flat).unwrap().angle.abs() < 0.3);
}

/// A form's printed frame is straight, four-cornered and not the sheet's edge,
/// whether it is black, gray or faint.
#[test]
fn a_printed_frame_is_not_taken_for_the_sheet() {
    for (level, inset) in [(20, 60), (150, 60), (215, 60), (20, 250), (215, 250)] {
        let mut image = make(&Spec {
            bed_margin: None,
            ..Spec::default()
        })
        .image;
        let (w, h) = image.dimensions();
        for (x, y, p) in image.enumerate_pixels_mut() {
            let across = (inset..inset + 3).contains(&x) || (w - inset - 3..w - inset).contains(&x);
            let down = (inset..inset + 3).contains(&y) || (h - inset - 3..h - inset).contains(&y);
            let within = x >= inset && x < w - inset && y >= inset && y < h - inset;
            if within && (across || down) {
                *p = image::Rgb([level; 3]);
            }
        }
        let found = find_page(&image);
        assert!(
            found.is_none_or(|f| f.confidence < find::SURE),
            "{level} {inset}: {found:?}"
        );
    }
}

/// A page lying far askew turns back to the nearest quarter: 60 degrees is 30
/// short of lying on its side.
#[test]
fn a_page_lying_far_askew_is_measured_to_the_nearest_quarter() {
    for (angle, expected) in [(22.0, 22.0), (-33.0, -33.0), (60.0, -30.0)] {
        let made = make(&Spec {
            bed_margin: None,
            angle,
            ..Spec::default()
        });
        let skew = content_angle(&made.image).expect("text");
        assert!(
            skew.confidence < skew::SURE || (skew.angle - expected).abs() < 0.3,
            "{skew:?} {angle}"
        );
        assert!(skew.confidence >= skew::SURE, "{skew:?} {angle}");
    }
}

/// A white page that fills its picture, with a shaded box and print below it, and the same
/// sheet's page number alone: the box is no sheet, and the page is kept whole.
#[test]
fn print_beside_a_shaded_box_is_never_cut_off() {
    for below in ["Text below the box", "3"] {
        let mut image = image::RgbImage::from_pixel(1275, 1650, image::Rgb([246, 246, 244]));
        for y in 150..450 {
            for x in 120..1155 {
                image.put_pixel(x, y, image::Rgb([229, 224, 199]));
            }
        }
        label(&mut image, 600, 1560, 24.0, below);
        let found = find_page(&image);
        assert!(
            found.is_none_or(|f| f.confidence < find::SURE && f.print_beyond),
            "{below}: {found:?}"
        );
    }
}
