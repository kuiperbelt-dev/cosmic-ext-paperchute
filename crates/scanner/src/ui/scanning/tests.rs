//! Which scanner is chosen, and what the buttons do.

use super::*;
use crate::engine::ScanJob;

fn device(name: &str, model: &str) -> Device {
    Device {
        name: name.into(),
        vendor: "Example".into(),
        model: model.into(),
        kind: String::new(),
    }
}

fn offer() -> Offer {
    Offer {
        sources: vec![SourceOffer {
            source: Source::Feeder,
            colors: vec![Color::Color],
            resolutions: vec![300],
            papers: vec![Paper::Full],
        }],
        ..Offer::default()
    }
}

/// A window with no choices kept in `dir` yet, or those a run before left there.
fn window(dir: &tempfile::TempDir) -> Scanning {
    Scanning::new(dir.path().join("scanners.json"))
}

/// The window ready to scan from one scanner.
fn ready(dir: &tempfile::TempDir) -> Scanning {
    let mut s = window(dir);
    s.found(Ok(vec![device("a", "Sheet 1")]), true);
    s.offered("a", Ok(offer()));
    s
}

/// The window waiting for the next sheet of a scan.
fn waiting(dir: &tempfile::TempDir) -> Scanning {
    let mut s = ready(dir);
    s.choice(Choice::Start, 0);
    s.connected();
    s.arrived();
    s.next_sheet();
    assert_eq!(s.status(), Status::NextSheet);
    s
}

#[test]
fn a_sheet_that_went_in_as_done_was_pressed_brings_the_scan_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = waiting(&dir);
    s.choice(Choice::Stop, 1);
    assert!(s.sheet_started(), "worth saying");
    assert_eq!(s.status(), Status::Scanning);
    s.arrived();
    assert_eq!(s.running.as_ref().unwrap().pages, 2);
    s.ended(None);
    assert_eq!(s.status(), Status::Ready);
    // It can be canceled too.
    let mut s = waiting(&dir);
    s.choice(Choice::Stop, 1);
    s.sheet_started();
    assert!(matches!(s.choice(Choice::Stop, 1), Do::Stop));
}

fn chosen(s: &Scanning) -> String {
    let at = s.chosen().unwrap();
    let name = s.card_of(at).unwrap().0;
    if s.is_away(at) {
        format!("{name} (not connected)")
    } else {
        name
    }
}

fn both() -> Vec<Device> {
    vec![device("a", "Sheet 1"), device("b", "Office 2")]
}

/// A run in which the person picked the second scanner.
fn picked_office(dir: &tempfile::TempDir) {
    let mut s = window(dir);
    s.found(Ok(both()), true);
    s.offered("a", Ok(offer()));
    s.choice(Choice::Scanner(1), 0);
}

#[test]
fn a_scanner_used_before_stays_the_choice_while_it_is_away() {
    let dir = tempfile::tempdir().unwrap();
    picked_office(&dir);
    let mut s = window(&dir);
    s.remembered();
    s.offered("b", Err(ErrorKind::Gone));
    let asked = s.found(Ok(vec![device("a", "Sheet 1")]), true);
    assert!(matches!(asked, Do::Nothing), "{asked:?}");
    assert_eq!(chosen(&s), "Example Office 2 (not connected)");
    assert!(!s.ready() && s.wrong.is_none());
    // Nothing of that was saved over the choice, and it is used again when it is back.
    let asked = s.found(Ok(both()), true);
    assert!(matches!(asked, Do::Look(d) if d.name == "b"));
    assert_eq!(chosen(&s), "Example Office 2");
    let mut again = window(&dir);
    assert!(matches!(again.remembered(), Do::Look(d) if d.name == "b"));
}

#[test]
fn a_sleeping_network_scanner_no_search_finds_is_asked_at_its_address() {
    let dir = tempfile::tempdir().unwrap();
    let asleep = device("brother-net:192.0.2.7", "Feeder 3");
    let name = asleep.name.as_str();
    let mut s = window(&dir);
    s.found(Ok(vec![asleep.clone(), device("a", "Sheet 1")]), true);
    s.choice(Choice::Scanner(0), 0);
    // The next run: it wakes up only after the search is over, and its answer counts.
    let mut s = window(&dir);
    s.remembered();
    s.found(Ok(vec![]), true);
    assert_eq!(s.status(), Status::Connecting);
    s.offered(name, Ok(offer()));
    assert!(s.ready());
    // Switched off, it is away; Search again asks it at once, and it may answer then.
    let mut s = window(&dir);
    s.remembered();
    s.offered(name, Err(ErrorKind::Gone));
    s.found(Ok(vec![]), true);
    s.offered(name, Err(ErrorKind::Gone));
    assert_eq!(s.status(), Status::NotConnected);
    let asked = s.choice(Choice::SearchAgain, 0);
    assert!(matches!(asked, Do::FindAndLook(_, d) if d.name == name));
    s.offered(name, Ok(offer()));
    s.found(Ok(vec![]), true);
    assert!(s.ready() && !s.is_away(0));
}

