//! An A4 sheet as a Brother feeder scanner gives it: measured 2475 by 3320 pixels at 300
//! dpi, between blue or gray surround, and on the front with a black strip over its left side.

use image::{Rgb, RgbImage};
use scan_core::edit::{Page, Shape};
use scan_core::geom::{Quad, point};
use scan_core::look::{Mode, Picture};
use scan_core::sides::borrow;
use scan_core::sizing::{Scale, Size};
use scan_core::strip::Strip;

const PAPER: Rgb<u8> = Rgb([250, 250, 248]);
const BLUE: Rgb<u8> = Rgb([100, 128, 195]);
const GRAY: Rgb<u8> = Rgb([120, 125, 127]);

/// The sheet from `left` across and from the top down, with lines of print.
fn scan(left: u32, surround: Rgb<u8>, strip: u32) -> RgbImage {
    RgbImage::from_fn(2539, 3400, |x, y| {
        if x < strip {
            return Rgb([0; 3]);
        }
        let on = (left..left + 2475).contains(&x) && (20..3340).contains(&y);
        let print = (500..2000).contains(&x)
            && (x / 40) % 3 != 0
            && y % 90 < 14
            && (300..3000).contains(&y);
        match (on, print) {
            (true, true) => Rgb([60; 3]),
            (true, false) => PAPER,
            _ => surround,
        }
    })
}

fn brother(image: RgbImage) -> Page {
    let mut page = Page::new(image, 300);
    page.scanner(Scale::BROTHER);
    page
}

fn color(page: &mut Page) -> RgbImage {
    let mut edit = page.edit();
    edit.look.mode = Mode::Color;
    page.change(edit);
    match page.picture() {
        Picture::Color(c) => c,
        _ => panic!("not in color"),
    }
}

fn black_pixels(picture: &RgbImage) -> usize {
    let dark = |p: &&Rgb<u8>| p.0.iter().all(|&c| c < 15);
    picture.pixels().filter(dark).count()
}

fn corners(page: &Page) -> Quad {
    match page.edit().shape {
        Shape::Corners(q) => q,
        other => panic!("{other:?}"),
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 6.0
}

#[test]
fn a_back_is_made_the_size_of_its_sheet() {
    let mut back = brother(scan(28, GRAY, 0));
    let judged = back.automatic(None);
    assert!(judged.cropped, "{judged:?}");
    assert_eq!(judged.size, Some(Size::A4));
    assert_eq!(back.edit().strip, Strip::default());
    assert_eq!(color(&mut back).dimensions(), (2480, 3508));
}

#[test]
fn a_front_is_looked_at_without_its_dead_strip() {
    let mut front = brother(scan(36, BLUE, 191));
    let judged = front.automatic(None);
    let strip = front.edit().strip;
    assert!(
        (190..=193).contains(&strip.left) && strip.right == 0,
        "{strip:?}"
    );
    // Its width is not seen, so it is no size.
    assert_eq!(judged.size, None);
    assert_eq!(black_pixels(&color(&mut front)), 0);
}

#[test]
fn a_front_with_its_back_is_the_whole_sheet() {
    let mut back = brother(scan(28, GRAY, 0));
    back.automatic(None);
    let mut front = brother(scan(36, BLUE, 191));
    front.automatic(None);
    let found = borrow(
        corners(&back),
        2539,
        Some(corners(&front)),
        front.edit().strip,
    );
    // 36 to 2511 across.
    let [tl, tr, br, _] = found.0;
    assert!(near(tl.x, 36.0) && near(tr.x, 2511.0), "{found:?}");
    assert!(near(tl.y, 20.0) && near(br.y, 3340.0), "{found:?}");
    let mut edit = front.edit();
    edit.shape = Shape::Corners(found);
    edit.fit = back.edit().fit;
    front.change(edit);
    let picture = color(&mut front);
    assert_eq!(picture.dimensions(), (2480, 3508));
    // The strip is in the page now, in the paper's color.
    assert_eq!(black_pixels(&picture), 0);
    assert!(picture.get_pixel(60, 1600).0.iter().all(|&c| c > 235));
}

#[test]
fn another_scanners_picture_keeps_its_black_side() {
    let mut page = Page::new(scan(36, BLUE, 191), 300);
    page.automatic(None);
    assert_eq!(page.edit().strip, Strip::default());
}

#[test]
fn what_is_dark_but_no_strip_is_left_alone() {
    let found = |image: RgbImage| Strip::find(&image);
    let white = Rgb([245; 3]);
    let of = |dark: fn(u32, u32) -> bool| {
        RgbImage::from_fn(
            600,
            800,
            move |x, y| if dark(x, y) { Rgb([0; 3]) } else { white },
        )
    };
    assert_eq!(found(of(|x, _| x < 40)), Strip { left: 41, right: 0 });
    assert_eq!(found(of(|x, _| x >= 560)), Strip { left: 0, right: 41 });
    // A black page.
    assert_eq!(found(of(|_, _| true)), Strip::default());
    // The dark beside a sheet that lies a little askew, and beside one with a torn side.
    assert_eq!(found(of(|x, y| x < 30 + y / 40)), Strip::default());
    assert_eq!(found(of(|x, y| x < 40 + y % 17)), Strip::default());
    // A dark photo's edge is not black, and a soft edge is not sharp.
    let photo = RgbImage::from_fn(600, 800, |x, y| {
        if x < 40 {
            Rgb([(x * 7 + y * 3) as u8 % 50; 3])
        } else {
            white
        }
    });
    assert_eq!(found(photo), Strip::default());
    let soft = RgbImage::from_fn(600, 800, |x, _| {
        Rgb([(x.saturating_sub(40) * 6).min(245) as u8; 3])
    });
    assert_eq!(found(soft), Strip::default());
    // A bar of print that does not run all the way down.
    assert_eq!(found(of(|x, y| x < 40 && y < 700)), Strip::default());
}

#[test]
fn the_borrowed_side_is_mirrored() {
    let back = Quad([
        point(28.0, 10.0),
        point(2503.0, 10.0),
        point(2503.0, 3350.0),
        point(28.0, 3350.0),
    ]);
    let front = borrow(
        back,
        2539,
        None,
        Strip {
            left: 191,
            right: 0,
        },
    );
    assert_eq!(front.0[0], point(36.0, 10.0));
}
