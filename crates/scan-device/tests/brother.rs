//! The helper with a made-up Brother scanner on the loopback. Runs on any machine: nothing
//! here needs libsane or a network.

use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use scan_device::brother::fake::{Fake, Script, data, done, page};
use scan_device::brother::link;
use scan_device::proto::{self, Frame, Reply};
use scan_device::{
    Client, Color, Device, ErrorKind, Failure, Format, Paper, Settings, Source, Update,
};

const HELPER: &str = env!("CARGO_BIN_EXE_scan-device");

fn helper() -> Client {
    Client::spawn(Command::new(HELPER)).unwrap()
}

fn device(fake: &Fake) -> Device {
    Device {
        name: format!("brother-net:{}", fake.host),
        ..Device::default()
    }
}

fn settings(source: Source, color: Color) -> Settings {
    Settings {
        source,
        color,
        dpi: 100,
        paper: Paper::Full,
        ..Settings::default()
    }
}

#[derive(Debug, PartialEq)]
struct Got {
    format: Format,
    width: u32,
    lines: u32,
    /// The first sample of the page.
    first: u8,
}

/// The pages of one scan and how it ended.
fn scan(client: &mut Client, settings: &Settings) -> (Vec<Got>, Result<(), Failure>) {
    client.scan(settings).unwrap();
    let mut pages = Vec::new();
    let mut now: Option<(Format, u32, Option<u8>)> = None;
    loop {
        match client.update() {
            Ok(Update::Page {
                format, width, dpi, ..
            }) => {
                assert_eq!(dpi, settings.dpi);
                now = Some((format, width, None));
            }
            Ok(Update::Strip(strip)) => {
                let page = now.as_mut().unwrap();
                page.2 = page.2.or(strip.first().copied());
            }
            Ok(Update::PageDone { lines }) => {
                let (format, width, first) = now.take().unwrap();
                let first = first.unwrap();
                pages.push(Got {
                    format,
                    width,
                    lines,
                    first,
                });
            }
            Ok(Update::Started) => {}
            Ok(Update::Done) => return (pages, Ok(())),
            Err(failure) => return (pages, Err(failure)),
        }
    }
}

fn near(got: u8, wanted: u8) {
    assert!(got.abs_diff(wanted) <= 4, "{got} for {wanted}");
}

/// Both sides of three sheets as a Brother sends them: pages numbered on through the stack, the
/// sides of a sheet mixed, completed in the order 2, 1, 4, 3, 5, 6, and one end for all.
fn three_sheets() -> Vec<u8> {
    let sheet = |first: u8, shade: u8, back_done_first: bool| {
        let (front, back) = (first, first + 1);
        let halves = |bytes: Vec<u8>| {
            let (a, b) = bytes.split_at(bytes.len() / 2);
            (a.to_vec(), b.to_vec())
        };
        let (front1, front2) = halves(page(WIDE, 64, 400, shade));
        let (back1, back2) = halves(page(WIDE, 48, 400, shade + 20));
        let mut ends = [
            [data(back, &back2), done(back)].concat(),
            [data(front, &front2), done(front)].concat(),
        ];
        if !back_done_first {
            ends.reverse();
        }
        [data(back, &back1), data(front, &front1), ends.concat()].concat()
    };
    [
        sheet(1, 40, true),
        sheet(3, 100, true),
        sheet(5, 160, false),
        vec![0x80],
    ]
    .concat()
}

/// Wider than the scanner's width by what it pads a row with.
const WIDE: u16 = 176;

#[test]
fn both_sides_come_front_first_with_the_rows_that_came() {
    let fake = Fake::start(Script {
        scan: three_sheets(),
        piece: 97,
        ..Script::default()
    });
    let mut client = helper();
    let offer = client.open_device(&device(&fake)).unwrap();
    assert_eq!(offer.sources.len(), 2);
    assert!(offer.feeder_only);
    let (pages, end) = scan(&mut client, &settings(Source::BothSides, Color::Color));
    assert_eq!(end, Ok(()));
    let lines: Vec<u32> = pages.iter().map(|p| p.lines).collect();
    assert_eq!(lines, [64, 48, 64, 48, 64, 48]);
    // Cut to the width asked for.
    assert!(
        pages
            .iter()
            .all(|p| p.width == 160 && p.format == Format::Rgb)
    );
    for (page, shade) in pages.iter().zip([40, 60, 100, 120, 160, 180]) {
        near(page.first, shade);
    }
    assert!(fake.told_to_stop());
    let heard = String::from_utf8_lossy(&fake.heard()).into_owned();
    assert!(heard.contains("A=0,0,160,1400\nD=DUP\n"), "{heard}");
}

fn ends_with(scan_bytes: Vec<u8>, close: bool) -> (usize, ErrorKind) {
    let fake = Fake::start(Script {
        scan: scan_bytes,
        close,
        ..Script::default()
    });
    let mut client = helper();
    client.open_device(&device(&fake)).unwrap();
    let (pages, end) = scan(&mut client, &settings(Source::Feeder, Color::Color));
    let kind = end.unwrap_err().kind();
    // The helper is ready for another.
    assert!(client.open_device(&device(&fake)).is_ok());
    (pages.len(), kind)
}

