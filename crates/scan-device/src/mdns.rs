//! What is announced on the network, as the machine's mDNS responder knows it, asked of Avahi
//! over D-Bus. A program named in `SCANNER_MDNS_BROWSE` answers in its place, with made-up
//! scanners, printing what `avahi-browse -rpt` would.

use std::ffi::OsStr;
use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub use cosmic_ext_devices::mdns::Service;
use cosmic_ext_devices::mdns::snapshot;

/// How long one search of the network may take.
const PATIENCE: Duration = Duration::from_secs(5);

/// The services announced now of these kinds, in the order of `kinds`. It takes as long as it
/// takes, within limits. Nothing where there is no Avahi to ask.
pub fn heard(kinds: &[&str]) -> Vec<Service> {
    let Some(program) = std::env::var_os("SCANNER_MDNS_BROWSE").filter(|p| !p.is_empty()) else {
        return snapshot(None, kinds, PATIENCE);
    };
    let printed: Option<String> = kinds.iter().map(|kind| run(&program, kind)).collect();
    printed.map_or_else(Vec::new, |printed| read(&printed))
}

/// The resolved services among these lines:
/// `=;interface;protocol;name;service;domain;host;address;port;words`.
pub fn read(printed: &str) -> Vec<Service> {
    printed.lines().filter_map(line).collect()
}

fn line(line: &str) -> Option<Service> {
    let mut fields = line.splitn(10, ';');
    if fields.next()? != "=" {
        return None;
    }
    let name = plain(fields.nth(2)?);
    let kind = fields.next()?.to_owned();
    let host = fields.nth(1)?.to_owned();
    let address = fields.next()?.to_owned();
    let port = fields.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let words = fields.next().unwrap_or_default();
    let words = words.split('"').skip(1).step_by(2);
    let txt = words.filter_map(|w| w.split_once('='));
    Some(Service {
        name,
        kind,
        host,
        address,
        port,
        txt: txt.map(|(k, v)| (k.into(), v.into())).collect(),
        local: false,
    })
}

/// A service's name as written, with `\032` and the like taken for the byte of that number.
fn plain(name: &str) -> String {
    let mut bytes = Vec::with_capacity(name.len());
    let mut rest = name.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let number = after.get(..3).filter(|_| first == b'\\');
        let number = number.and_then(|d| std::str::from_utf8(d).ok()?.parse::<u8>().ok());
        match number {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[3..];
            }
            None => {
                bytes.push(first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// What `program` prints for one service. `None` when the program cannot be run.
fn run(program: &OsStr, kind: &str) -> Option<String> {
    let mut child = Command::new(program)
        .args(["-rpt", kind])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = out.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let until = Instant::now() + PATIENCE;
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < until {
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    Some(reader.join().unwrap_or_default())
}
