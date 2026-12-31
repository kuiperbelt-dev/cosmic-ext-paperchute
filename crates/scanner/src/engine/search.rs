//! Looking for scanners, off the scan thread. The usual backends are each asked on their own, at
//! once, and what one finds is handed out as soon as it answers. All the others, which take
//! many seconds, are asked afterwards.

use cosmic_ext_log::{debug, info, warning};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use scan_device::hotplug::{self, Change, Events};
use scan_device::usb::{Reset, Roots, numbers};
use scan_device::{Client, Device, ErrorKind, Failure, search};

use super::usb::{self, Silent};
use super::{Connect, Event, Shared};
use crate::kind;
use crate::kind::{Connection, connection};

/// A scanner just plugged in is not asked before this.
const SETTLE: Duration = Duration::from_millis(500);
/// And one just reset is given this long.
const AFTER_RESET: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct State {
    /// What each usual backend found, and under "" what only a search of all found.
    found: BTreeMap<String, Vec<Device>>,
    /// The helpers that are searching: the backend each asks ("" for all) and its process.
    helpers: Vec<(String, Option<u32>)>,
    running: bool,
    /// The search under way was given up.
    stopped: bool,
    /// Why nothing can be asked.
    broken: bool,
    /// Asked for while a search or a scan was under way, to be done after it.
    queued: Option<Reach>,
    /// What was done about scanners that do not answer.
    silent: Silent,
    /// The cards of those.
    cards: Vec<Device>,
}

#[derive(Default)]
pub(super) struct Finder {
    state: Mutex<State>,
    denied: OnceLock<fn() -> bool>,
    roots: OnceLock<Roots>,
}

impl Finder {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        // Nothing is done under the lock that could leave the state half changed.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn ask_about_usb(&self, denied: fn() -> bool) {
        // Set once, at the start.
        let _ = self.denied.set(denied);
    }

    /// Ends the search under way: nothing more is started, and helpers that only ask the
    /// network are killed. One that may be talking to a USB scanner is left to finish, since
    /// killed half way it can leave the scanner in the middle of an exchange.
    pub(super) fn stop(&self) {
        let mut state = self.state();
        state.stopped = state.running;
        for (backend, id) in &state.helpers {
            let pid = id
                .and_then(|id| i32::try_from(id).ok())
                .and_then(Pid::from_raw);
            if network(backend)
                && let Some(pid) = pid
            {
                let _ = kill_process(pid, Signal::KILL);
            }
        }
    }

    /// Whether a helper is still asking this backend on its own.
    pub(super) fn asking(&self, backend: &str) -> bool {
        self.state().helpers.iter().any(|(b, _)| b == backend)
    }

    fn report(&self, shared: &Shared, done: bool) {
        let state = self.state();
        let found = if state.broken {
            Err(ErrorKind::NoSupport)
        } else {
            let mut all = search::once(state.found.values().flatten().cloned());
            all.extend(state.cards.iter().cloned());
            // A driver that may not open its scanner lists nothing.
            let refused = done && all.is_empty() && self.denied.get().is_some_and(|d| d());
            if refused {
                Err(ErrorKind::AccessDenied)
            } else {
                Ok(all)
            }
        };
        // Sent under the lock, so that an older answer never follows a newer one.
        let devices = found.as_deref().unwrap_or_default();
        let usb = kind::usb_of(Path::new("/sys/bus/usb/devices"), devices);
        (shared.send)(Event::Scanners { found, usb, done });
    }

    /// Runs one helper, unless the search has been given up.
    fn ask<T>(
        &self,
        backend: &str,
        connect: &Connect,
        ask: impl FnOnce(&mut Client) -> Result<T, Failure>,
    ) -> Option<Result<T, ErrorKind>> {
        let (mut client, id) = {
            // Started under the lock, so that `stop` misses none.
            let mut state = self.state();
            if state.stopped {
                return None;
            }
            let Ok(client) = connect() else {
                return Some(Err(ErrorKind::NoSupport));
            };
            let id = client.id();
            state.helpers.push((backend.to_owned(), id));
            (client, id)
        };
        let found = ask(&mut client).map_err(|f| f.kind());
        let mut state = self.state();
        state
            .helpers
            .retain(|(b, h)| (b.as_str(), *h) != (backend, id));
        // What a killed helper failed to say is not news.
        (!(state.stopped && network(backend))).then_some(found)
    }
}

