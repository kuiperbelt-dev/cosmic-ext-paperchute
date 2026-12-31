//! The helper against libsane and its `test` backend. These need libsane, which
//! `tools/sane-test.sh` provides in a container; without it they fail.

use std::process::Command;

use scan_device::{Client, Color, ErrorKind, Failure, Format, Paper, Settings, Source, Update};

const HELPER: &str = env!("CARGO_BIN_EXE_scan-device");

/// A helper that sees only the `test` backend.
fn helper() -> (Client, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("dll.conf"), "test\n").unwrap();
    let mut command = Command::new(HELPER);
    command.env("SANE_CONFIG_DIR", dir.path());
    (Client::spawn(command).unwrap(), dir)
}

fn opened() -> (Client, tempfile::TempDir) {
    let (mut client, dir) = helper();
    client.open("test:0").unwrap();
    (client, dir)
}

fn settings(color: Color, depth: Option<u8>, set: &[(&str, &str)]) -> Settings {
    Settings {
        source: Source::Glass,
        color,
        dpi: 100,
        paper: Paper::Full,
        depth,
        set: set.iter().map(|&(n, v)| (n.into(), v.into())).collect(),
    }
}

struct Page {
    format: Format,
    width: u32,
    promised: Option<u32>,
    lines: u32,
    bytes: Vec<u8>,
}

fn scanned(client: &mut Client, settings: &Settings) -> (Vec<Page>, Result<(), Failure>) {
    client.scan(settings).unwrap();
    let mut pages: Vec<Page> = Vec::new();
    let mut done = 0;
    let end = loop {
        match client.update() {
            Ok(Update::Page {
                format,
                width,
                lines,
                ..
            }) => pages.push(Page {
                format,
                width,
                promised: lines,
                lines: 0,
                bytes: Vec::new(),
            }),
            Ok(Update::Strip(strip)) => pages.last_mut().unwrap().bytes.extend(strip),
            Ok(Update::PageDone { lines }) => {
                pages[done].lines = lines;
                done += 1;
            }
            Ok(Update::Started) => {}
            Ok(Update::Done) => break Ok(()),
            Err(e) => break Err(e),
        }
    };
    pages.truncate(done);
    (pages, end)
}

fn one(settings: &Settings) -> Page {
    let (mut client, _dir) = opened();
    let (mut pages, end) = scanned(&mut client, settings);
    end.unwrap();
    assert_eq!(pages.len(), 1);
    pages.remove(0)
}

// The test backend's whole area is 200 by 200 mm: 787 pixels a side at 100 dpi.
const SIDE: u32 = 787;

#[test]
#[ignore = "needs libsane: tools/sane-test.sh"]
fn the_scanner_is_listed_and_says_what_it_offers() {
    let (mut client, _dir) = helper();
    let names: Vec<String> = client.list().unwrap().into_iter().map(|d| d.name).collect();
    assert_eq!(names, ["test:0", "test:1"]);
    let offer = client.open("test:0").unwrap();
    let sources: Vec<Source> = offer.sources.iter().map(|s| s.source).collect();
    assert_eq!(sources, [Source::Glass, Source::Feeder]);
    for from in &offer.sources {
        assert_eq!(from.colors, [Color::Gray, Color::Color, Color::BlackWhite]);
        assert_eq!(from.resolutions, [75, 100, 150, 200, 300, 400, 600, 1200]);
        assert_eq!(from.papers, [Paper::Full]);
    }
    assert!(!offer.feeder_only);
    let gone = client.open("test:nothing").unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::Gone);
}

#[test]
#[ignore = "needs libsane: tools/sane-test.sh"]
fn every_mode_and_depth_comes_out_in_eight_bits_or_one() {
    for (color, depth, format, row) in [
        (Color::Gray, Some(8), Format::Gray, 787),
        (Color::Gray, Some(16), Format::Gray, 787),
        (Color::Color, Some(8), Format::Rgb, 2361),
        (Color::Color, Some(16), Format::Rgb, 2361),
        // 787 bits and five of padding.
        (Color::BlackWhite, None, Format::Bits, 99),
    ] {
        for (picture, black) in [("Solid black", true), ("Solid white", false)] {
            let page = one(&settings(color, depth, &[("test-picture", picture)]));
            assert_eq!((page.format, page.width, page.lines), (format, SIDE, SIDE));
            assert_eq!(page.promised, Some(SIDE));
            assert_eq!(page.bytes.len(), row * SIDE as usize, "{color:?} {depth:?}");
            // In one bit a set bit is black; the padding may be anything.
            let value = match (format, black) {
                (Format::Bits, true) => 255,
                (Format::Bits, false) | (_, true) => 0,
                (_, false) => 255,
            };
            let whole = if format == Format::Bits { 98 } else { row };
            for line in page.bytes.chunks(row) {
                assert!(
                    line[..whole].iter().all(|&b| b == value),
                    "{color:?} {depth:?} {picture}"
                );
            }
        }
    }
}

#[test]
#[ignore = "needs libsane: tools/sane-test.sh"]
fn the_feeder_is_read_until_it_is_empty() {
    let (mut client, _dir) = opened();
    let feeder = Settings {
        source: Source::Feeder,
        ..settings(Color::Color, None, &[])
    };
    let (pages, end) = scanned(&mut client, &feeder);
    assert_eq!((pages.len(), end), (10, Ok(())));
    assert!(pages.iter().all(|p| p.lines == SIDE));
}

/// A scan that takes long enough to be stopped part way.
fn slow() -> Settings {
    settings(
        Color::Color,
        None,
        &[
            ("read-delay", "yes"),
            ("read-delay-duration", "20000"),
            ("read-limit", "yes"),
            ("read-limit-size", "8192"),
        ],
    )
}

fn first_strip(client: &mut Client) {
    client.scan(&slow()).unwrap();
    while !matches!(client.update().unwrap(), Update::Strip(_)) {}
}

#[test]
#[ignore = "needs libsane: tools/sane-test.sh"]
fn cancel_stops_part_way() {
    let (mut client, _dir) = opened();
    first_strip(&mut client);
    client.stopper().cancel();
    let end = loop {
        match client.update() {
            Ok(Update::Strip(_)) => {}
            other => break other,
        }
    };
    assert_eq!(end, Err(Failure::Canceled));
    let (pages, end) = scanned(&mut client, &settings(Color::Gray, None, &[]));
    assert_eq!((pages.len(), end), (1, Ok(())));
}

#[test]
#[ignore = "needs libsane: tools/sane-test.sh"]
fn bytes_a_driver_leaves_after_each_row_are_dropped() {
    let grid = ("test-picture", "Grid");
    for (color, sample) in [(Color::Gray, 1), (Color::Color, 3)] {
        let whole = one(&settings(color, None, &[grid]));
        // Seven pixels at the end of each line are wasted, and the line is no shorter in bytes.
        let cut = one(&settings(color, None, &[grid, ("ppl-loss", "7")]));
        assert_eq!(cut.width, SIDE - 7);
        let row = (SIDE - 7) as usize * sample;
        assert_eq!(cut.bytes.len(), row * SIDE as usize);
        for (got, all) in cut
            .bytes
            .chunks(row)
            .zip(whole.bytes.chunks(SIDE as usize * sample))
        {
            assert_eq!(got, &all[..row]);
        }
    }
}
