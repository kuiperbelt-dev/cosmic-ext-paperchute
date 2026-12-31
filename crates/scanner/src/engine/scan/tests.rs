//! Scans from a made-up scanner into a store of their own.

use std::sync::mpsc;

use scan_device::fake::{Script, serve};
use scan_device::{Color, Source};

use super::*;
use crate::engine::{Cleaned, Engine, Reach, Unclean};
use crate::store::{Limits, Store};

fn faked(script: &str) -> Connect {
    let script = Script::parse(script).unwrap();
    Arc::new(move || {
        let (helper_in, to) = io::pipe()?;
        let (from, helper_out) = io::pipe()?;
        let script = script.clone();
        thread::spawn(move || serve(helper_in, helper_out, script));
        Ok(Client::connect(from, to))
    })
}

struct Rig {
    engine: Engine,
    events: mpsc::Receiver<Event>,
    dir: tempfile::TempDir,
}

fn rig(script: &str, limits: Limits) -> Rig {
    rig_asking(script, limits, "test")
}

/// A rig whose searches ask this one backend on its own.
fn rig_asking(script: &str, limits: Limits, backend: &str) -> Rig {
    rig_with(faked(script), limits, backend)
}

fn rig_with(connect: Connect, limits: Limits, backend: &str) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("kept"), limits).unwrap();
    let (send, events) = mpsc::channel();
    let engine = Engine::start_with(store, 1, connect, vec![backend.into()], move |e| {
        let _ = send.send(e);
    });
    Rig {
        engine,
        events,
        dir,
    }
}

#[derive(Default)]
struct Told {
    scanned: Vec<(u64, String, u32)>,
    cleaned: Vec<(u64, Cleaned)>,
    black_white: Vec<bool>,
    waits: usize,
    previews: usize,
    troubles: Vec<Trouble>,
    end: Option<Option<ErrorKind>>,
}

impl Rig {
    fn job(waits: bool) -> ScanJob {
        ScanJob {
            device: Device {
                name: "fake:0".into(),
                ..Device::default()
            },
            settings: Settings {
                source: Source::Feeder,
                color: Color::Gray,
                dpi: 100,
                ..Settings::default()
            },
            waits,
            otherwise: None,
            one: false,
            held: 0,
            black_white: false,
        }
    }

    /// Events until the scan has ended and its pages are cleaned. `on` sees each first.
    fn follow(&self, told: &mut Told, on: impl Fn(&Engine, &Event, &Told)) {
        while told.end.is_none() || told.cleaned.len() < told.scanned.len() {
            let event = self
                .events
                .recv_timeout(Duration::from_secs(60))
                .expect("an event");
            on(&self.engine, &event, told);
            match event {
                Event::Scanned {
                    id,
                    file,
                    dpi,
                    black_white,
                    ..
                } => {
                    told.black_white.push(black_white);
                    told.scanned.push((id, file, dpi));
                }
                Event::Cleaned(id, c) => told.cleaned.push((id, *c)),
                Event::NextSheet => told.waits += 1,
                Event::Arriving(_) => told.previews += 1,
                Event::Trouble(t) => told.troubles.push(t),
                Event::ScanEnded(end) => told.end = Some(end),
                _ => {}
            }
        }
    }

    fn scan(&self, job: ScanJob) -> Told {
        let mut told = Told::default();
        self.engine.scan(job);
        self.follow(&mut told, |_, _, _| {});
        told
    }

    fn scans(&self) -> usize {
        std::fs::read_dir(self.dir.path().join("kept/scans"))
            .unwrap()
            .count()
    }

    fn unfinished(&self) -> usize {
        std::fs::read_dir(self.dir.path().join("kept/incoming"))
            .unwrap()
            .count()
    }
}

/// The made-up page is 850 x 1100: the sheet takes 510 x 660 of it, 11 rows of the inside follow.
#[test]
fn rows_added_by_the_driver_are_not_kept_and_the_sheet_is_cropped() {
    let rig = rig("pages=2,small=1", Limits::default());
    let told = rig.scan(Rig::job(false));
    assert_eq!(told.cleaned.len(), 2);
    for (id, cleaned) in &told.cleaned {
        assert_eq!(cleaned.size, (850, 671));
        let [a, _, c, _] = cleaned.found.expect("the sheet's edges").0;
        let near = |v: f32, truth: f32| (v - truth).abs() < 3.0;
        assert!(
            near(a.x, 0.0) && near(a.y, 0.0) && near(c.x, 510.0) && near(c.y, 660.0),
            "page {id}: {a:?} {c:?}"
        );
    }
    // From the glass a page is kept as it came.
    let mut job = Rig::job(false);
    job.settings.source = Source::Glass;
    let told = rig.scan(job);
    assert_eq!(told.cleaned[0].1.size, (850, 1100));
}