#[test]
fn of_several_scanners_none_used_before_the_person_chooses() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = window(&dir);
    assert!(matches!(s.found(Ok(both()), true), Do::Nothing));
    assert!(s.must_choose() && s.chosen().is_none());
    assert!(matches!(s.choice(Choice::Scanner(1), 0), Do::Look(_)));
    assert!(!s.must_choose());
}

#[test]
fn cancel_before_the_scanner_is_open_ends_the_scan_in_the_window_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    s.choice(Choice::Start, 0);
    assert_eq!(s.status(), Status::Connecting);
    assert!(matches!(s.choice(Choice::Stop, 0), Do::Stop));
    assert!(s.running.is_none() && s.ready());
    // What is still said of the scan given up leaves the next one alone.
    s.choice(Choice::Start, 0);
    s.connected();
    s.ended(None);
    assert_eq!(s.status(), Status::Connecting);
    s.connected();
    assert_eq!(s.status(), Status::Scanning);
}

/// A scanner with a glass and a feeder, ready.
fn glass_and_feeder(dir: &tempfile::TempDir) -> Scanning {
    let from = |source| SourceOffer {
        source,
        colors: vec![Color::Color],
        resolutions: vec![300],
        papers: vec![Paper::A4],
    };
    let mut s = window(dir);
    s.found(Ok(vec![device("a", "Sheet 1")]), true);
    let offer = Offer {
        sources: vec![from(Source::Glass), from(Source::Feeder)],
        ..Offer::default()
    };
    s.offered("a", Ok(offer));
    s
}

#[test]
fn the_second_press_of_a_double_click_on_the_button_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    let first = Instant::now();
    let after = |ms| first + Duration::from_millis(ms);
    // Whatever the button said: Scan, then Cancel or Done in its place, then Scan again.
    assert!(s.press(first));
    assert!(!s.press(after(170)));
    assert!(s.press(after(1000)));
    assert!(!s.press(after(1170)));
    // A press that did nothing does not put off the next.
    assert!(s.press(after(1600)));
}

#[test]
fn a_document_can_be_saved_while_the_next_sheet_is_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    s.choice(Choice::Start, 0);
    assert!(s.sheet_due());
    assert!(matches!(s.end_wait(), Do::Nothing));
    s.connected();
    s.arrived();
    s.next_sheet();
    assert!(!s.sheet_due());
    assert!(matches!(s.end_wait(), Do::Finish));
    assert!(s.running.is_none());
    // The file is written once the engine says that no sheet had gone in.
    assert!(s.unfinished());
    s.ended(None);
    assert!(!s.unfinished() && !s.sheet_due());
}

#[test]
fn giving_up_a_scan_takes_nothing_more_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = waiting(&dir);
    assert!(matches!(s.abandon(), Do::Stop));
    assert!(s.running.is_none() && s.ready());
    assert!(s.dropped(), "what it still sends is not taken");
    // A sheet that had gone in does not bring it back.
    assert!(!s.sheet_started());
    assert!(s.running.is_none());
    s.ended(Some(ErrorKind::Jam));
    assert!(!s.dropped());
    assert_eq!(s.status(), Status::Ready);
    assert!(matches!(s.abandon(), Do::Nothing));
}

/// A scanner that reads both sides too.
fn duplex(dir: &tempfile::TempDir) -> Scanning {
    let from = |source| SourceOffer {
        source,
        colors: vec![Color::Color],
        resolutions: vec![300],
        papers: vec![Paper::A4],
    };
    let mut s = glass_and_feeder(dir);
    let offer = Offer {
        sources: vec![
            from(Source::Glass),
            from(Source::Feeder),
            from(Source::BothSides),
        ],
        ..Offer::default()
    };
    s.offered("a", Ok(offer));
    s
}

/// What a scan again of page 7 asks for.
fn again(s: &mut Scanning, both: bool) -> ScanJob {
    let again = Again {
        page: 7,
        number: Some(2),
        both,
        glass: false,
    };
    let Do::Scan(job) = s.start_again(again, 3) else {
        panic!("no scan");
    };
    *job
}

#[test]
fn scanning_a_page_again_asks_for_one_sheet_from_the_sides_it_came_from() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = duplex(&dir);
    let job = again(&mut s, true);
    assert!(job.one && !job.waits);
    assert_eq!(job.settings.source, Source::BothSides);
    // An empty feeder is waited for: what lies on the glass is not the page.
    assert_eq!(job.otherwise, None);
    let dir = tempfile::tempdir().unwrap();
    let mut s = duplex(&dir);
    s.choice(Choice::BothSides(true), 0);
    assert_eq!(again(&mut s, false).settings.source, Source::Feeder);
    // A page from the glass is read there, whatever the feeder holds.
    let dir = tempfile::tempdir().unwrap();
    let mut s = duplex(&dir);
    let page = Again {
        page: 7,
        number: Some(2),
        both: false,
        glass: true,
    };
    let Do::Scan(job) = s.start_again(page, 3) else {
        panic!("no scan");
    };
    assert_eq!(job.settings.source, Source::Glass);
}

