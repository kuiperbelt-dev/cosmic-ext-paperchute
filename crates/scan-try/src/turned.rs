//! Sheets that turn, slide or change speed while they are fed, against their truth: whether the
//! outline is right, and how far lines on the sheet are from straight on the page that comes out.

use rayon::prelude::*;
use scan_core::edit::{Page, Shape};
use scan_core::export;
use scan_core::geom::{Homography, Point, Quad, point};
use scan_core::look::Picture;
use scan_core::testpage::{Feed, LETTER, Lid, Made, Rng, Slip, Spec, make};
use scan_core::turned::Motion;

/// How much of the sheet may be cut off at its edge, and how much of the inside left, in
/// millimeters.
const CUT: f32 = 0.7;
const LEFT: f32 = 0.35;
/// How much farther from straight than with the outline laid flat a page may come out, in
/// pixels at 300 dpi.
const WORSE: f32 = 1.5;
/// A page whose lines stray less than this is good, in pixels at 300 dpi.
const GOOD: f32 = 5.0;
/// Lines across the page and along it that are followed.
const LINES: u32 = 24;

struct Outcome {
    seed: u64,
    found: bool,
    undone: bool,
    cut: bool,
    left: bool,
    /// Farthest that a line across or along the sheet strays, in pixels at 300 dpi: the worst line
    /// of the page and the middle one.
    worst: f32,
    middle: f32,
    /// The worst line with the same outline laid flat.
    flat: f32,
}

fn any<T: Copy>(rng: &mut Rng, from: &[T]) -> T {
    from[rng.below(from.len())]
}

pub fn spec(seed: u64, lid: Lid) -> Spec {
    let mut rng = Rng::new(seed ^ 0x7a17);
    let rng = &mut rng;
    let sizes = [
        (80.0, 200.0),
        (100.0, 150.0),
        (127.0, 175.0),
        (148.0, 210.0),
        (175.0, 127.0),
        (90.0, 420.0),
        LETTER,
    ];
    let sign = |rng: &mut Rng| any(rng, &[-1.0, 1.0]);
    let area = 215.4;
    let mut angle = sign(rng) * any(rng, &[0.0, 1.0, 4.0, 15.0]) * rng.unit();
    let mut paper_mm: (f32, f32) = any(rng, &sizes);
    paper_mm.0 = paper_mm.0.min(214.0);
    // What does not fit goes in straighter.
    let wide = |angle: f32| {
        let (sin, cos) = angle.to_radians().sin_cos();
        paper_mm.0 * cos + paper_mm.1 * sin.abs()
    };
    while wide(angle) > area && angle.abs() > 0.2 {
        angle *= 0.8;
    }
    let from = rng.unit() * 0.6;
    let (turn, aside, faster) = (rng.unit(), rng.unit(), rng.unit());
    let signs = [sign(rng), sign(rng), sign(rng)];
    let slip = Slip {
        turn: signs[0] * turn * 4.0,
        around: rng.unit(),
        aside_mm: signs[1] * aside * 4.0,
        faster: signs[2] * faster * 0.12,
        from,
        to: (from + 0.25 + rng.unit() * 0.75).min(1.0),
    };
    let slip = match rng.below(6) {
        0..=2 => Slip {
            aside_mm: 0.0,
            faster: 0.0,
            ..slip
        },
        3 => Slip {
            turn: 0.0,
            faster: 0.0,
            ..slip
        },
        4 => Slip {
            turn: 0.0,
            aside_mm: 0.0,
            ..slip
        },
        _ => slip,
    };
    // What fills the width has no room to turn.
    let mut slip = slip;
    let room = (area + 6.0 - wide(angle)).max(0.0);
    while paper_mm.1 * (slip.turn.to_radians().sin().abs()) + slip.aside_mm.abs() > room + 2.0 {
        slip.turn *= 0.8;
        slip.aside_mm *= 0.8;
    }
    let kind = rng.below(6);
    let some = rng.unit();
    Spec {
        seed,
        lid,
        dpi: any(rng, &[150, 200, 300]),
        paper_mm,
        angle,
        shading: rng.unit() * 0.08,
        noise: rng.unit() * 4.0,
        strip: kind == 1,
        dark_photo: kind == 2 && lid == Lid::Dark,
        photo: kind == 3,
        table: kind == 4,
        text: kind != 5,
        quarter: rng.below(4) as u8,
        tint: any(rng, &[[244, 243, 240], [255; 3], [236, 222, 160]]),
        feed: Some(Feed {
            area_mm: (area, any(rng, &[279.0, 355.0, 500.0])),
            across: any(rng, &[0.0, 0.5, 1.0, some]),
            lead_mm: any(rng, &[0.0, -2.0, some * 5.0]),
            trail_mm: any(rng, &[0.0, 1.0, 3.0]),
            filler: any(rng, &[Some(255), Some(255), None]),
            slip,
            marks: lid == Lid::Dark && rng.below(2) == 0,
        }),
        ..Spec::default()
    }
}

