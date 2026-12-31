//! Runs the automatic steps on picture files and writes a PDF.

use std::path::{Path, PathBuf};

use scan_core::edit::{Page, Shape};
use scan_core::export::QUALITY;
use scan_core::look::{Mode, Picture};
use scan_core::ocr::Tesseract;
use scan_core::pdf::{self, Meta, PdfPage};

pub struct Options {
    pub out: Option<PathBuf>,
    pub mode: String,
    pub title: String,
    pub ocr: bool,
    /// The pages are from a feeder.
    pub fed: bool,
    pub dpi: u32,
}

pub fn run(files: &[String], options: &Options) -> Result<(), Box<dyn std::error::Error>> {
    let mode = match options.mode.as_str() {
        "color" => Mode::Color,
        "magic" => Mode::Magic,
        "gray" => Mode::Gray,
        "bw" => Mode::BlackWhite,
        other => return Err(format!("unknown mode {other}").into()),
    };
    let tesseract = Tesseract::default();
    let mut pages: Vec<(Picture, Vec<scan_core::ocr::Word>)> = Vec::new();
    for (number, file) in files.iter().enumerate() {
        let mut page = Page::new(image::open(file)?.to_rgb8(), options.dpi);
        if options.fed {
            page.fed();
        }
        let judged = page.automatic(Some(&tesseract));
        let mut edit = page.edit();
        edit.look.mode = mode;
        page.change(edit);
        println!(
            "page {}: {:?} turn {} {judged:?}",
            number + 1,
            edit.shape,
            edit.turn
        );
        let picture = page.picture();
        let words = if options.ocr {
            page.words(&tesseract)?
        } else {
            Vec::new()
        };
        pages.push((picture, words));
    }
    if let Some(out) = &options.out {
        let pages: Vec<PdfPage> = pages
            .iter()
            .map(|(picture, words)| PdfPage {
                picture,
                dpi: options.dpi,
                words,
            })
            .collect();
        let meta = Meta {
            title: options.title.clone(),
            created: None,
        };
        std::fs::write(out, pdf::write(&pages, &meta, QUALITY)?)?;
    }
    Ok(())
}

/// One line per picture in a folder, as text: what the automatic crop takes of it. The
/// corners are in pixels of the picture, top left first and clockwise.
pub fn crops(folder: &Path, dpi: u32) -> Result<(), Box<dyn std::error::Error>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    files.sort();
    for file in files.iter().filter(|f| f.is_file()) {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let Ok(image) = image::open(file) else {
            println!("{name}\tnot a picture");
            continue;
        };
        let (w, h) = (image.width(), image.height());
        let mut page = Page::new(image.to_rgb8(), dpi);
        let judged = page.automatic(None);
        let text =
            |q: scan_core::geom::Quad| q.0.map(|p| format!("{:.0},{:.0}", p.x, p.y)).join(" ");
        let crop = match page.edit().shape {
            Shape::Corners(q) if judged.cropped => format!("cropped\t{}", text(q)),
            Shape::Straightened(a) => format!("whole, straightened {a:.1}\t"),
            _ => "whole\t".into(),
        };
        let doubted = judged.suggested.map(text).unwrap_or_default();
        println!("{name}\t{w}x{h}\t{crop}\tsuggested {doubted}");
    }
    Ok(())
}
