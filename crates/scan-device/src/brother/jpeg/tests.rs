use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

use super::*;

/// Smooth slopes with a few hard edges, made up.
fn picture(width: usize, height: usize) -> Vec<u8> {
    (0..width * height)
        .flat_map(|i| {
            let (x, y) = (i % width, i / width);
            let mark = if (x / 16 + y / 16) % 5 == 0 { 60 } else { 0 };
            [
                (x * 2 - mark.min(x * 2)) as u8,
                (y * 3) as u8,
                200 - mark as u8,
            ]
        })
        .collect()
}

fn encoded(width: usize, height: usize, sampling: SamplingFactor, restart: u16) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, 90);
    encoder.set_sampling_factor(sampling);
    if restart > 0 {
        encoder.set_restart_interval(restart);
    }
    encoder
        .encode(
            &picture(width, height),
            width as u16,
            height as u16,
            ColorType::Rgb,
        )
        .unwrap();
    bytes
}

/// Every row there is, handed the data in pieces of `piece` bytes.
fn decoded(bytes: &[u8], piece: usize, width: usize, gray: bool) -> (Vec<u8>, usize) {
    let mut jpeg = Jpeg::default();
    let (mut out, mut lines) = (Vec::new(), 0);
    for part in bytes.chunks(piece) {
        jpeg.push(part);
        loop {
            match jpeg.rows(width, gray, &mut out).unwrap() {
                0 => break,
                n => lines += n,
            }
        }
    }
    (out, lines)
}

fn far(a: &[u8], b: &[u8]) -> (u8, f64) {
    assert_eq!(a.len(), b.len());
    let each = || a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
    let mean = each().map(f64::from).sum::<f64>() / a.len() as f64;
    (each().max().unwrap_or(0), mean)
}

#[test]
fn pictures_read_as_another_decoder_reads_them() {
    use SamplingFactor::*;
    for (sampling, restart, most, mean) in [
        (F_1_1, 0, 3, 0.6),
        (F_1_1, 3, 3, 0.6),
        // Color is repeated here and smoothed there.
        (F_2_2, 0, 40, 2.0),
        (F_2_1, 5, 40, 2.0),
    ] {
        let bytes = encoded(83, 61, sampling, restart);
        let other = image::load_from_memory(&bytes).unwrap().into_rgb8();
        let (ours, lines) = decoded(&bytes, bytes.len(), 83, false);
        assert_eq!(lines, 61);
        let (worst, average) = far(&ours, other.as_raw());
        assert!(
            worst <= most && average <= mean,
            "{sampling:?} {restart}: {worst} {average}"
        );
    }
}

#[test]
fn a_page_whose_data_stops_has_the_rows_that_came() {
    let bytes = encoded(64, 256, SamplingFactor::F_2_2, 0);
    let (all, lines) = decoded(&bytes, bytes.len(), 64, false);
    assert_eq!(lines, 256);
    let mut before = 0;
    for cut in [bytes.len() * 2 / 3, bytes.len() * 9 / 10] {
        let (some, lines) = decoded(&bytes[..cut], 100, 64, false);
        // Whole rows of 16, and more of them for more data.
        assert!(lines > before && lines < 256 && lines % 16 == 0, "{lines}");
        assert_eq!(some, all[..lines * 64 * 3]);
        before = lines;
    }
    // An end marker after data that stopped changes nothing.
    let mut cut = bytes[..bytes.len() * 9 / 10].to_vec();
    cut.extend_from_slice(&[0xff, 0xd9]);
    assert_eq!(decoded(&cut, cut.len(), 64, false).1, before);
}

#[test]
fn gray_is_the_light_of_each_pixel_and_the_width_is_cut() {
    // Blocks of one color each: red, then white.
    let mut pixels = Vec::new();
    for _ in 0..16 {
        pixels.extend((0..32).flat_map(|x| if x < 16 { [255, 0, 0] } else { [255, 255, 255] }));
    }
    let mut bytes = Vec::new();
    Encoder::new(&mut bytes, 100)
        .encode(&pixels, 32, 16, ColorType::Rgb)
        .unwrap();
    let (gray, lines) = decoded(&bytes, bytes.len(), 20, true);
    assert_eq!((lines, gray.len()), (16, 16 * 20));
    // 0.299 of full red is 76.
    assert!(gray[0].abs_diff(76) <= 2, "{}", gray[0]);
    assert!(gray[19] >= 253);
    let (color, _) = decoded(&bytes, bytes.len(), 20, false);
    assert_eq!(color.len(), 16 * 20 * 3);
    assert!(
        color[0] >= 250 && color[1] <= 5 && color[2] <= 5,
        "{:?}",
        &color[..3]
    );
}

#[test]
fn spoiled_data_is_refused_or_read_short_and_never_panics() {
    let good = encoded(48, 48, SamplingFactor::F_2_2, 2);
    let mut seed = 1u32;
    let mut random = move |below: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 8) as usize % below
    };
    for _ in 0..3000 {
        let mut bytes = good.clone();
        for _ in 0..1 + random(8) {
            let at = random(bytes.len());
            bytes[at] = random(256) as u8;
        }
        let mut jpeg = Jpeg::default();
        jpeg.push(&bytes);
        let mut out = Vec::new();
        while matches!(jpeg.rows(MOST_WIDTH, false, &mut out), Ok(n) if n > 0) {
            out.clear();
        }
    }
}