/// How far lines of the sheet stray on a page whose pixels are taken from `place`: the worst line
/// and the middle one, in pixels of the sheet.
fn strays(
    made: &Made,
    (w, h): (u32, u32),
    place: &dyn Fn(u32, u32) -> Point,
) -> Option<(f32, f32)> {
    let (iw, ih) = (made.image.width() as f32, made.image.height() as f32);
    let on = |x: u32, y: u32| {
        let p = place(x, y);
        (p.x > 0.0 && p.y > 0.0 && p.x < iw && p.y < ih).then(|| made.on_sheet(p))
    };
    let mut all = Vec::new();
    for i in 1..LINES {
        let across: Vec<f32> = (0..60)
            .filter_map(|k| on(w * k / 60, h * i / LINES).map(|p| p.y))
            .collect();
        let along: Vec<f32> = (0..60)
            .filter_map(|k| on(w * i / LINES, h * k / 60).map(|p| p.x))
            .collect();
        for line in [across, along] {
            if line.len() > 30 {
                let most = line.iter().fold(f32::MIN, |m, v| m.max(*v));
                let least = line.iter().fold(f32::MAX, |m, v| m.min(*v));
                all.push((most - least) / 2.0);
            }
        }
    }
    all.sort_by(f32::total_cmp);
    Some((*all.last()?, all[all.len() / 2]))
}

/// Whether the page loses some of the sheet, and whether it shows some of what lies around it.
fn edges(
    made: &Made,
    paper: (f32, f32),
    mm: f32,
    (w, h): (u32, u32),
    place: &dyn Fn(u32, u32) -> Point,
) -> (bool, bool) {
    let (iw, ih) = (made.image.width() as f32, made.image.height() as f32);
    // Pixels inside the sheet's edge, negative outside.
    let within = |p: Point| p.x.min(p.y).min(paper.0 - p.x).min(paper.1 - p.y);
    let (mut cut, mut left) = (0, 0);
    let rim = |k: u32, side: u32| match side {
        0 => (w * k / 200, 0),
        1 => (w * k / 200, h - 1),
        2 => (0, h * k / 200),
        _ => (w - 1, h * k / 200),
    };
    for (k, side) in (0..200).flat_map(|k| (0..4).map(move |s| (k, s))) {
        let (x, y) = rim(k, side);
        let p = place(x, y);
        if p.x < 4.0 || p.y < 4.0 || p.x > iw - 4.0 || p.y > ih - 4.0 {
            continue;
        }
        let depth = within(made.on_sheet(p));
        cut += (depth > CUT * mm) as u32;
        left += (depth < -LEFT * mm) as u32;
    }
    (cut > 8, left > 8)
}

