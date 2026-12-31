//! Cleans up scanned pages and writes them as searchable PDF. No scanner and no
//! window: everything here works on pictures already in memory.

/// The app's name. A working title, kept here alone.
pub const APP_NAME: &str = "Paperchute";

mod beyond;
pub mod blank;
pub mod child;
mod curve;
pub mod edit;
pub mod export;
pub mod filler;
pub mod find;
pub mod geom;
mod glyphless;
mod inside;
pub mod known;
pub mod look;
pub mod ocr;
pub mod pdf;
pub mod plane;
pub mod reader;
mod rim;
#[cfg(feature = "testpages")]
pub mod score;
pub mod sides;
pub mod sizing;
pub mod skew;
pub mod strip;
pub mod surround;
#[cfg(feature = "testpages")]
pub mod testpage;
pub mod threads;
pub mod tint;
pub mod turned;
pub mod warp;
