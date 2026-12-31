//! How large a page is on paper, in words.

use scan_core::sizing::Size;

use crate::doc::Page;
use crate::fl;

/// How far a side may be off, in millimeters, for the page to go by the name of a size.
const OFF: f32 = 1.5;

/// The size the page has in the document: by its name where it has one, else measured.
/// Nothing while it is not known.
pub fn words(page: &Page, inches: bool) -> Option<String> {
    if !page.ready || page.guessed || page.dpi == 0 {
        return None;
    }
    let (w, h) = page.edit().size(page.size);
    let mm = |pixels: u32| pixels as f32 / page.dpi as f32 * 25.4;
    let (w, h) = (mm(w), mm(h));
    Some(match named(w, h) {
        Some(name) => name,
        None if inches => fl!("page-inches", width = tenths(w), height = tenths(h)),
        None => fl!(
            "page-millimeters",
            width = (w.round() as i32),
            height = (h.round() as i32)
        ),
    })
}

fn named(w: f32, h: f32) -> Option<String> {
    let (short, long) = (w.min(h), w.max(h));
    let size = Size::ALL.into_iter().find(|size| {
        let (a, b) = size.millimeters();
        (a - short).abs() <= OFF && (b - long).abs() <= OFF
    })?;
    match size {
        Size::Letter => Some(fl!("paper-letter")),
        Size::Legal => Some(fl!("paper-legal")),
        Size::HalfLetter => Some(fl!("paper-half-letter")),
        Size::Executive => Some(fl!("paper-executive")),
        Size::A4 => Some("A4".into()),
        Size::A5 => Some("A5".into()),
        Size::A6 => Some("A6".into()),
        Size::B5 => Some("B5".into()),
        // Photos and cards go by their measures.
        _ => None,
    }
}

/// Millimeters as inches: "8.5", "11".
fn tenths(mm: f32) -> String {
    let inches = format!("{:.1}", mm / 25.4);
    inches.strip_suffix(".0").unwrap_or(&inches).to_owned()
}
