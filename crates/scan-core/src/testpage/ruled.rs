//! Sheets that are mostly rules, dots, boxes and strokes: what an automatic
//! straightening can take for the wrong angle.

use ab_glyph::FontVec;

use super::{Rng, Sheet, draw_photo};

/// What is drawn on the sheet in place of text, a table or a photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ruled {
    /// Writing paper, empty.
    Lined,
    /// Writing paper with slanted writing on it.
    LinedWritten,
    /// Slanted writing without lines.
    Written,
    Graph,
    Dots,
    /// Rules and short words in cells.
    Table,
    /// Boxes to fill in, with labels.
    Form,
    /// Groups of five rules with notes.
    Staves,
    /// Short dashes above each other in even columns.
    Dashes,
    /// Bars as thick as a line of print, broken into pieces in even columns.
    BrokenBars,
    /// Even rules that end anywhere.
    UnevenRules,
    /// Upright bars of uneven width.
    Bars,
    /// Columns of short numbers.
    Numbers,
    /// One line across the sheet, 30 degrees from level, and nothing else.
    Diagonal,
    /// One short line of print.
    NearlyEmpty,
    /// A picture over most of the sheet.
    Photograph,
    /// Boxes filled with slanted hatching, each with a label.
    Hatched,
}

impl Ruled {
    pub const ALL: [Ruled; 17] = [
        Ruled::Lined,
        Ruled::LinedWritten,
        Ruled::Written,
        Ruled::Graph,
        Ruled::Dots,
        Ruled::Table,
        Ruled::Form,
        Ruled::Staves,
        Ruled::Dashes,
        Ruled::BrokenBars,
        Ruled::UnevenRules,
        Ruled::Bars,
        Ruled::Numbers,
        Ruled::Diagonal,
        Ruled::NearlyEmpty,
        Ruled::Photograph,
        Ruled::Hatched,
    ];
}

const BLACK: [f32; 3] = [0.10, 0.10, 0.11];
const PALE_BLUE: [f32; 3] = [0.55, 0.68, 0.84];
const PEN: [f32; 3] = [0.12, 0.16, 0.42];

/// Draws in millimeters.
struct Pen<'a> {
    sheet: &'a mut Sheet,
    font: &'a FontVec,
    mm: f32,
}

impl Pen<'_> {
    fn bar(&mut self, x: f32, y: f32, w: f32, h: f32, color: [f32; 3]) {
        let px = |v: f32| (v * self.mm).round() as u32;
        let (w, h) = (px(w).max(1), px(h).max(1));
        self.sheet.fill(px(x), px(y), w, h, color, true);
    }

    fn frame(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let t = 0.3;
        self.bar(x, y, w, t, BLACK);
        self.bar(x, y + h, w + t, t, BLACK);
        self.bar(x, y, t, h, BLACK);
        self.bar(x + w, y, t, h, BLACK);
    }

    /// A round dot.
    fn dot(&mut self, x: f32, y: f32, radius: f32, color: [f32; 3]) {
        let (cx, cy, r) = (x * self.mm, y * self.mm, radius * self.mm);
        for py in (cy - r - 1.0) as i64..=(cy + r + 1.0) as i64 {
            for px in (cx - r - 1.0) as i64..=(cx + r + 1.0) as i64 {
                let away = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy);
                let cover = (r + 0.5 - away).clamp(0.0, 1.0);
                self.sheet.paint(px, py, color, cover, true);
            }
        }
    }

    fn stroke(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: [f32; 3]) {
        let long = (to.0 - from.0).hypot(to.1 - from.1);
        let steps = (long * self.mm * 1.5).ceil().max(1.0);
        for i in 0..=steps as u32 {
            let t = i as f32 / steps;
            let x = from.0 + (to.0 - from.0) * t;
            let y = from.1 + (to.1 - from.1) * t;
            self.dot(x, y, width / 2.0, color);
        }
    }

    fn print(&mut self, x: f32, y: f32, high: f32, text: &str) {
        let (size, x, y) = (high * self.mm, x * self.mm, y * self.mm);
        self.sheet.word(self.font, size, x, y, text, BLACK);
    }

    /// Joined-up strokes that lean to the right, in groups like words.
    fn writing(&mut self, rng: &mut Rng, from: f32, to: f32, base: f32) {
        let mut x = from;
        while x < to - 12.0 {
            let letters = 2 + rng.below(7);
            let mut at = (x, base);
            for _ in 0..letters {
                let high = if rng.below(4) == 0 { 5.0 } else { 2.4 } * (0.85 + rng.unit() * 0.3);
                let step = 1.6 + rng.unit() * 0.9;
                let low = base + (rng.unit() - 0.5) * 0.8;
                let top = (at.0 + high * 0.55 + 0.3, low - high);
                self.stroke(at, top, 0.45, PEN);
                let foot = (at.0 + step, low);
                self.stroke(top, foot, 0.45, PEN);
                at = foot;
            }
            x = at.0 + 2.5 + rng.unit() * 2.0;
        }
    }
}