#[test]
fn a_page_on_the_glass_is_scanned_when_the_feeder_is_empty() {
    let rig = rig("pages=0", Limits::default());
    let mut job = Rig::job(false);
    job.otherwise = Some(Settings {
        source: Source::Glass,
        ..job.settings.clone()
    });
    let told = rig.scan(job);
    assert_eq!((told.end, told.scanned.len()), (Some(None), 1));
}

#[test]
fn ten_pages_from_the_feeder_arrive_and_are_cleaned() {
    let rig = rig("pages=10", Limits::default());
    let told = rig.scan(Rig::job(false));
    assert_eq!(told.end, Some(None));
    let ids: Vec<u64> = told.scanned.iter().map(|s| s.0).collect();
    assert_eq!(ids, (1..=10).collect::<Vec<_>>());
    assert!(
        told.scanned
            .iter()
            .all(|s| s.2 == 100 && s.1.ends_with(".jpg"))
    );
    for (_, cleaned) in &told.cleaned {
        assert_eq!(
            (cleaned.size, cleaned.dpi, cleaned.blank),
            ((850, 1100), 100, false)
        );
    }
    assert_eq!((rig.scans(), rig.unfinished()), (10, 0));
}

#[test]
fn a_jam_keeps_the_pages_before_it() {
    let rig = rig("pages=12,jam-after=4", Limits::default());
    let told = rig.scan(Rig::job(false));
    assert_eq!(told.end, Some(Some(ErrorKind::Jam)));
    assert_eq!(told.scanned.len(), 4);
    assert_eq!((rig.scans(), rig.unfinished()), (4, 0));
}

#[test]
fn one_sheet_at_a_time_waits_for_the_next_until_done() {
    let rig = rig("pages=2,one-sheet=1", Limits::default());
    let mut told = Told::default();
    rig.engine.scan(Rig::job(true));
    // Done is pressed once the second sheet is in and the third is waited for.
    rig.follow(&mut told, |engine, event, told| {
        if matches!(event, Event::NextSheet) && told.scanned.len() == 2 {
            engine.stop_scan();
        }
    });
    assert_eq!(
        (told.end, told.scanned.len(), told.waits),
        (Some(None), 2, 2)
    );
}

#[test]
fn a_scanner_busy_with_drawing_a_sheet_in_is_asked_again() {
    let rig = rig("pages=2,one-sheet=1,busy=1", Limits::default());
    let told = rig.scan(Rig::job(true));
    assert_eq!((told.end, told.scanned.len()), (Some(None), 2));
}

#[test]
fn cancel_keeps_the_finished_pages_and_drops_the_one_under_way() {
    let rig = rig("pages=3,delay-ms=60", Limits::default());
    let mut told = Told::default();
    rig.engine.scan(Rig::job(false));
    rig.follow(&mut told, |engine, event, told| {
        if matches!(event, Event::Arriving(_)) && told.scanned.len() == 2 {
            engine.stop_scan();
        }
    });
    assert_eq!((told.end, told.scanned.len()), (Some(None), 2));
    assert_eq!((rig.scans(), rig.unfinished()), (2, 0));
    // And the next scan runs.
    assert_eq!(rig.scan(Rig::job(false)).scanned.len(), 3);
    let one = ScanJob {
        one: true,
        ..Rig::job(false)
    };
    assert_eq!(rig.scan(one).scanned.len(), 1);
}

#[test]
fn no_more_pages_are_taken_than_fit() {
    let limits = Limits {
        pages: 3,
        ..Limits::default()
    };
    let rig = rig("pages=8", limits);
    let mut job = Rig::job(false);
    job.held = 1;
    let told = rig.scan(job);
    assert_eq!(told.scanned.len(), 2);
    assert_eq!(told.troubles, [Trouble::TooManyPages]);
}

#[test]
fn a_full_store_ends_the_scan_and_leaves_nothing_half_done() {
    let limits = Limits {
        bytes: 10,
        ..Limits::default()
    };
    let rig = rig("pages=3", limits);
    let told = rig.scan(Rig::job(false));
    assert_eq!(told.troubles, [Trouble::Store(Full::Limit)]);
    assert_eq!(
        (told.scanned.len(), rig.scans(), rig.unfinished()),
        (0, 0, 0)
    );
}

#[test]
fn a_scan_not_cleaned_before_the_end_is_cleaned_at_the_next_start() {
    let rig = rig("pages=1", Limits::default());
    let told = rig.scan(Rig::job(false));
    let (id, file, dpi) = told.scanned[0].clone();
    rig.engine.clean_kept([Unclean {
        id,
        file: file.clone(),
        dpi,
        fed: true,
        brother: false,
        short: false,
    }]);
    let again = loop {
        if let Event::Cleaned(_, c) = rig.events.recv_timeout(Duration::from_secs(60)).unwrap() {
            break c;
        }
    };
    assert_eq!(again.file, file);
    assert_eq!(rig.scans(), 1);
}

