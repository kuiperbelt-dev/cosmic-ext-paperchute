//! What is on screen: the page, those picked together, the open crop, and whether the sheet on
//! its way is shown instead. Commands act only on what is shown.

use std::collections::BTreeSet;

use crate::doc::PageId;

/// What Escape takes back, once menus, popups and dialogs are done with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Back {
    Crop,
    Drawer,
    Selection,
}

/// `feeding` in the calls below says that a sheet is going through.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    /// The page on screen.
    pub cursor: Option<PageId>,
    /// Where a run of picked pages starts.
    pub anchor: Option<PageId>,
    /// Two or more pages picked together; else empty.
    pub selected: BTreeSet<PageId>,
    /// The outline of the page on screen is being dragged.
    pub cropping: bool,
    /// A sheet going through is what is shown, not a page picked since the last one came in.
    pub watching: bool,
    /// The looks are for every page.
    pub all: bool,
}

impl Default for Screen {
    fn default() -> Screen {
        Screen {
            cursor: None,
            anchor: None,
            selected: BTreeSet::new(),
            cropping: false,
            watching: true,
            all: false,
        }
    }
}

impl Screen {
    /// The sheet on its way is what is shown.
    pub fn arriving(&self, feeding: bool) -> bool {
        self.watching && feeding
    }

    /// The page shown.
    pub fn page(&self, feeding: bool) -> Option<PageId> {
        self.cursor.filter(|_| !self.arriving(feeding))
    }

    /// The pages a command is for: those picked together, or the one shown.
    pub fn targets(&self, feeding: bool) -> BTreeSet<PageId> {
        if self.selected.len() > 1 {
            self.selected.clone()
        } else {
            self.page(feeding).into_iter().collect()
        }
    }

    /// The pages a look is for, of the pages `every` that there are.
    pub fn look_targets(&self, every: &[PageId], feeding: bool) -> BTreeSet<PageId> {
        if self.all {
            every.iter().copied().collect()
        } else {
            self.targets(feeding)
        }
    }

    /// "All pages" is chosen in the page drawer and ends with it.
    pub fn keep_all(&mut self, page_drawer: bool) {
        self.all &= page_drawer;
    }

    /// Shows the sheet on its way again, and the pages that follow it.
    pub fn watch(&mut self) {
        self.selected.clear();
        self.cropping = false;
        self.watching = true;
    }

    /// A page is whole. The screen moves to it, and shows the sheets that follow, unless the
    /// person is dragging a crop or has picked several pages.
    pub fn page_arrived(&mut self, id: PageId) {
        if self.cropping || !self.selected.is_empty() {
            return;
        }
        self.cursor = Some(id);
        self.anchor = Some(id);
        self.watching = true;
    }

    /// One step back, of those there are. The drawer itself is closed by the window.
    pub fn back(&mut self, drawer_open: bool) -> Option<Back> {
        if std::mem::take(&mut self.cropping) {
            Some(Back::Crop)
        } else if drawer_open {
            Some(Back::Drawer)
        } else if !self.selected.is_empty() {
            self.selected.clear();
            Some(Back::Selection)
        } else {
            None
        }
    }

    pub fn crop(&mut self) {
        self.cropping = !self.cropping;
        self.watching = false;
    }

    pub fn pick(&mut self, id: PageId) {
        if self.cursor != Some(id) {
            self.cropping = false;
        }
        self.selected.clear();
        self.cursor = Some(id);
        self.anchor = Some(id);
        self.watching = false;
    }

    /// Picks a page along with those picked, or takes it out of them.
    pub fn toggle_pick(&mut self, id: PageId) {
        if self.selected.is_empty()
            && let Some(cursor) = self.cursor
            && cursor != id
        {
            self.selected.insert(cursor);
        }
        if self.selected.remove(&id) {
            if Some(id) == self.cursor {
                self.cursor = self.selected.first().copied();
            }
        } else {
            self.selected.insert(id);
            self.cursor = Some(id);
        }
        self.anchor = Some(id);
        if self.selected.len() < 2 {
            self.cursor = self.selected.pop_first().or(Some(id));
        }
        self.cropping = false;
        self.watching = false;
    }

    pub fn extend_to(&mut self, shown: &[PageId], id: PageId) {
        let at = |of: Option<PageId>| shown.iter().position(|&p| Some(p) == of);
        let Some(to) = at(Some(id)) else { return };
        let from = at(self.anchor.or(self.cursor)).unwrap_or(to);
        self.anchor = shown.get(from).copied();
        self.selected = shown[from.min(to)..=from.max(to)].iter().copied().collect();
        if self.selected.len() < 2 {
            self.selected.clear();
        }
        self.cursor = Some(id);
        self.cropping = false;
        self.watching = false;
    }

    pub fn select_all(&mut self, shown: &[PageId]) {
        if shown.len() > 1 {
            self.selected = shown.iter().copied().collect();
            self.cropping = false;
            self.watching = false;
        }
    }

    /// Moves the keyboard by `by` places among the pages `shown`. The sheet on its way stands
    /// after the last of them.
    pub fn walk(&mut self, shown: &[PageId], by: isize, extend: bool, feeding: bool) {
        let Some(last) = shown.len().checked_sub(1) else {
            return;
        };
        let now = if self.arriving(feeding) {
            if by > 0 {
                return;
            }
            Some(shown.len())
        } else {
            shown.iter().position(|&p| Some(p) == self.cursor)
        };
        if feeding && !extend && by > 0 && now == Some(last) {
            self.watch();
            return;
        }
        let next = now.map_or(0, |now| now.saturating_add_signed(by).min(last));
        if extend {
            self.extend_to(shown, shown[next]);
        } else {
            self.pick(shown[next]);
        }
    }

    /// Moves the keyboard among the pages `shown`, leaving those picked as they are.
    pub fn step(&mut self, shown: &[PageId], by: isize) {
        let now = shown.iter().position(|&p| Some(p) == self.cursor);
        let (Some(now), Some(last)) = (now, shown.len().checked_sub(1)) else {
            return;
        };
        self.cursor = Some(shown[now.saturating_add_signed(by).min(last)]);
        self.cropping = false;
        self.watching = false;
    }

    /// Picks the page the keyboard is on, or takes it out, and stays there.
    pub fn toggle_here(&mut self) {
        let Some(id) = self.cursor else { return };
        self.toggle_pick(id);
        if self.selected.len() > 1 {
            self.cursor = Some(id);
        }
    }

    /// Pages shown `before` may have left the screen, which now shows `left`. The keyboard
    /// stays at the place of the first that did, which is returned.
    pub fn gone(&mut self, before: &[PageId], left: &[PageId]) -> Option<usize> {
        let first = before.iter().position(|p| !left.contains(p))?;
        self.selected.clear();
        self.cursor = left.get(first).or(left.last()).copied();
        self.anchor = self.cursor;
        if self.cursor.is_none() {
            self.cropping = false;
        }
        Some(first)
    }

    /// Keeps only pages that are still among those `shown`.
    pub fn tidy(&mut self, shown: &[PageId]) {
        self.selected.retain(|id| shown.contains(id));
        if self.selected.len() < 2 {
            self.selected.clear();
        }
        if self.cursor.is_none_or(|c| !shown.contains(&c)) {
            self.cursor = self.selected.first().or(shown.first()).copied();
            self.cropping = false;
        }
    }
}

#[cfg(test)]
mod tests;
