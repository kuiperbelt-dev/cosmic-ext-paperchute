//! The two sides of a sheet read on both at once: a side with a dead strip, or without edges
//! that were found, takes them from the other.

use scan_core::geom::Quad;
use scan_core::sides::borrow;
use scan_core::tint::{Tint, tinted};

use super::{Document, Page};
use crate::doc::PageId;

/// How much the two sides' lengths may differ, as a share.
const ALIKE: f32 = 0.02;

/// A side whose edges are not all seen.
fn weak(page: &Page) -> bool {
    page.found.is_none() || !page.strip.is_none()
}

/// An outline's width and height in the scan.
fn lengths(q: Quad) -> (f32, f32) {
    let [tl, tr, br, bl] = q.0;
    (
        (tr.x - tl.x + br.x - bl.x) / 2.0,
        (bl.y - tl.y + br.y - tr.y) / 2.0,
    )
}

/// What `to` takes from `from`, the other side of its sheet.
fn taken(from: &Page, to: &Page) -> Option<Page> {
    let good = from.found?;
    if weak(from) || from.size.0 != to.size.0 {
        return None;
    }
    let mut page = to.clone();
    if weak(to) {
        let (width, height) = lengths(good);
        // What was seen of this side cannot be larger than the sheet.
        if to
            .found
            .map(lengths)
            .is_some_and(|(w, h)| w > width * (1.0 + ALIKE) || h > height * (1.0 + ALIKE))
        {
            return None;
        }
        let found = borrow(good, to.size.0, to.found, to.strip);
        page.found = Some(found);
        page.angle = found.angle();
        page.suggested = None;
        page.uncut = false;
        page.fit = from.fit;
    } else {
        let (a, b) = (lengths(good), lengths(to.found?));
        let alike = |a: f32, b: f32| (a - b).abs() <= a * ALIKE;
        if to.fit.is_some() || from.fit.is_none() || !alike(a.0, b.0) || !alike(a.1, b.1) {
            return None;
        }
        page.fit = from.fit;
    }
    Some(page)
}

impl Document {
    fn other_side(&self, page: &Page) -> Option<&Page> {
        let (sheet, back) = page.sheet?;
        self.pages
            .iter()
            .find(|p| p.sheet == Some((sheet, !back)) && p.stack == page.stack)
    }

    /// Takes the cast off the tinted sides of each scan, told by the color around its
    /// neutral sides.
    fn clear_casts(&mut self) {
        let read = |p: &&Page| p.brother && p.ready && p.surround.is_some();
        let mut stacks: Vec<_> = self.pages.iter().filter(read).map(|p| p.stack).collect();
        stacks.sort();
        stacks.dedup();
        for stack in stacks {
            let of_stack = || self.pages.iter().filter(read).filter(|p| p.stack == stack);
            let median = |cast: bool| {
                let colors: Vec<[u8; 3]> = of_stack()
                    .filter_map(|p| p.surround)
                    .filter(|&c| tinted(c) == cast)
                    .collect();
                (!colors.is_empty()).then(|| {
                    std::array::from_fn(|c| {
                        let mut values: Vec<u8> = colors.iter().map(|color| color[c]).collect();
                        values.sort_unstable();
                        values[values.len() / 2]
                    })
                })
            };
            let Some(tint) = median(true)
                .zip(median(false))
                .and_then(|(front, back)| Tint::between(front, back))
            else {
                continue;
            };
            let ids: Vec<PageId> = of_stack()
                .filter(|p| p.surround.is_some_and(tinted) && p.tint != tint)
                .map(|p| p.id)
                .collect();
            for id in ids {
                self.arrived(id, |p| p.tint = tint);
            }
        }
    }

    /// Gives a side that needs it the size and place the other side of its sheet shows. Only
    /// for a scanner whose two sides are known to lie mirrored.
    pub fn follow_sheets(&mut self) {
        self.clear_casts();
        let ripe: Vec<PageId> = self
            .pages
            .iter()
            .filter(|p| p.brother && p.ready && !p.paired && p.hand.is_none())
            .filter(|p| {
                self.other_side(p)
                    .is_some_and(|o| o.ready && !o.paired && o.hand.is_none())
            })
            .map(|p| p.id)
            .collect();
        let changes: Vec<Page> = ripe
            .iter()
            .filter_map(|&id| {
                let page = self.page(id)?;
                taken(self.other_side(page)?, page)
            })
            .collect();
        for id in ripe {
            let change = changes.iter().find(|c| c.id == id).cloned();
            self.arrived(id, |p| {
                p.paired = true;
                if let Some(c) = &change {
                    (p.found, p.fit, p.angle) = (c.found, c.fit, c.angle);
                    (p.suggested, p.uncut) = (c.suggested, c.uncut);
                }
            });
        }
    }

    /// A dead strip that has not been told of for this scan, with the inches of the sheet it
    /// covers where those are known.
    pub fn strip_to_tell(&mut self) -> Option<Option<f32>> {
        let page = self.pages.iter().find(|p| {
            p.ready
                && !p.strip.is_none()
                && self.told_strip != Some(p.stack.unwrap_or(p.id))
                && self.other_side(p).is_none_or(|o| o.ready)
        })?;
        let inches = page.found.and_then(|q| {
            let [tl, tr, br, bl] = q.0;
            let left = page.strip.left as f32 - (tl.x + bl.x) / 2.0;
            let edge = page.size.0.saturating_sub(page.strip.right) as f32;
            let right = (tr.x + br.x) / 2.0 - edge;
            let covered = match (page.strip.left > 0, page.strip.right > 0) {
                (true, false) => left,
                (false, true) => right,
                _ => left.max(0.0) + right.max(0.0),
            };
            (covered > 15.0).then_some(covered / page.dpi.max(1) as f32)
        });
        self.told_strip = Some(page.stack.unwrap_or(page.id));
        Some(inches)
    }
}
