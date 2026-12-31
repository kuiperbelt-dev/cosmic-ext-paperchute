//! The asking side against made-up helpers: one that behaves, and ones that hang, end, or say
//! things that cannot be.

use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use scan_device::client::Patience;
use scan_device::fake::{Script, serve};
use scan_device::proto::{self, Reply};
use scan_device::{Client, ErrorKind, Failure, Format, Settings, Source, Update};

fn faked(script: &str) -> Client {
    let (helper_in, to) = io::pipe().unwrap();
    let (from, helper_out) = io::pipe().unwrap();
    let script = Script::parse(script).unwrap();
    thread::spawn(move || serve(helper_in, helper_out, script));
    Client::connect(from, to)
}

fn feeder() -> Settings {
    Settings {
        source: Source::Feeder,
        dpi: 100,
        ..Settings::default()
    }
}

/// The pages' row counts, and how the scan ended.
fn pages(client: &mut Client) -> (Vec<u32>, Result<(), Failure>) {
    let mut pages = Vec::new();
    loop {
        match client.update() {
            Ok(Update::PageDone { lines }) => pages.push(lines),
            Ok(Update::Done) => return (pages, Ok(())),
            Ok(_) => {}
            Err(e) => return (pages, Err(e)),
        }
    }
}

#[test]
fn a_feeder_hands_over_every_page() {
    let mut client = faked("pages=3");
    let device = client.list().unwrap().remove(0);
    client.open(&device.name).unwrap();
    client.scan(&feeder()).unwrap();
    assert_eq!(pages(&mut client), (vec![1100; 3], Ok(())));
    // The same helper answers the next request.
    client.scan(&feeder()).unwrap();
    let (none, end) = pages(&mut client);
    assert!(none.is_empty());
    assert_eq!(end.unwrap_err().kind(), ErrorKind::NoPaper);
}

#[test]
fn cancel_stops_the_sheet_and_keeps_those_done() {
    let mut client = faked("pages=5,delay-ms=5");
    client.open("fake:0").unwrap();
    client.scan(&feeder()).unwrap();
    let stopper = client.stopper();
    let mut done = 0;
    let end = loop {
        match client.update() {
            Ok(Update::PageDone { .. }) => done += 1,
            Ok(Update::Page { .. }) if done == 1 => stopper.cancel(),
            Ok(Update::Done) => break Ok(()),
            Ok(_) => {}
            Err(e) => break Err(e),
        }
    };
    assert_eq!((done, end), (1, Err(Failure::Canceled)));
    assert!(client.list().is_ok());
}

fn script(dir: &std::path::Path, body: &str) -> PathBuf {
    let path = dir.join("helper");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn short() -> Patience {
    Patience {
        list: Duration::from_millis(300),
        open: Duration::from_millis(300),
        first: Duration::from_millis(300),
        scan: Duration::from_millis(300),
        cancel: Duration::from_millis(200),
    }
}

fn running(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

#[test]
fn a_helper_that_never_answers_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let path = script(dir.path(), "exec sleep 30");
    let mut client = Client::spawn(Command::new("/bin/sh").tap(&path)).unwrap();
    client.patience = short();
    let pid = client.id().unwrap();
    let started = Instant::now();
    assert_eq!(client.list(), Err(Failure::NoAnswer));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!running(pid));
}

/// Running a script through the shell: a file just written cannot always be run by itself
/// while other tests start processes.
trait Tap {
    fn tap(&mut self, script: &std::path::Path) -> Command;
}

impl Tap for Command {
    fn tap(&mut self, script: &std::path::Path) -> Command {
        let mut command = Command::new(self.get_program());
        command.arg(script);
        command
    }
}

#[test]
fn a_cancel_that_is_not_heard_ends_the_helper() {
    let (from, _keep) = io::pipe().unwrap();
    let mut client = Client::connect(from, io::sink());
    client.patience = Patience {
        scan: Duration::from_secs(30),
        ..short()
    };
    client.scan(&feeder()).unwrap();
    client.stopper().cancel();
    let started = Instant::now();
    assert_eq!(client.update(), Err(Failure::NoAnswer));
    assert!(started.elapsed() < Duration::from_secs(5));
}

fn page(format: Format, width: u32, lines: Option<u32>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let reply = Reply::Page {
        format,
        width,
        lines,
        dpi: 100,
    };
    proto::send(&mut bytes, &reply).unwrap();
    bytes
}

/// A client fed by hand, and the frames' other end.
fn fed() -> (Client, io::PipeWriter) {
    let (from, to) = io::pipe().unwrap();
    let mut client = Client::connect(from, io::sink());
    client.patience = Patience {
        first: Duration::from_secs(3),
        ..short()
    };
    client.scan(&feeder()).unwrap();
    (client, to)
}

#[test]
fn a_page_that_is_long_in_coming_is_waited_for() {
    let (mut client, mut to) = fed();
    let helper = thread::spawn(move || {
        // Longer than is allowed between two parts of a page, before the sheet, the page and
        // its first rows.
        let wait = || thread::sleep(Duration::from_millis(600));
        wait();
        proto::send(&mut to, &Reply::Started).unwrap();
        wait();
        to.write_all(&page(Format::Gray, 4, Some(2))).unwrap();
        wait();
        proto::send_strip(&mut to, &[0; 4]).unwrap();
        to
    });
    assert_eq!(client.update(), Ok(Update::Started));
    assert!(matches!(client.update(), Ok(Update::Page { .. })));
    assert!(matches!(client.update(), Ok(Update::Strip(_))));
    // With rows on the way, a silence is the end.
    let started = Instant::now();
    assert_eq!(client.update(), Err(Failure::NoAnswer));
    assert!(started.elapsed() < Duration::from_secs(2));
    helper.join().unwrap();
}
