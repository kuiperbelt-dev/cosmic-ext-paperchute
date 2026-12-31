//! Times each step on one page, on one thread and on several.

use std::time::Instant;

use scan_core::blank;
use scan_core::edit::{Page, PageEdit, Shape};
use scan_core::export::{self, QUALITY};
use scan_core::find::find_page;
use scan_core::look::{Look, Mode, Picture, analyze, render};
use scan_core::pdf::{self, Meta, PdfPage};
use scan_core::skew::content_angle;
use scan_core::testpage::{Spec, make};
use scan_core::{plane, threads, turned};

/// Longer side of a page shown on a screen.
const SCREEN: u32 = 1200;
const ROUNDS: usize = 7;

/// The middle time of several runs, in milliseconds.
fn time<T>(mut work: impl FnMut() -> T) -> f64 {
    let mut times: Vec<f64> = (0..ROUNDS)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(work());
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[ROUNDS / 2]
}

/// The most memory the process has held, in megabytes.
fn peak() -> u64 {
    peak_now("VmHWM:")
}

/// A memory figure of the process, in megabytes.
fn peak_now(name: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix(name))
                .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        })
        .map_or(0, |kb| kb / 1024)
}

pub fn run(dpi: u32) -> Result<(), Box<dyn std::error::Error>> {
    let spec = Spec {
        dpi,
        angle: 2.0,
        photo: true,
        table: true,
        color: true,
        show_through: true,
        ..Spec::default()
    };
    let scan = make(&spec).image;
    println!(
        "page: {} x {} px, {} threads on the limited pool",
        scan.width(),
        scan.height(),
        threads::run(rayon::current_num_threads)
    );
    let several = threads::run(rayon::current_num_threads);
    let mut table: Vec<(&str, Vec<f64>)> = Vec::new();
    for count in [1, several] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(count).build()?;
        pool.install(|| -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
            let found = find_page(&scan).ok_or("no page")?;
            let flat = turned::flatten(&scan, &found.corners).ok_or("no page")?;
            let analysis = analyze(&flat);
            let look = |mode| Look {
                mode,
                ..Look::default()
            };
            let (w, h, _) = plane::fit(flat.width(), flat.height(), SCREEN);
            let small = plane::shrink_rgb(&flat, w, h);
            let magic = render(&flat, &analysis, &look(Mode::Magic));
            let bw = render(&flat, &analysis, &look(Mode::BlackWhite));
            let gray = Picture::Gray(plane::luma(&flat));
            let pdf = |p: &Picture| {
                pdf::write(
                    &[PdfPage {
                        picture: p,
                        dpi,
                        words: &[],
                    }],
                    &Meta::default(),
                    QUALITY,
                )
            };
            let mut page = Page::new(scan.clone(), dpi);
            page.change(PageEdit {
                shape: Shape::Corners(found.corners),
                ..PageEdit::default()
            });
            page.preview(SCREEN);
            let rows: Vec<(&str, f64)> = vec![
                ("find the sheet", time(|| find_page(&scan))),
                ("angle from the text", time(|| content_angle(&scan))),
                ("lay flat", time(|| turned::flatten(&scan, &found.corners))),
                ("measure paper and light", time(|| analyze(&flat))),
                (
                    "magic",
                    time(|| render(&flat, &analysis, &look(Mode::Magic))),
                ),
                (
                    "black and white",
                    time(|| render(&flat, &analysis, &look(Mode::BlackWhite))),
                ),
                ("gray", time(|| render(&flat, &analysis, &look(Mode::Gray)))),
                (
                    "color with brightness",
                    time(|| {
                        render(
                            &flat,
                            &analysis,
                            &Look {
                                mode: Mode::Color,
                                brightness: 0.2,
                                contrast: 0.1,
                            },
                        )
                    }),
                ),
                (
                    "empty page test",
                    time(|| blank::ink_share(&flat, &analysis)),
                ),
                (
                    "clean-up in all: find, flat, measure, magic, empty",
                    time(|| {
                        let found = find_page(&scan).expect("page");
                        let flat = turned::flatten(&scan, &found.corners).expect("page");
                        let analysis = analyze(&flat);
                        let out = render(&flat, &analysis, &look(Mode::Magic));
                        (out, blank::ink_share(&flat, &analysis))
                    }),
                ),
                (
                    "preview, magic",
                    time(|| render(&small, &analysis, &look(Mode::Magic))),
                ),
                (
                    "preview, black and white",
                    time(|| render(&small, &analysis, &look(Mode::BlackWhite))),
                ),
                (
                    "preview of a page, slider moved",
                    time(|| {
                        let mut e = page.edit();
                        e.look.brightness += 0.01;
                        page.change(e);
                        page.preview(SCREEN)
                    }),
                ),
                ("JPEG, color", time(|| export::jpeg(&magic, dpi, QUALITY))),
                ("PNG, black and white", time(|| export::png(&bw, dpi))),
                ("PDF, color", time(|| pdf(&magic))),
                ("PDF, gray", time(|| pdf(&gray))),
                ("PDF, black and white", time(|| pdf(&bw))),
            ];
            for (i, (name, ms)) in rows.into_iter().enumerate() {
                match table.get_mut(i) {
                    Some(row) => row.1.push(ms),
                    None => table.push((name, vec![ms])),
                }
            }
            for (name, picture) in [("magic", &magic), ("gray", &gray), ("black and white", &bw)] {
                if count == 1 {
                    println!("PDF size, {name}: {} kB", pdf(picture)?.len() / 1024);
                }
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    }
    println!("| step | 1 thread ms | {several} threads ms |\n|---|---|---|");
    for (name, ms) in table {
        println!("| {name} | {:.1} | {:.1} |", ms[0], ms[1]);
    }
    // One page from the scan to a PDF, with the high-water mark started afresh.
    let held = peak_now("VmRSS:");
    std::fs::write("/proc/self/clear_refs", "5")?;
    let mut page = Page::new(scan.clone(), dpi);
    page.automatic(None);
    let picture = page.picture();
    let out = pdf::write(
        &[PdfPage {
            picture: &picture,
            dpi,
            words: &[],
        }],
        &Meta::default(),
        QUALITY,
    )?;
    std::hint::black_box(out);
    println!(
        "memory for one page from scan to PDF: {} MB above the {held} MB held before",
        peak() - held
    );
    Ok(())
}
