//! Made-up scanned pages whose truth is known: where the page lies, how it is
//! turned and which pixels carry ink. The same seed gives the same picture.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point as glyph_point};
use image::{GrayImage, Luma, Rgb, RgbImage};

use crate::geom::{Homography, Point, Quad, point};

mod designed;
mod feed;
mod ruled;
pub use designed::{Design, designed};
pub use feed::{Feed, Slip};
pub use ruled::Ruled;

/// A small seeded generator, so pages repeat exactly.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// Uniform in 0..1.
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
    /// Roughly normal with a standard deviation of one.
    fn normal(&mut self) -> f32 {
        let v = self.next_u64();
        let sum: u32 = (0..4).map(|i| ((v >> (i * 16)) & 0xffff) as u32).sum();
        (sum as f32 / 65535.0 - 2.0) * 1.732
    }
}

/// What the scanner sees around the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lid {
    /// A white lid, barely different from the paper.
    White,
    Dark,
}

/// The parts a page can have.
#[derive(Debug, Clone)]
pub struct Spec {
    pub seed: u64,
    pub dpi: u32,
    /// Paper size in millimeters.
    pub paper_mm: (f32, f32),
    /// Margin of lid around the page, as a share of the page. `None` means the
    /// paper runs past the glass on every side, so no edge is seen.
    pub bed_margin: Option<f32>,
    /// A glass of this size in millimeters, for a page smaller than the glass.
    pub glass_mm: Option<(f32, f32)>,
    /// The page is pushed against the top left of the glass.
    pub in_corner: bool,
    /// The page went through a feeder, which decides its place in place of the glass.
    pub feed: Option<Feed>,
    pub lid: Lid,
    /// Turn of the page on the glass in degrees, positive clockwise.
    pub angle: f32,
    /// How far each corner is pulled out of square, as a share of the width.
    pub keystone: f32,
    /// Quarter turns clockwise of the content on the glass.
    pub quarter: u8,
    pub tint: [u8; 3],
    /// Darkening from one side of the glass to the other, 0..1.
    pub shading: f32,
    /// Standard deviation of the sensor noise in levels.
    pub noise: f32,
    pub show_through: bool,
    pub holes: bool,
    pub text: bool,
    pub light_text: bool,
    pub photo: bool,
    pub table: bool,
    pub color: bool,
    /// A slanted strip of dark pictures near the top, printed to the edges.
    pub strip: bool,
    /// One dark picture over the whole sheet, printed to the edges.
    pub dark_photo: bool,
    /// Drawn in place of all other content.
    pub ruled: Option<Ruled>,
}

pub const A4: (f32, f32) = (210.0, 297.0);
pub const LETTER: (f32, f32) = (215.9, 279.4);

impl Default for Spec {
    fn default() -> Spec {
        Spec {
            seed: 1,
            dpi: 150,
            paper_mm: A4,
            bed_margin: Some(0.06),
            glass_mm: None,
            in_corner: false,
            feed: None,
            lid: Lid::White,
            angle: 0.0,
            keystone: 0.0,
            quarter: 0,
            tint: [244, 243, 240],
            shading: 0.05,
            noise: 2.0,
            show_through: false,
            holes: false,
            text: true,
            light_text: false,
            photo: false,
            table: false,
            color: false,
            strip: false,
            dark_photo: false,
            ruled: None,
        }
    }
}

/// A made page and the truth about it.
pub struct Made {
    /// What the scanner delivers.
    pub image: RgbImage,
    /// The page's corners in `image`: top left, top right, bottom right, bottom left
    /// of the sheet as it lies, before any quarter turn of its content.
    pub corners: Quad,
    /// 255 where text or a ruled line covers the pixel.
    pub ink: GrayImage,
    /// 255 on the part of `ink` that is light gray print.
    pub light: GrayImage,
    /// 255 where the sheet is bare paper.
    pub paper: GrayImage,
    /// 255 inside the photo.
    pub photo: GrayImage,
    /// The words drawn, in reading order.
    pub words: Vec<String>,
    lies: Lies,
}

