//! Needs pdfinfo, pdftotext, pdfimages and pdftoppm (poppler), and fails
//! without them.

use std::path::{Path, PathBuf};
use std::process::Command;

use image::{GrayImage, Luma, Rgb, RgbImage};
use scan_core::export;
use scan_core::look::Picture;
use scan_core::ocr::Word;
use scan_core::pdf::{Meta, PdfPage, Writer, write};

fn run(program: &str, args: &[&str]) -> String {
    let out = Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{program}: {e}"));
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && errors.trim().is_empty(),
        "{program}: {errors}"
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn saved(dir: &Path, bytes: &[u8]) -> PathBuf {
    let path = dir.join("pages.pdf");
    std::fs::write(&path, bytes).unwrap();
    path
}

fn word(left: u32, top: u32, width: u32, height: u32, text: &str, line: u32) -> Word {
    Word {
        left,
        top,
        width,
        height,
        text: text.into(),
        line: (1, 1, line),
        confidence: 1.0,
    }
}

/// Stripes and blocks, so a flipped or shifted picture shows.
fn marks() -> GrayImage {
    GrayImage::from_fn(1241, 1754, |x, y| {
        Luma([if (x / 7 + y / 40) % 5 == 0 || (x < 300 && y < 100) {
            0
        } else {
            255
        }])
    })
}

#[test]
fn pages_have_their_real_size_title_and_date() {
    // 1240 x 1754 px at 150 dpi is 595.2 x 841.92 pt, A4. 1275 x 1650 px at
    // 150 dpi is 612 x 792 pt, Letter.
    let a4 = Picture::Color(RgbImage::from_pixel(1240, 1754, Rgb([250, 250, 250])));
    let letter = Picture::Gray(GrayImage::from_pixel(1275, 1650, Luma([200])));
    let pages = [
        PdfPage {
            picture: &a4,
            dpi: 150,
            words: &[],
        },
        PdfPage {
            picture: &letter,
            dpi: 150,
            words: &[],
        },
    ];
    let meta = Meta {
        title: "Orchard letter".into(),
        created: Some((2026, 3, 14, 9, 26)),
    };
    let dir = tempfile::tempdir().unwrap();
    let path = saved(dir.path(), &write(&pages, &meta, 80).unwrap());
    let info = run(
        "pdfinfo",
        &["-isodates", "-f", "1", "-l", "2", path.to_str().unwrap()],
    );
    assert!(info.contains("Title:           Orchard letter"), "{info}");
    assert!(info.contains("2026-03-14T09:26"), "{info}");
    assert!(
        info.contains("Page    1 size:  595.276 x 841.89 pts (A4)"),
        "{info}"
    );
    assert!(
        info.contains("Page    2 size:  612 x 792 pts (letter)"),
        "{info}"
    );
    let images = run("pdfimages", &["-list", path.to_str().unwrap()]);
    let rows: Vec<Vec<&str>> = images
        .lines()
        .skip(2)
        .map(|l| l.split_whitespace().collect())
        .collect();
    assert_eq!((rows[0][5], rows[0][8]), ("rgb", "jpeg"), "{images}");
    assert_eq!((rows[1][5], rows[1][8]), ("gray", "jpeg"), "{images}");
}

#[test]
fn recognized_words_can_be_searched_where_they_stand() {
    let picture = Picture::Gray(GrayImage::from_pixel(1240, 1754, Luma([255])));
    let words = [
        word(150, 300, 300, 50, "lantern", 1),
        word(474, 300, 250, 50, "harbor", 1),
        word(150, 900, 400, 50, "Żółć-Ελλάδα", 2),
    ];
    let pages = [PdfPage {
        picture: &picture,
        dpi: 150,
        words: &words,
    }];
    let dir = tempfile::tempdir().unwrap();
    let path = saved(dir.path(), &write(&pages, &Meta::default(), 80).unwrap());
    let text = run("pdftotext", &[path.to_str().unwrap(), "-"]);
    assert!(text.contains("lantern harbor"), "{text}");
    assert!(text.contains("Żółć-Ελλάδα"), "{text}");
    // At 150 dpi a pixel is 0.48 pt: "lantern" spans 72 to 216 pt across and
    // lies 144 to 168 pt from the top.
    let boxes = run("pdftotext", &["-bbox", path.to_str().unwrap(), "-"]);
    let line = boxes
        .lines()
        .find(|l| l.contains(">lantern<"))
        .unwrap_or_else(|| panic!("{boxes}"));
    let value = |name: &str| -> f32 {
        line.split(&format!("{name}=\""))
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    assert!(
        (value("xMin") - 72.0).abs() < 2.0 && (value("xMax") - 216.0).abs() < 3.0,
        "{line}"
    );
    assert!(
        (value("yMin") - 144.0).abs() < 4.0 && (value("yMax") - 168.0).abs() < 4.0,
        "{line}"
    );
    // The text itself is not seen.
    let prefix = dir.path().join("seen");
    run(
        "pdftoppm",
        &[
            "-r",
            "50",
            "-gray",
            "-png",
            path.to_str().unwrap(),
            prefix.to_str().unwrap(),
        ],
    );
    let seen = image::open(dir.path().join("seen-1.png"))
        .unwrap()
        .to_luma8();
    assert!(seen.pixels().all(|p| p.0[0] > 250));
}

#[test]
fn pictures_are_written_with_their_resolution() {
    let picture = Picture::Color(RgbImage::from_pixel(30, 20, Rgb([200, 40, 40])));
    let jpeg = export::jpeg(&picture, 300, 90).unwrap();
    // The JFIF header: units in inches, then 300 x 300.
    assert_eq!(&jpeg[6..11], b"JFIF\0");
    assert_eq!(&jpeg[13..18], &[1, 1, 44, 1, 44]);
    let back = image::load_from_memory(&jpeg).unwrap().to_rgb8();
    assert_eq!(back.dimensions(), (30, 20));
    assert!(back.get_pixel(5, 5).0[0].abs_diff(200) < 4);

    let page = marks();
    let png = export::png(&Picture::BlackWhite(page.clone()), 300).unwrap();
    // 300 dpi is 11811 pixels a meter, and black and white takes one bit.
    let at = png
        .windows(4)
        .position(|w| w == b"pHYs")
        .expect("resolution");
    assert_eq!(&png[at + 4..at + 8], &11811u32.to_be_bytes());
    assert_eq!(png[24], 1);
    assert!(image::load_from_memory(&png).unwrap().to_luma8() == page);
}

/// From a crooked, upside down scan to a PDF that can be searched.
#[test]
fn a_scan_becomes_a_searchable_pdf() {
    use scan_core::edit::Page;
    use scan_core::ocr::Tesseract;
    use scan_core::testpage::{Spec, make};

    let made = make(&Spec {
        angle: 3.0,
        quarter: 1,
        dpi: 300,
        ..Spec::default()
    });
    let mut page = Page::new(made.image, 300);
    page.automatic(Some(&Tesseract::default()));
    let words = page.words(&Tesseract::default()).unwrap();
    let picture = page.picture();
    let pages = [PdfPage {
        picture: &picture,
        dpi: 300,
        words: &words,
    }];
    let dir = tempfile::tempdir().unwrap();
    let path = saved(dir.path(), &write(&pages, &Meta::default(), 80).unwrap());
    let text = run("pdftotext", &[path.to_str().unwrap(), "-"]);
    let mut left: Vec<&str> = text.split_whitespace().collect();
    let found = made
        .words
        .iter()
        .filter(|w| {
            left.iter()
                .position(|l| l == w)
                .map(|i| left.swap_remove(i))
                .is_some()
        })
        .count();
    assert!(
        found * 100 >= made.words.len() * 98,
        "{found} of {}",
        made.words.len()
    );
}

/// Pages added one at a time make the same document as all of them at once.
#[test]
fn a_document_written_page_by_page_is_the_same() {
    let color = Picture::Color(RgbImage::from_pixel(300, 400, Rgb([250, 250, 250])));
    let black = Picture::BlackWhite(marks());
    let words = [word(20, 20, 120, 30, "orchard", 1)];
    let pages = [
        PdfPage {
            picture: &color,
            dpi: 150,
            words: &[],
        },
        PdfPage {
            picture: &black,
            dpi: 150,
            words: &words,
        },
    ];
    let meta = Meta {
        title: "Orchard".into(),
        created: Some((2026, 3, 14, 9, 26)),
    };
    let mut writer = Writer::new(&meta, 80);
    for page in &pages {
        writer.add(page).unwrap();
    }
    let pdf = writer.finish().unwrap();
    assert_eq!(pdf, write(&pages, &meta, 80).unwrap());
    let dir = tempfile::tempdir().unwrap();
    let path = saved(dir.path(), &pdf);
    let out = dir.path().join("out");
    run(
        "pdfimages",
        &["-png", path.to_str().unwrap(), out.to_str().unwrap()],
    );
    let back = image::open(dir.path().join("out-001.png")).unwrap();
    assert!(back.to_luma8() == marks());
    assert!(Writer::new(&meta, 80).finish().is_err());
}
