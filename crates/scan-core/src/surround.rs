//! Whether something around the paper is left on a page: a strip of lid or of a feeder's inside
//! along a whole side. White paper on a white lid shows none, and neither does a page that fills
//! its picture. Where it could as well be print, it is taken for print.

use image::{Rgb, RgbImage};

/// Levels by which a strip is darker than the paper where it can be told from it.
const APART: i32 = 15;
/// Levels by which a strip's pixels may differ from its own level, as noise does.
const NOISE: i32 = 12;
/// Share of a line that is at the strip's level. A line with print in it falls short.
const EVEN: f32 = 0.97;
/// A band wider than this share of the page is part of what is printed on it.
const WIDEST: f32 = 0.1;

/// `page` is the page as it is shown, after whatever crop is applied.
pub fn left_around(page: &RgbImage) -> bool {
    let (width, height) = page.dimensions();
    if width.min(height) < 40 {
        return false;
    }
    let level = |x: u32, y: u32| {
        let Rgb([r, g, b]) = *page.get_pixel(x, y);
        ((u32::from(r) + u32::from(g) + u32::from(b)) / 3) as u8
    };
    let every = (0..height).step_by(4);
    let paper = i32::from(median(
        every
            .flat_map(|y| (0..width).step_by(4).map(move |x| (x, y)))
            .map(|(x, y)| level(x, y))
            .collect(),
    ));
    // Each side: how long its lines are, how many lie before the middle, and a pixel of them.
    (0..4).any(|side| {
        let (long, deep) = if side < 2 {
            (width, height)
        } else {
            (height, width)
        };
        let line = |v: u32| -> Vec<u8> {
            (0..long)
                .map(|u| match side {
                    0 => level(u, v),
                    1 => level(u, height - 1 - v),
                    2 => level(v, u),
                    _ => level(width - 1 - v, u),
                })
                .collect()
        };
        // The outermost line may be blurred into what lies beyond the picture.
        let edge = line(1);
        let strip = i32::from(median(edge.clone()));
        let at = |line: &[u8], want: i32| {
            let near = line
                .iter()
                .filter(|&&l| (i32::from(l) - want).abs() <= NOISE);
            near.count() as f32 >= line.len() as f32 * EVEN
        };
        if paper - strip <= APART || !at(&edge, strip) {
            return false;
        }
        let widest = (deep as f32 * WIDEST) as u32;
        let Some(end) = (2..widest).find(|&v| !at(&line(v), strip)) else {
            return false;
        };
        // Behind a strip comes bare paper, behind a bar of print its lettering.
        (end + 2..end + 5).any(|v| {
            let behind = line(v);
            let bare = behind
                .iter()
                .filter(|&&l| (i32::from(l) - paper).abs() <= NOISE);
            bare.count() as f32 >= behind.len() as f32 * EVEN
        })
    })
}

fn median(mut levels: Vec<u8>) -> u8 {
    let middle = levels.len() / 2;
    *levels.select_nth_unstable(middle).1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of one level with lines of print, and with `level` wherever `part` gives one.
    fn page(paper: u8, part: impl Fn(u32, u32) -> Option<u8>) -> RgbImage {
        RgbImage::from_fn(300, 400, |x, y| {
            let print = (50..250).contains(&x) && y % 20 < 4 && (60..340).contains(&y);
            let level = part(x, y).unwrap_or(if print { 30 } else { paper });
            Rgb([level; 3])
        })
    }

    #[test]
    fn a_page_that_fills_the_picture_has_nothing_around_it() {
        assert!(!left_around(&page(245, |_, _| None)));
        // A dark photo to every side, uneven as photos are.
        let photo = |x: u32, y: u32| Some(((x * 7 + y * 13) % 90) as u8);
        assert!(!left_around(&page(245, photo)));
        // White on a white lid.
        assert!(!left_around(&page(246, |x, _| (x < 12).then_some(238))));
    }

    #[test]
    fn a_strip_of_lid_along_a_whole_side_is_left_over() {
        for part in [
            (|x, _| (x < 9).then_some(25)) as fn(u32, u32) -> Option<u8>,
            |x, _| (x >= 291).then_some(180),
            |_, y| (y < 12).then_some(25),
            |_, y| (y >= 385).then_some(170),
        ] {
            assert!(left_around(&page(245, part)));
        }
    }

    #[test]
    fn print_that_reaches_the_edge_is_not() {
        // A dark header with lettering in it.
        let header = |x: u32, y: u32| {
            let letter = (40..200).contains(&x) && (10..20).contains(&y) && x % 6 < 3;
            (y < 30).then_some(if letter { 240 } else { 30 })
        };
        assert!(!left_around(&page(245, header)));
        // A film strip down one side, with its holes.
        let film = |x: u32, y: u32| (x < 24).then_some(if y % 30 < 10 && x > 6 { 230 } else { 20 });
        assert!(!left_around(&page(245, film)));
        // A broad bar, and one that stops short of the side.
        assert!(!left_around(&page(245, |_, y| (y < 90).then_some(30))));
        let short = |x: u32, y: u32| (y < 20 && x < 200).then_some(30);
        assert!(!left_around(&page(245, short)));
    }
}