/// How places in the picture and on the sheet belong together.
enum Lies {
    Still(Homography),
    Moving(feed::Path),
}

impl Made {
    /// The place on the sheet, in pixels from its top left corner as it lies, that is seen at `p`
    /// of the picture.
    pub fn on_sheet(&self, p: Point) -> Point {
        self.lies.on_sheet(p)
    }
}

impl Lies {
    fn on_sheet(&self, p: Point) -> Point {
        match self {
            Lies::Still(map) => map.apply(p),
            Lies::Moving(path) => path.at(p),
        }
    }
}

const LIGHT_INK: [f32; 3] = [0.68, 0.68, 0.69];

const WORDS: &[&str] = &[
    "the", "garden", "report", "monthly", "water", "little", "river", "account", "green", "window",
    "please", "find", "our", "order", "number", "station", "bright", "morning", "letter", "paper",
    "market", "simple", "yellow", "travel", "before", "after", "summer", "winter", "bridge",
    "copper", "silver", "orchard", "meadow", "lantern", "harbor", "pencil", "kitchen", "weather",
    "quarter", "public", "library", "because", "through", "people", "school", "music", "answer",
];

/// The fonts of the Debian and Fedora packaging of DejaVu, or `SCAN_TEST_FONT`.
fn load_font() -> FontVec {
    let paths = [
        std::env::var("SCAN_TEST_FONT").unwrap_or_default(),
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf".into(),
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf".into(),
    ];
    paths
        .iter()
        .find_map(|p| FontVec::try_from_vec(std::fs::read(p).ok()?).ok())
        .expect("made-up pages need DejaVu Sans; set SCAN_TEST_FONT to a TTF file")
}

/// The flat sheet: how much light each point reflects, and the truth layers.
struct Sheet {
    w: u32,
    h: u32,
    rgb: Vec<[f32; 3]>,
    ink: Vec<u8>,
    light: Vec<u8>,
    paper: Vec<u8>,
    photo: Vec<u8>,
}

impl Sheet {
    fn new(w: u32, h: u32) -> Sheet {
        let n = (w * h) as usize;
        Sheet {
            w,
            h,
            rgb: vec![[1.0; 3]; n],
            ink: vec![0; n],
            light: vec![0; n],
            paper: vec![255; n],
            photo: vec![0; n],
        }
    }

    fn paint(&mut self, x: i64, y: i64, color: [f32; 3], cover: f32, is_ink: bool) {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 || cover <= 0.0 {
            return;
        }
        let i = (y as u32 * self.w + x as u32) as usize;
        for (have, want) in self.rgb[i].iter_mut().zip(color) {
            *have += (want - *have) * cover.min(1.0);
        }
        self.paper[i] = 0;
        if is_ink && cover >= 0.5 {
            self.ink[i] = 255;
            if color == LIGHT_INK {
                self.light[i] = 255;
            }
        }
    }

    fn fill(&mut self, x: u32, y: u32, w: u32, h: u32, color: [f32; 3], is_ink: bool) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.paint(xx as i64, yy as i64, color, 1.0, is_ink);
            }
        }
    }

    /// Draws one word with its left end on the baseline at (x, y), returning its width.
    fn word(
        &mut self,
        font: &FontVec,
        size: f32,
        x: f32,
        y: f32,
        text: &str,
        color: [f32; 3],
    ) -> f32 {
        let scaled = font.as_scaled(PxScale::from(size));
        let mut pen = x;
        for ch in text.chars() {
            let id = font.glyph_id(ch);
            let glyph = id.with_scale_and_position(PxScale::from(size), glyph_point(pen, y));
            if let Some(outline) = font.outline_glyph(glyph) {
                let b = outline.px_bounds();
                outline.draw(|gx, gy, cover| {
                    let px = b.min.x as i64 + gx as i64;
                    let py = b.min.y as i64 + gy as i64;
                    self.paint(px, py, color, cover, true);
                });
            }
            pen += scaled.h_advance(id);
        }
        pen - x
    }
}

