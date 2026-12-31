//! Needs tesseract with its `eng` and `osd` data, and fails without them.

use image::{RgbImage, imageops};
use scan_core::edit::Page;
use scan_core::ocr::{Closer, Tesseract};
use scan_core::testpage::{Design, Spec, designed, make};

#[test]
fn a_turned_page_is_set_upright() {
    // Content turned k quarters clockwise needs 4 - k more to stand upright.
    for (quarter, needed) in [(0, 0), (1, 3), (2, 2), (3, 1)] {
        let made = make(&Spec {
            quarter,
            bed_margin: None,
            dpi: 200,
            ..Spec::default()
        });
        let turn = Tesseract::default()
            .upright(&made.image)
            .expect("tesseract");
        assert_eq!(turn, Some(needed), "quarter {quarter}");
    }
}

#[test]
fn a_blank_page_is_not_turned() {
    let made = make(&Spec {
        text: false,
        bed_margin: None,
        dpi: 100,
        ..Spec::default()
    });
    assert_eq!(Tesseract::default().upright(&made.image), Ok(None));
}

fn lying(page: &RgbImage, quarter: u8) -> RgbImage {
    match quarter {
        1 => imageops::rotate90(page),
        2 => imageops::rotate180(page),
        3 => imageops::rotate270(page),
        _ => page.clone(),
    }
}

/// A poster and a flyer say too little to tesseract's own orientation, and enough to
/// a reading in all four directions.
#[test]
fn a_page_of_mostly_pictures_is_set_upright_by_its_words() {
    let t = Tesseract::default();
    for (design, seed) in [(Design::Poster, 1), (Design::Flyer, 2)] {
        let page = designed(design, 200, seed);
        for (quarter, needed) in [(0, 0), (1, 3), (2, 2), (3, 1)] {
            let lies = lying(&page, quarter);
            assert_eq!(t.upright(&lies), Ok(None), "{design:?} {quarter}");
            assert_eq!(
                Page::new(lies, 200).upright_closer(&t),
                Ok(Closer::Turn(needed)),
                "{design:?} {quarter}"
            );
        }
    }
}
