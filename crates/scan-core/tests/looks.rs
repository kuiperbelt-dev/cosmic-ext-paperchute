use image::{GrayImage, Rgb, RgbImage};
use scan_core::blank::{self, is_blank};
use scan_core::look::{Look, Mode, Picture, analyze, render};
use scan_core::score::text_score;
use scan_core::testpage::{Made, Spec, make};

/// A page filling the glass, badly lit, on cream paper, with print behind it.
fn hard() -> Spec {
    Spec {
        bed_margin: None,
        tint: [236, 228, 196],
        shading: 0.3,
        show_through: true,
        light_text: true,
        ..Spec::default()
    }
}

fn shown(made: &Made, mode: Mode) -> Picture {
    let look = Look {
        mode,
        ..Look::default()
    };
    render(&made.image, &analyze(&made.image), &look)
}

fn color(made: &Made, mode: Mode) -> RgbImage {
    match shown(made, mode) {
        Picture::Color(c) => c,
        other => panic!("{other:?}"),
    }
}

fn black_and_white(made: &Made) -> GrayImage {
    match shown(made, Mode::BlackWhite) {
        Picture::BlackWhite(g) => g,
        other => panic!("{other:?}"),
    }
}

/// The share of the pixels under `mask` for which `is` holds.
fn share(image: &RgbImage, mask: &GrayImage, is: impl Fn([u8; 3]) -> bool) -> f32 {
    let (mut yes, mut all) = (0, 0);
    for (p, m) in image.pixels().zip(mask.pixels()) {
        if m.0[0] == 255 {
            all += 1;
            yes += is(p.0) as u32;
        }
    }
    assert!(all > 100, "{all}");
    yes as f32 / all as f32
}

#[test]
fn magic_makes_tinted_shaded_paper_white() {
    let made = make(&hard());
    let white = share(&color(&made, Mode::Magic), &made.paper, |p| {
        p.iter().all(|&c| c >= 250)
    });
    assert!(white > 0.98, "{white}");
}

#[test]
fn magic_keeps_the_print_dark() {
    let made = make(&hard());
    let magic = color(&made, Mode::Magic);
    let black = GrayImage::from_fn(made.ink.width(), made.ink.height(), |x, y| {
        let is = made.ink.get_pixel(x, y).0[0] == 255 && made.light.get_pixel(x, y).0[0] == 0;
        image::Luma([if is { 255 } else { 0 }])
    });
    let dark = share(&magic, &black, |p| p[1] < 170);
    assert!(dark > 0.95, "black print: {dark}");
    let seen = share(&magic, &made.light, |p| p[1] < 225);
    assert!(seen > 0.9, "light print: {seen}");
}

#[test]
fn black_and_white_keeps_light_text_and_drops_what_shows_through() {
    for spec in [
        Spec {
            bed_margin: None,
            ..Spec::default()
        },
        hard(),
    ] {
        let made = make(&spec);
        let bw = black_and_white(&made);
        let score = text_score(&bw, &made.ink, &made.photo);
        assert!(score.lost < 0.03, "{score:?} {spec:?}");
        assert!(score.added < 0.03, "{score:?} {spec:?}");
        assert!(bw.pixels().all(|p| p.0[0] == 0 || p.0[0] == 255));
        if spec.light_text {
            let light = text_score(&bw, &made.light, &made.photo);
            assert!(light.lost < 0.1, "light print {light:?}");
        }
    }
}

#[test]
fn magic_keeps_a_photo_from_fading() {
    let made = make(&Spec {
        bed_margin: None,
        photo: true,
        ..Spec::default()
    });
    let magic = color(&made, Mode::Magic);
    let (mut before, mut after, mut n) = (0f32, 0f32, 0);
    for ((a, b), m) in made
        .image
        .pixels()
        .zip(magic.pixels())
        .zip(made.photo.pixels())
    {
        if m.0[0] == 255 {
            for c in 0..3 {
                before += a.0[c] as f32;
                after += b.0[c] as f32;
                n += 1;
            }
        }
    }
    // Whitening the paper lifts it by the paper's own tint, a few levels at most.
    let lift = (after - before) / n as f32;
    assert!((0.0..14.0).contains(&lift), "{lift}");
}

