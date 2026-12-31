//! USB scanners as `/sys` shows them: which of them a search has not heard from, and the one
//! reset each of those gets.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use scan_device::Device;
use scan_device::usb::{Plugged, Reset, Roots, numbers, plugged_in};

use crate::kind::{Connection, connection};

/// The backend in the name of a card for a scanner that is plugged in and does not answer.
pub const SILENT: &str = "silent";
/// How long after its reset a scanner that leaves and comes back has not been pulled out: a
/// reset may make it register afresh.
const RENEWING: Duration = Duration::from_secs(3);

/// The made-up machine `SCANNER_USB` names, or this one. A replaced helper means made-up
/// scanners, and then nothing of this machine's is looked at.
pub fn roots() -> Option<Roots> {
    match std::env::var_os("SCANNER_USB").filter(|v| !v.is_empty()) {
        Some(folder) => Some(Roots::under(folder.as_ref())),
        None if std::env::var_os("SCAN_DEVICE").is_some() => None,
        None => Some(Roots::machine()),
    }
}

/// The scanners libsane lists that this user may open.
pub fn scanners(roots: &Roots) -> Vec<Plugged> {
    let all = plugged_in(roots).into_iter();
    all.filter(|p| p.listed && p.open_to_us).collect()
}

/// Which of `plugged` none of `found` is. Where a driver's name does not say which device it
/// means, none can be told to be silent.
pub fn unanswered(plugged: &[Plugged], found: &[Device]) -> Vec<Plugged> {
    let near = || {
        found
            .iter()
            .filter(|d| connection(d) != Some(Connection::Network))
    };
    if near().any(|d| numbers(&d.name).is_none()) {
        return Vec::new();
    }
    let answers = |p: &&Plugged| !near().any(|d| numbers(&d.name) == Some((p.bus, p.device)));
    plugged.iter().filter(answers).cloned().collect()
}

/// What the card of a silent scanner is made from.
pub fn placeholder(scanner: &Plugged) -> Device {
    let model = match scanner.product.as_str() {
        "" => "USB".to_owned(),
        product => product.to_owned(),
    };
    Device {
        name: format!("{SILENT}:libusb:{:03}:{:03}", scanner.bus, scanner.device),
        vendor: scanner.vendor.clone(),
        model,
        kind: String::new(),
    }
}

#[derive(Debug)]
struct Tried {
    /// When it was reset.
    reset: Option<Instant>,
    /// It does not answer, and nobody else has it.
    silent: bool,
    /// When it was found gone.
    gone: Option<Instant>,
}

/// What was done about each silent scanner, by where it is plugged in.
#[derive(Debug, Default)]
pub struct Silent(BTreeMap<String, Tried>);

impl Silent {
    /// Whether this one is still to be seen to: once by itself, and again when the person
    /// asks and it was not reset yet.
    pub fn due(&self, scanner: &Plugged, asked: bool) -> bool {
        match self.0.get(&scanner.port) {
            Some(tried) => asked && tried.reset.is_none(),
            None => true,
        }
    }

    /// What a reset of it came to. One in use is not silent.
    pub fn tried(&mut self, scanner: &Plugged, outcome: Reset) {
        let tried = Tried {
            reset: (outcome == Reset::Done).then(Instant::now),
            silent: outcome != Reset::InUse,
            gone: None,
        };
        self.0.insert(scanner.port.clone(), tried);
    }

    /// Those of `unanswered` whose card says so.
    pub fn cards(&self, unanswered: &[Plugged]) -> Vec<Device> {
        let silent = |p: &&Plugged| self.0.get(&p.port).is_some_and(|t| t.silent);
        unanswered.iter().filter(silent).map(placeholder).collect()
    }

    /// After a search: one that answered may be reset again another time, and so may one that
    /// was pulled out.
    pub fn heard(&mut self, plugged: &[Plugged], unanswered: &[Plugged], now: Instant) {
        let is = |of: &[Plugged], port: &str| of.iter().any(|p| p.port == port);
        self.0.retain(|port, tried| {
            if is(plugged, port) {
                tried.gone = None;
                is(unanswered, port)
            } else {
                !pulled(tried, now)
            }
        });
    }

