//! What is done to a scanned page. The scan itself is never changed: the steps
//! are applied to it each time, so any of them can be taken back.

use std::sync::Arc;

use image::{GrayImage, RgbImage, imageops};

use crate::geom::{Quad, point};
use crate::look::{self, Analysis, Look, Picture};
use crate::ocr::{self, Closer, OcrError, Tesseract, Word};
use crate::reader::{Reader, Request};
use crate::sizing::{self, Fit, Scale, Size};
use crate::strip::Strip;
use crate::tint::{self, Tint};
use crate::{blank, filler, find, known, plane, rim, skew, threads, turned, warp};

/// How the sheet is taken out of the scan.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Shape {
    #[default]
    AsScanned,
    /// The whole picture, turned back by this many degrees.
    Straightened(f32),
    /// The part inside these corners of the scan, laid flat.
    Corners(Quad),
}

/// Everything done to a page, in the order it is applied.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PageEdit {
    pub shape: Shape,
    /// The common size the sheet inside the corners is made, when it is nearly one.
    pub fit: Option<Fit>,
    /// Quarter turns clockwise, after the shape.
    pub turn: u8,
    pub look: Look,
    /// Columns of the scan that the scanner left black; inside the corners they are painted
    /// as paper.
    pub strip: Strip,
    /// The cast taken off the scan before anything else is done to it.
    pub tint: Tint,
}

impl PageEdit {
    /// How many pixels a scan of `scan` pixels has after the edit.
    pub fn size(&self, scan: (u32, u32)) -> (u32, u32) {
        let (w, h) = match (self.shape, self.fit) {
            (Shape::Corners(_), Some(fit)) => (fit.width, fit.height),
            (Shape::Corners(corners), None) => corners.flat_size(),
            (Shape::Straightened(angle), _) => warp::canvas(scan.0, scan.1, angle).flat_size(),
            (Shape::AsScanned, _) => scan,
        };
        if self.turn % 2 == 1 { (h, w) } else { (w, h) }
    }
}

/// What the automatic steps concluded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Judged {
    /// The sheet's edges were seen and used.
    pub cropped: bool,
    /// The turn of the content could be told.
    pub straight_known: bool,
    /// Which way is up could be told.
    pub upright_known: bool,
    pub blank: bool,
    /// The common size the page was made.
    pub size: Option<Size>,
    /// Corners in the scan of an outline too unsure to crop to.
    pub suggested: Option<Quad>,
    /// An outline was found and not used, since print lies beyond it.
    pub print_beyond: bool,
    /// The color around the sheet, where a scanner of known surroundings showed it.
    pub surround: Option<[u8; 3]>,
}

/// A small flattened copy of a page with what is known of its paper: any look
/// can be rendered from it at once, without the scan.
pub struct Proof {
    small: RgbImage,
    analysis: Analysis,
}

impl Proof {
    pub fn render(&self, look: &Look) -> Picture {
        threads::run(|| look::render(&self.small, &self.analysis, look))
    }
}

/// The flattened page an edit's shape and turn give, and what is known of it.
struct Shaped {
    key: (Shape, Option<Fit>, u8, Strip, Tint),
    picture: Arc<RgbImage>,
    analysis: Analysis,
    /// The last copy made for previewing, and the side it was made for.
    small: Option<(u32, RgbImage)>,
}

pub struct Page {
    original: Arc<RgbImage>,
    pub dpi: u32,
    /// `dpi` is not known to be the sheet's.
    guessed: bool,
    /// A feeder read it, to the end of the sheet.
    fed: bool,
    /// The scale of a scanner that measures wrong and may leave a dead strip.
    scale: Option<Scale>,
    /// The scale of a feeder that only makes sheets short.
    short: Option<Scale>,
    /// The cast this scanner's tinted sides had before.
    learned: Tint,
    edit: PageEdit,
    history: Vec<PageEdit>,
    shaped: Option<Shaped>,
}

fn turned(image: &RgbImage, quarters: u8) -> Option<RgbImage> {
    match quarters % 4 {
        1 => Some(imageops::rotate90(image)),
        2 => Some(imageops::rotate180(image)),
        3 => Some(imageops::rotate270(image)),
        _ => None,
    }
}

