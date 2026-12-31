//! A scanned sheet that is nearly a common size comes out exactly that size.

use image::RgbImage;
use scan_core::edit::{Judged, Page, Shape};
use scan_core::export;
use scan_core::look::{Mode, Picture};
use scan_core::pdf::{self, Meta, PdfPage};
use scan_core::sizing::Size;
use scan_core::testpage::{Feed, Lid, Spec, make};

/// A sheet in the middle of a feeder as wide as Letter.
fn sheet(paper_mm: (f32, f32), lid: Lid) -> Spec {
    Spec {
        dpi: 200,
        lid,
        paper_mm,
        angle: 0.3,
        shading: 0.02,
        feed: Some(Feed {
            area_mm: (215.9, 900.0),
            across: 0.5,
            lead_mm: 4.0,
            trail_mm: 6.0,
            filler: None,
            ..Feed::default()
        }),
        ..Spec::default()
    }
}

fn page(spec: &Spec) -> Page {
    let bytes = export::jpeg(&Picture::Color(make(spec).image), spec.dpi, 92).unwrap();
    let kept = image::load_from_memory(&bytes).unwrap().into_rgb8();
    Page::new(kept, spec.dpi)
}

fn color(page: &mut Page) -> RgbImage {
    let mut edit = page.edit();
    edit.look.mode = Mode::Color;
    page.change(edit);
    match page.picture() {
        Picture::Color(c) => c,
        _ => panic!("not color"),
    }
}

fn cleaned(spec: &Spec) -> (Judged, RgbImage, Page) {
    let mut page = page(spec);
    let judged = page.automatic(None);
    let picture = color(&mut page);
    (judged, picture, page)
}

#[test]
fn a_sheet_a_little_off_comes_out_exactly_its_size() {
    // Hand values at 200 dpi.
    let cases = [
        ((203.2, 254.0), Size::Photo8x10, (1600, 2000)),
        ((204.6, 255.4), Size::Photo8x10, (1600, 2000)),
        ((184.15, 266.7), Size::Executive, (1450, 2100)),
        ((147.0, 209.0), Size::A5, (1165, 1654)),
        ((149.0, 211.0), Size::A5, (1165, 1654)),
    ];
    for (paper, size, pixels) in cases {
        let (judged, picture, _) = cleaned(&sheet(paper, Lid::Dark));
        assert_eq!(judged.size, Some(size), "{paper:?}");
        assert_eq!(picture.dimensions(), pixels, "{paper:?}");
    }
}

#[test]
fn a_sheet_that_is_no_common_size_keeps_its_own() {
    for paper in [(210.0, 279.0), (80.0, 480.0), (200.0, 250.0)] {
        let (judged, picture, _) = cleaned(&sheet(paper, Lid::Dark));
        assert!(judged.cropped, "{paper:?}");
        assert_eq!(judged.size, None, "{paper:?}");
        let mm = |px: u32| px as f32 * 25.4 / 200.0;
        let (w, h) = picture.dimensions();
        assert!((mm(w) - paper.0).abs() < 1.0, "{paper:?} {w}");
        assert!((mm(h) - paper.1).abs() < 1.0, "{paper:?} {h}");
    }
}

/// The strip that is filled in looks like the paper: neither white nor the dark inside.
#[test]
fn a_tinted_sheet_that_is_short_is_filled_with_its_own_color() {
    let tint = [236, 222, 160];
    let spec = Spec {
        tint,
        shading: 0.0,
        noise: 0.0,
        ..sheet((201.8, 252.6), Lid::Dark)
    };
    let (judged, picture, _) = cleaned(&spec);
    assert_eq!(judged.size, Some(Size::Photo8x10));
    assert_eq!(picture.dimensions(), (1600, 2000));
    for (x, y) in [(2, 1000), (1597, 1000), (800, 2), (800, 1997), (2, 2)] {
        let p = picture.get_pixel(x, y).0;
        let off = p
            .iter()
            .zip(tint)
            .map(|(&a, b)| a.abs_diff(b))
            .max()
            .unwrap();
        assert!(off <= 8, "{x} {y} {p:?}");
    }
}

#[test]
fn a_dark_picture_to_the_edges_of_a_sheet_too_large_is_not_cut() {
    let spec = Spec {
        dark_photo: true,
        ..sheet((205.4, 256.2), Lid::Dark)
    };
    let (judged, picture, _) = cleaned(&spec);
    assert!(judged.cropped && judged.size.is_none(), "{judged:?}");
    assert!(picture.width() > 1610, "{:?}", picture.dimensions());
}

/// With a white inside only a shadow shows where a sheet ends; a crop that is made is sized the
/// same way.
#[test]
fn a_sheet_on_a_white_inside_is_sized_when_it_is_cropped() {
    let mut cropped = 0;
    for seed in 1..=6 {
        let spec = Spec {
            seed,
            strip: true,
            ..sheet((184.15, 266.7), Lid::White)
        };
        let (judged, picture, _) = cleaned(&spec);
        if judged.cropped {
            cropped += 1;
            assert_eq!(judged.size, Some(Size::Executive), "{seed}");
            assert_eq!(picture.dimensions(), (1450, 2100), "{seed}");
        }
    }
    assert!(cropped > 0);
}

#[test]
fn a_resolution_that_was_guessed_sizes_nothing() {
    let mut page = page(&sheet((203.2, 254.0), Lid::Dark));
    page.dpi_guessed();
    let judged = page.automatic(None);
    assert!(judged.cropped);
    assert_eq!(judged.size, None);
    assert_eq!(page.edit().fit, None);
}

#[test]
fn the_pdf_page_has_the_exact_size() {
    for (paper, box_) in [
        ((203.2, 254.0), "[0 0 576 720]"),
        ((148.0, 210.0), "[0 0 419.52756 595.2756]"),
    ] {
        let (judged, _, mut page) = cleaned(&sheet(paper, Lid::Dark));
        assert!(judged.size.is_some(), "{paper:?}");
        assert!(matches!(page.edit().shape, Shape::Corners(_)));
        let picture = page.picture();
        let pages = [PdfPage {
            picture: &picture,
            dpi: 200,
            words: &[],
        }];
        let out = pdf::write(&pages, &Meta::default(), 85).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains(&format!("/MediaBox {box_}")), "{paper:?}");
    }
}

#[test]
fn a_sheet_against_one_side_of_the_scan_is_sized() {
    let mut spec = sheet((127.0, 177.8), Lid::Dark);
    spec.angle = 0.0;
    if let Some(feed) = &mut spec.feed {
        feed.across = 0.0;
    }
    let (judged, picture, _) = cleaned(&spec);
    assert_eq!(judged.size, Some(Size::Photo5x7));
    assert_eq!(picture.dimensions(), (1000, 1400));
}
