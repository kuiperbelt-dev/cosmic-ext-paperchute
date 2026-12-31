use super::*;
use crate::engine::Cleaned;
use crate::prefs::Automatic;
use scan_core::ocr::Closer;
use scan_core::sizing::{Fit, Size};
use scan_core::tint::Tint;

fn doc(n: u64) -> Document {
    let pages = (1..=n).map(|id| Page {
        ready: true,
        file: format!("{id}.png"),
        ..Page::waiting(id)
    });
    Document::new(pages.collect(), false)
}

fn order(d: &Document) -> Vec<PageId> {
    d.pages().iter().map(|p| p.id).collect()
}

fn ids(of: &[PageId]) -> BTreeSet<PageId> {
    of.iter().copied().collect()
}

/// A file of these pages, as they are now, is written.
fn write(d: &mut Document, of: &[PageId], scanning: bool) {
    let edit = |&id| (id, d.page(id).expect("a page").edit());
    let file: Written = of.iter().map(edit).collect();
    d.written(&file, scanning);
}

fn square() -> Quad {
    // A square turned: the top side runs down 10 over 100.
    Quad([
        point(10., 20.),
        point(110., 30.),
        point(100., 130.),
        point(0., 120.),
    ])
}

#[test]
fn a_dropped_page_goes_where_it_was_left_and_brings_the_selection() {
    let mut d = doc(5);
    // Page 1 left after page 3.
    assert!(d.drop_in(&[2, 3, 1, 4, 5], &ids(&[1]), false));
    assert_eq!(order(&d), [2, 3, 1, 4, 5]);
    // Page 2 left last, with page 1 selected along with it.
    d.drop_in(&[3, 1, 4, 5, 2], &ids(&[1, 2]), false);
    assert_eq!(order(&d), [3, 4, 5, 2, 1]);
    // A page that is not selected goes alone.
    d.drop_in(&[5, 3, 4, 2, 1], &ids(&[2, 1]), false);
    assert_eq!(order(&d), [5, 3, 4, 2, 1]);
    // Two neighbors that changed places: the selected one is taken to be the dragged one.
    d.drop_in(&[3, 5, 4, 2, 1], &ids(&[5, 1]), false);
    assert_eq!(order(&d), [3, 5, 1, 4, 2]);
    // A page that is not shown stays where it was.
    let mut d = doc(4);
    d.set_aside(&ids(&[3]), true);
    d.drop_in(&[2, 1, 4], &ids(&[1]), false);
    assert_eq!(order(&d), [2, 3, 1, 4]);
    assert!(!d.drop_in(&[2, 1, 4], &ids(&[1]), false));
}

#[test]
fn a_page_arriving_is_not_taken_back_with_a_step() {
    let mut d = doc(2);
    d.delete(&ids(&[1]));
    d.add(Page::waiting(9));
    d.arrived(9, |p| p.ready = true);
    d.undo();
    assert_eq!(order(&d), [1, 2, 9]);
    assert!(d.page(9).unwrap().ready);
}

#[test]
fn a_deleted_page_keeps_its_file_while_it_can_come_back() {
    let mut d = doc(2);
    d.delete(&ids(&[1]));
    assert_eq!(
        d.files().into_iter().collect::<Vec<_>>(),
        ["1.png", "2.png"]
    );
    assert_eq!(Document::new(d.pages().to_vec(), false).files().len(), 1);
}

#[test]
fn any_change_means_not_saved_anymore() {
    let mut d = doc(1);
    d.saved = true;
    d.rotate(&ids(&[1]), 1);
    assert!(!d.saved);
}

#[test]
fn a_new_document_starts_only_after_a_save_and_undo_puts_the_pages_back_in_front() {
    let mut d = doc(3);
    d.arrived(2, |p| (p.blank, p.aside) = (true, true));
    d.set_aside(&ids(&[3]), true);
    // Not saved: a scan clears nothing.
    assert!(!d.start_new());
    assert_eq!(order(&d), [1, 2, 3]);
    d.saved = true;
    assert!(d.start_new());
    // The page left out by hand is not in the file.
    assert_eq!(order(&d), [3]);
    d.add(Page::waiting(9));
    assert!(d.undo());
    assert_eq!(order(&d), [1, 2, 3, 9]);
}

#[test]
fn pages_changed_after_a_save_are_not_taken_away() {
    let mut d = doc(2);
    d.saved = true;
    d.rotate(&ids(&[1]), 1);
    assert!(!d.start_new());
    d.saved = true;
    d.add(Page::waiting(9));
    assert!(!d.start_new());
    assert_eq!(order(&d), [1, 2, 9]);
}

