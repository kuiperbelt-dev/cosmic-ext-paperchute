use image::Rgb;

use super::*;

fn of(w: f32, h: f32) -> Option<Size> {
    fit((w, h), 300).map(|f| f.size)
}

type Row = (Size, (f32, f32), [(u32, u32); 3]);

/// Every size with its sides in millimeters, and its pixels at 200, 300 and 600 dpi.
#[rustfmt::skip]
const SIZES: [Row; 13] = [
    (Size::Letter, (215.9, 279.4), [(1700, 2200), (2550, 3300), (5100, 6600)]),
    (Size::Legal, (215.9, 355.6), [(1700, 2800), (2550, 4200), (5100, 8400)]),
    (Size::HalfLetter, (139.7, 215.9), [(1100, 1700), (1650, 2550), (3300, 5100)]),
    (Size::Executive, (184.15, 266.7), [(1450, 2100), (2175, 3150), (4350, 6300)]),
    (Size::A4, (210.0, 297.0), [(1654, 2339), (2480, 3508), (4961, 7016)]),
    (Size::A5, (148.0, 210.0), [(1165, 1654), (1748, 2480), (3496, 4961)]),
    (Size::A6, (105.0, 148.0), [(827, 1165), (1240, 1748), (2480, 3496)]),
    (Size::B5, (176.0, 250.0), [(1386, 1969), (2079, 2953), (4157, 5906)]),
    (Size::Photo4x6, (101.6, 152.4), [(800, 1200), (1200, 1800), (2400, 3600)]),
    (Size::Photo5x7, (127.0, 177.8), [(1000, 1400), (1500, 2100), (3000, 4200)]),
    (Size::Photo8x10, (203.2, 254.0), [(1600, 2000), (2400, 3000), (4800, 6000)]),
    (Size::Card, (53.98, 85.6), [(425, 674), (638, 1011), (1275, 2022)]),
    (Size::BusinessCard, (50.8, 88.9), [(400, 700), (600, 1050), (1200, 2100)]),
];

#[test]
fn a_millimeter_or_two_off_is_still_the_size_where_the_sheet_is_large_enough() {
    for (size, (w, h), _) in SIZES {
        // Cards are so narrow that a millimeter is more than 1.2 %.
        let card = matches!(size, Size::Card | Size::BusinessCard);
        for sign in [-1.0, 1.0] {
            let one = of(w + sign, h + sign);
            assert_eq!(one, (!card).then_some(size), "{size:?} {sign} mm");
            // 2 mm are within 1.2 % of sides from 167 mm on.
            let two = of(w + 2.0 * sign, h + 2.0 * sign);
            assert_eq!(two, (w >= 167.0).then_some(size), "{size:?} {sign} x 2 mm");
        }
    }
}

#[test]
fn just_outside_is_no_size_and_one_side_is_not_enough() {
    // 2.5 mm is the most for a large side, though 1.2 % of 279.4 is more.
    assert_eq!(of(215.9, 281.8), Some(Size::Letter));
    assert_eq!(of(215.9, 282.0), None);
    assert_eq!(of(215.9, 276.8), None);
    assert_eq!(of(213.2, 279.4), None);
    // 1.5 mm is the most below 160 mm.
    assert_eq!(of(139.7, 215.9), Some(Size::HalfLetter));
    assert_eq!(of(141.1, 215.9), Some(Size::HalfLetter));
    assert_eq!(of(141.3, 215.9), None);
    // 1.2 % of 53.98 is 0.65.
    assert_eq!(of(54.6, 85.6), Some(Size::Card));
    assert_eq!(of(54.7, 85.6), None);
    // A sheet just short of a 5x7 photo.
    assert_eq!(of(127.0, 175.0), None);
}

#[test]
fn what_is_no_common_size_is_left() {
    // Between Letter and A4.
    assert_eq!(of(210.0, 279.0), None);
    assert_eq!(of(80.0, 480.0), None);
    assert_eq!(of(80.0, 200.0), None);
    assert_eq!(of(210.0, 250.0), None);
}

/// Paper of this color with a printed block from each edge `margin` pixels in.
fn page(w: u32, h: u32, paper: [u8; 3], margin: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| {
        let inside = x >= margin && y >= margin && x < w - margin && y < h - margin;
        Rgb(if inside && (y / 20) % 2 == 0 {
            [20; 3]
        } else {
            paper
        })
    })
}

fn fit_to(width: u32, height: u32) -> Fit {
    let size = Size::Letter;
    Fit {
        size,
        width,
        height,
        resample: false,
    }
}

