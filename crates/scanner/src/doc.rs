//! The pages in the window and the steps done to them. The scans are never
//! touched: a page is a file and what to do with it, so every step is undone by
//! going back to the list as it was.

use crate::engine::Cleaned;
use crate::prefs::Automatic;
use std::collections::BTreeSet;

use scan_core::edit::{PageEdit, Shape};
use scan_core::geom::{Quad, point};
use scan_core::look::{Look, Mode};
use scan_core::sizing::Fit;
use scan_core::strip::Strip;
use scan_core::tint::Tint;
use serde::{Deserialize, Serialize};

pub type PageId = u64;

/// What a file is written from: each page and what was done to it.
pub type Written = Vec<(PageId, PageEdit)>;

/// Steps that can be taken back.
const STEPS: usize = 200;
/// Less than this turn is not seen, and turning would only soften the print.
pub const CROOKED: f32 = 0.15;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: PageId,
    /// The name of the picture file in the store.
    pub file: String,
    pub dpi: u32,
    /// `dpi` is a guess.
    #[serde(default)]
    pub guessed: bool,
    /// Size of the picture in pixels.
    pub size: (u32, u32),
    /// The sheet's outline as found.
    pub found: Option<Quad>,
    /// Corners set by hand; they win over `found`.
    pub hand: Option<Quad>,
    /// An outline too unsure to use without asking.
    pub suggested: Option<Quad>,
    /// The common size the found sheet is made.
    pub fit: Option<Fit>,
    /// How far the print is turned when no outline is used, in degrees.
    pub angle: f32,
    pub crop: bool,
    pub straighten: bool,
    /// Quarter turns clockwise.
    pub turn: u8,
    /// The quarter turns that set the print upright, as found.
    #[serde(default)]
    pub upright: u8,
    /// Those turns are part of `turn`.
    #[serde(default = "yes")]
    pub keep_upright: bool,
    /// Which way up was told from the page itself.
    #[serde(default)]
    pub upright_known: bool,
    /// A closer look at which way up it is has not answered yet.
    #[serde(default)]
    pub looking: bool,
    /// Not a word was read on it in any direction.
    #[serde(default)]
    pub wordless: bool,
    /// Turned by the person: it is not turned by itself from then on.
    #[serde(default)]
    pub hand_turned: bool,
    /// Scanned from the feeder in one go with others: the first of them.
    #[serde(default)]
    pub stack: Option<PageId>,
    /// Its stack has been asked which way up its pages without words go.
    #[serde(default)]
    pub followed: bool,
    pub mode: Mode,
    /// -1 to 1: how heavy print is in black and white.
    pub strength: f32,
    /// Nothing is on it.
    pub blank: bool,
    /// Something besides the paper is left in the picture.
    #[serde(default)]
    pub uncut: bool,
    /// Left out of the document.
    pub aside: bool,
    /// Read on both sides of a sheet: the sheet, and whether this is its back.
    #[serde(default)]
    pub sheet: Option<(PageId, bool)>,
    /// Scanned from the glass.
    #[serde(default)]
    pub glass: bool,
    /// Scanned by a Brother spoken to directly, which measures wrong and may leave a dead
    /// strip (`docs/BROTHER.md`).
    #[serde(default)]
    pub brother: bool,
    /// Scanned by an ES-50, which makes sheets short.
    #[serde(default)]
    pub short: bool,
    /// Columns of the scan the scanner left black.
    #[serde(default)]
    pub strip: Strip,
    /// The color around the sheet in the scan.
    #[serde(default)]
    pub surround: Option<[u8; 3]>,
    /// The cast taken off the scan.
    #[serde(default)]
    pub tint: Tint,
    /// Has taken what it needs from the other side of its sheet.
    #[serde(default)]
    pub paired: bool,
    /// Cleaning has finished.
    pub ready: bool,
}

fn yes() -> bool {
    true
}