/// Backends that reach their scanners over the network only.
fn network(backend: &str) -> bool {
    matches!(backend, "airscan" | "escl" | "brother-net")
}

/// Which backends a search asks. All of them together take many seconds and ask every device
/// on the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// The usual ones that talk to USB.
    Usb,
    /// The usual ones that reach over the network only.
    Network,
    Usual,
    /// All, when the usual ones found nothing.
    IfNone,
    /// All: the person asked.
    All,
}

impl Reach {
    /// One search that does for both.
    fn and(self, other: Reach) -> Reach {
        use Reach::{All, IfNone, Usual};
        match (self, other) {
            _ if self == other => self,
            (All, _) | (_, All) => All,
            (IfNone, _) | (_, IfNone) => IfNone,
            _ => Usual,
        }
    }

    fn asks(self, backend: &str) -> bool {
        match self {
            Reach::Usb => !network(backend),
            Reach::Network => network(backend),
            _ => true,
        }
    }
}

/// Looks for scanners and reports with `Event::Scanners` as they are found. One asked for
/// while a look or a scan is under way follows it.
pub(super) fn look(shared: Arc<Shared>, connect: Connect, backends: Arc<[String]>, reach: Reach) {
    {
        let mut state = shared.finder.state();
        if state.running || shared.scanning.load(Ordering::SeqCst) > 0 {
            state.queued = Some(state.queued.map_or(reach, |q| q.and(reach)));
            return;
        }
        state.running = true;
        state.stopped = false;
        state.broken = false;
    }
    thread::spawn(move || {
        let mut reach = reach;
        loop {
            search_once(&shared, &connect, &backends, reach);
            let finder = &shared.finder;
            let next = {
                let mut state = finder.state();
                let busy = shared.scanning.load(Ordering::SeqCst) > 0;
                let next = if busy { None } else { state.queued.take() };
                state.running = next.is_some();
                state.stopped &= !state.running;
                next
            };
            // Nothing follows: this is the whole answer.
            finder.report(&shared, next.is_none());
            let Some(next) = next else { return };
            reach = next;
        }
    });
}

/// Does what was put off while a scan was under way.
pub(super) fn resume(shared: Arc<Shared>, connect: Connect, backends: Arc<[String]>) {
    let queued = {
        let mut state = shared.finder.state();
        if state.running {
            return;
        }
        state.queued.take()
    };
    if let Some(reach) = queued {
        look(shared, connect, backends, reach);
    }
}

/// Asks each of `asked` on its own, at once.
fn ask_each(shared: &Shared, connect: &Connect, asked: &[&String]) {
    let started = Instant::now();
    let finder = &shared.finder;
    thread::scope(|threads| {
        for &backend in asked {
            threads.spawn(move || {
                let Some(found) = finder.ask(backend, connect, |c| c.list_of(backend)) else {
                    return;
                };
                let count = found.as_ref().map_or(0, Vec::len);
                debug!(
                    "backend-answered",
                    "{backend}: {count} scanners after {} ms",
                    started.elapsed().as_millis()
                );
                finder
                    .state()
                    .found
                    .insert(backend.clone(), found.unwrap_or_default());
                if count > 0 {
                    finder.report(shared, false);
                }
            });
        }
    });
}

/// Asks all the backends together, for what the usual ones do not find.
fn ask_all(shared: &Shared, connect: &Connect, backends: &[String]) {
    let started = Instant::now();
    let finder = &shared.finder;
    let Some(found) = finder.ask("", connect, Client::list) else {
        return;
    };
    debug!(
        "backends-answered",
        "All backends answered after {} ms",
        started.elapsed().as_millis()
    );
    let mut state = finder.state();
    match found {
        Ok(mut devices) => {
            devices.retain(|d| !backends.iter().any(|b| b == search::backend(&d.name)));
            state.found.insert(String::new(), devices);
        }
        Err(ErrorKind::NoSupport) => {
            if !state.broken {
                warning!(
                    "no-scanner-support",
                    "No scanners can be looked for: the helper or libsane is missing"
                );
            }
            state.broken = true;
        }
        Err(_) => {}
    }
}

