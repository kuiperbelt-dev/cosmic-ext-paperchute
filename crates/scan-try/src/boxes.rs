//! The automatic crop of made-up pages with shaded and framed boxes, faint lines and page
//! numbers, and of receipts, cards and photos, on light and dark surroundings. What counts is
//! that no print is cut off.

use std::path::Path;

use image::{Rgb, RgbImage, imageops};
use rayon::prelude::*;
use scan_core::edit::{Page, Shape};
use scan_core::export;
use scan_core::geom::{Point, Quad, point};
use scan_core::look::Picture;
use scan_core::testpage::{Rng, label};

const DPI: u32 = 150;
/// How far inside or outside the true edge the crop may be, in pixels.
const CUT: f32 = 8.0;
const LEFT: f32 = 2.0;

const WHAT: [&str; 12] = [
    "box at the top, text and page foot",
    "box in the middle, text above",
    "framed box, page number below",
    "tall box, one line at the foot",
    "framed box, faint line of print",
    "one faint rule",
    "box, page number only",
    "plain text",
    "receipt",
    "card",
    "photo",
    "two boxes",
];
const AROUND: [&str; 5] = [
    "page fills the picture",
    "white lid",
    "dark inside",
    "blue-gray inside",
    "black strip",
];
const TINTS: [[u8; 3]; 7] = [
    [229, 224, 199],
    [214, 214, 214],
    [198, 218, 240],
    [246, 232, 150],
    [243, 205, 212],
    [60, 90, 160],
    [70, 70, 70],
];

struct Sheet {
    image: RgbImage,
    /// Where something is printed: left, top, right, bottom in pixels of the sheet.
    print: Vec<[u32; 4]>,
}

impl Sheet {
    fn new(w: u32, h: u32, paper: u8) -> Sheet {
        Sheet {
            image: RgbImage::from_pixel(w, h, Rgb([paper, paper, paper.saturating_sub(2)])),
            print: Vec::new(),
        }
    }

    fn mm(v: f32) -> u32 {
        (v * DPI as f32 / 25.4) as u32
    }

    fn fill(&mut self, x: u32, y: u32, w: u32, h: u32, color: [u8; 3]) {
        let (iw, ih) = self.image.dimensions();
        for yy in y..(y + h).min(ih) {
            for xx in x..(x + w).min(iw) {
                self.image.put_pixel(xx, yy, Rgb(color));
            }
        }
        self.print.push([x, y, (x + w).min(iw), (y + h).min(ih)]);
    }

    fn frame(&mut self, x: u32, y: u32, w: u32, h: u32, color: [u8; 3]) {
        let t = 3;
        self.fill(x, y, w, t, color);
        self.fill(x, y + h - t, w, t, color);
        self.fill(x, y, t, h, color);
        self.fill(x + w - t, y, t, h, color);
    }

    /// Print with its left end at `x` and its baseline at `y`, in the given level.
    fn text(&mut self, x: u32, y: u32, pt: f32, level: u8, words: &str) {
        let size = pt * DPI as f32 / 72.0 * 1.17;
        let wide = (size * 0.62 * words.len() as f32) as u32 + 8;
        let high = (size * 1.6) as u32;
        let top = y.saturating_sub(size as u32);
        let mut ink = RgbImage::from_pixel(wide, high, Rgb([255; 3]));
        label(&mut ink, 2, size as u32, size, words);
        let mut area: Option<[u32; 4]> = None;
        for (dx, dy, p) in ink.enumerate_pixels() {
            let share = 1.0 - f32::from(p.0[0]) / 255.0;
            let (xx, yy) = (x + dx, top + dy);
            if share <= 0.0 || xx >= self.image.width() || yy >= self.image.height() {
                continue;
            }
            for c in &mut self.image.get_pixel_mut(xx, yy).0 {
                *c = (f32::from(*c) + (f32::from(level) - f32::from(*c)) * share) as u8;
            }
            if share > 0.5 {
                let a = area.get_or_insert([xx, yy, xx + 1, yy + 1]);
                *a = [
                    a[0].min(xx),
                    a[1].min(yy),
                    a[2].max(xx + 1),
                    a[3].max(yy + 1),
                ];
            }
        }
        self.print.extend(area);
    }

    #[allow(clippy::too_many_arguments)]
    fn lines(&mut self, rng: &mut Rng, x: u32, y: u32, count: u32, pt: f32, level: u8, most: u32) {
        const WORDS: [&str; 8] = [
            "monthly", "report", "garden", "water", "please", "find", "order", "number",
        ];
        for i in 0..count {
            let n = 1 + rng.below(most.max(1) as usize);
            let words: Vec<&str> = (0..n).map(|_| WORDS[rng.below(WORDS.len())]).collect();
            self.text(x, y + i * Sheet::mm(7.0), pt, level, &words.join(" "));
        }
    }
}

