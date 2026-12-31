//! The dark inside of a feeder that is left at the sides of a sheet, a millimeter or so.

use image::RgbImage;

use crate::find::DARK;
use crate::geom::{Quad, point};
use crate::plane::luma_of;

/// As deep as such a rim can be, in millimeters. What is dark farther in is print.
const DEEPEST: f32 = 3.0;
/// Left out at both ends of a side, where the next side's rim lies.
const ENDS: f32 = 4.0;
const POINTS: usize = 400;
/// A line with fewer of them in the picture says nothing.
const FEWEST: usize = 8;
/// The share of a line that is dark where a rim begins, and at most behind it.
const RIM: f32 = 0.1;
const BEHIND: f32 = 0.02;
/// The blurred edge behind the rim, in millimeters.
const BLUR: f32 = 0.17;

/// The outline with every side moved in past the rim along it.
pub fn without(image: &RgbImage, quad: Quad, dpi: u32) -> Quad {
    let pixels = |mm: f32| mm * dpi as f32 / 25.4;
    let sides: [_; 4] = std::array::from_fn(|i| {
        let (a, b) = (quad.0[i], quad.0[(i + 1) % 4]);
        let long = a.distance(b).max(1.0);
        let along = ((b.x - a.x) / long, (b.y - a.y) / long);
        let inward = (-along.1, along.0);
        let ends = pixels(ENDS).min(long / 4.0);
        // Of the points of the line this deep that are in the picture, how many, and the dark ones.
        let line = |deep: usize| {
            let step = (long - 2.0 * ends) / POINTS as f32;
            let seen = (0..POINTS).filter_map(|n| {
                let t = ends + n as f32 * step;
                let x = a.x + along.0 * t + inward.0 * deep as f32;
                let y = a.y + along.1 * t + inward.1 * deep as f32;
                let inside = x >= 0.0 && y >= 0.0;
                let pixel = inside.then(|| image.get_pixel_checked(x as u32, y as u32))??;
                Some((luma_of(pixel.0) as f32) < DARK)
            });
            seen.fold((0, 0), |(all, dark), is| (all + 1, dark + is as usize))
        };
        let lines: Vec<_> = (0..=pixels(DEEPEST) as usize).map(line).collect();
        let share = |&(all, dark): &(usize, usize)| dark as f32 / all.max(1) as f32;
        // It begins where the picture does, not farther in.
        let first = lines.iter().position(|l| l.0 >= FEWEST);
        let rim = first.filter(|&f| share(&lines[f]) >= RIM);
        let behind = rim.and_then(|r| (r..lines.len()).find(|&d| share(&lines[d]) <= BEHIND));
        let by = behind.map_or(0.0, |d| d as f32 + pixels(BLUR));
        (inward.0 * by, inward.1 * by)
    });
    Quad(std::array::from_fn(|i| {
        let (p, before, after) = (quad.0[i], sides[(i + 3) % 4], sides[i]);
        point(p.x + before.0 + after.0, p.y + before.1 + after.1)
    }))
}