/// The scan with the sheet taken out. Corners that do not outline a page leave it whole.
fn flat_sheet(original: &Arc<RgbImage>, edit: &PageEdit) -> Arc<RgbImage> {
    let cleared;
    let original = if edit.tint.is_none() {
        original
    } else {
        cleared = Arc::new(edit.tint.apply(original));
        &cleared
    };
    let flat = match edit.shape {
        Shape::AsScanned => None,
        Shape::Straightened(angle) => Some(warp::straighten(original, angle)),
        Shape::Corners(corners) if edit.strip.is_none() => turned::flatten(original, &corners),
        Shape::Corners(corners) => turned::flatten(&edit.strip.filled(original), &corners),
    };
    flat.map(Arc::new).unwrap_or_else(|| original.clone())
}

/// The sheet made its size, when it has one.
fn sized(flat: Arc<RgbImage>, edit: &PageEdit, dpi: u32) -> Arc<RgbImage> {
    match (edit.fit, edit.shape) {
        (Some(fit), Shape::Corners(_)) if flat.dimensions() != (fit.width, fit.height) => {
            Arc::new(sizing::resize(&flat, fit, dpi))
        }
        _ => flat,
    }
}

fn quartered(flat: Arc<RgbImage>, quarters: u8) -> Arc<RgbImage> {
    turned(&flat, quarters).map(Arc::new).unwrap_or(flat)
}

/// With this much of the ink outside the words read, the page is read again
/// (`ocr::unread`). Pages read in full leave next to none.
const MUCH_UNREAD: f32 = 0.1;

/// How far inside the sheet's edges the page begins, in pixels.
const INSET: f32 = 1.5;

/// The sheet taken out of the scan, made its size and turned.
fn shape(original: &Arc<RgbImage>, edit: &PageEdit, dpi: u32) -> Arc<RgbImage> {
    quartered(sized(flat_sheet(original, edit), edit, dpi), edit.turn)
}

/// The outline with each corner moved `by` pixels toward the middle along both axes.
fn inset(quad: Quad, by: f32) -> Quad {
    let signs = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)];
    Quad(std::array::from_fn(|i| {
        point(quad.0[i].x + signs[i].0 * by, quad.0[i].y + signs[i].1 * by)
    }))
}

/// Whether a side of the outline is where a dead strip ends.
fn at_strip(quad: Quad, strip: Strip, width: u32) -> bool {
    let near = 8.0;
    let [tl, tr, br, bl] = quad.0;
    (strip.left > 0 && tl.x.min(bl.x) <= strip.left as f32 + near)
        || (strip.right > 0 && tr.x.max(br.x) >= (width - strip.right) as f32 - near)
}

/// The outline moved right and down.
fn moved(quad: Quad, x: f32, y: f32) -> Quad {
    Quad(quad.0.map(|p| point(p.x + x, p.y + y)))
}

impl Page {
    pub fn new(original: RgbImage, dpi: u32) -> Page {
        Page {
            original: Arc::new(original),
            dpi,
            guessed: false,
            fed: false,
            scale: None,
            short: None,
            learned: Tint::default(),
            edit: PageEdit::default(),
            history: Vec::new(),
            shaped: None,
        }
    }

    /// The resolution is a guess, so the sheet's real size is not known.
    pub fn dpi_guessed(&mut self) {
        self.guessed = true;
    }

    /// The scan is from a feeder, and ends where the sheet does.
    pub fn fed(&mut self) {
        self.fed = true;
    }

    /// The scan is from a scanner of this scale, which may also leave a dead strip.
    pub fn scanner(&mut self, scale: Scale) {
        self.scale = Some(scale);
    }

    /// The scan is from a feeder of this scale, which is otherwise like any other.
    pub fn fed_short(&mut self, scale: Scale) {
        self.fed = true;
        self.short = Some(scale);
    }

    /// The cast to take off a side whose surroundings show one.
    pub fn learned(&mut self, tint: Tint) {
        self.learned = tint;
    }

    pub fn original(&self) -> &RgbImage {
        &self.original
    }

    pub fn edit(&self) -> PageEdit {
        self.edit
    }

    pub fn change(&mut self, edit: PageEdit) {
        if edit != self.edit {
            self.history.push(self.edit);
            self.edit = edit;
        }
    }

    /// Takes back the last change. False when there is none.
    pub fn undo(&mut self) -> bool {
        let before = self.history.pop();
        self.edit = before.unwrap_or(self.edit);
        before.is_some()
    }