    /// The one at `port` has gone.
    pub fn went(&mut self, port: &str, now: Instant) {
        if let Some(tried) = self.0.get_mut(port) {
            if pulled(tried, now) {
                self.0.remove(port);
            } else {
                tried.gone = Some(now);
            }
        }
    }
}

/// Whether a scanner that is not there was taken out, and not just renewed by its reset.
fn pulled(tried: &Tried, now: Instant) -> bool {
    tried
        .reset
        .is_none_or(|at| now.duration_since(at) >= RENEWING)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugged(port: &str, device: u32) -> Plugged {
        Plugged {
            port: port.into(),
            bus: 1,
            device,
            listed: true,
            open_to_us: true,
            vendor: "Example".into(),
            product: "S-50".into(),
            interfaces: vec![0],
        }
    }

    fn found(name: &str) -> Device {
        Device {
            name: name.into(),
            ..Device::default()
        }
    }

    #[test]
    fn a_scanner_is_silent_only_when_no_name_can_be_its_own() {
        let two = [plugged("1-1", 4), plugged("1-2", 5)];
        let other = found("airscan:e0:Hall");
        let one = found("epsonds:libusb:001:004");
        assert_eq!(
            unanswered(&two, &[other.clone(), one.clone()]),
            [two[1].clone()]
        );
        assert_eq!(unanswered(&two, std::slice::from_ref(&other)), two);
        // A driver that names no numbers may mean either.
        assert!(unanswered(&two, &[found("pixma:04A91234"), one]).is_empty());
    }

    #[test]
    fn one_reset_until_it_has_answered_or_been_pulled_out() {
        let scanner = plugged("1-2", 5);
        let there = std::slice::from_ref(&scanner);
        let mut silent = Silent::default();
        assert!(silent.due(&scanner, false));
        silent.tried(&scanner, Reset::Done);
        assert!(!silent.due(&scanner, false) && !silent.due(&scanner, true));
        assert_eq!(silent.cards(there)[0].name, "silent:libusb:001:005");
        let now = Instant::now();
        // Gone and back at once, as a reset may do.
        silent.went("1-2", now);
        silent.heard(&[], &[], now);
        silent.heard(there, there, now);
        assert!(!silent.due(&scanner, false));
        silent.went("1-2", now + RENEWING);
        assert!(silent.due(&scanner, false));
        silent.tried(&scanner, Reset::Done);
        silent.heard(there, &[], now);
        assert!(silent.due(&scanner, false));
        assert!(silent.cards(there).is_empty());
    }
}

/// A made-up machine, its news and a helper for it, driven through the engine.
#[cfg(test)]
mod flow {
    use std::fs;
    use std::io::{self, BufReader};
    use std::path::Path;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread;
    use std::time::Duration;

    use scan_device::hotplug::Events;
    use scan_device::proto::{self, Frame, Reply, Request};
    use scan_device::{Client, Device};

    use super::*;
    use crate::engine::{Connect, Engine, Event};
    use crate::store::{Limits, Store};

    struct News(mpsc::Receiver<()>);

    impl Events for News {
        fn wait(&mut self) -> bool {
            self.0.recv().is_ok()
        }
    }