fn draw_sheet(spec: &Spec, rng: &mut Rng, w: u32, h: u32) -> (Sheet, Vec<String>) {
    let mut sheet = Sheet::new(w, h);
    let mut words = Vec::new();
    let mm = spec.dpi as f32 / 25.4;
    let font = load_font();
    if let Some(kind) = spec.ruled {
        ruled::draw(kind, &mut sheet, &font, rng, mm);
        return (sheet, words);
    }
    let black = [0.10, 0.10, 0.11];
    let left = (22.0 * mm).min(w as f32 * 0.12);
    let right = w as f32 - left;
    let body = 11.0 / 72.0 * spec.dpi as f32 * 1.17;
    let mut y = 25.0 * mm;

    let line = |sheet: &mut Sheet,
                rng: &mut Rng,
                words: &mut Vec<String>,
                y: f32,
                size: f32,
                color,
                end: f32| {
        let mut x = left;
        loop {
            let word = WORDS[rng.below(WORDS.len())];
            let scaled = font.as_scaled(PxScale::from(size));
            let width: f32 = word
                .chars()
                .map(|c| scaled.h_advance(font.glyph_id(c)))
                .sum();
            if x + width > end {
                break;
            }
            sheet.word(&font, size, x, y, word, color);
            words.push(word.to_string());
            x += width + size * 0.33;
        }
    };

    if spec.text {
        let heading = if spec.color {
            [0.05, 0.25, 0.65]
        } else {
            black
        };
        line(
            &mut sheet,
            rng,
            &mut words,
            y,
            body * 1.8,
            heading,
            right * 0.8,
        );
        y += body * 2.6;
    }
    let bottom = h as f32 - 22.0 * mm;
    let mut n = 0;
    while y < bottom {
        if spec.photo && n == 4 {
            let ph = (h as f32 * 0.24).min(bottom - y);
            draw_photo(
                &mut sheet,
                rng,
                left as u32,
                y as u32,
                (w as f32 * 0.55) as u32,
                ph as u32,
            );
            y += ph + body * 2.0;
        }
        if spec.table && n == 9 {
            let row = body * 1.8;
            let rows = 5;
            if y + row * rows as f32 >= bottom {
                break;
            }
            let t = (mm * 0.3).max(1.0) as u32;
            let width = (right - left) as u32;
            let head = if spec.color {
                [0.75, 0.86, 0.96]
            } else {
                [0.86, 0.86, 0.86]
            };
            sheet.fill(left as u32, y as u32, width, row as u32, head, false);
            for r in 0..=rows {
                sheet.fill(
                    left as u32,
                    (y + r as f32 * row) as u32,
                    width,
                    t,
                    black,
                    true,
                );
            }
            for c in 0..=4 {
                let x = left as u32 + width * c / 4;
                sheet.fill(
                    x.min(left as u32 + width - t),
                    y as u32,
                    t,
                    (row * rows as f32) as u32,
                    black,
                    true,
                );
            }
            for r in 0..rows {
                for c in 0..4 {
                    let x = left + width as f32 * c as f32 / 4.0 + body * 0.5;
                    let word = WORDS[rng.below(WORDS.len())];
                    sheet.word(&font, body, x, y + r as f32 * row + row * 0.7, word, black);
                    words.push(word.to_string());
                }
            }
            y += row * rows as f32 + body * 2.0;
        }
        if y >= bottom {
            break;
        }
        if spec.text {
            let light = spec.light_text && n % 3 == 1;
            let color = if light { LIGHT_INK } else { black };
            let end = if n % 6 == 5 { right * 0.55 } else { right };
            line(&mut sheet, rng, &mut words, y, body, color, end);
        }
        n += 1;
        y += body * if n % 6 == 0 { 2.4 } else { 1.45 };
    }
    if spec.color && spec.text {
        // A stamp across the lower part.
        let red = [0.80, 0.12, 0.10];
        let size = body * 2.4;
        let (x, y) = (w as f32 * 0.55, h as f32 - 14.0 * mm);
        let width = sheet.word(&font, size, x, y, "PAID", red);
        words.push("PAID".into());
        let t = (mm * 0.7) as u32;
        for dy in [-size * 0.95, size * 0.2] {
            sheet.fill(
                (x - size * 0.2) as u32,
                (y + dy) as u32,
                (width + size * 0.4) as u32,
                t,
                red,
                true,
            );
        }
    }
    if spec.strip {
        draw_strip(&mut sheet, rng);
    }
    if spec.dark_photo {
        draw_dark(&mut sheet, rng, |_, _| true);
    }
    (sheet, words)
}

