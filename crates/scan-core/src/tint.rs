//! The color cast of one side of a scan. A Brother's fronts come out blue and its backs
//! neutral, white being white on both. A power for each channel that brings the color around a
//! front to the color around a back takes the cast off and leaves white as it is.

use image::RgbImage;

/// Powers of red, green and blue in thousandths; all 0 is no correction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Tint(pub [u16; 3]);

/// Levels between the strongest and weakest channel from which a gray is clearly tinted, and
/// below which it is taken for neutral.
const TINTED: u8 = 40;
const NEUTRAL: u8 = 25;
/// The least and most a power is.
const LIMITS: (f32, f32) = (0.5, 4.0);

fn spread(color: [u8; 3]) -> u8 {
    let [r, g, b] = color;
    r.max(g).max(b) - r.min(g).min(b)
}

/// Whether this color around a sheet shows a cast.
pub fn tinted(color: [u8; 3]) -> bool {
    spread(color) > TINTED
}

impl Tint {
    /// What brings `front`, the color around a tinted side, to `back`, the same inside seen
    /// without a cast. `None` unless the one is clearly tinted and the other is not.
    pub fn between(front: [u8; 3], back: [u8; 3]) -> Option<Tint> {
        if !tinted(front) || spread(back) >= NEUTRAL {
            return None;
        }
        Some(Tint(std::array::from_fn(|c| {
            let level = |v: u8| (f32::from(v.clamp(1, 254)) / 255.0).ln();
            let power = (level(back[c]) / level(front[c])).clamp(LIMITS.0, LIMITS.1);
            (power * 1000.0).round() as u16
        })))
    }

    pub fn is_none(&self) -> bool {
        *self == Tint::default()
    }

    /// The picture without the cast.
    pub fn apply(&self, image: &RgbImage) -> RgbImage {
        let tables = self.0.map(|power| {
            let power = f32::from(power) / 1000.0;
            std::array::from_fn::<u8, 256, _>(|v| {
                (255.0 * (v as f32 / 255.0).powf(power)).round() as u8
            })
        });
        let mut out = image.clone();
        for pixel in out.pixels_mut() {
            for (value, table) in pixel.0.iter_mut().zip(&tables) {
                *value = table[usize::from(*value)];
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    const BLUE: [u8; 3] = [98, 125, 196];
    const GRAY: [u8; 3] = [109, 115, 117];

    #[test]
    fn colors_survive_the_correction() {
        let tint = Tint::between(BLUE, GRAY).unwrap();
        // Paper, black ink, red, green, blue and yellow.
        let colors: [[u8; 3]; 6] = [
            [250, 250, 250],
            [20, 20, 20],
            [200, 30, 40],
            [40, 160, 60],
            [30, 60, 190],
            [240, 210, 40],
        ];
        // The cast, the other way round: ln(98/255) / ln(109/255) and so on.
        let cast = [1.1254, 0.8950, 0.3376];
        let page = RgbImage::from_fn(60, 10, |x, _| {
            let color = colors[x as usize / 10];
            Rgb(std::array::from_fn(|c| {
                (255.0 * (f32::from(color[c]) / 255.0).powf(cast[c])).round() as u8
            }))
        });
        let back = tint.apply(&page);
        let worst = (0..6)
            .flat_map(|i| {
                let got = back.get_pixel(i as u32 * 10, 0).0;
                (0..3).map(move |c| got[c].abs_diff(colors[i][c]))
            })
            .max()
            .unwrap();
        assert!(worst <= 3, "{worst}");
    }

    #[test]
    fn only_a_tinted_side_against_a_neutral_one_is_corrected() {
        assert_eq!(Tint::between(GRAY, GRAY), None);
        assert_eq!(Tint::between(BLUE, BLUE), None);
        // Past the limits the power stops.
        assert_eq!(
            Tint::between([30, 30, 252], [200, 200, 200]).unwrap().0[2],
            4000
        );
    }
}