#[test]
fn a_page_scanned_again_is_put_in_only_when_the_scan_brought_it_and_was_not_canceled() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    again(&mut s, false);
    s.connected();
    s.next_sheet();
    // There is nothing to be done with: the button cancels.
    assert!(matches!(s.button(3), (Button::Cancel, Some(Choice::Stop))));
    assert!(matches!(s.choice(Choice::Stop, 3), Do::Stop));
    assert!(s.dropped() && s.running.is_none());
    assert_eq!(s.ended(None), Some((7, false)));
    again(&mut s, false);
    s.connected();
    s.arrived();
    assert_eq!(s.ended(None), Some((7, true)));
    again(&mut s, false);
    s.arrived();
    assert_eq!(s.ended(Some(ErrorKind::Jam)), Some((7, false)));
    // An ordinary scan puts nothing in place of anything, and both sides tell of no backs.
    s.choice(Choice::Start, 0);
    assert_eq!(s.ended(None), None);
}

#[test]
fn pages_of_both_sides_know_their_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = duplex(&dir);
    s.choice(Choice::BothSides(true), 0);
    s.choice(Choice::Start, 0);
    let mut told = |id| {
        let sheet = s.sheet_of(id, false);
        s.arrived();
        sheet
    };
    assert_eq!(told(11), Some((11, false)));
    assert_eq!(told(12), Some((11, true)));
    assert_eq!(told(13), Some((13, false)));
    s.ended(None);
    s.choice(Choice::BothSides(false), 0);
    s.choice(Choice::Start, 0);
    assert_eq!(s.sheet_of(14, false), None);
}

#[test]
fn an_odd_number_of_pages_from_both_sides_says_backs_may_be_missing() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = window(&dir);
    s.found(Ok(vec![device("a", "Sheet 1")]), true);
    let mut two_sided = offer();
    two_sided.sources.push(SourceOffer {
        source: Source::BothSides,
        ..two_sided.sources[0].clone()
    });
    s.offered("a", Ok(two_sided));
    s.settings.source = Source::BothSides;
    let mut scan = |pages, stop: bool| {
        s.choice(Choice::Start, 0);
        for _ in 0..pages {
            s.arrived();
        }
        if stop {
            s.choice(Choice::Stop, 0);
        }
        s.ended(None);
        s.one_side()
    };
    assert!(scan(3, false));
    assert!(!scan(4, false));
    // A canceled scan says nothing of the scanner.
    assert!(!scan(3, true));
}

#[test]
fn a_feeder_page_scanned_again_with_photo_chosen_is_not_read_from_the_glass() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = duplex(&dir);
    s.choice(Choice::Kind(Kind::Photo), 0);
    assert_eq!(again(&mut s, true).settings.source, Source::BothSides);
    s.ended(None);
    assert_eq!(again(&mut s, false).settings.source, Source::Feeder);
}

fn listed(s: &Scanning) -> Vec<(&str, bool)> {
    let devices = s.devices().iter().enumerate();
    devices
        .map(|(at, d)| (d.model.as_str(), s.is_away(at)))
        .collect()
}

#[test]
fn a_scanner_that_does_not_answer_says_so_and_offers_to_try_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    s.choice(Choice::Start, 0);
    s.ended(None);
    let silent = device("silent:libusb:001:005", "SHEET 1");
    let other = device("airscan:e0:Hall", "Hall");
    let asked = s.found(Ok(vec![other, silent]), true);
    // It stands for the one chosen before, and is not opened.
    assert!(matches!(asked, Do::Nothing));
    assert_eq!(s.status(), Status::NotResponding);
    // In the place of the card it stands for.
    assert_eq!(listed(&s), [("SHEET 1", false), ("Hall", false)]);
    assert_eq!(s.chosen(), Some(0));
    let (button, choice) = s.button(0);
    assert!(matches!(
        (button, choice),
        (Button::TryAgain, Some(Choice::SearchAgain))
    ));
}

#[test]
fn cancel_frees_the_window_before_the_scanner_has_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    s.choice(Choice::Start, 0);
    s.connected();
    s.arrived();
    assert!(matches!(s.choice(Choice::Stop, 1), Do::Stop));
    assert_eq!(s.status(), Status::Canceling);
    // Saving does not wait for it, and the next scan can be asked for.
    assert!(!s.unfinished() && !s.sheet_due() && s.running_feed().is_none());
    assert!(matches!(
        s.button(1),
        (Button::NextPage, Some(Choice::Start))
    ));
    assert!(matches!(s.choice(Choice::Start, 1), Do::Scan(_)));
    // The end of the canceled one leaves the new one running.
    s.ended(None);
    assert!(s.running.is_some());
    assert_ne!(s.status(), Status::Canceling);
}
