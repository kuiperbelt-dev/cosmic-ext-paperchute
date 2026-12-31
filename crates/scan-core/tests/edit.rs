use scan_core::edit::{Page, PageEdit, Shape};
use scan_core::geom::{Quad, point};
use scan_core::look::{Look, Mode, Picture};
use scan_core::testpage::{Spec, make};

fn size(p: &Picture) -> (u32, u32) {
    match p {
        Picture::Color(c) => c.dimensions(),
        Picture::Gray(g) | Picture::BlackWhite(g) => g.dimensions(),
    }
}

fn page(spec: &Spec) -> Page {
    Page::new(make(spec).image, spec.dpi)
}

#[test]
fn a_crooked_sheet_is_cropped_to_its_edges() {
    let mut page = page(&Spec {
        angle: 3.0,
        ..Spec::default()
    });
    let judged = page.automatic(None);
    assert!(judged.cropped && !judged.blank, "{judged:?}");
    // A4 at 150 dpi is 1240 x 1754 px.
    let (w, h) = size(&page.picture());
    assert!(w.abs_diff(1240) <= 4 && h.abs_diff(1754) <= 4, "{w}x{h}");
}

#[test]
fn a_sheet_without_edges_is_only_straightened() {
    let mut page = page(&Spec {
        angle: 3.0,
        bed_margin: None,
        ..Spec::default()
    });
    let judged = page.automatic(None);
    assert!(!judged.cropped && judged.straight_known, "{judged:?}");
    let Shape::Straightened(angle) = page.edit().shape else {
        panic!("{:?}", page.edit())
    };
    assert!((angle - 3.0).abs() < 0.2, "{angle}");
}

#[test]
fn a_page_that_says_nothing_is_left_as_it_is() {
    let mut page = page(&Spec {
        text: false,
        bed_margin: None,
        ..Spec::default()
    });
    let judged = page.automatic(None);
    assert!(judged.blank && !judged.cropped && !judged.straight_known && !judged.upright_known);
    assert_eq!(page.edit().shape, Shape::AsScanned);
}

#[test]
fn a_page_upside_down_is_turned_upright() {
    let mut page = page(&Spec {
        quarter: 2,
        bed_margin: None,
        dpi: 200,
        ..Spec::default()
    });
    let judged = page.automatic(Some(&Default::default()));
    assert!(judged.upright_known);
    assert_eq!(page.edit().turn, 2);
}

#[test]
fn settings_apply_to_the_scan_and_can_be_taken_back() {
    let made = make(&Spec {
        dpi: 75,
        ..Spec::default()
    });
    let scan = made.image.clone();
    let mut page = Page::new(made.image, 75);
    page.automatic(None);
    let first = page.picture();
    let automatic = page.edit();

    let brighter = PageEdit {
        look: Look {
            brightness: 0.4,
            ..automatic.look
        },
        ..automatic
    };
    page.change(brighter);
    assert!(page.picture() != first);
    page.change(automatic);
    assert!(page.picture() == first, "brightness left a trace");

    page.change(PageEdit {
        turn: 1,
        ..automatic
    });
    let (w, h) = size(&page.picture());
    assert!(w > h);
    assert!(page.undo());
    assert!(page.picture() == first);

    // Back to before the automatic steps.
    while page.undo() {}
    assert_eq!(page.edit(), PageEdit::default());
    page.change(PageEdit {
        look: Look {
            mode: Mode::Color,
            ..Look::default()
        },
        ..Default::default()
    });
    assert!(page.picture() == Picture::Color(scan.clone()));
    assert!(page.original() == &scan);
}

#[test]
fn corners_set_by_hand_are_used() {
    let mut page = page(&Spec {
        dpi: 75,
        ..Spec::default()
    });
    let corners = Quad([
        point(10., 20.),
        point(210., 20.),
        point(210., 120.),
        point(10., 120.),
    ]);
    page.change(PageEdit {
        shape: Shape::Corners(corners),
        ..PageEdit::default()
    });
    assert_eq!(size(&page.picture()), (200, 100));
}

#[test]
fn light_print_is_read_whatever_way_the_page_is_shown() {
    let made = make(&Spec {
        light_text: true,
        bed_margin: None,
        dpi: 300,
        ..Spec::default()
    });
    let words = made.words.clone();
    let mut page = Page::new(made.image, 300);
    page.change(PageEdit {
        look: Look {
            mode: Mode::Color,
            ..Look::default()
        },
        ..PageEdit::default()
    });
    let read = page
        .words(&scan_core::ocr::Tesseract::default())
        .expect("tesseract");
    let found = read.iter().filter(|w| words.contains(&w.text)).count();
    assert!(
        found * 100 >= words.len() * 95,
        "{found} of {}",
        words.len()
    );
}

#[test]
fn a_cropped_page_has_no_rim_of_the_dark_lid() {
    use scan_core::testpage::Lid;
    let mut page = page(&Spec {
        lid: Lid::Dark,
        angle: -7.0,
        text: false,
        ..Spec::default()
    });
    page.automatic(None);
    let shaped = match page.edit().shape {
        Shape::Corners(_) => page.picture(),
        other => panic!("{other:?}"),
    };
    let Picture::Color(c) = shaped else {
        panic!("not color")
    };
    let (w, h) = c.dimensions();
    let dark = (0..w)
        .flat_map(|x| [(x, 0), (x, h - 1)])
        .chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]))
        .filter(|&(x, y)| c.get_pixel(x, y).0[1] < 200)
        .count();
    assert!(dark < 10, "{dark}");
}

/// An outline too unsure to crop to is offered, not used.
#[test]
fn an_unsure_outline_is_suggested_and_not_used() {
    let made = make(&Spec {
        tint: [250, 250, 250],
        angle: 2.0,
        ..Spec::default()
    });
    let truth = made.corners;
    let mut page = Page::new(made.image, 150);
    let judged = page.automatic(None);
    assert!(!judged.cropped, "{judged:?}");
    assert!(!matches!(page.edit().shape, Shape::Corners(_)));
    let offered = judged.suggested.expect("a suggestion");
    for (a, b) in offered.0.iter().zip(truth.0) {
        assert!(a.distance(b) < 8.0, "{offered:?} {truth:?}");
    }
}