#[test]
fn turning_upright_can_be_taken_back_and_keeps_a_turn_made_by_hand() {
    let mut d = doc(1);
    // Found upside down and set right.
    d.arrived(1, |p| (p.turn, p.upright) = (2, 2));
    d.rotate(&ids(&[1]), 1);
    assert!(d.set_upright(1, false));
    let page = d.page(1).unwrap();
    assert_eq!((page.turn, page.keep_upright), (1, false));
    // Switching it off twice turns nothing twice.
    assert!(!d.set_upright(1, false));
    d.set_upright(1, true);
    assert_eq!(d.page(1).unwrap().turn, 3);
    d.use_original(1);
    let page = d.page(1).unwrap();
    assert_eq!((page.turn, page.keep_upright), (0, false));
}

#[test]
fn a_document_is_saved_only_with_every_page_in_the_file() {
    let mut d = doc(1);
    write(&mut d, &[1], false);
    assert!(d.saved);
    // A page arrived while the file was written, and is still being cleaned.
    d.add(Page::waiting(2));
    assert_eq!(d.hold(false), Some(Hold::Cleaning));
    write(&mut d, &[1], false);
    assert!(!d.saved);
    // Cleaned meanwhile, it is still not in the file.
    d.arrived(2, |p| p.ready = true);
    write(&mut d, &[1], false);
    assert!(!d.saved);
    write(&mut d, &[1, 2], false);
    assert!(d.saved);
}

#[test]
fn a_page_changed_while_the_file_was_written_is_not_saved_with_it() {
    let mut d = doc(2);
    let file = d.to_write();
    d.rotate(&ids(&[2]), 1);
    d.written(&file, false);
    assert!(!d.saved);
    let file = d.to_write();
    d.written(&file, false);
    assert!(d.saved);
}

#[test]
fn nothing_is_written_while_a_scan_runs() {
    let mut d = doc(1);
    assert_eq!(d.hold(false), None);
    assert_eq!(d.hold(true), Some(Hold::Scanning));
    write(&mut d, &[1], true);
    assert!(!d.saved);
}

#[test]
fn what_was_done_to_a_page_being_cleaned_stays_done() {
    let cleaned = Cleaned {
        file: "1.png".into(),
        dpi: 300,
        size: (100, 200),
        found: None,
        suggested: None,
        fit: None,
        strip: Default::default(),
        surround: None,
        tint: Default::default(),
        angle: 0.0,
        turn: 2,
        upright_known: true,
        blank: false,
        uncut: false,
        from_pdf: false,
        guessed: false,
    };
    let waiting = || {
        let mut d = Document::default();
        d.add(Page::waiting(1));
        d.rotate(&ids(&[1]), 1);
        d.set_aside(&ids(&[1]), true);
        d
    };
    let mut d = waiting();
    d.cleaned(1, &cleaned, Automatic::default());
    let page = d.page(1).unwrap();
    assert_eq!((page.turn, page.upright, page.aside), (3, 2, true));
    // The steps back are turned upright too.
    d.undo();
    d.undo();
    assert_eq!(d.page(1).unwrap().turn, 2);
    // Without turning upright only the turn made by hand is left.
    let mut d = waiting();
    let auto = Automatic {
        upright: false,
        ..Automatic::default()
    };
    d.cleaned(1, &cleaned, auto);
    assert_eq!(d.page(1).unwrap().turn, 1);
}

#[test]
fn only_a_whole_sheet_is_made_a_common_size() {
    let fit = Fit {
        size: Size::Letter,
        width: 2550,
        height: 3300,
        resample: false,
    };
    let found = Page {
        found: Some(square()),
        fit: Some(fit),
        ..Page::waiting(1)
    };
    assert_eq!(found.edit().fit, Some(fit));
    let by_hand = Page {
        hand: Some(square().scaled(0.98)),
        ..found.clone()
    };
    assert_eq!(by_hand.edit().fit, Some(fit));
    let part = Page {
        hand: Some(square().scaled(0.9)),
        ..found.clone()
    };
    assert_eq!(part.edit().fit, None);
    for (crop, straighten) in [(false, true), (true, false)] {
        let page = Page {
            crop,
            straighten,
            ..found.clone()
        };
        assert_eq!(page.edit().fit, None, "{crop} {straighten}");
    }
}

