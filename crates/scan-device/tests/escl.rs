//! The road to a network scanner: the helper, libsane, sane-airscan and a made-up eSCL scanner
//! on 127.0.0.1. These need libsane and sane-airscan, which `tools/sane-test.sh` provides in a
//! container; without them they fail.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use scan_device::{
    Client, Color, Device, ErrorKind, Failure, Format, Offer, Paper, Settings, Source, Update,
};

struct Scanner {
    server: Child,
    client: Client,
    offer: Offer,
    dir: tempfile::TempDir,
}

impl Drop for Scanner {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

/// The made-up scanner's server, and a helper set up to find it that has not been asked a thing.
fn served(args: &[&str]) -> (Child, Client, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("page.jpg");
    // A Letter sheet at 100 dpi, gray above and white below.
    image::RgbImage::from_fn(850, 1100, |_, y| {
        image::Rgb([if y < 550 { 90 } else { 250 }; 3])
    })
    .save(&picture)
    .unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/fake-escl.py");
    let mut server = Command::new("python3")
        .arg("-I")
        .arg(script)
        .arg(&picture)
        .args(args)
        .arg("--log")
        .arg(dir.path().join("deleted"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut port = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut port)
        .unwrap();
    std::fs::write(dir.path().join("dll.conf"), "airscan\n").unwrap();
    std::fs::write(
        dir.path().join("airscan.conf"),
        format!(
            "[devices]\n\"Paper Mill\" = http://127.0.0.1:{}/eSCL, eSCL\n\
             [options]\ndiscovery = disable\nws-discovery = off\n",
            port.trim()
        ),
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_scan-device"));
    command
        .env("SANE_CONFIG_DIR", dir.path())
        .env("HOME", dir.path());
    (server, Client::spawn(command).unwrap(), dir)
}

fn scanner(args: &[&str]) -> Scanner {
    let (server, mut client, dir) = served(args);
    let devices = client.list().unwrap();
    assert_eq!(devices.len(), 1, "{devices:?}");
    let offer = client.open(&devices[0].name).unwrap();
    Scanner {
        server,
        client,
        offer,
        dir,
    }
}

fn settings(source: Source, color: Color) -> Settings {
    Settings {
        source,
        color,
        dpi: 100,
        paper: Paper::Letter,
        ..Settings::default()
    }
}

/// A page's format, width, rows and bytes.
type Page = (Format, u32, u32, Vec<u8>);

/// The pages, and how the scan ended.
fn scanned(client: &mut Client, settings: &Settings) -> (Vec<Page>, Result<(), Failure>) {
    client.scan(settings).unwrap();
    let mut pages = Vec::new();
    let mut page = None;
    loop {
        match client.update() {
            Ok(Update::Page { format, width, .. }) => page = Some((format, width, Vec::new())),
            Ok(Update::Strip(strip)) => page.as_mut().unwrap().2.extend(strip),
            Ok(Update::PageDone { lines }) => {
                let (format, width, bytes) = page.take().unwrap();
                pages.push((format, width, lines, bytes));
            }
            Ok(Update::Started) => {}
            Ok(Update::Done) => return (pages, Ok(())),
            Err(e) => return (pages, Err(e)),
        }
    }
}

#[test]
#[ignore = "needs libsane and sane-airscan: tools/sane-test.sh"]
fn a_network_scanner_says_what_it_offers() {
    let s = scanner(&[]);
    use Paper::*;
    let [glass, feeder] = &s.offer.sources[..] else {
        panic!("{:?}", s.offer);
    };
    assert_eq!(
        (glass.source, feeder.source),
        (Source::Glass, Source::Feeder)
    );
    // No mode of one bit: sane-airscan passes on none.
    for from in [glass, feeder] {
        assert!(from.colors.contains(&Color::Color) && from.colors.contains(&Color::Gray));
        assert!(
            !from.colors.contains(&Color::BlackWhite),
            "{:?}",
            from.colors
        );
    }
    // The glass is finer, the feeder longer.
    assert_eq!(glass.resolutions, [100, 200, 300, 600, 1200]);
    assert_eq!(glass.papers, [Full, Letter, A4, A5]);
    assert_eq!(feeder.resolutions, [100, 200, 300, 600]);
    assert_eq!(feeder.papers, [Full, Letter, Legal, A4, A5]);
    assert!(!s.offer.feeder_only);
}

#[test]
#[ignore = "needs libsane and sane-airscan: tools/sane-test.sh"]
fn the_glass_gives_one_page() {
    let mut s = scanner(&[]);
    for (color, format, sample) in [
        (Color::Color, Format::Rgb, 3),
        (Color::Gray, Format::Gray, 1),
    ] {
        let (pages, end) = scanned(&mut s.client, &settings(Source::Glass, color));
        assert_eq!(end, Ok(()));
        let [(got, width, lines, bytes)] = &pages[..] else {
            panic!("{} pages", pages.len());
        };
        assert_eq!((*got, *width, *lines), (format, 850, 1100));
        assert!(bytes[100 * 850 * sample].abs_diff(90) < 4);
        assert!(bytes[900 * 850 * sample].abs_diff(250) < 4);
    }
}

#[test]
#[ignore = "needs libsane and sane-airscan: tools/sane-test.sh"]
fn the_feeder_is_read_until_it_is_empty_and_then_says_so() {
    let mut s = scanner(&["--feeder", "3"]);
    let feeder = settings(Source::Feeder, Color::Color);
    let (pages, end) = scanned(&mut s.client, &feeder);
    assert_eq!((pages.len(), end), (3, Ok(())));
    let (pages, end) = scanned(&mut s.client, &feeder);
    assert!(pages.is_empty());
    assert_eq!(end.unwrap_err().kind(), ErrorKind::NoPaper);
}

#[test]
#[ignore = "needs libsane and sane-airscan: tools/sane-test.sh"]
fn a_jam_keeps_what_came_before_it() {
    let mut s = scanner(&["--feeder", "5", "--jam-after", "2"]);
    let (pages, end) = scanned(&mut s.client, &settings(Source::Feeder, Color::Color));
    assert_eq!(pages.len(), 2);
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Jam);
}

#[test]
#[ignore = "needs libsane and sane-airscan: tools/sane-test.sh"]
fn cancel_reaches_the_scanner_while_its_page_is_being_fetched() {
    for source in [Source::Glass, Source::Feeder] {
        let mut s = scanner(&["--delay", "25"]);
        s.client.scan(&settings(source, Color::Gray)).unwrap();
        // The sheet is told of long before its page has come.
        let asked = Instant::now();
        assert_eq!(s.client.update(), Ok(Update::Started));
        assert!(asked.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_secs(1));
        s.client.stopper().cancel();
        let end = loop {
            match s.client.update() {
                Ok(_) => {}
                Err(end) => break end,
            }
        };
        assert_eq!(end, Failure::Canceled, "{source:?}");
        let deleted = std::fs::read_to_string(s.dir.path().join("deleted")).unwrap_or_default();
        assert!(deleted.contains("DELETE"), "{source:?}");
        // The helper was not killed and goes on.
        assert!(s.client.list().is_ok());
    }
}

#[test]
#[ignore = "needs libsane and sane-airscan: tools/sane-test.sh"]
fn a_scanner_at_another_address_is_not_taken_for_one_that_is_gone() {
    let (mut server, mut client, _dir) = served(&[]);
    let before = Device {
        name: "airscan:e0:Another".into(),
        vendor: "eSCL".into(),
        model: "Paper Mill".into(),
        kind: "ip=127.0.0.2".into(),
    };
    assert_eq!(
        client.open_device(&before).unwrap_err().kind(),
        ErrorKind::Gone
    );
    let _ = server.kill();
    let _ = server.wait();
}

#[test]
#[ignore = "needs libsane and sane-airscan: tools/sane-test.sh"]
fn finish_leaves_a_sheet_that_has_gone_in_to_be_read() {
    let mut s = scanner(&["--delay", "3", "--feeder", "1"]);
    s.client
        .scan(&settings(Source::Feeder, Color::Gray))
        .unwrap();
    assert_eq!(s.client.update(), Ok(Update::Started));
    s.client.stopper().finish();
    let mut pages = 0;
    loop {
        match s.client.update().unwrap() {
            Update::PageDone { .. } => pages += 1,
            Update::Done => break,
            _ => {}
        }
    }
    assert_eq!(pages, 1);
}
