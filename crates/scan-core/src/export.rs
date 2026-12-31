//! Pages as PNG and JPEG files, with their resolution.

use jpeg_encoder::{ColorType, Encoder, PixelDensity, PixelDensityUnit};

use crate::look::Picture;

/// JPEG quality used when a person has not chosen one.
pub const QUALITY: u8 = 85;

#[derive(Debug)]
pub struct EncodeError(pub String);

impl std::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "could not write the picture: {}", self.0)
    }
}

impl std::error::Error for EncodeError {}

fn failed(e: impl std::fmt::Display) -> EncodeError {
    EncodeError(e.to_string())
}

pub fn jpeg(picture: &Picture, dpi: u32, quality: u8) -> Result<Vec<u8>, EncodeError> {
    let (data, w, h, kind) = match picture {
        Picture::Color(c) => (c.as_raw(), c.width(), c.height(), ColorType::Rgb),
        Picture::Gray(g) | Picture::BlackWhite(g) => {
            (g.as_raw(), g.width(), g.height(), ColorType::Luma)
        }
    };
    let side = |v: u32| u16::try_from(v).map_err(|_| failed("too large for JPEG"));
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, quality);
    let dpi = dpi.min(u16::MAX as u32) as u16;
    encoder.set_density(PixelDensity {
        density: (dpi, dpi),
        unit: PixelDensityUnit::Inches,
    });
    encoder
        .encode(data, side(w)?, side(h)?, kind)
        .map_err(failed)?;
    Ok(out)
}

/// The pixels of a black and white page at one bit each, rows padded to bytes,
/// a set bit for white.
fn bits(page: &image::GrayImage) -> Vec<u8> {
    let w = page.width() as usize;
    page.as_raw()
        .chunks_exact(w)
        .flat_map(|row| {
            row.chunks(8).map(|eight| {
                eight
                    .iter()
                    .enumerate()
                    .fold(0u8, |byte, (i, &v)| byte | (((v >= 128) as u8) << (7 - i)))
            })
        })
        .collect()
}

pub fn png(picture: &Picture, dpi: u32) -> Result<Vec<u8>, EncodeError> {
    let (data, w, h, color, depth) = match picture {
        Picture::Color(c) => (
            c.as_raw().clone(),
            c.width(),
            c.height(),
            png::ColorType::Rgb,
            png::BitDepth::Eight,
        ),
        Picture::Gray(g) => (
            g.as_raw().clone(),
            g.width(),
            g.height(),
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
        ),
        Picture::BlackWhite(g) => (
            bits(g),
            g.width(),
            g.height(),
            png::ColorType::Grayscale,
            png::BitDepth::One,
        ),
    };
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w, h);
    encoder.set_color(color);
    encoder.set_depth(depth);
    let per_meter = (dpi as f32 / 0.0254).round() as u32;
    encoder.set_pixel_dims(Some(png::PixelDimensions {
        xppu: per_meter,
        yppu: per_meter,
        unit: png::Unit::Meter,
    }));
    let mut writer = encoder.write_header().map_err(failed)?;
    writer.write_image_data(&data).map_err(failed)?;
    writer.finish().map_err(failed)?;
    Ok(out)
}