#[test]
fn starting_over_takes_every_page_and_undo_brings_all_back() {
    let mut d = doc(3);
    d.rotate(&ids(&[1]), 1);
    d.set_aside(&ids(&[2]), true);
    write(&mut d, &[1, 3], false);
    let before = d.pages().to_vec();
    assert!(d.start_over());
    assert!(d.pages().is_empty() && !d.saved);
    // The scans stay while the step can be taken back.
    assert_eq!(d.files().len(), 3);
    assert!(d.undo());
    assert_eq!(d.pages(), before);
    assert!(d.saved, "the file still holds what is here");
    // With a page scanned since, the file no longer holds everything.
    d.start_over();
    d.add(Page::waiting(9));
    d.undo();
    assert_eq!(order(&d), [1, 2, 3, 9]);
    assert!(!d.saved);
    let mut empty = Document::default();
    assert!(!empty.start_over());
}

#[test]
fn a_page_scanned_again_takes_the_old_ones_place_with_a_crop_of_its_own() {
    let mut d = doc(3);
    d.set_mode(&ids(&[2]), Mode::Gray);
    d.rotate(&ids(&[2]), 1);
    d.set_corners(2, Some(square()));
    let before = d.pages().to_vec();
    d.hold_back(Page::waiting(9));
    // Nothing shows until the scan has ended well.
    assert_eq!(order(&d), [1, 2, 3]);
    d.arrived(9, |p| p.ready = true);
    assert_eq!(d.put_again(2), Some(9));
    assert_eq!(order(&d), [1, 9, 3]);
    let new = d.page(9).unwrap();
    assert!(new.ready, "what cleaning found while it was held back");
    assert_eq!((new.mode, new.turn, new.hand), (Mode::Gray, 0, None));
    d.undo();
    assert_eq!(d.pages(), before);
}

#[test]
fn both_sides_of_the_sheet_scanned_again_take_the_places_of_both() {
    let sheets = || {
        let mut d = doc(3);
        d.arrived(1, |p| p.sheet = Some((1, false)));
        d.arrived(2, |p| p.sheet = Some((1, true)));
        d.hold_back(Page::waiting(8));
        d.hold_back(Page::waiting(9));
        d
    };
    // Pressed on the back: the new back goes there, the new front where the old one is.
    let mut d = sheets();
    assert_eq!(d.put_again(2), Some(9));
    assert_eq!(order(&d), [8, 9, 3]);
    assert_eq!(d.page(9).unwrap().sheet, Some((1, true)));
    // A front that was deleted stays deleted.
    let mut d = sheets();
    d.delete(&ids(&[1]));
    assert_eq!(d.put_again(2), Some(9));
    assert_eq!(order(&d), [9, 3]);
    // A scanner that sent one side: it is the page that was asked for.
    let mut d = doc(2);
    d.arrived(2, |p| p.sheet = Some((1, true)));
    d.hold_back(Page::waiting(8));
    assert_eq!(d.put_again(2), Some(8));
    assert_eq!(order(&d), [1, 8]);
    // The page deleted meanwhile: nothing takes its place.
    let mut d = sheets();
    d.delete(&ids(&[2]));
    assert_eq!(d.put_again(2), None);
    assert_eq!(order(&d), [1, 3]);
    assert_eq!(d.put_again(3), None, "what was held is gone");
}

fn standing(d: &Document, id: PageId) -> (u8, u8) {
    let page = d.page(id).unwrap();
    (page.turn, page.upright)
}

#[test]
fn a_page_turned_by_hand_is_not_turned_by_itself() {
    let mut d = doc(3);
    d.rotate(&ids(&[1]), 1);
    // All the way around is still a say in how it stands.
    for _ in 0..4 {
        d.rotate(&ids(&[2]), 1);
    }
    d.use_original(3);
    let depth = d.depth();
    for id in 1..=3 {
        assert!(!d.looked(id, Closer::Turn(2)), "page {id}");
    }
    assert_eq!(d.depth(), depth);
    assert_eq!([1, 2, 3].map(|id| standing(&d, id).0), [1, 0, 0]);
}

#[test]
fn an_unsure_answer_or_a_saved_document_turns_nothing() {
    let mut d = doc(1);
    assert!(!d.looked(1, Closer::Unsure));
    assert!(!d.looked(1, Closer::NoWords));
    assert_eq!((d.depth(), standing(&d, 1)), (0, (0, 0)));
    d.saved = true;
    assert!(!d.looked(1, Closer::Turn(2)));
    assert!(d.saved);
    assert_eq!(standing(&d, 1), (0, 0));
}

