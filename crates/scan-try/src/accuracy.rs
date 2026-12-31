//! Measures every made-up case against its truth.

use image::{GrayImage, Rgb, RgbImage};
use scan_core::edit::{Page, PageEdit, Shape};
use scan_core::find::find_page;
use scan_core::geom::{Quad, point};
use scan_core::look::{Mode, Picture};
use scan_core::ocr::Tesseract;
use scan_core::score::text_score;
use scan_core::sizing;
use scan_core::testpage::{LETTER, Lid, Made, Spec, make};
use scan_core::warp;

/// Every kind of page the generator makes, by name.
pub fn cases(dpi: u32) -> Vec<(&'static str, Spec)> {
    let base = Spec {
        dpi,
        ..Spec::default()
    };
    let glass = Some((216.0, 297.0));
    let with = |f: &dyn Fn(&mut Spec)| {
        let mut s = base.clone();
        f(&mut s);
        s
    };
    vec![
        ("plain, white lid", with(&|_| {})),
        ("plain, dark lid", with(&|s| s.lid = Lid::Dark)),
        ("turned 2.5, white lid", with(&|s| s.angle = 2.5)),
        (
            "turned -7, dark lid",
            with(&|s| (s.angle, s.lid) = (-7.0, Lid::Dark)),
        ),
        ("turned 14, white lid", with(&|s| s.angle = 14.0)),
        (
            "out of square, white",
            with(&|s| (s.keystone, s.angle) = (0.02, 1.0)),
        ),
        (
            "out of square, dark",
            with(&|s| (s.keystone, s.lid) = (0.03, Lid::Dark)),
        ),
        (
            "receipt on the glass",
            with(&|s| (s.paper_mm, s.glass_mm, s.angle) = ((80.0, 180.0), glass, 6.0)),
        ),
        (
            "A5 in the corner, white",
            with(&|s| (s.paper_mm, s.glass_mm, s.in_corner) = ((148.0, 210.0), glass, true)),
        ),
        (
            "A5 in the corner, dark",
            with(&|s| {
                (s.paper_mm, s.glass_mm, s.in_corner, s.lid) =
                    ((148.0, 210.0), glass, true, Lid::Dark)
            }),
        ),
        (
            "paper as white as lid",
            with(&|s| (s.tint, s.angle) = ([250, 250, 250], 2.0)),
        ),
        (
            "yellow paper",
            with(&|s| (s.tint, s.angle) = ([236, 222, 160], 1.5)),
        ),
        (
            "uneven light",
            with(&|s| (s.shading, s.angle) = (0.35, 1.0)),
        ),
        ("noisy", with(&|s| (s.noise, s.angle) = (7.0, 1.5))),
        ("show-through", with(&|s| s.show_through = true)),
        ("punched holes", with(&|s| (s.holes, s.angle) = (true, 1.0))),
        ("light text", with(&|s| s.light_text = true)),
        ("photo", with(&|s| (s.photo, s.angle) = (true, -2.0))),
        (
            "table and color",
            with(&|s| (s.table, s.color, s.angle) = (true, true, 1.0)),
        ),
        (
            "letter, everything",
            with(&|s| {
                s.paper_mm = LETTER;
                (s.angle, s.keystone, s.tint) = (-3.0, 0.01, [240, 232, 205]);
                (s.shading, s.noise) = (0.2, 3.5);
                (
                    s.show_through,
                    s.holes,
                    s.light_text,
                    s.photo,
                    s.table,
                    s.color,
                ) = (true, true, true, true, true, true);
            }),
        ),
        ("no edge, straight", with(&|s| s.bed_margin = None)),
        (
            "no edge, turned 3",
            with(&|s| (s.bed_margin, s.angle) = (None, 3.0)),
        ),
        (
            "no edge, turned -12",
            with(&|s| (s.bed_margin, s.angle) = (None, -12.0)),
        ),
        (
            "no edge, table",
            with(&|s| (s.bed_margin, s.table, s.angle) = (None, true, 2.0)),
        ),
        ("lying sideways", with(&|s| (s.quarter, s.angle) = (1, 2.0))),
        (
            "upside down, no edge",
            with(&|s| (s.quarter, s.bed_margin) = (2, None)),
        ),
        (
            "empty back",
            with(&|s| (s.text, s.show_through, s.holes) = (false, true, true)),
        ),
        (
            "empty, no edge",
            with(&|s| (s.text, s.bed_margin, s.noise) = (false, None, 4.0)),
        ),
    ]
}

fn rgb(mask: &GrayImage) -> RgbImage {
    RgbImage::from_fn(mask.width(), mask.height(), |x, y| {
        Rgb([mask.get_pixel(x, y).0[0]; 3])
    })
}