#[test]
fn what_goes_wrong_is_told_and_earlier_pages_are_kept() {
    let whole = [data(1, &page(WIDE, 32, 400, 90)), done(1)].concat();
    let then = |more: &[u8]| [whole.as_slice(), more].concat();
    assert_eq!(ends_with(vec![0xc2], false), (0, ErrorKind::NoPaper));
    assert_eq!(ends_with(vec![0xc3], false), (0, ErrorKind::Other));
    assert_eq!(ends_with(then(&[0xc4]), false), (1, ErrorKind::Other));
    // Closed in a block, and ended in a page.
    assert_eq!(
        ends_with(then(&[0x64, 7, 0, 1]), true),
        (1, ErrorKind::Gone)
    );
    let half = then(&[data(1, &page(WIDE, 32, 400, 90)), vec![0x80]].concat());
    assert_eq!(ends_with(half, false), (1, ErrorKind::Gone));
    assert_eq!(
        ends_with(data(1, b"no picture"), false),
        (0, ErrorKind::Other)
    );
}

#[test]
fn cancel_stops_a_silent_scanner_and_leaves_it_free() {
    let whole = page(WIDE, 64, 400, 90);
    let fake = Fake::start(Script {
        scan: data(1, &whole[..whole.len() - 40]),
        ..Script::default()
    });
    let mut client = helper();
    client.open_device(&device(&fake)).unwrap();
    client
        .scan(&settings(Source::Feeder, Color::Color))
        .unwrap();
    assert_eq!(client.update(), Ok(Update::Started));
    assert!(matches!(client.update(), Ok(Update::Page { .. })));
    let started = Instant::now();
    client.stopper().cancel();
    let end = loop {
        match client.update() {
            Ok(Update::Strip(_)) => {}
            other => break other,
        }
    };
    assert_eq!(end, Err(Failure::Canceled));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(fake.told_to_stop());
}

#[test]
fn cancel_in_the_middle_of_a_page_closes_without_breaking_the_connection() {
    // A page, and then far more for it than the buffers on the way hold.
    let mut scan_bytes = data(1, &page(WIDE, 64, 64, 90));
    scan_bytes.extend(data(1, &vec![0; 60_000]).repeat(500));
    let fake = Fake::start(Script {
        scan: scan_bytes,
        piece: 64 * 1024,
        ..Script::default()
    });
    let mut client = helper();
    client.open_device(&device(&fake)).unwrap();
    client
        .scan(&settings(Source::Feeder, Color::Color))
        .unwrap();
    assert_eq!(client.update(), Ok(Update::Started));
    client.stopper().cancel();
    let end = loop {
        match client.update() {
            Ok(Update::Page { .. } | Update::Strip(_)) => {}
            other => break other,
        }
    };
    assert_eq!(end, Err(Failure::Canceled));
    assert!(fake.told_to_stop());
    assert!(!fake.was_reset());
}

#[test]
fn a_scanner_silent_past_the_stall_limit_is_given_up() {
    let fake = Fake::start(Script {
        scan: Vec::new(),
        ..Script::default()
    });
    let patience = link::Patience {
        stall: Duration::from_millis(200),
        ..link::Patience::default()
    };
    let (host, asked) = (fake.host.clone(), settings(Source::Feeder, Color::Color));
    let (done, ended) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        link::scan(&host, &asked, patience, &stop, &mut out, &mut |_| {}).unwrap();
        let _ = done.send(out);
    });
    let out = ended.recv_timeout(Duration::from_secs(10));
    cancel.store(true, Ordering::SeqCst);
    let reply = proto::receive::<Reply>(&mut &out.unwrap()[..]).unwrap();
    let gone = Reply::Error {
        kind: ErrorKind::Gone,
        status: 0,
    };
    assert_eq!(reply, Some(Frame::Message(gone)));
}

#[test]
fn no_paper_said_after_the_last_sheet_ends_the_scan_well() {
    let fake = Fake::start(Script {
        scan: [data(1, &page(WIDE, 32, 400, 90)), done(1), vec![0xc2]].concat(),
        ..Script::default()
    });
    let mut client = helper();
    client.open_device(&device(&fake)).unwrap();
    let (pages, end) = scan(&mut client, &settings(Source::Feeder, Color::Color));
    assert_eq!((pages.len(), end), (1, Ok(())));
}

#[test]
fn a_back_whose_front_never_came_is_handed_over_at_the_end() {
    let fake = Fake::start(Script {
        scan: [data(2, &page(WIDE, 32, 400, 90)), done(2), vec![0x80]].concat(),
        ..Script::default()
    });
    let mut client = helper();
    client.open_device(&device(&fake)).unwrap();
    let (pages, end) = scan(&mut client, &settings(Source::BothSides, Color::Color));
    assert_eq!((pages.len(), end), (1, Ok(())));
}