#[test]
fn what_is_missing_is_the_papers_color_and_the_print_is_not_stretched() {
    let tint = [236, 222, 160];
    let flat = page(400, 500, tint, 40);
    let made = resize(&flat, fit_to(406, 508), 200);
    assert_eq!(made.dimensions(), (406, 508));
    for (x, y) in [
        (0, 0),
        (2, 250),
        (405, 250),
        (200, 3),
        (200, 507),
        (405, 507),
    ] {
        assert_eq!(made.get_pixel(x, y).0, tint, "{x} {y}");
    }
    for (x, y) in [(0, 0), (39, 40), (40, 39), (40, 40), (399, 499)] {
        assert_eq!(
            made.get_pixel(x + 3, y + 4),
            flat.get_pixel(x, y),
            "{x} {y}"
        );
    }
}

#[test]
fn what_is_too_much_comes_off_both_sides() {
    let flat = page(400, 500, [240; 3], 40);
    let made = resize(&flat, fit_to(390, 491), 200);
    assert_eq!(made.dimensions(), (390, 491));
    for (x, y) in [(0, 0), (34, 36), (35, 35), (35, 36), (389, 490)] {
        assert_eq!(
            made.get_pixel(x, y),
            flat.get_pixel(x + 5, y + 4),
            "{x} {y}"
        );
    }
}

#[test]
fn print_in_the_surplus_is_told_and_bare_paper_is_not() {
    let fit = fit_to(380, 480);
    assert!(!cuts_ink(&page(400, 500, [240; 3], 40), fit, 200));
    // A dark sliver of the scanner's inside, a pixel wide, is not print.
    let mut sliver = page(400, 500, [240; 3], 40);
    for y in 0..500 {
        sliver.put_pixel(0, y, Rgb([25; 3]));
    }
    assert!(!cuts_ink(&sliver, fit, 200));
    for (x, y) in [(6, 100), (393, 100), (100, 6), (100, 493)] {
        let mut marked = page(400, 500, [240; 3], 40);
        for (dx, dy) in (0..4).flat_map(|dx| (0..4).map(move |dy| (dx, dy))) {
            marked.put_pixel(x + dx - 2, y + dy - 2, Rgb([120; 3]));
        }
        assert!(cuts_ink(&marked, fit, 200), "{x} {y}");
    }
    // A dark picture printed to the edges.
    let dark = RgbImage::from_pixel(400, 500, Rgb([80, 60, 50]));
    assert!(cuts_ink(&dark, fit, 200));
    // Nothing comes off a page that is too small.
    assert!(!cuts_ink(&dark, fit_to(410, 510), 200));
}

#[test]
fn a_picture_of_a_common_size_has_that_page_in_points() {
    assert_eq!(points(1700, 2200, 200), Some((612.0, 792.0)));
    assert_eq!(points(3300, 2550, 300), Some((792.0, 612.0)));
    let (w, h) = points(2480, 3508, 300).unwrap();
    assert!(
        (w - 595.276).abs() < 0.001 && (h - 841.89).abs() < 0.001,
        "{w} {h}"
    );
    assert_eq!(points(1701, 2200, 200), None);
    assert_eq!(points(1700, 2000, 200), None);
}

#[test]
fn a_sheet_a_brother_feeds_short_is_the_size_it_is() {
    let at = |w: f32, h: f32| fit_scaled((w, h), 300, Scale::BROTHER);
    let sized = |size, width, height| {
        Some(Fit {
            size,
            width,
            height,
            resample: true,
        })
    };
    // A4: 2469 to 2485 pixels across and 3312 to 3455 along, in millimeters.
    for (w, h) in [(209.0, 280.4), (210.4, 292.5), (209.2, 286.0)] {
        assert_eq!(at(w, h), sized(Size::A4, 2480, 3508), "{w} x {h}");
    }
    // As long as an A4 sheet comes out, a Letter sheet differs by its width.
    for (w, h) in [(214.8, 279.0), (215.9, 265.0)] {
        assert_eq!(at(w, h), sized(Size::Letter, 2550, 3300), "{w} x {h}");
    }
    assert_eq!(at(215.0, 345.0), sized(Size::Legal, 2550, 4200));
    assert_eq!(at(147.5, 203.0), sized(Size::A5, 1748, 2480));
    // A till receipt, and a width between A4 and Letter.
    assert_eq!(at(79.5, 200.0), None);
    assert_eq!(at(212.0, 285.0), None);
}

/// 100 dpi: a white sheet on white, its first 3 mm drawn in before the feeder read.
#[test]
fn a_fed_sheet_whose_sides_do_not_show_gets_its_size_by_its_length() {
    let sheet = |height, bed| {
        let color = |x, _| {
            if x < bed {
                Rgb([120; 3])
            } else {
                Rgb([246; 3])
            }
        };
        fit_length(&RgbImage::from_fn(850, height, color), 100, None).map(|(f, at)| (f.size, at))
    };
    assert_eq!(sheet(1157, 5), Some((Size::A4, 23)));
    assert_eq!(sheet(1088, 0).map(|s| s.0), Some(Size::Letter));
    assert_eq!(sheet(900, 5), None);
}