/// Draws the sheet. The seed varies spacing, lengths and words.
pub(super) fn draw(kind: Ruled, sheet: &mut Sheet, font: &FontVec, rng: &mut Rng, mm: f32) {
    let (w, h) = (sheet.w as f32 / mm, sheet.h as f32 / mm);
    let mut pen = Pen { sheet, font, mm };
    let number = |rng: &mut Rng| format!("{}", 3 + rng.below(980));
    match kind {
        Ruled::Lined | Ruled::LinedWritten => {
            let gap = 6.5 + rng.unit() * 2.0;
            let mut y = 25.0;
            while y < h - 12.0 {
                pen.bar(0.0, y, w, 0.25, PALE_BLUE);
                if kind == Ruled::LinedWritten && y < h * 0.7 {
                    let end = w - 15.0 - rng.unit() * 60.0;
                    pen.writing(rng, 28.0, end, y - 0.4);
                }
                y += gap;
            }
        }
        Ruled::Written => {
            let mut y = 30.0;
            while y < h * 0.75 {
                let end = w - 15.0 - rng.unit() * 60.0;
                pen.writing(rng, 25.0, end, y);
                y += 9.0;
            }
        }
        Ruled::Graph => {
            let gap = [4.0, 5.0, 6.35][rng.below(3)];
            for i in 1..(h / gap) as u32 {
                pen.bar(0.0, i as f32 * gap, w, 0.2, PALE_BLUE);
            }
            for i in 1..(w / gap) as u32 {
                pen.bar(i as f32 * gap, 0.0, 0.2, h, PALE_BLUE);
            }
        }
        Ruled::Dots => {
            let gap = [5.0, 5.0, 6.35][rng.below(3)];
            for i in 1..(h / gap) as u32 {
                for k in 1..(w / gap) as u32 {
                    let (x, y) = (k as f32 * gap, i as f32 * gap);
                    pen.dot(x, y, 0.35, [0.45, 0.45, 0.47]);
                }
            }
        }
        Ruled::Table => {
            let (row, rows) = (7.0 + rng.unit() * 2.0, 26);
            let columns = 5;
            let wide = (w - 40.0) / columns as f32;
            for r in 0..=rows {
                pen.bar(20.0, 25.0 + r as f32 * row, w - 40.0, 0.3, BLACK);
            }
            for c in 0..=columns {
                pen.bar(20.0 + c as f32 * wide, 25.0, 0.3, rows as f32 * row, BLACK);
            }
            for r in 0..rows {
                for c in 0..columns {
                    let text = number(rng);
                    let (x, y) = (22.0 + c as f32 * wide, 25.0 + (r as f32 + 0.7) * row);
                    pen.print(x, y, 4.2, &text);
                }
            }
        }
        Ruled::Form => {
            let labels = ["Name", "Street", "Town", "Date", "Number", "Signed"];
            let mut y = 25.0;
            while y < h - 35.0 {
                let split = 40.0 + rng.unit() * 60.0;
                let tall = 9.0 + rng.unit() * 8.0;
                for (x, wide) in [(20.0, split), (24.0 + split, w - 44.0 - split)] {
                    pen.frame(x, y, wide, tall);
                    pen.print(x + 1.5, y + 3.5, 3.0, labels[rng.below(labels.len())]);
                }
                y += tall + 4.0;
            }
        }
        Ruled::Staves => {
            let gap = 1.7 + rng.unit() * 0.3;
            let mut y = 25.0;
            while y < h - 25.0 {
                for i in 0..5 {
                    pen.bar(15.0, y + i as f32 * gap, w - 30.0, 0.2, BLACK);
                }
                let mut x = 25.0;
                while x < w - 20.0 {
                    let note = y + rng.below(9) as f32 * gap / 2.0;
                    pen.dot(x, note, gap * 0.5, BLACK);
                    pen.bar(x + gap * 0.45, note - 6.0, 0.25, 6.0, BLACK);
                    x += 5.0 + rng.unit() * 6.0;
                }
                y += 22.0;
            }
        }
        Ruled::Dashes => {
            let (down, across) = (6.0 + rng.unit() * 2.0, 11.0 + rng.unit() * 3.0);
            let mut y = 25.0;
            while y < h - 20.0 {
                let mut x = 20.0;
                while x < w - 25.0 {
                    pen.bar(x, y, across * 0.5, 0.5, BLACK);
                    x += across;
                }
                y += down;
            }
        }
        Ruled::BrokenBars => {
            let (down, across) = (11.0 + rng.unit(), 23.0 + rng.unit());
            let mut y = 25.0;
            while y < h - 25.0 {
                let mut x = 21.0;
                while x < w - 40.0 {
                    pen.bar(x, y, across * 0.75, down / 3.0, BLACK);
                    x += across;
                }
                y += down;
            }
        }
        Ruled::UnevenRules => {
            let gap = 5.0 + rng.unit() * 4.0;
            let mut y = 25.0;
            while y < h - 20.0 {
                pen.bar(20.0, y, 30.0 + rng.unit() * (w - 70.0), 0.5, BLACK);
                y += gap;
            }
        }
        Ruled::Bars => {
            for (top, tall) in [(40.0, 40.0), (150.0, 25.0)] {
                let mut x = 40.0;
                while x < w - 45.0 {
                    let wide = 0.4 * (1 + rng.below(4)) as f32;
                    pen.bar(x, top, wide, tall, BLACK);
                    x += wide + 0.4 * (1 + rng.below(4)) as f32;
                }
            }
        }
        Ruled::Numbers => {
            let mut y = 30.0;
            while y < h - 25.0 {
                for c in 0..5 {
                    let text = number(rng);
                    pen.print(25.0 + c as f32 * 34.0, y, 4.2, &text);
                }
                y += 7.5;
            }
        }
        Ruled::Diagonal => {
            let (x, long) = (25.0, (w - 50.0) / 30f32.to_radians().cos());
            let end = (w - 25.0, h * 0.6 - long * 0.5);
            pen.stroke((x, h * 0.6), end, 0.7, BLACK);
        }
        Ruled::NearlyEmpty => {
            pen.print(30.0, 40.0, 4.5, "please find the letter");
        }
        Ruled::Photograph => {
            let px = |v: f32| (v * mm) as u32;
            draw_photo(
                pen.sheet,
                rng,
                px(15.0),
                px(20.0),
                px(w - 30.0),
                px(h - 60.0),
            );
        }
        Ruled::Hatched => {
            let mut y = 30.0;
            while y < h - 60.0 {
                pen.frame(25.0, y, 90.0, 40.0);
                let lean = 40.0 * (0.6 + rng.unit() * 0.4);
                let mut x = 26.0;
                while x + lean < 114.0 {
                    pen.stroke((x, y + 40.0), (x + lean, y), 0.25, BLACK);
                    x += 2.5;
                }
                pen.print(122.0, y + 6.0, 4.2, "simple bridge");
                pen.print(122.0, y + 13.0, 4.2, "copper and silver");
                y += 55.0;
            }
        }
    }
}