    fn shaped(&mut self) -> &mut Shaped {
        let key = (
            self.edit.shape,
            self.edit.fit,
            self.edit.turn % 4,
            self.edit.strip,
            self.edit.tint,
        );
        if self.shaped.as_ref().is_none_or(|s| s.key != key) {
            let picture = shape(&self.original, &self.edit, self.dpi);
            let analysis = look::analyze(&picture);
            self.shaped = Some(Shaped {
                key,
                picture,
                analysis,
                small: None,
            });
        }
        self.shaped.as_mut().expect("just made")
    }

    /// Runs the automatic steps as one change.
    pub fn automatic(&mut self, tesseract: Option<&Tesseract>) -> Judged {
        threads::run(|| self.judge(tesseract))
    }

    fn judge(&mut self, tesseract: Option<&Tesseract>) -> Judged {
        let mut edit = PageEdit {
            look: self.edit.look,
            ..PageEdit::default()
        };
        // Everything is looked for in what was scanned, without what the driver added.
        let kept = filler::kept(filler::Pixels {
            data: self.original.as_raw(),
            width: self.original.width() as usize,
            height: self.original.height() as usize,
            channels: 3,
            blurred: true,
        });
        let [mut left, top, mut width, height] =
            [kept.left, kept.top, kept.width, kept.height].map(|v| v as u32);
        // A dead strip is left out before anything is looked for.
        if self.scale.is_some() {
            edit.strip = Strip::find(&self.original);
            let end = self.original.width() - edit.strip.right;
            let start = left.max(edit.strip.left);
            width = (left + width).min(end).saturating_sub(start);
            left = start;
        }
        let whole = (width, height) == self.original.dimensions();
        let scan = if whole {
            self.original.clone()
        } else {
            let part = imageops::crop_imm(&*self.original, left, top, width, height);
            Arc::new(part.to_image())
        };
        let placed = |quad: Quad| moved(quad, left as f32, top as f32);
        // A scanner whose surroundings are known shows its sheet by them.
        let by_surround = self
            .scale
            .and_then(|_| known::find(&self.original, edit.strip));
        let surround = by_surround.map(|sheet| sheet.surround);
        if surround.is_some_and(tint::tinted) {
            edit.tint = self.learned;
        }
        let found = match by_surround {
            Some(sheet) => Some(find::Found {
                corners: sheet.corners,
                confidence: 1.0,
                print_beyond: false,
            }),
            None => find::find_page(&scan).map(|f| find::Found {
                corners: placed(f.corners),
                ..f
            }),
        };
        let print_beyond = found.is_some_and(|f| f.print_beyond);
        // An outline that would lose print is not offered either.
        let suggested = found
            .filter(|f| f.confidence < find::SURE && !f.print_beyond)
            .map(|f| f.corners);
        let sheet = found.filter(|f| f.confidence >= find::SURE);
        let by_length = (self.fed && sheet.is_none() && self.scale.is_none())
            .then(|| sizing::fit_length(&scan, self.dpi, self.short))
            .flatten();
        let mut straight_known = true;
        if let Some(found) = sheet {
            // A hair inside the edges, so no lid and no shadow comes along.
            edit.shape = Shape::Corners(inset(found.corners, INSET));
        } else {
            // The sheet's own outline in the dark would be taken for print.
            let skew = (!find::in_the_dark(&scan))
                .then(|| skew::content_angle(&scan))
                .flatten()
                .filter(|s| s.confidence >= skew::SURE);
            straight_known = skew.is_some();
            // Less than this is not seen, and turning would only soften the print.
            let angle = skew.map(|s| s.angle).filter(|a| a.abs() >= 0.15);
            edit.shape = match (by_length, angle) {
                (Some((fit, across)), _) => {
                    let sheet = warp::canvas(fit.width.min(width), height, angle.unwrap_or(0.0));
                    Shape::Corners(placed(moved(sheet, across as f32, 0.0)))
                }
                _ if !whole => {
                    Shape::Corners(placed(warp::canvas(width, height, angle.unwrap_or(0.0))))
                }
                (_, Some(angle)) => Shape::Straightened(angle),
                _ => Shape::AsScanned,
            };
        }
        if self.fed
            && self.scale.is_none()
            && let Shape::Corners(quad) = edit.shape
        {
            edit.shape = Shape::Corners(rim::without(&self.original, quad, self.dpi));
        }
        drop(scan);
        let flat = flat_sheet(&self.original, &edit);
        edit.fit = sheet
            .filter(|_| !self.guessed)
            .and_then(|_| {
                let mm = |v: u32| v as f32 * 25.4 / self.dpi.max(1) as f32;
                // The page itself: the corners of a sheet that turned on its way lie farther apart
                // than it is long.
                let (w, h) = flat.dimensions();
                let around = (2.0 * INSET) as u32;
                let measured = (mm(w + around), mm(h + around));
                match self.scale {
                    // A sheet that reaches under the strip has a side not seen.
                    Some(_)
                        if sheet.is_some_and(|f| {
                            at_strip(f.corners, edit.strip, self.original.width())
                        }) =>
                    {
                        None
                    }
                    Some(scale) => sizing::fit_scaled(measured, self.dpi, scale),
                    None => self
                        .short
                        .and_then(|scale| sizing::fit_scaled(measured, self.dpi, scale))
                        .or_else(|| sizing::fit(measured, self.dpi)),
                }
            })
            .filter(|&fit| fit.resample || !sizing::cuts_ink(&flat, fit, self.dpi))
            .or(by_length.map(|(fit, _)| fit));
        let flat = sized(flat, &edit, self.dpi);
        // A missing or failing tesseract leaves the page the way it lies.
        let turn = tesseract.and_then(|t| t.upright(&flat).ok().flatten());
        edit.turn = turn.unwrap_or(0);
        self.change(edit);
        let shaped = self.shaped();
        Judged {
            cropped: sheet.is_some() || by_length.is_some(),
            straight_known,
            upright_known: turn.is_some(),
            blank: blank::is_blank(&shaped.picture, &shaped.analysis, blank::USUAL),
            size: edit.fit.map(|fit| fit.size),
            suggested,
            print_beyond,
            surround,
        }
    }

