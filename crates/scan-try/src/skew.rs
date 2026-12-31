//! The automatic straightening of ruled, dotted and nearly empty sheets against
//! their truth.

use std::path::Path;

use image::{Rgb, RgbImage, imageops};
use rayon::prelude::*;
use scan_core::edit::{Page, Shape};
use scan_core::testpage::{Lid, Ruled, Spec, label, make};
use scan_core::{plane, warp};

const ANGLES: [f32; 5] = [0.0, 0.4, -1.3, 3.0, -7.0];
const DPI: [u32; 3] = [100, 200, 300];
/// Farthest from the truth that a page may be turned, in degrees.
const NEAR: f32 = 0.3;
/// Size of a picture on the contact sheet.
const SMALL: u32 = 230;

struct Outcome {
    cell: String,
    wrong: bool,
    small: RgbImage,
}

fn judge(spec: &Spec) -> Outcome {
    let made = make(spec);
    let mut page = Page::new(made.image, spec.dpi);
    let known = page.automatic(None).straight_known;
    let (turned, mark) = match page.edit().shape {
        Shape::AsScanned => (known.then_some(0.0), ""),
        Shape::Straightened(a) => (Some(a), ""),
        Shape::Corners(c) => (Some(c.angle()), "c"),
    };
    let wrong = turned.is_some_and(|a| (a - spec.angle).abs() > NEAR);
    let cell = match turned {
        None => "left".to_string(),
        Some(a) if wrong => format!("**{a:.2}**{mark}"),
        Some(a) => format!("{a:.2}{mark}"),
    };
    let (w, h, _) = plane::fit(page.original().width(), page.original().height(), 900);
    let small = plane::shrink_rgb(page.original(), w, h);
    let flat = match page.edit().shape {
        Shape::AsScanned => small,
        Shape::Straightened(a) => warp::straighten(&small, a),
        Shape::Corners(c) => {
            let factor = w as f32 / page.original().width() as f32;
            warp::flatten(&small, &c.scaled(factor)).unwrap_or(small)
        }
    };
    let (w, h, _) = plane::fit(flat.width(), flat.height(), SMALL);
    Outcome {
        cell,
        wrong,
        small: plane::shrink_rgb(&flat, w, h),
    }
}

/// Prints the turn found for every sheet, `left` for one left as it is, `c` for
/// one cropped to its edges and bold for a wrong one. With a folder, also draws
/// what came out at 200 dpi.
pub fn run(dir: Option<&Path>, seed: u64) -> Result<(), Box<dyn std::error::Error>> {
    let surrounds = [
        ("none", None, Lid::White, 2.0),
        ("none-no-noise", None, Lid::White, 0.0),
        ("white", Some(0.06), Lid::White, 2.0),
        ("dark", Some(0.06), Lid::Dark, 2.0),
    ];
    let mut wrongs = 0;
    for (name, bed_margin, lid, noise) in surrounds {
        println!("\nSurround: {name}\n");
        print!("| sheet |");
        for dpi in DPI {
            ANGLES.iter().for_each(|a| print!(" {a} @{dpi} |"));
        }
        println!("\n|{}", "---|".repeat(1 + DPI.len() * ANGLES.len()));
        let columns = ANGLES.len() as u32;
        let rows = Ruled::ALL.len() as u32;
        let (wide, tall) = (SMALL + 10, SMALL + 34);
        let mut sheet = RgbImage::from_pixel(columns * wide, rows * tall, Rgb([110, 130, 150]));
        for (row, kind) in Ruled::ALL.into_iter().enumerate() {
            let specs: Vec<Spec> = DPI
                .iter()
                .flat_map(|&dpi| ANGLES.map(|angle| (dpi, angle)))
                .map(|(dpi, angle)| Spec {
                    seed,
                    dpi,
                    angle,
                    bed_margin,
                    lid,
                    noise,
                    ruled: Some(kind),
                    ..Spec::default()
                })
                .collect();
            let out: Vec<Outcome> = specs.par_iter().map(judge).collect();
            print!("| {kind:?} |");
            for (i, (o, spec)) in out.iter().zip(&specs).enumerate() {
                print!(" {} |", o.cell);
                wrongs += o.wrong as u32;
                if spec.dpi == 200 {
                    let x = (i as u32 % columns) * wide + 5;
                    let y = row as u32 * tall;
                    let flag = if o.wrong { "WRONG" } else { "" };
                    let note = format!("{:.1}: {} {flag}", spec.angle, o.cell.replace('*', ""));
                    label(&mut sheet, x, y + 20, 17.0, &note);
                    imageops::replace(&mut sheet, &o.small, x as i64, y as i64 + 28);
                }
            }
            println!();
        }
        if let Some(dir) = dir {
            std::fs::create_dir_all(dir)?;
            sheet.save(dir.join(format!("skew-{name}.png")))?;
        }
    }
    println!("\n{wrongs} turned more than {NEAR} degrees away from the truth");
    Ok(())
}
