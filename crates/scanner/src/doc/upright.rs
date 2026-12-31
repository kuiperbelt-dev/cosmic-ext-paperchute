//! Turning pages the way up their print stands.

use scan_core::ocr::Closer;

use super::{Document, Page};
use crate::doc::PageId;

/// Turns the page by itself, unless the person has had a say in how it stands.
fn turn(page: &mut Page, quarters: u8) {
    if page.keep_upright && !page.hand_turned && page.upright == 0 {
        page.turn = (page.turn + quarters) % 4;
        page.upright = quarters;
    }
}

/// The sheet lies wider than high in its scan.
fn wide(page: &Page) -> bool {
    match page.outline() {
        Some(q) => {
            let span = |v: [f32; 4]| {
                v.into_iter().fold(f32::MIN, f32::max) - v.into_iter().fold(f32::MAX, f32::min)
            };
            span(q.0.map(|p| p.x)) > span(q.0.map(|p| p.y))
        }
        None => page.size.0 > page.size.1,
    }
}

/// The quarter turns that all pages of one side of a stack that told agree on, when
/// there are two or more of them, and whether those lie wide.
fn agreed(side: &[&Page]) -> Option<(u8, bool)> {
    let mut told = side.iter().filter(|p| p.upright_known && !p.hand_turned);
    let first = told.next()?;
    let like = (first.upright, wide(first));
    let mut others = 0;
    for page in told {
        if (page.upright, wide(page)) != like {
            return None;
        }
        others += 1;
    }
    (others > 0 && like.0 != 0).then_some(like)
}

impl Document {
    /// Turns the page as its print was found to stand, or takes those turns back.
    pub fn set_upright(&mut self, id: PageId, on: bool) -> bool {
        self.each(&[id].into(), None, |p| {
            if p.keep_upright != on {
                let back = 4 - p.upright % 4;
                p.turn = (p.turn + if on { p.upright } else { back }) % 4;
                p.keep_upright = on;
                p.hand_turned = true;
            }
        })
    }

    /// The closer look at a page has answered. A turn it makes is a step of its own, so
    /// that Undo takes it back. A saved document is left as it was written.
    pub fn looked(&mut self, id: PageId, closer: Closer) -> bool {
        self.arrived(id, |p| {
            p.looking = false;
            p.upright_known |= matches!(closer, Closer::Turn(_));
            p.wordless = closer == Closer::NoWords;
        });
        let Closer::Turn(quarters) = closer else {
            return false;
        };
        if self.saved {
            return false;
        }
        self.step(None, |pages| {
            let page = pages.iter_mut().find(|p| p.id == id);
            page.into_iter().for_each(|p| turn(p, quarters));
        })
    }

    /// Turns the pages without a word on them as the rest of their stack stands, once
    /// all of it has told; `growing` is the stack still being scanned. One step, which
    /// Undo takes back. True when a page was turned.
    pub fn follow(&mut self, growing: Option<PageId>) -> bool {
        let mut turns = Vec::new();
        let mut asked = Vec::new();
        for first in self.pages.iter().filter(|p| !p.followed) {
            let Some(stack) = first.stack.filter(|&s| Some(s) != growing) else {
                continue;
            };
            let pages: Vec<&Page> = self
                .pages
                .iter()
                .filter(|p| p.stack == Some(stack))
                .collect();
            if asked.contains(&first.id) || pages.iter().any(|p| !p.ready || p.looking) {
                continue;
            }
            asked.extend(pages.iter().map(|p| p.id));
            for back in [false, true] {
                let of_side = |p: &&&Page| p.sheet.is_some_and(|s| s.1) == back;
                let side: Vec<&Page> = pages.iter().filter(of_side).copied().collect();
                let Some((quarters, lies_wide)) = agreed(&side) else {
                    continue;
                };
                let follows = side
                    .iter()
                    .filter(|p| p.wordless && !p.upright_known && !p.blank && wide(p) == lies_wide);
                turns.extend(follows.map(|p| (p.id, quarters)));
            }
        }
        for id in asked {
            self.arrived(id, |p| p.followed = true);
        }
        if turns.is_empty() || self.saved {
            return false;
        }
        self.step(None, |pages| {
            for page in pages.iter_mut() {
                if let Some(&(_, quarters)) = turns.iter().find(|t| t.0 == page.id) {
                    turn(page, quarters);
                }
            }
        })
    }
}
