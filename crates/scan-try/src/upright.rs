//! Which way up is told of made-up pages lying in all four directions.

use std::time::Instant;

use image::{RgbImage, imageops};
use scan_core::ocr::{Closer, Tesseract};
use scan_core::testpage::{Design, Spec, designed, make};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

const DPI: u32 = 200;

/// The pages of each kind, upright.
fn pages(kind: &str, seed: u64) -> RgbImage {
    let spec = Spec {
        seed,
        dpi: DPI,
        bed_margin: None,
        ..Spec::default()
    };
    match kind {
        "text" => {
            make(&Spec {
                photo: seed.is_multiple_of(2),
                table: seed.is_multiple_of(3),
                color: seed.is_multiple_of(4),
                ..spec
            })
            .image
        }
        "blank" => {
            make(&Spec {
                text: false,
                ..spec
            })
            .image
        }
        "poster" => designed(Design::Poster, DPI, seed),
        "flyer" => designed(Design::Flyer, DPI, seed),
        _ => designed(Design::Drawing, DPI, seed),
    }
}

/// The page lying `quarter` turns clockwise from upright.
fn lying(page: &RgbImage, quarter: u8) -> RgbImage {
    match quarter {
        1 => imageops::rotate90(page),
        2 => imageops::rotate180(page),
        3 => imageops::rotate270(page),
        _ => page.clone(),
    }
}

#[derive(Default, Clone, Copy)]
struct Tally {
    right: u32,
    wrong: u32,
    alone: u32,
}

impl Tally {
    /// A turn told for a page that needs `needed` quarter turns.
    fn count(&mut self, told: Option<u8>, needed: u8) {
        match told {
            Some(turn) if turn == needed => self.right += 1,
            Some(_) => self.wrong += 1,
            None => self.alone += 1,
        }
    }

    fn words(&self) -> String {
        format!(
            "{:>3} right {:>3} wrong {:>3} left",
            self.right, self.wrong, self.alone
        )
    }
}

pub fn run(seeds: u64, verbose: bool) -> Result {
    let tesseract = Tesseract::default();
    let mut totals = [Tally::default(); 2];
    let mut slowest = 0.0_f32;
    let (mut spent, mut looked) = (0.0, 0);
    for kind in ["text", "poster", "flyer", "drawing", "blank"] {
        let mut tallies = [Tally::default(); 2];
        for seed in 1..=seeds {
            let page = pages(kind, seed);
            for quarter in 0..4 {
                // A page with nothing to tell by stands as well as it lies.
                let needed = (4 - quarter) % 4;
                let image = lying(&page, quarter);
                let first = tesseract.upright(&image)?;
                let both = match first {
                    Some(turn) => Some(turn),
                    None => {
                        let started = Instant::now();
                        let told = match tesseract.upright_by_words(&image)? {
                            Closer::Turn(turn) => Some(turn),
                            Closer::Unsure | Closer::NoWords => None,
                        };
                        let took = started.elapsed().as_secs_f32();
                        (spent, looked) = (spent + took, looked + 1);
                        slowest = slowest.max(took);
                        told
                    }
                };
                tallies[0].count(first, needed);
                tallies[1].count(both, needed);
                if verbose {
                    println!(
                        "{kind:8} seed {seed} lying {quarter}: needs {needed}, first {first:?}, then {both:?}, {:?}",
                        tesseract.words_each_way(&image)?
                    );
                }
            }
        }
        println!(
            "{kind:8} before: {}   after: {}",
            tallies[0].words(),
            tallies[1].words()
        );
        for (total, tally) in totals.iter_mut().zip(tallies) {
            total.right += tally.right;
            total.wrong += tally.wrong;
            total.alone += tally.alone;
        }
    }
    println!(
        "all      before: {}   after: {}",
        totals[0].words(),
        totals[1].words()
    );
    if looked > 0 {
        println!(
            "second look: {looked} pages, {:.2} s each on average, {slowest:.2} s at most",
            spent / looked as f32
        );
    }
    Ok(())
}
