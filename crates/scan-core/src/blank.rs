//! Tells empty pages, such as the backs of a one-sided stack.

use image::RgbImage;

use crate::look::{Analysis, Look, Mode, Picture, render};
use crate::plane;

/// The sensitivity used when a person has not chosen one.
pub const USUAL: f32 = 0.5;

/// Longer side of the copy that is judged.
const JUDGE: u32 = 1200;

/// The share of the page, away from its margins, that carries marks.
pub fn ink_share(page: &RgbImage, analysis: &Analysis) -> f32 {
    let (w, h, _) = plane::fit(page.width(), page.height(), JUDGE);
    let small = plane::shrink_rgb(page, w, h);
    let look = Look {
        mode: Mode::BlackWhite,
        ..Look::default()
    };
    let Picture::BlackWhite(marks) = render(&small, analysis, &look) else {
        return 0.0;
    };
    // Punched holes, staples and edge shadows live in the margins.
    let (left, top) = (w * 8 / 100, h * 5 / 100);
    let black = |x: u32, y: u32| marks.get_pixel(x, y).0[0] == 0;
    let (mut ink, mut all) = (0u32, 0u32);
    for y in top.max(1)..h.saturating_sub(top.max(1)) {
        for x in left.max(1)..w.saturating_sub(left.max(1)) {
            all += 1;
            // A lone speck is dust; a mark has black around it.
            if black(x, y) {
                let near = (y - 1..=y + 1)
                    .flat_map(|yy| (x - 1..=x + 1).map(move |xx| (xx, yy)))
                    .filter(|&(xx, yy)| black(xx, yy))
                    .count();
                ink += (near >= 4) as u32;
            }
        }
    }
    ink as f32 / all.max(1) as f32
}

/// Whether the page counts as empty. A higher `sensitivity`, 0 to 1, lets more
/// marks pass as empty.
pub fn is_blank(page: &RgbImage, analysis: &Analysis, sensitivity: f32) -> bool {
    ink_share(page, analysis) <= 0.000005 * 100f32.powf(sensitivity.clamp(0.0, 1.0))
}