fn sheet(kind: usize, rng: &mut Rng) -> Sheet {
    let mm = Sheet::mm;
    let paper = 240 + rng.below(12) as u8;
    let tint = TINTS[rng.below(TINTS.len())];
    let dark = [30, 30, 34];
    let letter = rng.below(2) == 0;
    let (mut w, mut h) = if letter {
        (mm(215.9), mm(279.4))
    } else {
        (mm(210.0), mm(297.0))
    };
    match kind {
        8 => (w, h) = (mm(80.0), mm(150.0 + rng.unit() * 100.0)),
        9 => (w, h) = (mm(85.6), mm(54.0)),
        10 => (w, h) = (mm(101.6), mm(152.4)),
        _ => {}
    }
    let mut s = Sheet::new(w, h, paper);
    let left = mm(20.0).min(w / 12);
    let inner = w - 2 * left;
    let number = ["3", "- 2 -", "Page 1 of 2", "12"][rng.below(4)];
    let foot = h - mm(14.0);
    let middle = w / 2 - mm(4.0).min(w / 4);
    match kind {
        0 => {
            let top = mm(25.0) + rng.below(mm(30.0) as usize) as u32;
            s.fill(
                left,
                top,
                inner,
                mm(40.0) + rng.below(mm(30.0) as usize) as u32,
                tint,
            );
            s.text(left + mm(8.0), top + mm(10.0), 11.0, 25, "Notice");
            s.text(
                left + mm(8.0),
                top + mm(90.0),
                11.0,
                25,
                "Text below the box",
            );
            s.text(left + mm(8.0), foot, 11.0, 25, number);
        }
        1 => {
            let n = 1 + rng.below(3) as u32;
            s.lines(rng, left, mm(30.0), n, 11.0, 25, 5);
            let top = mm(90.0) + rng.below(mm(50.0) as usize) as u32;
            s.fill(left, top, inner, mm(60.0), tint);
            s.text(left + mm(8.0), top + mm(12.0), 11.0, 25, "Terms");
        }
        2 => {
            let top = mm(30.0) + rng.below(mm(60.0) as usize) as u32;
            s.frame(left, top, inner, mm(80.0), dark);
            s.lines(rng, left + mm(8.0), top + mm(14.0), 4, 11.0, 25, 5);
            s.text(middle, foot, 10.0, 25, number);
        }
        3 => {
            s.fill(left, mm(20.0), inner, h - mm(75.0), tint);
            s.lines(rng, left + mm(8.0), mm(35.0), 3, 11.0, 25, 5);
            s.text(left, foot, 9.0, 40, "see the other side for terms");
        }
        4 => {
            s.frame(left, mm(25.0), inner, mm(70.0), [50, 50, 55]);
            s.lines(rng, left + mm(8.0), mm(40.0), 3, 11.0, 25, 4);
            let n = 1 + rng.below(3) as u32;
            s.lines(rng, left, mm(180.0), n, 10.0, 170, 4);
        }
        5 => {
            s.lines(rng, left, mm(30.0), 4, 11.0, 25, 6);
            let y = mm(70.0) + rng.below(mm(150.0) as usize) as u32;
            s.fill(left, y, inner, 2, [185, 185, 185]);
            s.lines(rng, left, y + mm(20.0), 2, 11.0, 25, 4);
        }
        6 => {
            let top = mm(30.0) + rng.below(mm(40.0) as usize) as u32;
            s.fill(left, top, inner, mm(90.0), tint);
            s.text(left + mm(8.0), top + mm(12.0), 14.0, 25, "Summary");
            s.text(
                middle + rng.below(mm(40.0) as usize) as u32,
                foot,
                10.0,
                25,
                number,
            );
        }
        7 => {
            let n = 4 + rng.below(20) as u32;
            s.lines(rng, left, mm(30.0), n, 11.0, 25, 7);
        }
        8 => {
            s.text(left + mm(10.0), mm(12.0), 14.0, 20, "CORNER SHOP");
            let n = 8 + rng.below(8) as u32;
            s.lines(rng, left, mm(28.0), n, 9.0, 60, 2);
            s.text(left, h - mm(10.0), 9.0, 30, "TOTAL 12.40");
        }
        9 => {
            if rng.below(2) == 0 {
                s.fill(0, 0, w, mm(14.0), tint);
            }
            s.text(mm(8.0), mm(26.0), 11.0, 25, "Alex Example");
            s.text(mm(8.0), mm(36.0), 8.0, 50, "1 Example Street");
            s.text(mm(8.0), h - mm(6.0), 8.0, 50, "example");
        }
        10 => {
            let (bx, by) = (mm(4.0), mm(4.0));
            for y in by..h - by {
                for x in bx..w - bx {
                    let v = 40.0 + 70.0 * (x as f32 / 37.0).sin() * (y as f32 / 53.0).cos();
                    let v = (v + 40.0 + 20.0 * rng.unit()).clamp(0.0, 255.0) as u8;
                    s.image.put_pixel(x, y, Rgb([v, v.saturating_add(20), v]));
                }
            }
            s.print.push([bx, by, w - bx, h - by]);
        }
        _ => {
            s.fill(left, mm(30.0), inner / 2, mm(45.0), tint);
            s.fill(
                left,
                mm(130.0),
                inner,
                mm(35.0),
                TINTS[rng.below(TINTS.len())],
            );
            s.text(left, mm(100.0), 11.0, 25, "Between the boxes");
            s.text(middle, foot, 10.0, 25, number);
        }
    }
    s
}

