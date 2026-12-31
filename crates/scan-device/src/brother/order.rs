//! The order pages are handed out in. Both sides of a sheet arrive mixed, and are handed out
//! front first, each as it comes once it is its turn; what comes early waits here.

use std::collections::BTreeMap;

/// The most that waits: several pages of the finest scan.
const MOST_WAITING: usize = 96 * 1024 * 1024;
const MOST_PAGES: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// More waits than is held.
    TooMuch,
    /// Data for a page that is already through.
    Again,
}

/// What to do next with the page whose turn it is.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Begin { front: bool },
    Bytes(Vec<u8>),
    Finish,
}

#[derive(Default)]
struct Waiting {
    bytes: Vec<u8>,
    begun: bool,
    done: bool,
}

pub struct Order {
    both_sides: bool,
    /// By place: twice the sheet, and one for a back.
    pages: BTreeMap<u32, Waiting>,
    /// The place of each page number that is still arriving.
    arriving: BTreeMap<u8, u32>,
    /// Sheets seen so far, when one side is scanned.
    sheets: u32,
    /// The highest page number seen, past what a byte holds.
    furthest: u32,
    next: u32,
    held: usize,
}

impl Order {
    pub fn new(both_sides: bool) -> Order {
        Order {
            both_sides,
            pages: BTreeMap::new(),
            arriving: BTreeMap::new(),
            sheets: 0,
            furthest: 0,
            next: 0,
            held: 0,
        }
    }

    /// The place of page `number`, a new one when that number is not arriving.
    fn place(&mut self, number: u8) -> Result<u32, Refused> {
        if let Some(&place) = self.arriving.get(&number) {
            return Ok(place);
        }
        let place = if self.both_sides {
            // Pages are numbered on through the stack, odd for a front. The number is one
            // byte: it stands for the page of that byte nearest the furthest one seen.
            let number = u32::from(number);
            let base = self.furthest / 256 * 256;
            let full = [base.checked_sub(256), Some(base), Some(base + 256)]
                .into_iter()
                .flatten()
                .map(|b| b + number)
                .filter(|&n| n > 0)
                .min_by_key(|&n| n.abs_diff(self.furthest));
            let full = full.ok_or(Refused::Again)?;
            self.furthest = self.furthest.max(full);
            full - 1
        } else {
            // How one side is numbered is not known: they are taken as they come.
            self.sheets += 1;
            (self.sheets - 1) * 2
        };
        if place < self.next || self.pages.get(&place).is_some_and(|p| p.done) {
            return Err(Refused::Again);
        }
        self.arriving.insert(number, place);
        Ok(place)
    }

    pub fn data(&mut self, number: u8, bytes: &[u8]) -> Result<(), Refused> {
        if self.held + bytes.len() > MOST_WAITING || self.pages.len() > MOST_PAGES {
            return Err(Refused::TooMuch);
        }
        let place = self.place(number)?;
        self.held += bytes.len();
        let page = self.pages.entry(place).or_default();
        page.bytes.extend_from_slice(bytes);
        Ok(())
    }

    /// `false` when no such page was arriving: it is then complete with nothing on it.
    pub fn done(&mut self, number: u8) -> bool {
        let Some(place) = self.arriving.remove(&number) else {
            if self.pages.len() <= MOST_PAGES
                && let Ok(place) = self.place(number)
            {
                self.arriving.remove(&number);
                self.pages.entry(place).or_default().done = true;
            }
            return false;
        };
        if let Some(page) = self.pages.get_mut(&place) {
            page.done = true;
        }
        true
    }

    /// Whether a page has started and is not complete.
    pub fn unfinished(&self) -> bool {
        !self.arriving.is_empty()
    }

    /// What can be done now; `None` until more arrives.
    pub fn step(&mut self) -> Option<Step> {
        let back = self.next % 2 == 1;
        let page = self.pages.get_mut(&self.next)?;
        if !page.begun {
            page.begun = true;
            return Some(Step::Begin { front: !back });
        }
        if !page.bytes.is_empty() {
            let bytes = std::mem::take(&mut page.bytes);
            self.held -= bytes.len();
            return Some(Step::Bytes(bytes));
        }
        if page.done {
            self.pages.remove(&self.next);
            self.next += if self.both_sides { 1 } else { 2 };
            return Some(Step::Finish);
        }
        None
    }

    /// Called when no more will arrive: a side that never came is passed over.
    pub fn skip(&mut self) -> bool {
        match self.pages.keys().next() {
            Some(&first) if first > self.next => {
                self.next = first;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(order: &mut Order) -> Vec<Step> {
        std::iter::from_fn(|| order.step()).collect()
    }

    fn bytes(of: &[u8]) -> Step {
        Step::Bytes(of.to_vec())
    }

    const FRONT: Step = Step::Begin { front: true };
    const BACK: Step = Step::Begin { front: false };

    #[test]
    fn the_back_waits_for_its_front() {
        let mut order = Order::new(true);
        order.data(2, b"b").unwrap();
        assert_eq!(steps(&mut order), []);
        order.data(1, b"f").unwrap();
        assert_eq!(steps(&mut order), [FRONT, bytes(b"f")]);
        order.data(2, b"c").unwrap();
        assert!(order.done(2));
        assert_eq!(steps(&mut order), []);
        order.data(1, b"g").unwrap();
        assert!(order.unfinished());
        assert!(order.done(1));
        assert!(!order.unfinished());
        assert_eq!(
            steps(&mut order),
            [bytes(b"g"), Step::Finish, BACK, bytes(b"bc"), Step::Finish]
        );
    }

    /// Sends each page whole and says which bytes were handed out, in order.
    fn handed(order: &mut Order, pages: &[(u8, &[u8])]) -> Vec<u8> {
        let mut all = Vec::new();
        for &(number, what) in pages {
            order.data(number, what).unwrap();
            order.done(number);
            while let Some(step) = order.step() {
                if let Step::Bytes(bytes) = step {
                    all.extend(bytes);
                }
            }
        }
        all
    }

    #[test]
    fn a_missing_page_shifts_no_other() {
        // Page 3 never comes: 4 is still the back of the second sheet.
        let mut order = Order::new(true);
        let pages: [(u8, &[u8]); 5] = [(2, b"b"), (1, b"a"), (4, b"d"), (6, b"f"), (5, b"e")];
        assert_eq!(handed(&mut order, &pages), b"ab");
        let mut rest = Vec::new();
        loop {
            while let Some(step) = order.step() {
                match step {
                    Step::Begin { front } => rest.push(if front { b'F' } else { b'B' }),
                    Step::Bytes(bytes) => rest.extend(bytes),
                    Step::Finish => {}
                }
            }
            if !order.skip() {
                break;
            }
        }
        assert_eq!(rest, b"BdFeBf");
    }

    #[test]
    fn one_side_takes_every_number_for_a_front() {
        let mut order = Order::new(false);
        for (number, what) in [(1, b"a"), (2, b"b"), (1, b"c")] {
            order.data(number, what).unwrap();
            order.done(number);
        }
        let all = steps(&mut order);
        assert_eq!(all.len(), 9);
        assert_eq!(all[3..6], [FRONT, bytes(b"b"), Step::Finish]);
    }

    #[test]
    fn a_side_that_never_came_is_passed_over_at_the_end() {
        let mut order = Order::new(true);
        order.data(2, b"b").unwrap();
        order.done(2);
        assert_eq!(steps(&mut order), []);
        assert!(order.skip());
        assert_eq!(steps(&mut order), [BACK, bytes(b"b"), Step::Finish]);
        assert!(!order.skip());
    }
}