    /// Lists what is plugged into the made-up machine, but for a stuck one, which a reset
    /// helps when `helps` says so.
    fn helper(at: &Path, stuck: Arc<AtomicU32>, resets: Arc<AtomicU32>, helps: bool) -> Connect {
        let roots = Roots::under(at);
        Arc::new(move || {
            let (helper_in, to) = io::pipe()?;
            let (from, mut out) = io::pipe()?;
            let (roots, stuck, resets) = (roots.clone(), stuck.clone(), resets.clone());
            thread::spawn(move || {
                let mut input = BufReader::new(helper_in);
                while let Ok(Some(Frame::Message(request))) = proto::receive::<Request>(&mut input)
                {
                    let reply = match request {
                        Request::Reset { .. } => {
                            resets.fetch_add(1, Ordering::SeqCst);
                            if helps {
                                stuck.store(0, Ordering::SeqCst);
                            }
                            Reply::WasReset(Reset::Done)
                        }
                        Request::List { .. } => Reply::Devices(
                            scanners(&roots)
                                .iter()
                                .filter(|p| p.device != stuck.load(Ordering::SeqCst))
                                .map(|p| Device {
                                    name: format!("epsonds:libusb:{:03}:{:03}", p.bus, p.device),
                                    vendor: "Example".into(),
                                    model: "S-50".into(),
                                    kind: String::new(),
                                })
                                .collect(),
                        ),
                        _ => return,
                    };
                    if proto::send(&mut out, &reply).is_err() {
                        return;
                    }
                }
            });
            Ok(Client::connect(from, to))
        })
    }

    fn plug(at: &Path, number: u32) {
        let device = at.join("sys/1-2");
        fs::create_dir_all(&device).unwrap();
        fs::write(device.join("busnum"), "1\n").unwrap();
        fs::write(device.join("devnum"), format!("{number}\n")).unwrap();
        fs::write(device.join("manufacturer"), "Example\n").unwrap();
        fs::write(device.join("product"), "S-50\n").unwrap();
        fs::create_dir_all(at.join("udev")).unwrap();
        let mark = "E:libsane_matched=yes\n";
        fs::write(at.join(format!("udev/c189:{}", number - 1)), mark).unwrap();
    }

    struct Rig {
        engine: Engine,
        events: mpsc::Receiver<Event>,
        news: mpsc::Sender<()>,
        stuck: Arc<AtomicU32>,
        resets: Arc<AtomicU32>,
        dir: tempfile::TempDir,
    }

    fn rig(helps: bool) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let stuck = Arc::new(AtomicU32::new(0));
        let resets = Arc::new(AtomicU32::new(0));
        let connect = helper(dir.path(), stuck.clone(), resets.clone(), helps);
        let store = Store::open(dir.path().join("kept"), Limits::default()).unwrap();
        let (send, events) = mpsc::channel();
        let engine = Engine::start_with(store, 1, connect, vec!["epsonds".into()], move |e| {
            let _ = send.send(e);
        });
        let (news, heard) = mpsc::channel();
        engine.watch_usb(Roots::under(dir.path()), Box::new(News(heard)));
        Rig {
            engine,
            events,
            news,
            stuck,
            resets,
            dir,
        }
    }

    impl Rig {
        /// The names of the next whole answer, and what was said to be pulled out before it.
        fn answer(&self) -> (Vec<String>, Vec<(u32, u32)>) {
            let mut went = Vec::new();
            loop {
                let event = self.events.recv_timeout(Duration::from_secs(30));
                match event.expect("an event") {
                    Event::Unplugged { gone, .. } => went.extend(gone),
                    Event::Scanners {
                        found, done: true, ..
                    } => {
                        let names = found.unwrap().into_iter().map(|d| d.name).collect();
                        return (names, went);
                    }
                    _ => {}
                }
            }
        }

        fn resets(&self) -> u32 {
            self.resets.load(Ordering::SeqCst)
        }
    }

    #[test]
    fn nothing_is_searched_or_reset_while_a_scan_is_under_way() {
        let rig = rig(true);
        rig.engine.shared.scanning.store(1, Ordering::SeqCst);
        rig.stuck.store(7, Ordering::SeqCst);
        plug(rig.dir.path(), 7);
        rig.news.send(()).unwrap();
        let quiet = rig.events.recv_timeout(Duration::from_secs(2));
        assert!(quiet.is_err());
        assert_eq!(rig.resets(), 0);
        rig.engine.shared.scanning.store(0, Ordering::SeqCst);
        rig.engine.resume_search();
        assert_eq!(rig.answer().0, ["epsonds:libusb:001:007"]);
        assert_eq!(rig.resets(), 1);
    }
}
