//! One-channel pictures: brightness, smaller copies and local means.

use fast_image_resize::{
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer, images::Image, images::ImageRef,
};
use image::{GrayImage, RgbImage};
use rayon::prelude::*;

/// Brightness by the usual weights for red, green and blue.
pub fn luma_of(p: [u8; 3]) -> u8 {
    ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29 + 128) >> 8) as u8
}

pub fn luma(image: &RgbImage) -> GrayImage {
    let mut out = vec![0u8; (image.width() * image.height()) as usize];
    out.par_chunks_mut(image.width().max(1) as usize)
        .zip(image.as_raw().par_chunks(image.width().max(1) as usize * 3))
        .for_each(|(out, row)| {
            for (o, p) in out.iter_mut().zip(row.chunks_exact(3)) {
                *o = luma_of([p[0], p[1], p[2]]);
            }
        });
    GrayImage::from_raw(image.width(), image.height(), out).expect("one byte a pixel")
}

fn resize(data: &[u8], w: u32, h: u32, nw: u32, nh: u32, kind: PixelType) -> Vec<u8> {
    let source = ImageRef::new(w, h, data, kind).expect("a whole picture");
    let mut out = Image::new(nw, nh, kind);
    // Averaging the covered area keeps thin lines visible and calms noise.
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Box));
    Resizer::new()
        .resize(&source, &mut out, &options)
        .expect("same pixel type");
    out.into_vec()
}

/// The size whose longer side is at most `long`, and the factor it took.
pub fn fit(w: u32, h: u32, long: u32) -> (u32, u32, f32) {
    let factor = (long as f32 / w.max(h) as f32).min(1.0);
    let side = |v: u32| ((v as f32 * factor).round() as u32).max(1);
    (side(w), side(h), factor)
}

pub fn shrink_gray(image: &GrayImage, w: u32, h: u32) -> GrayImage {
    let data = resize(
        image.as_raw(),
        image.width(),
        image.height(),
        w,
        h,
        PixelType::U8,
    );
    GrayImage::from_raw(w, h, data).expect("one byte a pixel")
}

pub fn shrink_rgb(image: &RgbImage, w: u32, h: u32) -> RgbImage {
    let data = resize(
        image.as_raw(),
        image.width(),
        image.height(),
        w,
        h,
        PixelType::U8x3,
    );
    RgbImage::from_raw(w, h, data).expect("three bytes a pixel")
}

/// Running sums, for the mean of any rectangle in constant time.
pub struct Sums {
    w: usize,
    h: usize,
    at: Vec<u64>,
}

impl Sums {
    pub fn new(image: &GrayImage) -> Sums {
        let (w, h) = (image.width() as usize, image.height() as usize);
        let mut at = vec![0u64; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0u64;
            for x in 0..w {
                row += image.as_raw()[y * w + x] as u64;
                at[(y + 1) * (w + 1) + x + 1] = at[y * (w + 1) + x + 1] + row;
            }
        }
        Sums { w, h, at }
    }

    /// The mean of the square of side `2 * r + 1` around (x, y), cut at the edges.
    pub fn mean(&self, x: usize, y: usize, r: usize) -> f32 {
        let (x0, y0) = (x.saturating_sub(r), y.saturating_sub(r));
        let (x1, y1) = ((x + r + 1).min(self.w), (y + r + 1).min(self.h));
        let s = |x: usize, y: usize| self.at[y * (self.w + 1) + x];
        let sum = s(x1, y1) + s(x0, y0) - s(x0, y1) - s(x1, y0);
        sum as f32 / ((x1 - x0) * (y1 - y0)) as f32
    }
}
