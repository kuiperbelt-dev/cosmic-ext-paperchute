//! Lays a page flat.

use image::RgbImage;
use rayon::prelude::*;

use crate::geom::{Homography, Quad, point};

/// The longest side a flattened page may have.
pub(crate) const MOST: u32 = 20_000;

/// Fills a picture of the given size from `image`, taking each pixel from where
/// `back` puts it. Points outside `image` take `outside`.
fn resample(image: &RgbImage, size: (u32, u32), back: &Homography, outside: [u8; 3]) -> RgbImage {
    let m = &back.0;
    resample_rows(image, size, outside, |y| {
        let fy = y as f64 + 0.5;
        move |x| {
            let fx = x as f64 + 0.5;
            let d = m[6] * fx + m[7] * fy + m[8];
            (
                ((m[0] * fx + m[1] * fy + m[2]) / d - 0.5) as f32,
                ((m[3] * fx + m[4] * fy + m[5]) / d - 0.5) as f32,
            )
        }
    })
}

/// The same with a function for every row, which gives the place of each pixel in it, counted
/// from the middle of the first pixel of `image`.
pub(crate) fn resample_rows<Place: FnMut(usize) -> (f32, f32)>(
    image: &RgbImage,
    (w, h): (u32, u32),
    outside: [u8; 3],
    row_of: impl Fn(usize) -> Place + Sync,
) -> RgbImage {
    let (iw, ih) = (image.width() as usize, image.height() as usize);
    let data = image.as_raw();
    let mut out = vec![0u8; w as usize * h as usize * 3];
    out.par_chunks_mut(w as usize * 3)
        .enumerate()
        .for_each(|(y, row)| {
            let mut place = row_of(y);
            for (x, out) in row.chunks_exact_mut(3).enumerate() {
                let (sx, sy) = place(x);
                if sx < -0.5 || sy < -0.5 || sx > iw as f32 - 0.5 || sy > ih as f32 - 0.5 {
                    out.copy_from_slice(&outside);
                    continue;
                }
                let sx = sx.clamp(0.0, (iw - 1) as f32);
                let sy = sy.clamp(0.0, (ih - 1) as f32);
                let (x0, y0) = (sx as usize, sy as usize);
                let (x1, y1) = ((x0 + 1).min(iw - 1), (y0 + 1).min(ih - 1));
                // Weights in 256ths keep the inner loop in whole numbers.
                let wx = ((sx - x0 as f32) * 256.0) as u32;
                let wy = ((sy - y0 as f32) * 256.0) as u32;
                for c in 0..3 {
                    let at = |x: usize, y: usize| data[(y * iw + x) * 3 + c] as u32;
                    let top = at(x0, y0) * (256 - wx) + at(x1, y0) * wx;
                    let bottom = at(x0, y1) * (256 - wx) + at(x1, y1) * wx;
                    out[c] = ((top * (256 - wy) + bottom * wy + 32768) >> 16) as u8;
                }
            }
        });
    RgbImage::from_raw(w, h, out).expect("three bytes a pixel")
}

/// The part of `image` inside `corners`, laid flat. `None` for corners that do
/// not outline a page.
pub fn flatten(image: &RgbImage, corners: &Quad) -> Option<RgbImage> {
    if !corners.is_convex() {
        return None;
    }
    let (w, h) = corners.flat_size();
    if w < 16 || h < 16 || w > MOST || h > MOST {
        return None;
    }
    let back = Homography::between(&Quad::full(w, h), corners)?;
    Some(resample(image, (w, h), &back, [255; 3]))
}

/// The middle color of the picture's outermost pixels.
fn rim_color(image: &RgbImage) -> [u8; 3] {
    let (w, h) = image.dimensions();
    let mut channels: [Vec<u8>; 3] = Default::default();
    let rim = (0..w)
        .flat_map(|x| [(x, 0), (x, h - 1)])
        .chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]));
    for (x, y) in rim {
        for (c, values) in channels.iter_mut().enumerate() {
            values.push(image.get_pixel(x, y).0[c]);
        }
    }
    channels.map(|mut v| {
        let mid = v.len() / 2;
        *v.select_nth_unstable(mid).1
    })
}

/// The corners, in a picture of this size, of the smallest upright canvas that keeps every pixel
/// of it once it is turned counterclockwise by `angle` degrees.
pub fn canvas(width: u32, height: u32, angle: f32) -> Quad {
    let (w, h) = (width as f32, height as f32);
    let (sin, cos) = angle.to_radians().sin_cos();
    let nw = (w * cos.abs() + h * sin.abs() - 0.01).ceil().max(1.0);
    let nh = (w * sin.abs() + h * cos.abs() - 0.01).ceil().max(1.0);
    let corner = |x: f32, y: f32| {
        let (dx, dy) = (x - nw / 2.0, y - nh / 2.0);
        point(w / 2.0 + dx * cos - dy * sin, h / 2.0 + dx * sin + dy * cos)
    };
    Quad([
        corner(0., 0.),
        corner(nw, 0.),
        corner(nw, nh),
        corner(0., nh),
    ])
}

/// `image` turned counterclockwise by `angle` degrees on a canvas large enough
/// to keep every pixel.
pub fn straighten(image: &RgbImage, angle: f32) -> RgbImage {
    let from = canvas(image.width(), image.height(), angle);
    let (w, h) = from.flat_size();
    let back = Homography::between(&Quad::full(w, h), &from).expect("a turned rectangle");
    resample(image, (w, h), &back, rim_color(image))
}