#[test]
fn magic_keeps_colored_print_colored() {
    let made = make(&Spec {
        bed_margin: None,
        color: true,
        table: true,
        ..Spec::default()
    });
    let red = |p: [u8; 3]| p[0] as i32 - p[1] as i32 > 90;
    let count = |i: &RgbImage| i.pixels().filter(|p| red(p.0)).count();
    let (before, after) = (count(&made.image), count(&color(&made, Mode::Magic)));
    assert!(before > 500 && after * 10 > before * 9, "{before} {after}");
}

fn gray(made: &Made) -> GrayImage {
    match shown(made, Mode::Gray) {
        Picture::Gray(g) => g,
        other => panic!("{other:?}"),
    }
}

/// Grayscale is cleaned as Magic is: white paper, even light, nothing showing
/// through, and the print still dark.
#[test]
fn gray_makes_the_paper_white_and_keeps_the_print() {
    let made = make(&hard());
    let gray = image::DynamicImage::ImageLuma8(gray(&made)).into_rgb8();
    let white = share(&gray, &made.paper, |p| p[1] >= 250);
    assert!(white > 0.98, "{white}");
    let dark = share(&gray, &made.ink, |p| p[1] < 225);
    assert!(dark > 0.93, "print: {dark}");
}

#[test]
fn an_empty_back_is_blank_and_a_page_with_one_word_is_not() {
    let back = make(&Spec {
        text: false,
        show_through: true,
        holes: true,
        shading: 0.2,
        noise: 4.0,
        bed_margin: None,
        ..Spec::default()
    });
    assert!(is_blank(&back.image, &analyze(&back.image), blank::USUAL));

    let printed = make(&Spec {
        bed_margin: None,
        ..Spec::default()
    });
    assert!(!is_blank(
        &printed.image,
        &analyze(&printed.image),
        blank::USUAL
    ));

    // One short line of small print in the middle: 4 strokes of 3 x 16 px.
    let mut page = back.image;
    for x in [600, 610, 620, 630] {
        for dx in 0..3 {
            for y in 800..816 {
                page.put_pixel(x + dx, y, Rgb([30, 30, 30]));
            }
        }
    }
    assert!(!is_blank(&page, &analyze(&page), blank::USUAL));
    assert!(is_blank(&page, &analyze(&page), 1.0));
}

/// A pale fill behind words stays paper in black and white, and a cropped page
/// keeps no rim of the dark lid.
#[test]
fn a_pale_fill_does_not_turn_black() {
    let made = make(&Spec {
        bed_margin: None,
        table: true,
        color: true,
        ..Spec::default()
    });
    let score = text_score(&black_and_white(&made), &made.ink, &made.photo);
    assert!(score.added < 0.03 && score.lost < 0.03, "{score:?}");
}

/// One side of the glass much darker than the other is still paper all over.
#[test]
fn strong_uneven_light_leaves_no_gray_patches() {
    let made = make(&Spec {
        bed_margin: None,
        shading: 0.4,
        ..Spec::default()
    });
    let white = share(&color(&made, Mode::Magic), &made.paper, |p| {
        p.iter().all(|&c| c >= 250)
    });
    assert!(white > 0.997, "{white}");
    let score = text_score(&black_and_white(&made), &made.ink, &made.photo);
    assert!(score.added < 0.01 && score.lost < 0.01, "{score:?}");
}

/// The pale parts of a photo belong to the photo, and are not bleached to paper.
#[test]
fn magic_punches_no_hole_in_a_photo() {
    let made = make(&Spec {
        bed_margin: None,
        photo: true,
        ..Spec::default()
    });
    let white = share(&color(&made, Mode::Magic), &made.photo, |p| {
        p.iter().all(|&c| c >= 250)
    });
    assert!(white < 0.002, "{white}");
}