/// A scan and the truth about it.
struct Scan {
    image: RgbImage,
    /// The sheet's corners in the picture.
    corners: Quad,
    /// Corners of everything printed, in the picture.
    print: Vec<Point>,
}

fn scan(kind: usize, around: usize, seed: u64) -> Scan {
    let mut rng = Rng::new(seed);
    let rng = &mut rng;
    let sheet = sheet(kind, rng);
    let (w, h) = sheet.image.dimensions();
    let angle = if around == 0 {
        0.0
    } else {
        [0.0, 1.0, -1.0][rng.below(3)] * (0.5 + rng.unit())
    };
    let (sin, cos) = angle.to_radians().sin_cos();
    let mm = Sheet::mm;
    let (bw, bh, cx, cy) = match around {
        0 => (w, h, w as f32 / 2.0, h as f32 / 2.0),
        // A feeder: as wide as Letter at least, and the sheet fed from the top.
        2 | 3 => {
            let bw = mm(215.9).max(w) + mm(3.0);
            let cx = w as f32 / 2.0 + rng.unit() * (bw - w) as f32;
            (bw, h + mm(20.0), cx, h as f32 / 2.0 + mm(3.0) as f32)
        }
        _ => {
            let (bw, bh) = (w + mm(30.0), h + mm(30.0));
            (bw, bh, bw as f32 / 2.0, bh as f32 / 2.0)
        }
    };
    let base: [u8; 3] = match around {
        2 => [28, 28, 30],
        3 => [96, 108, 124],
        _ => [236, 236, 236],
    };
    let place = |x: f32, y: f32| {
        let (dx, dy) = (x - w as f32 / 2.0, y - h as f32 / 2.0);
        point(cx + dx * cos - dy * sin, cy + dx * sin + dy * cos)
    };
    let noise = (rng.unit() * 4.5 - 1.0).max(0.0);
    let streak = rng.below(bw as usize) as u32;
    let strip = rng.below(4);
    let mut image = RgbImage::new(bw, bh);
    for (x, y, out) in image.enumerate_pixels_mut() {
        let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
        let sx = dx * cos + dy * sin + w as f32 / 2.0 - 0.5;
        let sy = -dx * sin + dy * cos + h as f32 / 2.0 - 0.5;
        let mut color = base.map(f32::from);
        if around == 3 && (x == streak || x == streak + 1) {
            color = [140.0, 150.0, 165.0];
        }
        // The share of this pixel that the sheet covers, along its edges.
        let cover = |v: f32, len: u32| (v + 1.0).min(len as f32 - v).clamp(0.0, 1.0);
        let share = cover(sx, w) * cover(sy, h);
        if share > 0.0 {
            let (fx, fy) = (sx.clamp(0.0, w as f32 - 1.0), sy.clamp(0.0, h as f32 - 1.0));
            let (x0, y0) = (fx as u32, fy as u32);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
            let px = |x: u32, y: u32, c: usize| f32::from(sheet.image.get_pixel(x, y).0[c]);
            for (c, color) in color.iter_mut().enumerate() {
                let top = px(x0, y0, c) * (1.0 - ax) + px(x1, y0, c) * ax;
                let under = px(x0, y1, c) * (1.0 - ax) + px(x1, y1, c) * ax;
                *color += (top * (1.0 - ay) + under * ay - *color) * share;
            }
        }
        if around == 4 {
            let at = [y, bw - 1 - x, bh - 1 - y, x][strip];
            if at < mm(4.0) {
                color = [15.0; 3];
            }
        }
        let n = (rng.unit() + rng.unit() + rng.unit() - 1.5) * 2.0 * noise;
        *out = Rgb(color.map(|c| (c + n).clamp(0.0, 255.0) as u8));
    }
    let corners = Quad([
        place(0.0, 0.0),
        place(w as f32, 0.0),
        place(w as f32, h as f32),
        place(0.0, h as f32),
    ]);
    let print = sheet
        .print
        .iter()
        .flat_map(|&[l, t, r, b]| {
            [(l, t), (r, t), (r, b), (l, b)].map(|(x, y)| place(x as f32, y as f32))
        })
        .collect();
    Scan {
        image,
        corners,
        print,
    }
}

