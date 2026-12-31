//! Before and after pictures of the made-up cases.

use std::path::Path;

use image::{Rgb, RgbImage, imageops};
use scan_core::edit::{Page, Shape};
use scan_core::look::{Mode, Picture};
use scan_core::ocr::Tesseract;
use scan_core::testpage::{label, make};

use crate::accuracy::cases;

/// Height of a picture on a sheet.
const TALL: u32 = 620;
const WIDE: u32 = 520;
const PER_SHEET: usize = 4;

fn thumb(picture: Picture) -> RgbImage {
    let full = match picture {
        Picture::Color(c) => c,
        Picture::Gray(g) | Picture::BlackWhite(g) => {
            RgbImage::from_fn(g.width(), g.height(), |x, y| {
                Rgb([g.get_pixel(x, y).0[0]; 3])
            })
        }
    };
    let factor = (TALL as f32 / full.height() as f32).min(WIDE as f32 / full.width() as f32);
    let side = |v: u32| (v as f32 * factor) as u32;
    imageops::resize(
        &full,
        side(full.width()),
        side(full.height()),
        imageops::FilterType::Triangle,
    )
}

/// One row per case: the scan with the found corners, then Magic, gray and black
/// and white. A second picture shows a piece of each at full size.
pub fn run(dir: &Path, dpi: u32) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(dir)?;
    let tesseract = Tesseract::default();
    let cases = cases(dpi);
    for (number, group) in cases.chunks(PER_SHEET).enumerate() {
        let blue = Rgb([110, 130, 150]);
        let mut sheet =
            RgbImage::from_pixel(4 * (WIDE + 10) + 10, group.len() as u32 * (TALL + 40), blue);
        let mut close = RgbImage::from_pixel(4 * 510, group.len() as u32 * 340, blue);
        for (row, (name, spec)) in group.iter().enumerate() {
            let made = make(spec);
            let mut page = Page::new(made.image.clone(), dpi);
            let judged = page.automatic(Some(&tesseract));
            let edit = page.edit();
            let mut scan = made.image.clone();
            if let Shape::Corners(c) = edit.shape {
                for i in 0..4 {
                    let (a, b) = (c.0[i], c.0[(i + 1) % 4]);
                    for k in 0..3000 {
                        let t = k as f32 / 3000.0;
                        let (x, y) = (a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
                        for (dx, dy) in (-3i32..=3).flat_map(|dx| (-3..=3).map(move |dy| (dx, dy)))
                        {
                            let (px, py) = (x as i32 + dx, y as i32 + dy);
                            if px >= 0
                                && py >= 0
                                && (px as u32) < scan.width()
                                && (py as u32) < scan.height()
                            {
                                scan.put_pixel(px as u32, py as u32, Rgb([230, 40, 40]));
                            }
                        }
                    }
                }
            }
            let mut pictures = vec![Picture::Color(scan)];
            for mode in [Mode::Magic, Mode::Gray, Mode::BlackWhite] {
                let mut e = page.edit();
                e.look.mode = mode;
                page.change(e);
                pictures.push(page.picture());
            }
            let y = row as u32 * (TALL + 40);
            let shape = match edit.shape {
                Shape::AsScanned => "left as scanned".to_string(),
                Shape::Straightened(a) => format!("straightened {a:.1}"),
                Shape::Corners(_) => "cropped to the edges".to_string(),
            };
            let note = format!(
                "{name}: {shape}, turn {}, empty {}",
                edit.turn, judged.blank
            );
            label(&mut sheet, 10, y + 26, 24.0, &note);
            label(&mut close, 10, row as u32 * 340 + 26, 24.0, name);
            for (column, picture) in pictures.into_iter().enumerate() {
                let full = match &picture {
                    Picture::Color(c) => c.clone(),
                    Picture::Gray(g) | Picture::BlackWhite(g) => {
                        RgbImage::from_fn(g.width(), g.height(), |x, y| {
                            Rgb([g.get_pixel(x, y).0[0]; 3])
                        })
                    }
                };
                // A piece from the upper left part of the page, at full size.
                let (w, h) = (500.min(full.width()), 300.min(full.height()));
                let at = (full.width() / 12, full.height() * 3 / 10);
                let piece = imageops::crop_imm(
                    &full,
                    at.0.min(full.width() - w),
                    at.1.min(full.height() - h),
                    w,
                    h,
                )
                .to_image();
                imageops::replace(
                    &mut close,
                    &piece,
                    column as i64 * 510,
                    row as i64 * 340 + 36,
                );
                imageops::replace(
                    &mut sheet,
                    &thumb(picture),
                    (column as u32 * (WIDE + 10) + 10) as i64,
                    (y + 36) as i64,
                );
            }
        }
        sheet.save(dir.join(format!("sheet-{}.png", number + 1)))?;
        close.save(dir.join(format!("close-{}.png", number + 1)))?;
    }
    Ok(())
}