impl Page {
    /// A page that is still to be cleaned.
    /// Takes back the automatic steps that new pages are not to have.
    pub fn start_as(&mut self, auto: Automatic) {
        self.crop = auto.crop;
        self.straighten = auto.straighten;
        self.keep_upright = auto.upright;
        if !auto.upright {
            self.turn = (self.turn + 4 - self.upright % 4) % 4;
        }
        // Leaving a page out is also done by hand, while it is being cleaned.
        self.aside |= self.blank && auto.blank;
    }

    pub fn waiting(id: PageId) -> Page {
        Page {
            id,
            file: String::new(),
            dpi: 300,
            guessed: false,
            size: (0, 0),
            found: None,
            hand: None,
            suggested: None,
            fit: None,
            angle: 0.0,
            crop: true,
            straighten: true,
            turn: 0,
            upright: 0,
            keep_upright: true,
            upright_known: false,
            looking: false,
            wordless: false,
            hand_turned: false,
            stack: None,
            followed: false,
            mode: Mode::Magic,
            strength: 0.0,
            blank: false,
            uncut: false,
            aside: false,
            sheet: None,
            glass: false,
            brother: false,
            short: false,
            strip: Strip::default(),
            surround: None,
            tint: Tint::default(),
            paired: false,
            ready: false,
        }
    }

    /// The outline cropping would use.
    pub fn outline(&self) -> Option<Quad> {
        self.hand.or(self.found)
    }

    /// Whether the outline is that of the sheet: as found, or trimmed a little by hand. Corners
    /// set farther in cut a part out of it.
    fn whole_sheet(&self) -> bool {
        let (Some(hand), Some(found)) = (self.hand, self.found) else {
            return self.hand.is_none();
        };
        let (hand, found) = (hand.flat_size(), found.flat_size());
        let near = |a: u32, b: u32| a.abs_diff(b) as f32 <= b as f32 * TRIMMED;
        near(hand.0, found.0) && near(hand.1, found.1)
    }

    pub fn shape(&self) -> Shape {
        let outline = self.outline();
        match outline {
            Some(q) if self.crop => Shape::Corners(if self.straighten { q } else { bounds(q) }),
            _ => {
                let angle = outline.map_or(self.angle, |q| q.angle());
                if self.straighten && angle.abs() >= CROOKED {
                    Shape::Straightened(angle)
                } else {
                    Shape::AsScanned
                }
            }
        }
    }

    pub fn look(&self) -> Look {
        Look {
            mode: self.mode,
            // Heavier print is a darker page.
            brightness: if self.mode == Mode::BlackWhite {
                -self.strength
            } else {
                0.0
            },
            contrast: 0.0,
        }
    }

    pub fn edit(&self) -> PageEdit {
        PageEdit {
            shape: self.shape(),
            fit: self
                .fit
                .filter(|_| self.whole_sheet() && self.crop && self.straighten),
            turn: self.turn,
            look: self.look(),
            strip: self.strip,
            tint: self.tint,
        }
    }
}

/// The share of a sheet's width or length that corners set by hand may trim off, and it still
/// is a sheet of its size.
const TRIMMED: f32 = 0.03;

/// The upright rectangle around an outline.
fn bounds(q: Quad) -> Quad {
    let xs = q.0.map(|p| p.x);
    let ys = q.0.map(|p| p.y);
    let least = |v: [f32; 4]| v.into_iter().fold(f32::MAX, f32::min);
    let most = |v: [f32; 4]| v.into_iter().fold(f32::MIN, f32::max);
    let (l, r, t, b) = (least(xs), most(xs), least(ys), most(ys));
    Quad([point(l, t), point(r, t), point(r, b), point(l, b)])
}

/// Why no file can be written just now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// Pages may still come from the scanner.
    Scanning,
    Cleaning,
}

/// A page that is in no saved file and is not to be thrown away with it.
fn left_out_by_hand(page: &Page) -> bool {
    page.aside && !page.blank
}

