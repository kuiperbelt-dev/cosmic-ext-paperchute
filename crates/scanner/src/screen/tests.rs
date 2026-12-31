use super::*;

/// Page 2 is in and the third sheet is going through.
fn scanning() -> Screen {
    let mut s = Screen::default();
    s.page_arrived(1);
    s.page_arrived(2);
    s
}

#[test]
fn no_command_reaches_a_page_while_the_arriving_sheet_is_shown() {
    let s = scanning();
    assert_eq!(s.page(true), None);
    assert!(s.targets(true).is_empty());
    // Between sheets the last page is shown, and is the one acted on.
    assert_eq!(s.targets(false), [2].into());
}

#[test]
fn a_page_picked_during_a_scan_stays_until_the_next_page_is_in() {
    let mut s = scanning();
    s.pick(1);
    assert_eq!(s.targets(true), [1].into());
    s.page_arrived(3);
    assert_eq!(s.cursor, Some(3));
    assert_eq!(s.page(true), None, "the sheet after it is shown");
    assert_eq!(s.targets(false), [3].into());
}

#[test]
fn pages_picked_together_stay_picked_as_pages_arrive() {
    let mut s = scanning();
    s.select_all(&[1, 2]);
    s.page_arrived(3);
    assert_eq!(s.targets(true), [1, 2].into());
}