fn judge(seed: u64, lid: Lid) -> Result<Outcome, export::EncodeError> {
    let spec = spec(seed, lid);
    let made = make(&spec);
    let kept = export::jpeg(&Picture::Color(made.image.clone()), spec.dpi, 92)?;
    let kept = image::load_from_memory(&kept).map_err(|e| export::EncodeError(e.to_string()))?;
    let mut page = Page::new(kept.into_rgb8(), spec.dpi);
    let cropped = page.automatic(None).cropped;
    let mut outcome = Outcome {
        seed,
        found: false,
        undone: false,
        cut: false,
        left: false,
        worst: 0.0,
        middle: 0.0,
        flat: 0.0,
    };
    let (Shape::Corners(crop), true) = (page.edit().shape, cropped) else {
        return Ok(outcome);
    };
    outcome.found = true;
    let size = crop.flat_size();
    let back = Homography::between(&Quad::full(size.0, size.1), &crop).expect("a page");
    let flat = |x: u32, y: u32| back.apply(point(x as f32 + 0.5, y as f32 + 0.5));
    let motion = Motion::of(page.original(), &crop);
    outcome.undone = motion.is_some();
    let undone = motion.as_ref().map(Motion::places);
    let (now_size, place): (_, Box<dyn Fn(u32, u32) -> Point>) = match undone {
        Some((w, h, place)) => ((w, h), Box::new(place)),
        None => (size, Box::new(flat)),
    };
    let mm = spec.dpi as f32 / 25.4;
    let paper = (spec.paper_mm.0 * mm, spec.paper_mm.1 * mm);
    (outcome.cut, outcome.left) = edges(&made, paper, mm, now_size, &*place);
    let scale = 300.0 / spec.dpi as f32;
    if let (Some(now), Some(before)) =
        (strays(&made, now_size, &*place), strays(&made, size, &flat))
    {
        (outcome.worst, outcome.middle) = (now.0 * scale, now.1 * scale);
        outcome.flat = before.0 * scale;
    }
    Ok(outcome)
}

pub fn run(count: u64, seed: u64) -> Result<(), Box<dyn std::error::Error>> {
    println!("\nSheets that turn, slide or change speed. Pixels at 300 dpi, half the width of the");
    println!(
        "band that a straight line of the sheet needs on the page: middle, 90 %, worst sheet.\n"
    );
    println!(
        "| inside | outline | none | undone | cut into | rim left | worst line | middle line | worst line laid flat | made worse | of those good before |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    for (name, lid) in [("dark", Lid::Dark), ("white", Lid::White)] {
        let all: Vec<Outcome> = (seed..seed + count)
            .into_par_iter()
            .map(|seed| judge(seed, lid))
            .collect::<Result<_, _>>()?;
        let found: Vec<&Outcome> = all.iter().filter(|o| o.found).collect();
        let spread = |of: fn(&Outcome) -> f32| {
            let mut v: Vec<f32> = found.iter().map(|o| of(o)).collect();
            v.sort_by(f32::total_cmp);
            let at =
                |share: f32| v.get(((v.len() as f32 * share) as usize).min(v.len().max(1) - 1));
            let at = |share| at(share).copied().unwrap_or_default();
            format!("{:.1} {:.1} {:.1}", at(0.5), at(0.9), at(1.0))
        };
        let seeds = |of: fn(&Outcome) -> bool| {
            let v: Vec<String> = all
                .iter()
                .filter(|o| of(o))
                .map(|o| o.seed.to_string())
                .collect();
            let some = v.iter().take(12).cloned().collect::<Vec<_>>().join(" ");
            format!("{} ({some})", v.len())
        };
        println!(
            "| {name} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            found.len(),
            seeds(|o| !o.found),
            found.iter().filter(|o| o.undone).count(),
            seeds(|o| o.cut),
            seeds(|o| o.left),
            spread(|o| o.worst),
            spread(|o| o.middle),
            spread(|o| o.flat),
            seeds(|o| o.found && o.worst > o.flat + WORSE),
            seeds(|o| o.found && o.worst > o.flat + WORSE && o.flat < GOOD),
        );
        let mut worst = found.clone();
        worst.sort_by(|a, b| b.worst.total_cmp(&a.worst));
        let far = worst.iter().take(10);
        let far: Vec<String> = far.map(|o| format!("{}: {:.0}", o.seed, o.worst)).collect();
        eprintln!("{name}, farthest from straight: {}", far.join(", "));
    }
    Ok(())
}