#[derive(Debug, Default)]
pub struct Document {
    /// The scan whose dead strip has been told of, by its stack or page.
    told_strip: Option<PageId>,
    pages: Vec<Page>,
    undo: Vec<Vec<Page>>,
    /// The last step goes on: more of it does not count as another one.
    going: Option<(&'static str, BTreeSet<PageId>)>,
    /// How many pages the last step deleted, when it was a deletion.
    run: Option<usize>,
    /// Starting over, while nothing has come since: the depth of the steps after it, and
    /// whether the pages it took were saved.
    cleared: Option<(usize, bool)>,
    /// Pages scanned again, not yet in place of the old.
    coming: Vec<Page>,
    /// Saved to a file and not changed since.
    pub saved: bool,
}

impl Document {
    pub fn new(pages: Vec<Page>, saved: bool) -> Document {
        Document {
            pages,
            saved,
            ..Document::default()
        }
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    pub fn page(&self, id: PageId) -> Option<&Page> {
        self.pages.iter().find(|p| p.id == id)
    }

    /// The pages on screen: all of them, or those not set aside.
    pub fn shown(&self, with_aside: bool) -> Vec<PageId> {
        let shown = self.pages.iter().filter(|p| with_aside || !p.aside);
        shown.map(|p| p.id).collect()
    }

    /// One of the pages shown has been dragged, leaving them in `order`. When it is one of
    /// the `selected` pages, they all go there together.
    pub fn drop_in(
        &mut self,
        order: &[PageId],
        selected: &BTreeSet<PageId>,
        with_aside: bool,
    ) -> bool {
        let shown = self.shown(with_aside);
        let without = |list: &[PageId], id: PageId| {
            let others = list.iter().copied().filter(|&p| p != id);
            others.collect::<Vec<_>>()
        };
        // Of two neighbors that changed places either may have been dragged.
        let mut dragged = order
            .iter()
            .copied()
            .filter(|&id| shown != order && without(&shown, id) == without(order, id));
        let Some(first) = dragged.next() else {
            return false;
        };
        let dragged = std::iter::once(first)
            .chain(dragged)
            .find(|id| selected.contains(id))
            .unwrap_or(first);
        let moved = if selected.contains(&dragged) {
            selected.clone()
        } else {
            [dragged].into()
        };
        let at = order.iter().position(|&p| p == dragged).unwrap_or(0);
        let before = order[at + 1..].iter().find(|p| !moved.contains(p));
        self.move_before(&moved, before.copied())
    }

    /// How many pages are set aside, and whether every one of them is an empty page.
    pub fn aside(&self) -> (usize, bool) {
        let aside = || self.pages.iter().filter(|p| p.aside);
        (aside().count(), aside().all(|p| p.blank))
    }

    /// The number a page is shown with; one left out has none.
    pub fn number(&self, id: PageId) -> Option<usize> {
        let mut kept = self.pages.iter().filter(|p| !p.aside);
        kept.position(|p| p.id == id).map(|at| at + 1)
    }

    /// How many pages have a number.
    pub fn numbered(&self) -> usize {
        self.pages.iter().filter(|p| !p.aside).count()
    }

    /// The pages that go into a saved document.
    pub fn kept(&self) -> Vec<&Page> {
        self.pages.iter().filter(|p| p.ready && !p.aside).collect()
    }

    pub fn hold(&self, scanning: bool) -> Option<Hold> {
        if scanning {
            Some(Hold::Scanning)
        } else if self.pages.iter().any(|p| !p.ready) {
            Some(Hold::Cleaning)
        } else {
            None
        }
    }

    /// What a file written now would hold.
    pub fn to_write(&self) -> Written {
        self.kept().iter().map(|p| (p.id, p.edit())).collect()
    }

    /// A file holding the pages `written` is on disk. The document is saved only if those are
    /// all it has to hold and no page is still to come.
    pub fn written(&mut self, written: &[(PageId, PageEdit)], scanning: bool) {
        let all = self.to_write() == written;
        self.saved = all && self.hold(scanning).is_none();
    }

    /// How many steps can be taken back.
    pub fn depth(&self) -> usize {
        self.undo.len()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Every file a page or a step back still needs.
    pub fn files(&self) -> BTreeSet<&str> {
        let all = self.pages.iter().chain(self.undo.iter().flatten());
        let all = all.chain(&self.coming);
        all.map(|p| p.file.as_str())
            .filter(|f| !f.is_empty())
            .collect()
    }

    /// A page arriving. It is not a step: taking a step back keeps it.
    pub fn add(&mut self, page: Page) {
        for before in &mut self.undo {
            before.push(page.clone());
        }
        self.pages.push(page);
        self.saved = false;
        self.cleared = None;
    }

    /// What cleaning found out, for the page now and in every step back.
    pub fn arrived(&mut self, id: PageId, change: impl Fn(&mut Page)) {
        let lists = self
            .undo
            .iter_mut()
            .chain([&mut self.pages, &mut self.coming]);
        for page in lists.flatten().filter(|p| p.id == id) {
            change(page);
        }
    }

    /// What cleaning found out. A turn made or a page left out while it ran stays.
    pub fn cleaned(&mut self, id: PageId, cleaned: &Cleaned, auto: Automatic) {
        self.arrived(id, |p| {
            p.file = cleaned.file.clone();
            p.dpi = cleaned.dpi;
            p.guessed = cleaned.guessed;
            p.size = cleaned.size;
            p.found = cleaned.found;
            p.suggested = cleaned.suggested;
            p.fit = cleaned.fit;
            p.strip = cleaned.strip;
            p.surround = cleaned.surround;
            p.tint = cleaned.tint;
            p.angle = cleaned.angle;
            p.turn = (p.turn + cleaned.turn) % 4;
            p.upright = cleaned.turn;
            p.blank = cleaned.blank;
            p.uncut = cleaned.uncut;
            p.upright_known = cleaned.upright_known;
            p.start_as(auto);
            if cleaned.from_pdf {
                p.mode = Mode::Color;
            }
            p.looking = !p.upright_known && !p.blank && p.keep_upright && !p.hand_turned;
            p.ready = true;
        });
    }

    /// The pages the document has to hold once more come: those of a saved document are
    /// done with, but for those left out by hand.
    pub fn held(&self) -> usize {
        let stays = |p: &&Page| !self.saved || left_out_by_hand(p);
        self.pages.iter().filter(stays).count()
    }

    /// A page that could not be read leaves without a trace.
    pub fn failed(&mut self, id: PageId) {
        for list in self
            .undo
            .iter_mut()
            .chain([&mut self.pages, &mut self.coming])
        {
            list.retain(|p| p.id != id);
        }
    }

    /// A page scanned to take the place of one. It is cleaned like any other.
    pub fn hold_back(&mut self, page: Page) {
        self.coming.push(page);
    }

    pub fn drop_coming(&mut self) {
        self.coming.clear();
    }

    /// Puts what was held back where the page `old` is, as one step: one page, or both sides
    /// of its sheet, the other side where that one still is. Returns the page now there.
    pub fn put_again(&mut self, old: PageId) -> Option<PageId> {
        let mut new = std::mem::take(&mut self.coming);
        let sheet = self.page(old)?.sheet;
        if new.is_empty() {
            return None;
        }
        // Front first.
        let at = usize::from(sheet.is_some_and(|s| s.1) && new.len() > 1);
        let mut own = new.remove(at);
        let id = own.id;
        let other = new.into_iter().next();
        let other_side = sheet.map(|(front, back)| (front, !back));
        self.step(None, |pages| {
            for page in pages.iter_mut() {
                let take = if page.id == old {
                    &mut own
                } else if let Some(other) = &other
                    && other_side.is_some()
                    && page.sheet == other_side
                {
                    &mut other.clone()
                } else {
                    continue;
                };
                // A page taken out by hand stays out.
                take.aside |= left_out_by_hand(page);
                // The look chosen stays; crop and turn are the new scan's own.
                (take.mode, take.strength) = (page.mode, page.strength);
                take.sheet = page.sheet;
                *page = take.clone();
            }
        });
        Some(id)
    }

    fn step(
        &mut self,
        going: Option<(&'static str, BTreeSet<PageId>)>,
        change: impl FnOnce(&mut Vec<Page>),
    ) -> bool {
        let before = self.pages.clone();
        change(&mut self.pages);
        if before == self.pages {
            return false;
        }
        if going.is_none() || going != self.going {
            self.undo.push(before);
            if self.undo.len() > STEPS {
                self.undo.remove(0);
            }
        }
        self.going = going;
        self.run = None;
        self.saved = false;
        true
    }

    /// Ends a step that goes on, such as a slider being dragged.
    pub fn settle(&mut self) {
        self.going = None;
    }

    pub fn undo(&mut self) -> bool {
        (self.going, self.run) = (None, None);
        let depth = self.depth();
        let Some(before) = self.undo.pop() else {
            return false;
        };
        self.pages = before;
        let cleared = self.cleared.take_if(|c| c.0 == depth);
        self.saved = cleared.is_some_and(|c| c.1);
        true
    }

    fn each(
        &mut self,
        ids: &BTreeSet<PageId>,
        going: Option<&'static str>,
        change: impl Fn(&mut Page),
    ) -> bool {
        let going = going.map(|what| (what, ids.clone()));
        self.step(going, |pages| {
            pages
                .iter_mut()
                .filter(|p| ids.contains(&p.id))
                .for_each(&change)
        })
    }

    pub fn rotate(&mut self, ids: &BTreeSet<PageId>, quarters: u8) -> bool {
        self.each(ids, None, |p| {
            p.turn = (p.turn + quarters) % 4;
            p.hand_turned = true;
        })
    }

    pub fn set_mode(&mut self, ids: &BTreeSet<PageId>, mode: Mode) -> bool {
        self.each(ids, None, |p| p.mode = mode)
    }

    /// The same look for every page named, as one step.
    pub fn set_look(&mut self, ids: &BTreeSet<PageId>, mode: Mode, strength: f32) -> bool {
        self.each(ids, None, |p| (p.mode, p.strength) = (mode, strength))
    }

    /// Goes on as one step until `settle`.
    pub fn set_strength(&mut self, ids: &BTreeSet<PageId>, strength: f32) -> bool {
        self.each(ids, Some("strength"), |p| {
            p.strength = strength.clamp(-1.0, 1.0)
        })
    }

    pub fn set_crop(&mut self, id: PageId, crop: bool) -> bool {
        self.each(&[id].into(), None, |p| p.crop = crop)
    }

    pub fn set_straighten(&mut self, id: PageId, straighten: bool) -> bool {
        self.each(&[id].into(), None, |p| p.straighten = straighten)
    }

    /// Corners by hand, or `None` to go back to what was found. Goes on as one
    /// step until `settle`.
    /// The person has opened the crop: its mark is done with. Not a step to take back.
    pub fn crop_checked(&mut self, id: PageId) {
        if let Some(page) = self.pages.iter_mut().find(|p| p.id == id) {
            page.uncut = false;
        }
    }

    pub fn set_corners(&mut self, id: PageId, corners: Option<Quad>) -> bool {
        self.each(&[id].into(), Some("corners"), |p| {
            p.hand = corners;
            p.crop = true;
            p.straighten = true;
        })
    }

    /// The page as scanned: no cropping, straightening, turning or cleaning.
    pub fn use_original(&mut self, id: PageId) -> bool {
        self.each(&[id].into(), None, |p| {
            (p.crop, p.straighten, p.turn, p.mode) = (false, false, 0, Mode::Color);
            p.keep_upright = false;
            p.hand_turned = true;
        })
    }

    pub fn set_aside(&mut self, ids: &BTreeSet<PageId>, aside: bool) -> bool {
        self.each(ids, None, |p| p.aside = aside)
    }

    pub fn delete(&mut self, ids: &BTreeSet<PageId>) -> bool {
        self.step(None, |pages| pages.retain(|p| !ids.contains(&p.id)))
    }

    /// Deletes, and with `join` makes one step of this and the deletion just before it.
    /// Returns how many pages the step took.
    pub fn delete_in_a_row(&mut self, ids: &BTreeSet<PageId>, join: bool) -> Option<usize> {
        let before = self.run.filter(|_| join);
        let held = self.pages.len();
        if !self.delete(ids) {
            return None;
        }
        if before.is_some() {
            self.undo.pop();
        }
        let taken = before.unwrap_or(0) + held - self.pages.len();
        self.run = Some(taken);
        Some(taken)
    }

    /// Makes room for the next document: takes out what the saved file holds, and the empty
    /// pages. Nothing happens unless the document is saved.
    pub fn start_new(&mut self) -> bool {
        self.saved && self.step(None, |pages| pages.retain(left_out_by_hand))
    }

    /// Takes out every page.
    pub fn start_over(&mut self) -> bool {
        let saved = self.saved;
        let done = self.step(None, Vec::clear);
        if done {
            self.cleared = Some((self.depth(), saved));
        }
        done
    }

    /// Whether the person has done with what the steps back hold: the document is saved, or
    /// holds no page, or was started over and nothing has come since.
    pub fn done_with(&self) -> bool {
        self.saved || self.pages.is_empty() || self.cleared.is_some()
    }

    /// Gives up every step back. The saved pages of a saved document go too.
    pub fn forget_steps(&mut self) {
        if self.saved {
            self.pages.retain(left_out_by_hand);
            self.saved = false;
        }
        self.undo.clear();
        (self.cleared, self.going) = (None, None);
    }

    /// Puts the named pages, in their order, before the page `before`, or last.
    pub fn move_before(&mut self, ids: &BTreeSet<PageId>, before: Option<PageId>) -> bool {
        self.step(None, |pages| {
            // Dropped on one of themselves, they go before the next that stays.
            let from = before.and_then(|b| pages.iter().position(|p| p.id == b));
            let before = from.and_then(|at| pages[at..].iter().find(|p| !ids.contains(&p.id)));
            let before = before.map(|p| p.id);
            let (moved, mut rest): (Vec<Page>, Vec<Page>) =
                pages.drain(..).partition(|p| ids.contains(&p.id));
            let at = before
                .and_then(|b| rest.iter().position(|p| p.id == b))
                .unwrap_or(rest.len());
            rest.splice(at..at, moved);
            *pages = rest;
        })
    }

    /// Where the front and the back of each sheet read on both sides are.
    fn sheets(pages: &[Page]) -> Vec<(usize, usize)> {
        let side = |of: &Page, back| {
            let sheet = Some((of.sheet?.0, back));
            pages
                .iter()
                .position(|p| p.sheet == sheet && p.stack == of.stack)
        };
        let front = |p: &&Page| p.sheet.is_some_and(|(_, back)| !back);
        pages
            .iter()
            .filter(front)
            .filter_map(|p| side(p, false).zip(side(p, true)))
            .collect()
    }

    pub fn has_sheets(&self) -> bool {
        !Self::sheets(&self.pages).is_empty()
    }

    /// The two sides of each sheet change places.
    pub fn swap_sides(&mut self) -> bool {
        self.step(None, |pages| {
            for (front, back) in Self::sheets(pages) {
                pages.swap(front, back);
            }
        })
    }

    pub fn reverse(&mut self) -> bool {
        self.step(None, |pages| pages.reverse())
    }

    /// Moves the named pages one place earlier or later among the shown ones.
    pub fn shift(&mut self, ids: &BTreeSet<PageId>, later: bool, with_aside: bool) -> bool {
        let shown = self.shown(with_aside);
        let others = |id: &&PageId| !ids.contains(id);
        let at: Vec<usize> = (0..shown.len())
            .filter(|&i| ids.contains(&shown[i]))
            .collect();
        let (Some(&first), Some(&last)) = (at.first(), at.last()) else {
            return false;
        };
        let before = if later {
            let Some(next) = shown[last + 1..].iter().position(|id| !ids.contains(id)) else {
                return false;
            };
            shown[last + next + 2..].iter().find(others).copied()
        } else {
            let Some(before) = shown[..first].iter().rfind(|id| !ids.contains(id)) else {
                return false;
            };
            Some(*before)
        };
        self.move_before(ids, before)
    }
}

mod sides;
mod upright;

#[cfg(test)]
mod tests;
