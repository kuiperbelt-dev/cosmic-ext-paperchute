//! Writes made-up pages to try the window with: `made-pages DIR [COUNT [DPI]]`.
//! The first ten differ from each other; more repeat them with other words.

use std::io::Write;
use std::path::PathBuf;

use scan_core::export;
use scan_core::look::Picture;
use scan_core::testpage::{Lid, Spec, make};

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("a folder"));
    let count: u64 = args.next().map_or(10, |n| n.parse().expect("a count"));
    let dpi: u32 = args
        .next()
        .map_or(150, |n| n.parse().expect("a resolution"));
    std::fs::create_dir_all(&dir).expect("the folder");
    for n in 0..count {
        let mut spec = Spec {
            seed: n + 1,
            dpi,
            lid: Lid::Dark,
            angle: [1.8, -3.0, 0.0, 2.5][n as usize % 4],
            ..Spec::default()
        };
        match n % 10 {
            1 => (spec.table, spec.color) = (true, true),
            2 => (spec.photo, spec.lid) = (true, Lid::White),
            // An empty back.
            3 => (spec.text, spec.show_through) = (false, true),
            // Paper as white as the lid: its edges are only suggested.
            4 => (spec.tint, spec.lid, spec.angle) = ([250, 250, 250], Lid::White, 2.0),
            5 => (spec.tint, spec.shading) = ([236, 222, 160], 0.3),
            6 => spec.holes = true,
            7 => spec.light_text = true,
            8 => spec.lid = Lid::White,
            _ => {}
        }
        let picture = Picture::Color(make(&spec).image);
        let path = dir.join(format!("page-{:03}.jpg", n + 1));
        let bytes = export::jpeg(&picture, dpi, 90).expect("encoded");
        std::fs::write(&path, bytes).expect("written");
        let _ = writeln!(std::io::stdout(), "{}", path.display());
    }
}
