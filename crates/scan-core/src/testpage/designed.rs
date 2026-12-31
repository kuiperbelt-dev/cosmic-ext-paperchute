//! Made-up pages that are mostly pictures: posters, flyers and line drawings,
//! drawn upright. The same seed gives the same page.

use image::{Rgb, RgbImage};

use super::{A4, Rng, Sheet, draw_photo, load_font};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Design {
    /// A large picture under a headline, a few lines below.
    Poster,
    /// Colored bands, a picture and short lines in several sizes.
    Flyer,
    /// Lines and shapes without a single word.
    Drawing,
}

const HEADLINES: &[&str] = &[
    "SUMMER FAIR",
    "OPEN GARDEN",
    "RIVER WALK",
    "BOOK MARKET",
    "MUSIC NIGHT",
    "HARVEST DAY",
    "NOON SWIM",
    "LANTERNS",
];
const LINES: &[&str] = &[
    "Saturday from ten",
    "Free entry for members",
    "Bring your friends",
    "Behind the old library",
    "Food and drinks all day",
    "Tickets at the door",
    "Every first Sunday",
    "Music in the meadow",
];
const SHORT: &[&str] = &["JUNE 14", "2 PM", "HALL B", "$5", "NEW", "FREE"];

const INK: [f32; 3] = [0.08, 0.08, 0.1];
const WHITE: [f32; 3] = [1.0, 1.0, 1.0];

fn pick<'a>(rng: &mut Rng, of: &[&'a str]) -> &'a str {
    of[rng.below(of.len())]
}

/// The page, `dpi` pixels to the inch, on paper of A4 size.
pub fn designed(design: Design, dpi: u32, seed: u64) -> RgbImage {
    let mm = dpi as f32 / 25.4;
    let (w, h) = ((A4.0 * mm) as u32, (A4.1 * mm) as u32);
    let mut sheet = Sheet::new(w, h);
    let mut rng = Rng::new(seed.wrapping_mul(31).wrapping_add(design as u64));
    match design {
        Design::Poster => poster(&mut sheet, &mut rng, seed, mm),
        Design::Flyer => flyer(&mut sheet, &mut rng, seed, mm),
        Design::Drawing => drawing(&mut sheet, &mut rng, mm),
    }
    let mut image = RgbImage::new(w, h);
    for (to, from) in image.pixels_mut().zip(&sheet.rgb) {
        let grain = rng.normal() * 2.0;
        *to = Rgb(from.map(|v| (v * 243.0 + grain).clamp(0.0, 255.0) as u8));
    }
    image
}

/// A line of text with its middle at `x`, made smaller where it would not fit.
fn centered(sheet: &mut Sheet, size: f32, x: f32, y: f32, text: &str, color: [f32; 3]) {
    let font = load_font();
    let width = |size: f32| Sheet::new(1, 1).word(&font, size, 0.0, 0.0, text, color);
    let most = sheet.w as f32 * 0.9;
    let size = size.min(size * most / width(size));
    sheet.word(&font, size, x - width(size) / 2.0, y, text, color);
}

fn poster(sheet: &mut Sheet, rng: &mut Rng, seed: u64, mm: f32) {
    let (w, h) = (sheet.w as f32, sheet.h as f32);
    let middle = w / 2.0;
    centered(
        sheet,
        30.0 * mm,
        middle,
        42.0 * mm,
        pick(rng, HEADLINES),
        INK,
    );
    let top = 55.0 * mm;
    let picture = (h * (0.5 + 0.1 * rng.unit())) as u32;
    draw_photo(
        sheet,
        rng,
        (w * 0.06) as u32,
        top as u32,
        (w * 0.88) as u32,
        picture,
    );
    let mut y = top + picture as f32 + 16.0 * mm;
    // Every other poster has next to nothing to read below its picture.
    let lines = if seed.is_multiple_of(2) { 1 } else { 3 };
    for _ in 0..lines {
        centered(sheet, 8.0 * mm, middle, y, pick(rng, LINES), INK);
        y += 12.0 * mm;
    }
}