#[test]
fn done_while_a_sheet_is_going_through_keeps_that_sheet() {
    let rig = rig("pages=3,one-sheet=1,feed-ms=300", Limits::default());
    let mut told = Told::default();
    rig.engine.scan(Rig::job(true));
    // Done comes just as the second sheet has been taken.
    rig.follow(&mut told, |engine, event, told| {
        if matches!(event, Event::SheetStarted) && told.scanned.len() == 1 {
            engine.finish_scan();
        }
    });
    assert_eq!((told.end, told.scanned.len()), (Some(None), 2));
    assert_eq!((rig.scans(), rig.unfinished()), (2, 0));
    // And Done is forgotten by the next scan, which waits again.
    let mut told = Told::default();
    rig.engine.scan(Rig::job(true));
    rig.follow(&mut told, |engine, event, _| {
        if matches!(event, Event::NextSheet) {
            engine.finish_scan();
        }
    });
    assert_eq!(
        (told.end, told.scanned.len(), told.waits),
        (Some(None), 1, 1)
    );
}

#[test]
fn two_sides_of_one_sheet_are_one_sheet() {
    let sheets = |pages, source| fewest_sheets(pages, source);
    assert_eq!(sheets(2, Source::Feeder), 2);
    assert_eq!(sheets(2, Source::BothSides), 1);
    // Only the front came: a sheet still.
    assert_eq!(sheets(1, Source::BothSides), 1);
    assert_eq!(sheets(4, Source::BothSides), 2);
}

#[test]
fn a_search_of_a_usb_backend_is_let_finish_before_its_scanner_is_scanned_from() {
    let rig = rig_asking("pages=1,search-ms=500", Limits::default(), "fake");
    rig.engine.find_scanners(Reach::Usual);
    // Until the backend's helper is at work.
    while !rig.engine.shared.finder.asking("fake") {
        thread::sleep(Duration::from_millis(1));
    }
    rig.engine.scan(Rig::job(false));
    let mut order = Vec::new();
    while !order.contains(&"ended") {
        match rig.events.recv_timeout(Duration::from_secs(60)).unwrap() {
            Event::Scanners {
                found, done: true, ..
            } => {
                assert_eq!(found.unwrap().len(), 1, "what it found is kept");
                order.push("found");
            }
            Event::Scanned { .. } => order.push("page"),
            Event::ScanEnded(_) => order.push("ended"),
            _ => {}
        }
    }
    assert_eq!(order, ["found", "page", "ended"]);
}

/// The made-up scanner sends one page a sheet, as one does that reads only fronts whatever it
/// was asked.
#[test]
fn fronts_alone_from_both_sides_come_in_order_and_each_is_kept() {
    let rig = rig("pages=5,feeder-only=1", Limits::default());
    let mut job = Rig::job(false);
    job.settings.source = Source::BothSides;
    let told = rig.scan(job);
    let ids: Vec<u64> = told.scanned.iter().map(|s| s.0).collect();
    assert_eq!(
        (told.end, ids, told.waits),
        (Some(None), vec![1, 2, 3, 4, 5], 0)
    );
    assert!(told.cleaned.iter().all(|(_, c)| !c.blank));
}

#[test]
fn a_page_to_scan_again_is_kept_when_the_next_sheet_fails() {
    use scan_device::proto::{self, Frame, Reply, Request};
    // A driver that draws in the next sheet at once, and jams on it.
    let connect: Connect = Arc::new(|| {
        let (helper_in, to) = io::pipe()?;
        let (from, mut out) = io::pipe()?;
        thread::spawn(move || {
            let mut input = io::BufReader::new(helper_in);
            while let Ok(Some(Frame::Message(request))) = proto::receive::<Request>(&mut input) {
                let replies = match request {
                    Request::Open { .. } => vec![Reply::Opened(Offer::default())],
                    Request::Start(_) => {
                        proto::send(&mut out, &Reply::Started).unwrap();
                        let page = Reply::Page {
                            format: Format::Gray,
                            width: 200,
                            lines: Some(200),
                            dpi: 100,
                        };
                        proto::send(&mut out, &page).unwrap();
                        proto::send_strip(&mut out, &vec![245; 200 * 200]).unwrap();
                        let jam = Reply::Error {
                            kind: ErrorKind::Jam,
                            status: 6,
                        };
                        vec![Reply::PageDone, jam]
                    }
                    _ => Vec::new(),
                };
                for reply in replies {
                    proto::send(&mut out, &reply).unwrap();
                }
            }
        });
        Ok(Client::connect(from, to))
    });
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("kept"), Limits::default()).unwrap();
    let (send, events) = mpsc::channel();
    let engine = Engine::start_with(store, 1, connect, vec!["test".into()], move |e| {
        let _ = send.send(e);
    });
    let rig = Rig {
        engine,
        events,
        dir,
    };
    let again = ScanJob {
        one: true,
        ..Rig::job(false)
    };
    let told = rig.scan(again);
    assert_eq!((told.scanned.len(), told.end), (1, Some(None)));
    // An ordinary scan keeps the page and says what happened.
    let told = rig.scan(Rig::job(false));
    assert_eq!(
        (told.scanned.len(), told.end),
        (1, Some(Some(ErrorKind::Jam)))
    );
}
