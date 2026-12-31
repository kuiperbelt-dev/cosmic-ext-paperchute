//! Pages whose rules, dots or strokes could pass for a turn they do not have.

use image::{Rgb, RgbImage};
use scan_core::edit::{Page, Shape};
use scan_core::skew::{self, Skew, content_angle};
use scan_core::testpage::{Ruled, Spec, make};

fn sheet(ruled: Option<Ruled>, dpi: u32, angle: f32) -> RgbImage {
    make(&Spec {
        ruled,
        dpi,
        angle,
        bed_margin: None,
        ..Spec::default()
    })
    .image
}

/// The angle a page would be turned by, or `None` when it is left as it is.
fn sure(image: &RgbImage) -> Option<f32> {
    content_angle(image)
        .filter(|s| s.confidence >= skew::SURE)
        .map(|s| s.angle)
}

/// Eighteen rows of bars without any noise: letter paper, rows a 24th of its
/// height apart and a third of that thick, unbroken or in pieces of 69 px.
#[test]
fn even_bars_on_an_upright_page_are_not_a_turn() {
    for (dpi, broken) in [(100, true), (300, false)] {
        let (w, h) = (dpi * 17 / 2, dpi * 11);
        let row = h / 24;
        let image = RgbImage::from_fn(w, h, |x, y| {
            let bar = y / row;
            let end = if broken {
                w * 9 / 10
            } else {
                w * (50 + (bar * 37) % 40) / 100
            };
            let ink = (2..20).contains(&bar)
                && y % row < row / 3
                && (w / 10..end).contains(&x)
                && !(broken && (x / 23) % 4 == 3);
            Rgb([if ink { 30 } else { 245 }; 3])
        });
        let angle = sure(&image).expect("many rows");
        assert!(angle.abs() < 0.1, "{angle} at {dpi} dpi, broken {broken}");
    }
}

/// The line rises by 30 degrees on the sheet.
#[test]
fn a_page_with_one_slanted_line_is_left_as_it_is() {
    for angle in [0.0, 3.0, 25.0] {
        let image = sheet(Some(Ruled::Diagonal), 150, angle);
        assert_eq!(sure(&image), None, "{angle}");
        let mut page = Page::new(image, 150);
        assert!(!page.automatic(None).straight_known);
        assert_eq!(page.edit().shape, Shape::AsScanned);
    }
}

#[test]
fn ruled_sheets_are_straightened_by_their_turn() {
    for kind in Ruled::ALL {
        if kind == Ruled::Diagonal {
            continue;
        }
        for angle in [0.0, -1.3] {
            let Skew { angle: found, .. } =
                content_angle(&sheet(Some(kind), 100, angle)).expect("marks");
            assert!((found - angle).abs() <= 0.3, "{kind:?}: {found} {angle}");
        }
    }
}