fn search_once(shared: &Shared, connect: &Connect, backends: &[String], reach: Reach) {
    let asked: Vec<&String> = backends.iter().filter(|b| reach.asks(b)).collect();
    ask_each(shared, connect, &asked);
    let all = match reach {
        Reach::IfNone => shared.finder.state().found.values().all(Vec::is_empty),
        Reach::All => true,
        _ => false,
    };
    if all {
        ask_all(shared, connect, backends);
    }
    if reach != Reach::Network {
        see_to_silent(shared, connect, backends, &asked, all, reach == Reach::All);
    }
}

/// Resets, once, each scanner that is plugged in and that no driver lists, and asks again.
/// Every backend is asked first, so that none is reset for want of the right one.
fn see_to_silent(
    shared: &Shared,
    connect: &Connect,
    backends: &[String],
    asked: &[&String],
    mut all: bool,
    by_person: bool,
) {
    let finder = &shared.finder;
    let Some(roots) = finder.roots.get() else {
        return;
    };
    let unanswered = || {
        let found: Vec<Device> = finder.state().found.values().flatten().cloned().collect();
        usb::unanswered(&usb::scanners(roots), &found)
    };
    let due = |of: Vec<_>| {
        let state = finder.state();
        of.into_iter()
            .filter(|p| state.silent.due(p, by_person))
            .collect::<Vec<_>>()
    };
    let mut silent = due(unanswered());
    if !silent.is_empty() && !all {
        ask_all(shared, connect, backends);
        all = true;
        silent = due(unanswered());
    }
    let mut reset = false;
    for scanner in &silent {
        // A scan stops the search, and nothing is reset under it.
        let outcome = finder.ask("", connect, |c| c.reset(scanner.bus, scanner.device));
        let Some(outcome) = outcome else { break };
        let outcome = outcome.unwrap_or(Reset::Refused);
        match outcome {
            Reset::Done => info!("scanner-reset", "A scanner that did not answer was reset"),
            _ => warning!(
                "scanner-reset-failed",
                "A scanner that did not answer could not be reset: {outcome:?}"
            ),
        }
        reset |= outcome == Reset::Done;
        finder.state().silent.tried(scanner, outcome);
    }
    if reset {
        thread::sleep(AFTER_RESET);
        ask_each(shared, connect, asked);
        if all && !unanswered().is_empty() {
            ask_all(shared, connect, backends);
        }
    }
    let still = unanswered();
    let mut state = finder.state();
    state
        .silent
        .heard(&usb::scanners(roots), &still, Instant::now());
    state.cards = state.silent.cards(&still);
}

impl Finder {
    /// Forgets what was found of scanners that have been pulled out, and says which went.
    fn pulled(&self, shared: &Shared, change: &Change) {
        let gone: Vec<(u32, u32)> = change.went.iter().map(|p| (p.bus, p.device)).collect();
        // With none left, one whose driver gives no numbers is gone too.
        let none_left = change.left == 0;
        {
            let mut state = self.state();
            for scanner in &change.went {
                state.silent.went(&scanner.port, Instant::now());
            }
            let there = |d: &Device| match numbers(&d.name) {
                Some(at) => !gone.contains(&at),
                None => !none_left || connection(d) == Some(Connection::Network),
            };
            for found in state.found.values_mut() {
                found.retain(there);
            }
            state.cards.retain(there);
        }
        (shared.send)(Event::Unplugged { gone, none_left });
        let done = !self.state().running;
        self.report(shared, done);
    }
}

/// Follows what is plugged in and pulled out, for as long as the program runs.
pub(super) fn watch(
    shared: Arc<Shared>,
    connect: Connect,
    backends: Arc<[String]>,
    roots: Roots,
    mut events: Box<dyn Events + Send>,
) {
    if shared.finder.roots.set(roots.clone()).is_err() {
        return;
    }
    let before = hotplug_now(&roots);
    thread::spawn(move || {
        let changed = |change: Change| {
            debug!(
                "usb-changed",
                "USB scanners: {} came, {} went",
                change.came.len(),
                change.went.len()
            );
            if !change.went.is_empty() {
                shared.finder.pulled(&shared, &change);
            }
            if !change.came.is_empty() {
                thread::sleep(SETTLE);
                look(
                    shared.clone(),
                    connect.clone(),
                    backends.clone(),
                    Reach::Usb,
                );
            }
        };
        hotplug::follow(&mut *events, before, || hotplug_now(&roots), changed);
    });
}

fn hotplug_now(roots: &Roots) -> Vec<scan_device::usb::Plugged> {
    scan_device::usb::plugged_in(roots)
}
