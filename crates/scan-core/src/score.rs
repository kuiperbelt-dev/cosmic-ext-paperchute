//! How well a cleaned page keeps the truth of a made-up one.

use image::GrayImage;

/// Text pixels lost and marks added, as shares of the true text pixels.
#[derive(Debug, Clone, Copy)]
pub struct Score {
    pub lost: f32,
    pub added: f32,
}

/// Compares a black and white page with the true ink. A pixel one away from its
/// truth counts as neither lost nor added: that is where an edge is rounded.
/// Marks inside `ignore` (a photo) are not counted.
pub fn text_score(shown: &GrayImage, ink: &GrayImage, ignore: &GrayImage) -> Score {
    let (w, h) = (shown.width() as i64, shown.height() as i64);
    let near = |mask: &GrayImage, x: i64, y: i64, value: u8| {
        (-1..=1).any(|dy| {
            (-1..=1).any(|dx| {
                let (x, y) = (x + dx, y + dy);
                x >= 0
                    && y >= 0
                    && x < w
                    && y < h
                    && mask.get_pixel(x as u32, y as u32).0[0] == value
            })
        })
    };
    let (mut truth, mut lost, mut added) = (0u64, 0u64, 0u64);
    for (x, y, p) in ink.enumerate_pixels() {
        let (xi, yi) = (x as i64, y as i64);
        if ignore.get_pixel(x, y).0[0] == 255 {
            continue;
        }
        if p.0[0] == 255 {
            truth += 1;
            if !near(shown, xi, yi, 0) {
                lost += 1;
            }
        } else if shown.get_pixel(x, y).0[0] == 0 && !near(ink, xi, yi, 255) {
            added += 1;
        }
    }
    let truth = truth.max(1) as f32;
    Score {
        lost: lost as f32 / truth,
        added: added as f32 / truth,
    }
}
