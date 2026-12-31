//! How a page is shown: as scanned, cleaned, gray, or black and white.
//!
//! Cleaning divides every pixel by the color that bare paper has at that place,
//! which takes out tint and uneven light in one step, and then moves what is
//! nearly white to white.

use image::{GrayImage, RgbImage};
use rayon::prelude::*;

use crate::plane::{self, luma_of};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Mode {
    /// The scan as it is.
    Color,
    /// Paper made white and evenly lit, text crisp, colors and photos kept.
    #[default]
    Magic,
    /// Cleaned as Magic is, without color.
    Gray,
    BlackWhite,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Look {
    pub mode: Mode,
    /// -1 to 1, 0 leaves the page alone.
    pub brightness: f32,
    /// -1 to 1, 0 leaves the page alone. Black and white has no contrast.
    pub contrast: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Picture {
    Color(RgbImage),
    Gray(GrayImage),
    /// Every pixel is 0 or 255.
    BlackWhite(GrayImage),
}

/// Cells along the page's longer side.
const CELLS: u32 = 160;
/// Longer side of the copy the paper is measured on.
const MEASURE: u32 = 960;
/// A cell this much darker than the page's usual paper is not paper.
const NOT_PAPER: f32 = 0.74;
/// Flattened brightness from which the page is white.
const WHITE: f32 = 0.895;
/// Flattened brightness below which the page is black.
const BLACK: f32 = 0.16;
/// Flattened brightness from which a pixel is never black in black and white.
/// Pale fills and what shows through the sheet lie above it.
const INK_AT_MOST: f32 = 0.80;
/// Cells this far apart in any channel, as a share of the paper's, have an edge between them.
/// Light falls off far more gently.
const SHADE_STEP: f32 = 0.015;
/// Cells a filled box has at least along each side, and how much of its bounds it fills.
const SHADE_SIDE: usize = 3;
const SHADE_FILL: f32 = 0.75;
/// Steps of the flattened value in the tables.
const ONE: usize = 1024;

/// What is known about a page's paper and light. It fits any copy of the page,
/// whatever its size, so it is worked out once and used for every look.
#[derive(Debug, Clone)]
pub struct Analysis {
    cols: usize,
    rows: usize,
    /// The paper's color in each cell.
    paper: Vec<[f32; 3]>,
    /// How much of each cell is picture or filled area, 0 to 1.
    picture: Vec<f32>,
    /// How much of each cell is an evenly shaded box, 0 to 1.
    shade: Vec<f32>,
    /// The usual paper color of the page.
    usual: [f32; 3],
}

fn percentile(values: &mut [u8], share: f32) -> u8 {
    let at = ((values.len() - 1) as f32 * share) as usize;
    *values.select_nth_unstable(at).1
}

/// Each cell's mean of itself and its neighbors.
fn blur<const N: usize>(cells: &[[f32; N]], cols: usize, rows: usize) -> Vec<[f32; N]> {
    (0..cells.len())
        .map(|i| {
            let (x, y) = (i % cols, i / cols);
            let mut sum = [0.0; N];
            let mut n = 0.0;
            for yy in y.saturating_sub(1)..(y + 2).min(rows) {
                for xx in x.saturating_sub(1)..(x + 2).min(cols) {
                    for k in 0..N {
                        sum[k] += cells[yy * cols + xx][k];
                    }
                    n += 1.0;
                }
            }
            sum.map(|s| s / n)
        })
        .collect()
}

/// The brightness paper has in each cell, taking the light to change evenly
/// across the glass: a plane fitted to the cells known to be paper, a second time
/// without those well below it, which are pale parts of pictures.
fn lighting(paper: &[Option<f32>], cols: usize, usual: f32) -> Vec<f32> {
    let at = |i: usize| [1.0, (i % cols) as f64, (i / cols) as f64];
    let mut plane = [usual as f64, 0.0, 0.0];
    let value = |plane: &[f64; 3], i: usize| {
        let p = at(i);
        plane[0] * p[0] + plane[1] * p[1] + plane[2] * p[2]
    };
    for round in 0..3 {
        // The normal equations of the least squares fit, solved by elimination.
        let mut m = [[0f64; 4]; 3];
        for (i, v) in paper.iter().enumerate() {
            let Some(v) = v else { continue };
            if round > 0 && (*v as f64) < value(&plane, i) * 0.93 {
                continue;
            }
            let p = at(i);
            for r in 0..3 {
                for c in 0..3 {
                    m[r][c] += p[r] * p[c];
                }
                m[r][3] += p[r] * *v as f64;
            }
        }
        for col in 0..3 {
            if m[col][col].abs() < 1e-9 {
                return vec![usual; paper.len()];
            }
            let pivot = m[col];
            for (r, row) in m.iter_mut().enumerate() {
                if r != col {
                    let f = row[col] / pivot[col];
                    for (value, p) in row.iter_mut().zip(pivot) {
                        *value -= f * p;
                    }
                }
            }
        }
        plane = [m[0][3] / m[0][0], m[1][3] / m[1][1], m[2][3] / m[2][2]];
    }
    (0..paper.len())
        .map(|i| (value(&plane, i) as f32).clamp(usual * 0.5, usual * 1.2))
        .collect()
}

/// The cells that hold a picture or a filled area: 1 for those, 0 for the rest.
/// It starts at cells that are clearly not paper and spreads over what touches
/// them, so the pale parts of a photo stay with the photo and a pale fill on its
/// own counts as paper. `dim` tells whether little of a cell reaches `floor`
/// times the brightness that paper has there.
fn pictures(
    known: &[Option<[f32; 3]>],
    cols: usize,
    dim: impl Fn(usize, f32) -> bool,
) -> Vec<[f32; 1]> {
    let mut picture = vec![[0.0]; known.len()];
    let mut open: Vec<usize> = (0..known.len())
        .filter(|&i| known[i].is_none() && dim(i, 0.7))
        .collect();
    for &i in &open {
        picture[i] = [1.0];
    }
    while let Some(i) = open.pop() {
        let x = i % cols;
        let beside = [
            (x > 0).then(|| i - 1),
            (x + 1 < cols).then_some(i + 1),
            i.checked_sub(cols),
            Some(i + cols),
        ];
        for j in beside.into_iter().flatten() {
            if j < known.len() && picture[j][0] == 0.0 && known[j].is_none() && dim(j, 0.9) {
                picture[j] = [1.0];
                open.push(j);
            }
        }
    }
    picture
}

/// The cells of evenly shaded boxes: rectangles of one tone, a step darker than all
/// around them. A shade that runs to the edge of the picture is taken for light, not print.
fn shades(bright: &[Option<[f32; 3]>], usual: [f32; 3], cols: usize, rows: usize) -> Vec<bool> {
    let step = |from: [f32; 3], to: [f32; 3]| {
        (0..3)
            .map(|c| (to[c] - from[c]) / usual[c])
            .fold((0.0f32, 0.0f32), |(up, any), d| {
                (up.max(d), any.max(d.abs()))
            })
    };
    let mut seen = vec![false; bright.len()];
    let mut shade = vec![false; bright.len()];
    for start in 0..bright.len() {
        if seen[start] || bright[start].is_none() {
            continue;
        }
        seen[start] = true;
        let mut open = vec![start];
        let mut cells = Vec::new();
        // The cells around it, and how much brighter each is at its most.
        let mut around = Vec::new();
        let (mut left, mut right, mut top, mut bottom) = (cols, 0, rows, 0);
        while let Some(i) = open.pop() {
            cells.push(i);
            let (x, y) = (i % cols, i / cols);
            (left, right) = (left.min(x), right.max(x));
            (top, bottom) = (top.min(y), bottom.max(y));
            let beside = [
                (x > 0).then(|| i - 1),
                (x + 1 < cols).then_some(i + 1),
                i.checked_sub(cols),
                (y + 1 < rows).then_some(i + cols),
            ];
            for j in beside.into_iter().flatten() {
                let (Some(here), Some(there)) = (bright[i], bright[j]) else {
                    continue;
                };
                let (up, any) = step(here, there);
                if any < SHADE_STEP {
                    if !seen[j] {
                        seen[j] = true;
                        open.push(j);
                    }
                } else {
                    around.push((j % cols, j / cols, up));
                }
            }
        }
        let (wide, high) = (right - left + 1, bottom - top + 1);
        // Print inside its bounds says nothing about what lies around a box.
        let outside = around
            .iter()
            .filter(|&&(x, y, _)| x < left || x > right || y < top || y > bottom);
        let (all, lighter) = outside.fold((0, 0), |(all, lighter), &(_, _, up)| {
            (all + 1, lighter + (up >= SHADE_STEP) as u32)
        });
        let inside = left > 0 && top > 0 && right + 1 < cols && bottom + 1 < rows;
        if inside
            && wide >= SHADE_SIDE
            && high >= SHADE_SIDE
            && cells.len() as f32 >= (wide * high) as f32 * SHADE_FILL
            && lighter * 5 >= all * 4
            && all > 0
        {
            // All of its bounds: where print is in the box, the tone is not the box's.
            if bright[start].is_some_and(|b| luma(b) >= luma(usual) * NOT_PAPER) {
                for y in top..=bottom {
                    shade[y * cols + left..=y * cols + right].fill(true);
                }
            }
        }
    }
    shade
}

fn luma(p: [f32; 3]) -> f32 {
    (p[0] * 0.3 + p[1] * 0.59 + p[2] * 0.11).max(1.0)
}

pub fn analyze(page: &RgbImage) -> Analysis {
    let (w, h, _) = plane::fit(page.width(), page.height(), MEASURE);
    let small = plane::shrink_rgb(page, w, h);
    let cell = (w.max(h) as f32 / CELLS as f32).max(2.0);
    let cols = (w as f32 / cell).ceil() as usize;
    let rows = (h as f32 / cell).ceil() as usize;
    let pixels = |i: usize| {
        let (cx, cy) = (i % cols, i / cols);
        let x = (cx as f32 * cell) as u32..(((cx + 1) as f32 * cell) as u32).min(w);
        let y = (cy as f32 * cell) as u32..(((cy + 1) as f32 * cell) as u32).min(h);
        let small = &small;
        y.flat_map(move |y| x.clone().map(move |x| small.get_pixel(x, y).0))
    };
    // The bright end of a cell is its paper.
    let bright: Vec<Option<[f32; 3]>> = (0..cols * rows)
        .into_par_iter()
        .map(|i| {
            let mut channels: [Vec<u8>; 3] = Default::default();
            for p in pixels(i) {
                for c in 0..3 {
                    channels[c].push(p[c]);
                }
            }
            (!channels[0].is_empty()).then(|| channels.map(|mut v| percentile(&mut v, 0.85) as f32))
        })
        .collect();
    let usual: [f32; 3] = std::array::from_fn(|c| {
        let mut all: Vec<u8> = bright.iter().flatten().map(|b| b[c] as u8).collect();
        percentile(&mut all, 0.75).max(1) as f32
    });
    let light = luma;
    // The rim of a box lies in the cells beside it, which would pass for its paper.
    let boxes = shades(&bright, usual, cols, rows);
    let shaded: Vec<bool> = (0..cols * rows)
        .map(|i| {
            let (x, y) = (i % cols, i / cols);
            (y.saturating_sub(1)..(y + 2).min(rows))
                .any(|yy| (x.saturating_sub(1)..(x + 2).min(cols)).any(|xx| boxes[yy * cols + xx]))
        })
        .collect();
    let color = |p: [f32; 3]| {
        (
            p[0] / usual[0] - p[2] / usual[2],
            p[1] / usual[1] - p[2] / usual[2],
        )
    };
    // Paper is bright and has the page's own color; a photo, a filled box or a
    // dark surround is not.
    let known: Vec<Option<[f32; 3]>> = bright
        .iter()
        .zip(&shaded)
        .map(|(b, &shaded)| {
            b.filter(|_| !shaded).filter(|&b| {
                let (a, c) = color(b);
                light(b) >= light(usual) * NOT_PAPER && a.abs() < 0.1 && c.abs() < 0.1
            })
        })
        .collect();
    // Grow the paper color into the cells without any, from their neighbors.
    let mut grown = known.clone();
    while grown.iter().any(Option::is_none) {
        let next: Vec<Option<[f32; 3]>> = (0..grown.len())
            .map(|i| {
                grown[i].or_else(|| {
                    let (x, y) = (i % cols, i / cols);
                    let near: Vec<[f32; 3]> = [
                        (x.wrapping_sub(1), y),
                        (x + 1, y),
                        (x, y.wrapping_sub(1)),
                        (x, y + 1),
                    ]
                    .iter()
                    .filter(|&&(x, y)| x < cols && y < rows)
                    .filter_map(|&(x, y)| grown[y * cols + x])
                    .collect();
                    (!near.is_empty()).then(|| {
                        std::array::from_fn(|c| {
                            near.iter().map(|n| n[c]).sum::<f32>() / near.len() as f32
                        })
                    })
                })
            })
            .collect();
        if next == grown {
            // Nothing on the page passed for paper.
            grown = vec![Some(usual); cols * rows];
        } else {
            grown = next;
        }
    }
    let paper: Vec<[f32; 3]> = grown.into_iter().flatten().collect();
    let falling = lighting(
        &known.iter().map(|k| k.map(light)).collect::<Vec<_>>(),
        cols,
        light(usual),
    );
    let picture = pictures(&known, cols, |i, floor| {
        // Against the light that falls there, so a dim side of the glass does
        // not pass for a picture.
        let floor = falling[i] * floor;
        let (mut paper, mut all) = (0, 0);
        for p in pixels(i) {
            all += 1;
            paper += (luma_of(p) as f32 >= floor) as u32;
        }
        paper * 4 < all
    });
    let paper = blur(&blur(&paper, cols, rows), cols, rows);
    // Widen pictures by a cell so their borders are treated like their middles.
    let widened: Vec<[f32; 1]> = (0..cols * rows)
        .map(|i| {
            let (x, y) = (i % cols, i / cols);
            let most = (y.saturating_sub(1)..(y + 2).min(rows))
                .flat_map(|yy| {
                    (x.saturating_sub(1)..(x + 2).min(cols)).map(move |xx| yy * cols + xx)
                })
                .fold(0.0f32, |m, j| m.max(picture[j][0]));
            [most]
        })
        .collect();
    let picture = blur(&widened, cols, rows)
        .into_iter()
        .map(|p| p[0])
        .collect();
    Analysis {
        shade: shaded.iter().map(|&s| s as u8 as f32).collect(),
        cols,
        rows,
        paper,
        picture,
        usual,
    }
}

/// For each of `n` pixels along a side of `cells` cells: the two cells around it
/// and the weight of the second.
fn between(n: usize, cells: usize) -> Vec<(usize, usize, f32)> {
    (0..n)
        .map(|i| {
            let at =
                ((i as f32 + 0.5) / n as f32 * cells as f32 - 0.5).clamp(0.0, (cells - 1) as f32);
            (at as usize, (at as usize + 1).min(cells - 1), at.fract())
        })
        .collect()
}

/// The flattened value of each pixel, in steps of `ONE`, with the pixel's row
/// handed to `row_done`.
fn flattened<T: Send>(
    page: &RgbImage,
    analysis: &Analysis,
    per_pixel: usize,
    out: &mut [T],
    row_done: impl Fn(usize, &[[u16; 3]], &[[f32; 2]], &mut [T]) + Sync,
) {
    let (w, h) = (page.width() as usize, page.height() as usize);
    let xs = between(w, analysis.cols);
    let ys = between(h, analysis.rows);
    out.par_chunks_mut(w * per_pixel)
        .enumerate()
        .for_each(|(y, out)| {
            let (y0, y1, fy) = ys[y];
            let cols = analysis.cols;
            // This row's paper, as the factor that turns a pixel into its flat value.
            let factor: Vec<[f32; 5]> = (0..cols)
                .map(|x| {
                    let (a, b) = (analysis.paper[y0 * cols + x], analysis.paper[y1 * cols + x]);
                    let f: [f32; 3] =
                        std::array::from_fn(|c| ONE as f32 / (a[c] + (b[c] - a[c]) * fy).max(16.0));
                    let (p, q) = (
                        analysis.picture[y0 * cols + x],
                        analysis.picture[y1 * cols + x],
                    );
                    let (s, t) = (analysis.shade[y0 * cols + x], analysis.shade[y1 * cols + x]);
                    [f[0], f[1], f[2], p + (q - p) * fy, s + (t - s) * fy]
                })
                .collect();
            let source = &page.as_raw()[y * w * 3..(y + 1) * w * 3];
            let mut flat = vec![[0u16; 3]; w];
            // How much of a picture and of a shaded box each pixel is.
            let mut area = vec![[0f32; 2]; w];
            for (x, p) in source.chunks_exact(3).enumerate() {
                let (x0, x1, fx) = xs[x];
                let (a, b) = (factor[x0], factor[x1]);
                for c in 0..3 {
                    flat[x][c] = (p[c] as f32 * (a[c] + (b[c] - a[c]) * fx))
                        .min((2 * ONE - 1) as f32) as u16;
                }
                area[x] = [3, 4].map(|k| a[k] + (b[k] - a[k]) * fx);
            }
            row_done(y, &flat, &area, out);
        });
}

fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What cleaning makes of a flattened brightness.
fn curve(v: f32) -> f32 {
    let dark = ((v - BLACK) / (WHITE - BLACK)).clamp(0.0, 1.0).powf(1.8);
    let white = smooth(WHITE - 0.09, WHITE, v);
    dark + (1.0 - dark) * white
}

/// The level that brightness and contrast make of each level.
fn levels(look: &Look) -> [u8; 256] {
    let contrast = look.contrast.clamp(-1.0, 1.0);
    let factor = if contrast >= 0.0 {
        1.0 + 2.0 * contrast
    } else {
        1.0 + contrast
    };
    let shift = look.brightness.clamp(-1.0, 1.0) * 128.0;
    std::array::from_fn(|v| {
        ((v as f32 - 128.0) * factor + 128.0 + shift)
            .round()
            .clamp(0.0, 255.0) as u8
    })
}

fn magic(page: &RgbImage, analysis: &Analysis, table: &[u8; 256]) -> RgbImage {
    let curve: Vec<f32> = (0..2 * ONE).map(|i| curve(i as f32 / ONE as f32)).collect();
    // A picture keeps its tones: only the page's tint is taken out of it.
    let gentle: [f32; 3] = analysis.usual.map(|u| (255.0 / u).min(1.25));
    let mut out = vec![0u8; page.as_raw().len()];
    let w = page.width() as usize;
    flattened(page, analysis, 3, &mut out, |y, flat, area, out| {
        let source = &page.as_raw()[y * w * 3..(y + 1) * w * 3];
        let light = |f: [u16; 3]| (f[0] as u32 * 77 + f[1] as u32 * 150 + f[2] as u32 * 29) >> 8;
        for (x, out) in out.chunks_exact_mut(3).enumerate() {
            let mut l = light(flat[x]) as i32;
            // Sharpen print along the row; paper is left alone so noise stays quiet.
            if l < (ONE * 3 / 4) as i32 && x > 0 && x + 1 < w {
                let around = (light(flat[x - 1]) + light(flat[x + 1])) as i32 / 2;
                l = (l + (l - around) / 2).clamp(0, 2 * ONE as i32 - 1);
            }
            let f = flat[x];
            let (lo, hi) = (f[0].min(f[1]).min(f[2]), f[0].max(f[1]).max(f[2]));
            // Grays follow the curve; strong colors keep their own tones.
            let colored = smooth(0.07, 0.2, (hi - lo) as f32 / ONE as f32);
            let gain = curve[l as usize] * ONE as f32 / (l as f32).max(1.0);
            let gain = gain + (1.0 - gain) * colored;
            let [p, shade] = area[x];
            // A shaded box keeps its tone; print in it and paper beside it do not.
            let tone = l as f32 / ONE as f32;
            let keep = shade * smooth(0.6, 0.75, tone) * (1.0 - smooth(0.975, 0.995, tone));
            for c in 0..3 {
                let mut v = f[c] as f32 * gain * (255.0 / ONE as f32);
                if colored == 0.0 && curve[l as usize] >= 1.0 {
                    v = 255.0;
                }
                v += (f[c] as f32 * (255.0 / ONE as f32) - v) * keep;
                if p > 0.0 {
                    v += (source[x * 3 + c] as f32 * gentle[c] - v) * p;
                }
                out[c] = table[(v + 0.5).min(255.0) as usize];
            }
        }
    });
    RgbImage::from_raw(page.width(), page.height(), out).expect("three bytes a pixel")
}

/// The order in which the pixels of a square turn dark.
const BAYER: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// With `dots`, pictures become a pattern of dots; without, they are cut off at
/// the same level as print.
fn black_and_white(page: &RgbImage, analysis: &Analysis, brightness: f32, dots: bool) -> GrayImage {
    let (w, h) = (page.width() as usize, page.height() as usize);
    // Flattened brightness, 0..=255 with paper at 255.
    let mut flat = vec![0u8; w * h];
    flattened(page, analysis, 1, &mut flat, |_, row, _, out| {
        for (o, f) in out.iter_mut().zip(row) {
            let l = (f[0] as u32 * 77 + f[1] as u32 * 150 + f[2] as u32 * 29) >> 8;
            *o = (l * 255 / ONE as u32).min(255) as u8;
        }
    });
    // The darkest value near each pixel says how strong the print there is: the
    // border between ink and paper lies half way between the two.
    let block = (w.max(h) / 350).max(3);
    let (bw, bh) = (w.div_ceil(block), h.div_ceil(block));
    let mut darkest = vec![255u8; bw * bh];
    darkest
        .par_chunks_mut(bw)
        .enumerate()
        .for_each(|(by, out)| {
            for y in by * block..((by + 1) * block).min(h) {
                for (x, &v) in flat[y * w..(y + 1) * w].iter().enumerate() {
                    out[x / block] = out[x / block].min(v);
                }
            }
        });
    let near: Vec<f32> = (0..bw * bh)
        .map(|i| {
            let (x, y) = (i % bw, i / bw);
            let least = (y.saturating_sub(1)..(y + 2).min(bh))
                .flat_map(|yy| (x.saturating_sub(1)..(x + 2).min(bw)).map(move |xx| yy * bw + xx))
                .fold(255u8, |m, j| m.min(darkest[j]));
            let middle = (least as f32 + 255.0) / 2.0;
            middle.clamp(0.5 * 255.0, INK_AT_MOST * 255.0) - brightness.clamp(-1.0, 1.0) * 64.0
        })
        .collect();
    let xs = between(w, bw);
    let ys = between(h, bh);
    // Where the page holds a picture, its shades become a pattern of dots.
    let gentle: [f32; 3] = analysis.usual.map(|u| (255.0 / u).min(1.25));
    let (cx, cy) = (between(w, analysis.cols), between(h, analysis.rows));
    flat.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let (y0, y1, fy) = ys[y];
        for (x, v) in row.iter_mut().enumerate() {
            let (x0, x1, fx) = xs[x];
            let top = near[y0 * bw + x0] + (near[y0 * bw + x1] - near[y0 * bw + x0]) * fx;
            let bottom = near[y1 * bw + x0] + (near[y1 * bw + x1] - near[y1 * bw + x0]) * fx;
            let mut limit = top + (bottom - top) * fy;
            let mut value = *v as f32;
            let ((c0, c1, gx), (r0, r1, gy)) = (cx[x], cy[y]);
            let at = |c: usize, r: usize| analysis.picture[r * analysis.cols + c];
            let above = at(c0, r0) + (at(c1, r0) - at(c0, r0)) * gx;
            let below = at(c0, r1) + (at(c1, r1) - at(c0, r1)) * gx;
            if dots && above + (below - above) * gy > 0.6 {
                let p = &page.as_raw()[(y * w + x) * 3..];
                let level: f32 = [0.3, 0.59, 0.11]
                    .iter()
                    .enumerate()
                    .map(|(c, part)| p[c] as f32 * gentle[c] * part)
                    .sum();
                value = level.min(255.0);
                // Larger dots at higher resolutions survive printing.
                let dot = (w.max(h) / 1600).max(1);
                limit = (BAYER[(y / dot) % 8][(x / dot) % 8] as f32 + 0.5) * (255.0 / 64.0)
                    - brightness.clamp(-1.0, 1.0) * 64.0;
            }
            *v = if value < limit { 0 } else { 255 };
        }
    });
    GrayImage::from_raw(page.width(), page.height(), flat).expect("one byte a pixel")
}

/// Black and white for reading the words from. It has no dot patterns, which
/// keep tesseract busy for minutes and hold no words.
pub fn readable(page: &RgbImage, analysis: &Analysis) -> GrayImage {
    black_and_white(page, analysis, 0.0, false)
}

pub fn render(page: &RgbImage, analysis: &Analysis, look: &Look) -> Picture {
    let table = levels(look);
    let plain = look.brightness == 0.0 && look.contrast == 0.0;
    match look.mode {
        Mode::Color => {
            let mut out = page.clone();
            if !plain {
                out.par_chunks_mut(4096).for_each(|chunk| {
                    chunk.iter_mut().for_each(|v| *v = table[*v as usize]);
                });
            }
            Picture::Color(out)
        }
        Mode::Magic => Picture::Color(magic(page, analysis, &table)),
        Mode::Gray => Picture::Gray(plane::luma(&magic(page, analysis, &table))),
        Mode::BlackWhite => {
            Picture::BlackWhite(black_and_white(page, analysis, look.brightness, true))
        }
    }
}