/// A truth mask put through the same shape, size and turn as the scan.
fn shaped(mask: &GrayImage, edit: PageEdit, dpi: u32) -> GrayImage {
    let mask = rgb(mask);
    let mut flat = match edit.shape {
        Shape::AsScanned => mask,
        Shape::Straightened(a) => warp::straighten(&mask, a),
        Shape::Corners(c) => warp::flatten(&mask, &c).unwrap_or(mask),
    };
    if let (Some(fit), Shape::Corners(_)) = (edit.fit, edit.shape) {
        flat = sizing::resize(&flat, fit, dpi);
    }
    let flat = match edit.turn {
        1 => image::imageops::rotate90(&flat),
        2 => image::imageops::rotate180(&flat),
        3 => image::imageops::rotate270(&flat),
        _ => flat,
    };
    GrayImage::from_fn(flat.width(), flat.height(), |x, y| {
        image::Luma([if flat.get_pixel(x, y).0[0] >= 128 {
            255
        } else {
            0
        }])
    })
}

/// The share of the true ink that lies outside the corners.
fn cut_off(made: &Made, corners: &Quad) -> f32 {
    let outside = |x: f32, y: f32| {
        (0..4).any(|i| {
            let (a, b) = (corners.0[i], corners.0[(i + 1) % 4]);
            let d = ((b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x)) / a.distance(b);
            d < -1.0
        })
    };
    let (mut all, mut out) = (0u32, 0u32);
    for (x, y, p) in made.ink.enumerate_pixels() {
        if p.0[0] == 255 {
            all += 1;
            let at = point(x as f32 + 0.5, y as f32 + 0.5);
            out += outside(at.x, at.y) as u32;
        }
    }
    out as f32 / all.max(1) as f32
}

fn percent(v: f32) -> String {
    format!("{:.2}", v * 100.0)
}

pub fn run(dpi: u32, ocr: bool) -> Result<(), Box<dyn std::error::Error>> {
    let tesseract = Tesseract::default();
    print!(
        "| case | edges | corner px | angle err | text cut % | lost % | added % | light lost % | blank | turn |"
    );
    println!("{}", if ocr { " words scan/magic/bw % |" } else { "" });
    println!("|{}", "---|".repeat(10 + ocr as usize));
    for (name, spec) in cases(dpi) {
        let made = make(&spec);
        let mut page = Page::new(made.image.clone(), dpi);
        let judged = page.automatic(Some(&tesseract));
        let edit = page.edit();
        let endless = spec.bed_margin.is_none() && spec.glass_mm.is_none();
        let (corner, angle, cut) = match edit.shape {
            Shape::Corners(c) => {
                // As found: the crop itself stays a hair inside these.
                let found = find_page(&made.image).map_or(c, |f| f.corners);
                let error = (0..4)
                    .map(|i| found.0[i].distance(made.corners.0[i]))
                    .fold(0.0, f32::max);
                (
                    format!("{error:.1}"),
                    format!("{:.2}", (c.angle() - made.corners.angle()).abs()),
                    percent(cut_off(&made, &c)),
                )
            }
            shape => {
                let found = match shape {
                    Shape::Straightened(a) => a,
                    _ => 0.0,
                };
                (
                    "-".into(),
                    format!("{:.2}", (found - spec.angle).abs()),
                    "0.00".into(),
                )
            }
        };
        let edges = match (judged.cropped, endless) {
            (true, false) => "found",
            (false, true) => "none",
            (true, true) => "WRONG",
            (false, false) => "MISSED",
        };
        let mut shown = |mode| {
            let mut e = page.edit();
            e.look.mode = mode;
            page.change(e);
            page.picture()
        };
        let ink = shaped(&made.ink, edit, dpi);
        let light = shaped(&made.light, edit, dpi);
        let photo = shaped(&made.photo, edit, dpi);
        // A page with its corners found has no lid left in it; otherwise the
        // lid around a missed sheet counts as added marks.
        let Picture::BlackWhite(bw) = shown(Mode::BlackWhite) else {
            return Err("no black and white".into());
        };
        let score = spec.text.then(|| text_score(&bw, &ink, &photo));
        let light_lost = spec
            .light_text
            .then(|| text_score(&bw, &light, &photo).lost);
        print!(
            "| {name} | {edges} | {corner} | {angle} | {cut} | {} | {} | {} | {} | {} |",
            score.map_or("-".into(), |s| percent(s.lost)),
            score.map_or("-".into(), |s| percent(s.added)),
            light_lost.map_or("-".into(), percent),
            if judged.blank { "yes" } else { "no" },
            if !judged.upright_known {
                "unsure".into()
            } else if (edit.turn + spec.quarter).is_multiple_of(4) {
                format!("{} ok", edit.turn)
            } else {
                format!("{} WRONG", edit.turn)
            },
        );
        if ocr && spec.text {
            let flat = |p: Picture| match p {
                Picture::Color(c) => c,
                Picture::Gray(g) | Picture::BlackWhite(g) => rgb(&g),
            };
            let mut read = Vec::new();
            for mode in [Mode::Color, Mode::Magic, Mode::BlackWhite] {
                let mut left = made.words.clone();
                for word in tesseract.words(&flat(shown(mode)), dpi)? {
                    if let Some(i) = left.iter().position(|w| *w == word.text) {
                        left.swap_remove(i);
                    }
                }
                let share = 1.0 - left.len() as f32 / made.words.len().max(1) as f32;
                read.push(format!("{:.0}", share * 100.0));
            }
            print!(" {} |", read.join("/"));
        } else if ocr {
            print!(" - |");
        }
        println!();
    }
    Ok(())
}
