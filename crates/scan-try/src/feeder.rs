//! The automatic crop of sheets that went through a feeder, against their truth: many sizes,
//! places, turns and kinds of print, with a dark and with a white inside.

use rayon::prelude::*;
use scan_core::edit::{Page, Shape};
use scan_core::export;
use scan_core::geom::{Point, Quad, point};
use scan_core::look::Picture;
use scan_core::sizing::{self, Size};
use scan_core::testpage::{Feed, LETTER, Lid, Rng, Spec, make};

/// How far inside or outside the true edge the crop may be, in pixels.
const CUT: f32 = 6.0;
const LEFT: f32 = 1.5;

#[derive(PartialEq)]
enum Outcome {
    Right,
    /// Not cropped to a sheet.
    Whole,
    /// Some of the sheet is cut off.
    Cut,
    /// Some of what lies around it is left.
    Left,
}

fn any<T: Copy>(rng: &mut Rng, from: &[T]) -> T {
    from[rng.below(from.len())]
}

fn spec(seed: u64, lid: Lid) -> Spec {
    let mut rng = Rng::new(seed);
    let rng = &mut rng;
    let sizes = [
        (55.0, 85.0),
        (80.0, 200.0),
        (100.0, 150.0),
        (127.0, 175.0),
        (148.0, 210.0),
        (210.0, 200.0),
        (210.0, 250.0),
        LETTER,
    ];
    let kind = rng.below(5);
    let (some, turn) = (rng.unit(), (rng.unit() - 0.5) * 6.0);
    Spec {
        seed,
        lid,
        dpi: any(rng, &[100, 150, 200, 300]),
        paper_mm: any(rng, &sizes),
        angle: any(rng, &[0.0, turn, turn]),
        shading: rng.unit() * 0.08,
        noise: rng.unit() * 4.0,
        strip: kind == 1,
        dark_photo: kind == 2 && lid == Lid::Dark,
        photo: kind == 3,
        table: kind == 4,
        quarter: rng.below(4) as u8,
        tint: any(rng, &[[244, 243, 240], [255; 3], [236, 222, 160]]),
        feed: Some(Feed {
            area_mm: (215.4, any(rng, &[279.0, 355.0, 900.0])),
            across: any(rng, &[0.0, 0.5, 1.0, some]),
            lead_mm: any(rng, &[0.0, -1.0, some * 5.0]),
            trail_mm: any(rng, &[0.0, 0.5, 1.0, 3.0]),
            filler: any(rng, &[Some(255), Some(255), None]),
            ..Feed::default()
        }),
        ..Spec::default()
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

fn judge(spec: &Spec) -> Result<Outcome, export::EncodeError> {
    let made = make(spec);
    let (w, h) = made.image.dimensions();
    // As scans are kept.
    let kept = export::jpeg(&Picture::Color(made.image), spec.dpi, 92)?;
    let kept = image::load_from_memory(&kept).map_err(|e| export::EncodeError(e.to_string()))?;
    let mut page = Page::new(kept.into_rgb8(), spec.dpi);
    let cropped = page.automatic(None).cropped;
    let (Shape::Corners(crop), true) = (page.edit().shape, cropped) else {
        return Ok(Outcome::Whole);
    };
    // Points of the picture that are cut off the sheet, and those left of the inside.
    let (mut cut, mut left) = (0, 0);
    for y in (3..h - 3).step_by(3) {
        for x in (3..w - 3).step_by(3) {
            let p = point(x as f32 + 0.5, y as f32 + 0.5);
            let (sheet, crop) = (outside(&made.corners, p), outside(&crop, p));
            cut += (sheet < -CUT && crop > 0.0) as u32;
            left += (sheet > LEFT && crop <= 0.0) as u32;
        }
    }
    Ok(if cut > 3 {
        Outcome::Cut
    } else if left > 3 {
        Outcome::Left
    } else {
        Outcome::Right
    })
}

/// Sheets near a common size, and near none.
const OTHERS: [(f32, f32); 8] = [
    (210.0, 279.0),
    (100.0, 150.0),
    (127.0, 175.0),
    (55.0, 85.0),
    (80.0, 200.0),
    (210.0, 250.0),
    (205.0, 290.0),
    (190.0, 260.0),
];

/// A sheet of a common size for every other seed, else one of none.
fn sized(seed: u64, lid: Lid) -> (Spec, bool) {
    let mut spec = spec(seed, lid);
    let mut rng = Rng::new(seed ^ 0x512e);
    let common = seed.is_multiple_of(2);
    spec.paper_mm = if common {
        any(&mut rng, &Size::ALL).millimeters()
    } else if rng.below(2) == 0 {
        any(&mut rng, &OTHERS)
    } else {
        // Anything a feeder takes that is 4 mm or more from every size.
        loop {
            let (w, h) = (60.0 + rng.unit() * 155.0, 80.0 + rng.unit() * 280.0);
            let near = |s: &Size| {
                let (a, b) = s.millimeters();
                let off = |x: f32, y: f32| (w - x).abs() < 4.0 && (h - y).abs() < 4.0;
                off(a, b) || off(b, a)
            };
            if !Size::ALL.iter().any(near) {
                break (w, h);
            }
        }
    };
    let lengths = [279.4, 355.6, 900.0];
    let fits: Vec<f32> = lengths
        .into_iter()
        .filter(|&l| l >= spec.paper_mm.1)
        .collect();
    let length = any(&mut rng, &fits);
    if let Some(feed) = &mut spec.feed {
        feed.area_mm = (215.9, length);
    }
    (spec, common)
}

/// What became of the size of one sheet.
struct Sized {
    seed: u64,
    common: bool,
    cropped: bool,
    /// The picture has exactly the pixels of the sheet.
    exact: bool,
    /// It was made a common size, or happens to have one's pixels.
    snapped: bool,
    /// How far the found sides are from the sheet's, in millimeters.
    off: Option<(f32, f32)>,
}

fn size_of(seed: u64, lid: Lid) -> Result<Sized, export::EncodeError> {
    let (spec, common) = sized(seed, lid);
    let made = make(&spec);
    let kept = export::jpeg(&Picture::Color(made.image), spec.dpi, 92)?;
    let kept = image::load_from_memory(&kept).map_err(|e| export::EncodeError(e.to_string()))?;
    let mut page = Page::new(kept.into_rgb8(), spec.dpi);
    let cropped = page.automatic(None).cropped;
    let (w, h) = match page.picture() {
        Picture::Color(c) => c.dimensions(),
        Picture::Gray(g) | Picture::BlackWhite(g) => g.dimensions(),
    };
    let (pw, ph) = spec.paper_mm;
    let px = |mm| sizing::pixels(mm, spec.dpi);
    // The crop lies 1.5 pixels inside the found edges.
    let mm = |v: u32| (v as f32 + 3.0) * 25.4 / spec.dpi as f32;
    let off = match page.edit().shape {
        Shape::Corners(q) if cropped => {
            let (a, b) = q.flat_size();
            Some((mm(a) - pw, mm(b) - ph))
        }
        _ => None,
    };
    Ok(Sized {
        seed,
        common,
        cropped,
        exact: (w, h) == (px(pw), px(ph)),
        snapped: page.edit().fit.is_some() || (cropped && sizing::points(w, h, spec.dpi).is_some()),
        off,
    })
}

/// How many sheets of a common size come out exactly that size, and how many others are given
/// one.
pub fn sizes(count: u64, seed: u64) -> Result<(), Box<dyn std::error::Error>> {
    println!("| inside | common, cropped | exact | other, cropped | given a size (seeds) |");
    println!("|---|---|---|---|---|");
    for (name, lid) in [("dark", Lid::Dark), ("white", Lid::White)] {
        let all: Vec<Sized> = (seed..seed + count)
            .into_par_iter()
            .map(|seed| size_of(seed, lid))
            .collect::<Result<_, _>>()?;
        let n = |f: &dyn Fn(&Sized) -> bool| all.iter().filter(|s| f(s)).count();
        let wrong: Vec<String> = all
            .iter()
            .filter(|s| !s.common && s.snapped)
            .map(|s| s.seed.to_string())
            .collect();
        println!(
            "| {name} | {} of {} | {} | {} of {} | {} ({}) |",
            n(&|s| s.common && s.cropped),
            n(&|s| s.common),
            n(&|s| s.common && s.exact),
            n(&|s| !s.common && s.cropped),
            n(&|s| !s.common),
            wrong.len(),
            wrong.join(" ")
        );
        // The worse of the two sides of each sheet found close to its size.
        let mut off: Vec<f32> = all
            .iter()
            .filter_map(|s| s.off)
            .map(|(a, b)| a.abs().max(b.abs()))
            .collect();
        off.sort_by(f32::total_cmp);
        let at = |share: f32| off.get((off.len() as f32 * share) as usize).copied();
        println!(
            "{name}: error of the found sides in mm: half {:?}, 90 % {:?}, 95 % {:?}, 99 % {:?}",
            at(0.5),
            at(0.9),
            at(0.95),
            at(0.99)
        );
    }
    Ok(())
}

pub fn run(count: u64, seed: u64) -> Result<(), Box<dyn std::error::Error>> {
    println!("| inside | right | left whole | sheet cut off (seeds) | rim left (seeds) |");
    println!("|---|---|---|---|---|");
    for (name, lid) in [("dark", Lid::Dark), ("white", Lid::White)] {
        let outcomes: Vec<(u64, Outcome)> = (seed..seed + count)
            .into_par_iter()
            .map(|seed| Ok((seed, judge(&spec(seed, lid))?)))
            .collect::<Result<_, export::EncodeError>>()?;
        let of = |kind: Outcome| outcomes.iter().filter(move |o| o.1 == kind);
        let wrong = |kind| {
            let seeds: Vec<String> = of(kind).map(|o| o.0.to_string()).collect();
            format!("{} ({})", seeds.len(), seeds.join(" "))
        };
        println!(
            "| {name} | {} | {} | {} | {} |",
            of(Outcome::Right).count(),
            of(Outcome::Whole).count(),
            wrong(Outcome::Cut),
            wrong(Outcome::Left)
        );
    }
    Ok(())
}