/// A strip that climbs from the left edge to the right one, a seventh of the sheet high.
fn draw_strip(sheet: &mut Sheet, rng: &mut Rng) {
    let (w, h) = (sheet.w as f32, sheet.h as f32);
    draw_dark(sheet, rng, |x, y| {
        let top = h * 0.06 * (1.0 - x as f32 / w);
        (top..top + h / 7.0).contains(&(y as f32))
    });
}

/// Dark blotches where `covers` says, over whatever is there.
fn draw_dark(sheet: &mut Sheet, rng: &mut Rng, covers: impl Fn(u32, u32) -> bool) {
    let waves: [f32; 4] = std::array::from_fn(|_| 0.01 + rng.unit() * 0.03);
    for y in 0..sheet.h {
        for x in (0..sheet.w).filter(|&x| covers(x, y)) {
            let (fx, fy) = (x as f32, y as f32);
            let v = 0.32
                + 0.12 * (fx * waves[0] + fy * waves[1]).sin()
                + 0.12 * (fy * waves[2] - fx * waves[3]).sin();
            sheet.paint(x as i64, y as i64, [v, v * 0.8, v * 0.7], 1.0, false);
            let i = (y * sheet.w + x) as usize;
            (sheet.ink[i], sheet.light[i], sheet.photo[i]) = (0, 0, 255);
        }
    }
}

fn draw_photo(sheet: &mut Sheet, rng: &mut Rng, x0: u32, y0: u32, w: u32, h: u32) {
    let suns: Vec<(f32, f32, f32, [f32; 3])> = (0..6)
        .map(|_| {
            let color = [rng.unit(), rng.unit(), rng.unit()];
            (rng.unit(), rng.unit(), 0.08 + rng.unit() * 0.25, color)
        })
        .collect();
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            // Sky to ground, then soft round shapes.
            let mut c = [0.35 + 0.45 * v, 0.55 + 0.15 * v, 0.85 - 0.6 * v];
            for (sx, sy, r, color) in &suns {
                let d = (u - sx).hypot(v - sy) / r;
                if d < 1.0 {
                    let a = (1.0 - d * d).min(0.9);
                    for k in 0..3 {
                        c[k] += (color[k] - c[k]) * a;
                    }
                }
            }
            sheet.paint((x0 + x) as i64, (y0 + y) as i64, c, 1.0, false);
            if x0 + x < sheet.w && y0 + y < sheet.h {
                sheet.photo[((y0 + y) * sheet.w + x0 + x) as usize] = 255;
            }
        }
    }
}

/// The text of a back side, mirrored as it shines through.
fn back_side(spec: &Spec, w: u32, h: u32) -> Sheet {
    let back = Spec {
        text: true,
        light_text: false,
        photo: false,
        table: false,
        color: false,
        strip: false,
        dark_photo: false,
        ruled: None,
        ..spec.clone()
    };
    let mut rng = Rng::new(spec.seed ^ 0x5eed);
    draw_sheet(&back, &mut rng, w, h).0
}

fn bilinear<const N: usize>(
    at: impl Fn(u32, u32) -> [f32; N],
    w: u32,
    h: u32,
    p: Point,
) -> [f32; N] {
    let x = (p.x - 0.5).clamp(0.0, (w - 1) as f32);
    let y = (p.y - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as u32, y as u32);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    std::array::from_fn(|i| {
        let top = a[i] + (b[i] - a[i]) * fx;
        let bottom = c[i] + (d[i] - c[i]) * fx;
        top + (bottom - top) * fy
    })
}