fn flyer(sheet: &mut Sheet, rng: &mut Rng, seed: u64, mm: f32) {
    let (w, h) = (sheet.w, sheet.h);
    let band = [
        0.1 + 0.3 * rng.unit(),
        0.2 + 0.3 * rng.unit(),
        0.4 + 0.3 * rng.unit(),
    ];
    let (middle, tall) = (w as f32 / 2.0, (48.0 * mm) as u32);
    sheet.fill(0, 0, w, tall, band, false);
    centered(
        sheet,
        22.0 * mm,
        middle,
        31.0 * mm,
        pick(rng, HEADLINES),
        WHITE,
    );
    let picture = (h as f32 * 0.34) as u32;
    draw_photo(sheet, rng, w / 12, tall + h / 40, w * 5 / 6, picture);
    let mut y = (tall + picture + h / 40) as f32 + 18.0 * mm;
    centered(sheet, 14.0 * mm, middle, y, pick(rng, SHORT), band);
    for _ in 0..2 + seed % 3 {
        y += 13.0 * mm;
        centered(sheet, 6.0 * mm, middle, y, pick(rng, LINES), INK);
    }
    sheet.fill(
        0,
        h - (22.0 * mm) as u32,
        w,
        (22.0 * mm) as u32,
        band,
        false,
    );
    centered(
        sheet,
        7.0 * mm,
        middle,
        h as f32 - 9.0 * mm,
        pick(rng, LINES),
        WHITE,
    );
    // Some carry a line up their side, which reads in another direction than the rest.
    if seed.is_multiple_of(3) {
        side_line(sheet, 6.0 * mm, pick(rng, LINES), 3.0 * mm);
    }
}

/// A line of text that reads from the bottom of the page to its top, `from_left` of the edge.
fn side_line(sheet: &mut Sheet, size: f32, text: &str, from_left: f32) {
    let font = load_font();
    let mut strip = Sheet::new(sheet.h, (size * 1.4) as u32);
    strip.word(&font, size, sheet.h as f32 * 0.3, size, text, INK);
    for y in 0..strip.h {
        for x in 0..strip.w {
            let i = (y * strip.w + x) as usize;
            if strip.ink[i] != 0 {
                let to = (from_left as u32 + y, sheet.h - 1 - x);
                sheet.paint(to.0 as i64, to.1 as i64, strip.rgb[i], 1.0, true);
            }
        }
    }
}

fn drawing(sheet: &mut Sheet, rng: &mut Rng, mm: f32) {
    let (w, h) = (sheet.w as f32, sheet.h as f32);
    let thick = (0.8 * mm) as u32;
    // Ground, a house on it and round shapes in the sky.
    let ground = h * 0.75;
    sheet.fill(
        (w * 0.08) as u32,
        ground as u32,
        (w * 0.84) as u32,
        thick,
        INK,
        true,
    );
    let (hw, hh) = (w * 0.4, h * 0.2);
    let (left, top) = (w * (0.15 + 0.2 * rng.unit()), ground - hh);
    for x in [left, left + hw] {
        sheet.fill(x as u32, top as u32, thick, hh as u32, INK, true);
    }
    sheet.fill(left as u32, top as u32, hw as u32, thick, INK, true);
    for step in 0..=(hw / 2.0) as u32 {
        let rise = step as f32 * 0.6;
        for x in [left + step as f32, left + hw - step as f32] {
            sheet.fill(x as u32, (top - rise) as u32, thick, thick, INK, true);
        }
    }
    for _ in 0..4 {
        let (cx, cy) = (w * (0.1 + 0.8 * rng.unit()), h * (0.1 + 0.3 * rng.unit()));
        let r = (8.0 + 14.0 * rng.unit()) * mm;
        for at in 0..720 {
            let (sin, cos) = (at as f32 / 720.0 * std::f32::consts::TAU).sin_cos();
            sheet.fill(
                (cx + r * cos) as u32,
                (cy + r * sin) as u32,
                thick,
                thick,
                INK,
                true,
            );
        }
    }
}
