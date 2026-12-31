//! What a driver's option names and values mean.

use crate::proto::{Color, Paper, Source};

/// The kind of source a driver's word for it means.
pub fn source(name: &str) -> Option<Source> {
    let n = name.to_ascii_lowercase();
    if n.contains("transparency") || n.contains("negative") || n.contains("back") {
        None
    } else if n.contains("duplex") || n.contains("both") {
        Some(Source::BothSides)
    } else if n.contains("adf") || n.contains("feeder") {
        Some(Source::Feeder)
    } else if n.contains("flatbed") || n.contains("platen") || n.contains("glass") {
        Some(Source::Glass)
    } else {
        None
    }
}

/// The color a driver's scan mode gives.
pub fn color(mode: &str) -> Option<Color> {
    match mode.to_ascii_lowercase().as_str() {
        "color" | "colour" | "rgb24" | "24bit color" => Some(Color::Color),
        "gray" | "grey" | "grayscale" | "grayscale8" | "true gray" => Some(Color::Gray),
        "lineart" | "black & white" | "black and white" | "binary" | "monochrome"
        | "blackandwhite1" => Some(Color::BlackWhite),
        _ => None,
    }
}

/// The resolutions to offer out of a driver's range.
pub fn resolutions(min: u32, max: u32) -> Vec<u32> {
    [75, 100, 150, 200, 300, 400, 600, 1200]
        .into_iter()
        .filter(|&d| d >= min && d <= max)
        .collect()
}

/// The most rows asked for: a page of more is longer than is taken in.
pub const MOST_ROWS: u32 = 20_000;

/// How much of a length in millimeters is asked for at a resolution.
pub fn length(height: f32, dpi: u32) -> f32 {
    height.min(MOST_ROWS as f32 / dpi.max(1) as f32 * 25.4)
}

/// The whole area first, then the papers that fit on an area of this size in millimeters, give or
/// take one.
pub fn papers(width: f32, height: f32) -> Vec<Paper> {
    let named = [Paper::Letter, Paper::Legal, Paper::A4, Paper::A5]
        .into_iter()
        .filter(|p| {
            p.millimeters()
                .is_some_and(|(w, h)| w <= width + 1.0 && h <= height + 1.0)
        });
    [Paper::Full].into_iter().chain(named).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sources_of_real_drivers_are_told_apart() {
        for (name, kind) in [
            ("Flatbed", Some(Source::Glass)),
            ("ADF", Some(Source::Feeder)),
            ("ADF Front", Some(Source::Feeder)),
            ("ADF Duplex", Some(Source::BothSides)),
            ("Automatic Document Feeder", Some(Source::Feeder)),
            ("ADF Back", None),
            ("Transparency Unit", None),
        ] {
            assert_eq!(source(name), kind, "{name}");
        }
    }

    #[test]
    fn the_modes_of_real_drivers_are_told_apart() {
        for (name, kind) in [
            ("Color", Some(Color::Color)),
            ("RGB24", Some(Color::Color)),
            ("Grayscale8", Some(Color::Gray)),
            ("Lineart", Some(Color::BlackWhite)),
            ("BlackAndWhite1", Some(Color::BlackWhite)),
            ("Halftone", None),
        ] {
            assert_eq!(color(name), kind, "{name}");
        }
    }
}