/// How far `p` lies outside the outline; negative inside.
fn outside(quad: &Quad, p: Point) -> f32 {
    (0..4)
        .map(|i| {
            let (a, b) = (quad.0[i], quad.0[(i + 1) % 4]);
            -((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)) / a.distance(b)
        })
        .fold(f32::MIN, f32::max)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Outcome {
    /// The sheet, or the whole picture where the page fills it.
    Right,
    /// Kept whole though there is something around the sheet.
    Whole,
    /// Print is cut off.
    Lost,
    /// Bare paper is cut off.
    Cut,
    /// Some of what lies around the sheet is left.
    Left,
}

fn judge(kind: usize, around: usize, seed: u64, out: Option<&Path>) -> Result<Outcome, String> {
    let made = scan(kind, around, seed);
    let (w, h) = made.image.dimensions();
    // As scans are kept.
    let kept = export::jpeg(&Picture::Color(made.image), DPI, 92).map_err(|e| e.to_string())?;
    let kept = image::load_from_memory(&kept).map_err(|e| e.to_string())?;
    let kept = kept.into_rgb8();
    let mut page = Page::new(kept.clone(), DPI);
    let cropped = page.automatic(None).cropped;
    let outcome = match page.edit().shape {
        Shape::Corners(crop) if cropped => {
            let lost = made.print.iter().any(|&p| outside(&crop, p) > 3.0);
            let (mut cut, mut left) = (0, 0);
            for y in (3..h - 3).step_by(3) {
                for x in (3..w - 3).step_by(3) {
                    let p = point(x as f32 + 0.5, y as f32 + 0.5);
                    let (sheet, crop) = (outside(&made.corners, p), outside(&crop, p));
                    cut += u32::from(sheet < -CUT && crop > 0.0);
                    left += u32::from(sheet > LEFT && crop <= 0.0);
                }
            }
            if lost {
                Outcome::Lost
            } else if cut > 3 {
                Outcome::Cut
            } else if left > 40 {
                Outcome::Left
            } else {
                Outcome::Right
            }
        }
        _ if around == 0 => Outcome::Right,
        _ => Outcome::Whole,
    };
    if let Some(dir) = out
        && outcome != Outcome::Right
    {
        let name = format!("{seed:04}-{kind}-{around}-{outcome:?}.png");
        let small = imageops::thumbnail(&kept, w / 3, h / 3);
        small.save(dir.join(name)).map_err(|e| e.to_string())?;
    }
    Ok(outcome)
}

pub fn run(count: u64, seed: u64, out: Option<&Path>) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(dir) = out {
        std::fs::create_dir_all(dir)?;
    }
    let outcomes: Vec<(u64, usize, usize, Outcome)> = (0..count)
        .into_par_iter()
        .map(|i| {
            let (kind, around) = (
                i as usize % WHAT.len(),
                i as usize / WHAT.len() % AROUND.len(),
            );
            let seed = seed + i;
            judge(kind, around, seed, out).map(|o| (seed, kind, around, o))
        })
        .collect::<Result<_, _>>()?;
    for (seed, kind, around, outcome) in &outcomes {
        println!("case {seed} {kind} {around} {outcome:?}");
    }
    let all = [
        Outcome::Right,
        Outcome::Whole,
        Outcome::Lost,
        Outcome::Cut,
        Outcome::Left,
    ];
    let row = |name: &str, of: &dyn Fn(usize, usize) -> bool| {
        let n = all.map(|kind| {
            outcomes
                .iter()
                .filter(|o| of(o.1, o.2) && o.3 == kind)
                .count()
                .to_string()
        });
        println!("| {name} | {} |", n.join(" | "));
    };
    println!("| what | right | left whole | print lost | paper cut | rim left |");
    println!("|---|---|---|---|---|---|");
    for (i, name) in WHAT.iter().enumerate() {
        row(name, &|k, _| k == i);
    }
    for (i, name) in AROUND.iter().enumerate() {
        row(name, &|_, a| a == i);
    }
    row("all", &|_, _| true);
    Ok(())
}