/// Pages of one stack: each told `Some` turn, or has no words on it.
fn stack(told: &[Option<u8>]) -> Document {
    let pages = (1..).zip(told).map(|(id, told)| Page {
        ready: true,
        stack: Some(1),
        size: (100, 200),
        upright_known: told.is_some(),
        wordless: told.is_none(),
        upright: told.unwrap_or(0),
        turn: told.unwrap_or(0),
        ..Page::waiting(id)
    });
    Document::new(pages.collect(), false)
}

#[test]
fn a_page_without_words_stays_where_the_stack_is_no_guide() {
    let stays = |mut d: Document, growing| {
        assert!(!d.follow(growing), "{:?}", d.pages());
        assert_eq!(standing(&d, 2), (0, 0));
    };
    // One page is not enough, and two that differ say nothing.
    stays(stack(&[Some(2), None]), None);
    stays(stack(&[Some(2), None, Some(2), Some(0)]), None);
    // More sheets may come.
    stays(stack(&[Some(2), None, Some(2)]), Some(1));
    let with = |change: fn(&mut Page)| {
        let mut d = stack(&[Some(2), None, Some(2)]);
        d.arrived(2, change);
        d
    };
    // Words that did not tell are not the same as none.
    stays(with(|p| p.wordless = false), None);
    stays(with(|p| p.blank = true), None);
    stays(with(|p| p.hand_turned = true), None);
    // It lies the other way round.
    stays(with(|p| p.size = (200, 100)), None);
    // It is a back, and only the fronts told.
    stays(with(|p| p.sheet = Some((2, true))), None);
    stays(with(|p| p.stack = None), None);
    // Another page is still to answer.
    let mut d = stack(&[Some(2), None, Some(2), None]);
    d.arrived(4, |p| p.looking = true);
    stays(d, None);
}

/// Both sides of one sheet from a Brother: the front with its strip and cut there, the back
/// whole and made a size.
fn two_sides() -> Document {
    let quad = |l: f32, r: f32| {
        Quad([
            point(l, 10.0),
            point(r, 10.0),
            point(r, 3350.0),
            point(l, 3350.0),
        ])
    };
    let side = |id, back| Page {
        size: (2539, 3400),
        brother: true,
        stack: Some(1),
        sheet: Some((1, back)),
        ready: true,
        ..Page::waiting(id)
    };
    let mut d = Document::default();
    d.add(Page {
        found: Some(quad(192.0, 2511.0)),
        strip: Strip {
            left: 191,
            right: 0,
        },
        ..side(1, false)
    });
    d.add(Page {
        found: Some(quad(28.0, 2503.0)),
        fit: Some(Fit {
            size: Size::Letter,
            width: 2550,
            height: 3300,
            resample: true,
        }),
        ..side(2, true)
    });
    d
}

#[test]
fn a_front_with_a_dead_strip_takes_its_size_from_the_back() {
    let mut d = two_sides();
    d.follow_sheets();
    let (front, back) = (d.page(1).unwrap(), d.page(2).unwrap());
    let q = front.found.unwrap();
    assert_eq!((q.0[0].x, q.0[1].x), (36.0, 2511.0));
    assert_eq!(front.fit, back.fit);
    assert_eq!(front.edit().strip.left, 191);
    // Told once, with the 155 pixels of the sheet that lie under the strip.
    let inches = d.strip_to_tell().unwrap().unwrap();
    assert!((inches - 155.0 / 300.0).abs() < 0.001, "{inches}");
    assert_eq!(d.strip_to_tell(), None);
}

#[test]
fn a_side_takes_nothing_from_another_scanner_or_a_hand_set_page() {
    for change in [(|p: &mut Page| p.brother = false) as fn(&mut Page), |p| {
        p.hand = p.found
    }] {
        let mut d = two_sides();
        d.arrived(1, change);
        d.follow_sheets();
        assert_eq!(d.page(1).unwrap().fit, None);
        assert_eq!(d.page(1).unwrap().found.unwrap().0[0].x, 192.0);
    }
}

#[test]
fn a_tinted_front_takes_its_cast_off_by_the_color_around_its_back() {
    let mut d = two_sides();
    d.arrived(1, |p| p.surround = Some([98, 125, 196]));
    d.follow_sheets();
    assert!(d.page(1).unwrap().tint.is_none(), "one side tells nothing");
    d.arrived(2, |p| p.surround = Some([109, 115, 117]));
    d.follow_sheets();
    let front = d.page(1).unwrap().edit();
    assert_eq!(
        Some(front.tint),
        Tint::between([98, 125, 196], [109, 115, 117])
    );
    assert!(d.page(2).unwrap().tint.is_none());
}