pub fn make(spec: &Spec) -> Made {
    let mm = spec.dpi as f32 / 25.4;
    let (pw, ph) = (
        (spec.paper_mm.0 * mm).round() as u32,
        (spec.paper_mm.1 * mm).round() as u32,
    );
    let mut rng = Rng::new(spec.seed);
    // Content turned by a quarter is drawn upright, then turned with the sheet.
    let (cw, ch) = if spec.quarter % 2 == 1 {
        (ph, pw)
    } else {
        (pw, ph)
    };
    let (mut sheet, words) = draw_sheet(spec, &mut rng, cw, ch);
    if spec.show_through {
        let back = back_side(spec, cw, ch);
        for y in 0..ch {
            for x in 0..cw {
                let through = back.rgb[(y * cw + (cw - 1 - x)) as usize][1];
                let factor = 1.0 - (1.0 - through) * 0.09;
                for c in &mut sheet.rgb[(y * cw + x) as usize] {
                    *c *= factor;
                }
            }
        }
    }
    let quarter = spec.quarter % 4;
    let from_sheet = |x: u32, y: u32| -> usize {
        // Where the pixel (x, y) of the lying sheet comes from in the upright drawing.
        let (sx, sy) = match quarter {
            0 => (x, y),
            1 => (y, ch - 1 - x),
            2 => (cw - 1 - x, ch - 1 - y),
            _ => (cw - 1 - y, x),
        };
        (sy * cw + sx) as usize
    };

    // Where the sheet lies on the glass.
    let (bw, bh) = match spec.bed_margin {
        Some(m) => (
            (pw as f32 * (1.0 + 2.0 * m)).round() as u32,
            (ph as f32 * (1.0 + 2.0 * m)).round() as u32,
        ),
        None => (pw, ph),
    };
    let (bw, bh) = match spec.glass_mm {
        Some((w, h)) => ((w * mm).round() as u32, (h * mm).round() as u32),
        None => (bw, bh),
    };
    let (bw, bh) = match spec.feed {
        Some(feed) => (
            (feed.area_mm.0 * mm).round() as u32,
            (feed.area_mm.1 * mm).round() as u32,
        ),
        None => (bw, bh),
    };
    let (sin, cos) = spec.angle.to_radians().sin_cos();
    let (hw, hh) = (pw as f32 / 2.0, ph as f32 / 2.0);
    let half = (
        hw * cos.abs() + hh * sin.abs(),
        hw * sin.abs() + hh * cos.abs(),
    );
    let (cx, cy) = if let Some(feed) = spec.feed {
        feed.middle(half, bw as f32, mm)
    } else if spec.in_corner {
        half
    } else {
        (bw as f32 / 2.0, bh as f32 / 2.0)
    };
    let mut corners = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)]
        .map(|(x, y)| point(cx + x * cos - y * sin, cy + x * sin + y * cos));
    for p in &mut corners {
        p.x += (rng.unit() - 0.5) * 2.0 * spec.keystone * pw as f32;
        p.y += (rng.unit() - 0.5) * 2.0 * spec.keystone * pw as f32;
    }
    let mut corners = Quad(corners);
    let still = Homography::between(&corners, &Quad::full(pw, ph)).expect("a flat page");
    let mut lies = Lies::Still(still);
    if let Some(slip) = spec.feed.map(|f| f.slip)
        && let Some(path) =
            feed::Path::new(&slip, &corners, spec.angle, slip.around * bw as f32, mm)
    {
        corners = Quad(Quad::full(pw, ph).0.map(|p| path.shows(p)));
        lies = Lies::Moving(path);
    }

    let lid = match spec.lid {
        Lid::White => [250.0, 250.0, 250.0],
        Lid::Dark => [38.0, 38.0, 40.0],
    };
    let tint = spec.tint.map(|c| c as f32);
    let holes: Vec<(f32, f32)> = if spec.holes {
        [0.5f32, -0.5]
            .iter()
            .map(|s| (12.0 * mm, ph as f32 / 2.0 + s * 80.0 * mm))
            .collect()
    } else {
        Vec::new()
    };
    let hole_radius = 3.0 * mm;

    let inside_of = spec.feed.map(|_| feed::Inside::new(spec, bw, bh));
    let filled = spec.feed.and_then(|feed| {
        let end = corners.0.iter().fold(0.0, |m: f32, p| m.max(p.y)) + feed.trail_mm * mm;
        Some((end.round() as u32, feed.filler?))
    });

    let mut image = RgbImage::new(bw, bh);
    let mut ink = GrayImage::new(bw, bh);
    let mut light = GrayImage::new(bw, bh);
    let mut paper = GrayImage::new(bw, bh);
    let mut photo = GrayImage::new(bw, bh);
    for y in 0..bh {
        if let Some((from, value)) = filled
            && y >= from
        {
            for x in 0..bw {
                image.put_pixel(x, y, Rgb([value; 3]));
            }
            continue;
        }
        for x in 0..bw {
            let p = lies.on_sheet(point(x as f32 + 0.5, y as f32 + 0.5));
            let endless = spec.bed_margin.is_none();
            let inside = p.x >= 0.0 && p.y >= 0.0 && p.x < pw as f32 && p.y < ph as f32;
            // Share of the pixel that the sheet covers, from its distance to the edge.
            let edge = p.x.min(p.y).min(pw as f32 - p.x).min(ph as f32 - p.y);
            let mut cover = if endless {
                1.0
            } else {
                (edge + 0.5).clamp(0.0, 1.0)
            };
            for &(hx, hy) in &holes {
                cover *= ((p.x - hx).hypot(p.y - hy) - hole_radius + 0.5).clamp(0.0, 1.0);
            }
            let refl = if inside {
                bilinear(|x, y| sheet.rgb[from_sheet(x, y)], pw, ph, p)
            } else {
                [1.0; 3]
            };
            if inside {
                let i = from_sheet(p.x as u32, p.y as u32);
                ink.put_pixel(x, y, Luma([sheet.ink[i]]));
                light.put_pixel(x, y, Luma([sheet.light[i]]));
                photo.put_pixel(x, y, Luma([sheet.photo[i]]));
                let hole = holes
                    .iter()
                    .any(|&(hx, hy)| (p.x - hx).hypot(p.y - hy) < hole_radius + 1.0);
                if !hole && edge > 1.5 {
                    paper.put_pixel(x, y, Luma([sheet.paper[i]]));
                }
            }
            // A shadow line where the sheet meets a white lid.
            let shadow = if !endless && spec.lid == Lid::White && edge < 0.0 {
                1.0 - 0.10 * (1.0 + edge / (0.5 * mm)).max(0.0)
            } else {
                1.0
            };
            let lit =
                1.0 - spec.shading * (0.7 * x as f32 / bw as f32 + 0.3 * y as f32 / bh as f32);
            let grain = rng.normal() * spec.noise;
            let lid = inside_of.as_ref().map_or(lid, |i| [i.at(x, y); 3]);
            let px = std::array::from_fn(|c| {
                let v = refl[c] * tint[c] * cover + lid[c] * shadow * (1.0 - cover);
                (v * lit + grain + rng.normal() * spec.noise * 0.4).clamp(0.0, 255.0) as u8
            });
            image.put_pixel(x, y, Rgb(px));
        }
    }
    Made {
        image,
        corners,
        ink,
        light,
        paper,
        photo,
        words,
        lies,
    }
}

/// Writes a line of black text on a picture, for labels on contact sheets.
pub fn label(image: &mut RgbImage, x: u32, y: u32, size: f32, text: &str) {
    let font = load_font();
    let mut sheet = Sheet::new(image.width(), image.height());
    sheet.word(&font, size, x as f32, y as f32, text, [0.0; 3]);
    for (to, from) in image.pixels_mut().zip(&sheet.rgb) {
        for (value, share) in to.0.iter_mut().zip(from) {
            *value = (*value as f32 * share) as u8;
        }
    }
}