    /// Which way up the page is, read in all four directions. For a page whose
    /// automatic steps could not tell; the turn is from the shape, unturned.
    pub fn upright_closer(&mut self, tesseract: &Tesseract) -> Result<Closer, OcrError> {
        let unturned = PageEdit {
            turn: 0,
            ..self.edit
        };
        tesseract.upright_by_words(&shape(&self.original, &unturned, self.dpi))
    }

    /// The page as it is shown and saved.
    pub fn picture(&mut self) -> Picture {
        threads::run(|| {
            let look = self.edit.look;
            let shaped = self.shaped();
            look::render(&shaped.picture, &shaped.analysis, &look)
        })
    }

    /// The words on the page, in pixels of `picture`. They are read from the page in
    /// plain gray. Where that leaves print unread, a reader that asks for it also reads
    /// the black and white rendering, and the better reading is kept.
    pub fn words(&mut self, reader: &dyn Reader) -> Result<Vec<Word>, OcrError> {
        let dpi = self.dpi;
        let languages = reader.languages();
        let read = |picture: &GrayImage| {
            reader.read(&Request {
                picture,
                dpi,
                languages: &languages,
                cancel: None,
            })
        };
        let gray = threads::run(|| plane::luma(&self.shaped().picture));
        let words = read(&gray)?.words;
        if !reader.second_look() {
            return Ok(words);
        }
        let flat = threads::run(|| {
            let shaped = self.shaped();
            look::readable(&shaped.picture, &shaped.analysis)
        });
        if ocr::unread(&flat, &words) < MUCH_UNREAD {
            return Ok(words);
        }
        // The first reading stands when the second cannot be had.
        Ok(match read(&flat) {
            Ok(again) if ocr::worth(&again.words) > ocr::worth(&words) => again.words,
            _ => words,
        })
    }

    /// A copy no longer than `side`, quick enough to follow a slider.
    pub fn preview(&mut self, side: u32) -> Picture {
        threads::run(|| self.small_picture(side))
    }

    /// The page under its shape and turn, no longer than `side`, to try looks on.
    pub fn proof(&mut self, side: u32) -> Proof {
        threads::run(|| {
            self.small_picture(side);
            let shaped = self.shaped();
            let (_, small) = shaped.small.as_ref().expect("just made");
            Proof {
                small: small.clone(),
                analysis: shaped.analysis.clone(),
            }
        })
    }

    fn small_picture(&mut self, side: u32) -> Picture {
        let look = self.edit.look;
        let shaped = self.shaped();
        if shaped
            .small
            .as_ref()
            .is_none_or(|(made_for, _)| *made_for != side)
        {
            let (w, h, _) = plane::fit(shaped.picture.width(), shaped.picture.height(), side);
            shaped.small = Some((side, plane::shrink_rgb(&shaped.picture, w, h)));
        }
        let (_, small) = shaped.small.as_ref().expect("just made");
        look::render(small, &shaped.analysis, &look)
    }
}
