//! Which backends to ask for scanners, and which of the answers are the same scanner.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::brother;
use crate::proto::Device;

/// The backends asked each on their own, ahead of the rest: network scanners, and the USB ones
/// in common use. Asking all of them in turn takes many seconds.
const USUAL: &[&str] = &[
    "airscan", "escl", "epsonds", "epson2", "pixma", "fujitsu", "canon_dr", "genesys", "hpaio",
    "epjitsu", "avision", "plustek", "snapscan", "kodakaio", "epkowa", "brother4", "brother5",
    "test",
];

/// The backends a `dll.conf` and the files of `dll.d` under `folder` name.
fn named(folder: &Path) -> BTreeSet<String> {
    let extra = std::fs::read_dir(folder.join("dll.d"))
        .into_iter()
        .flatten();
    let files = std::iter::once(folder.join("dll.conf")).chain(extra.flatten().map(|e| e.path()));
    files
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .flat_map(|text| {
            text.lines()
                .filter_map(|l| l.split('#').next()?.split_whitespace().next())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The usual backends that SANE is set up to use.
pub fn usual_in(folder: &Path) -> Vec<String> {
    let named = named(folder);
    let usual = USUAL.iter().filter(|b| named.contains(**b));
    usual.map(|b| b.to_string()).collect()
}

/// As `usual_in`, for this machine's settings of SANE.
pub fn usual() -> Vec<String> {
    let folder = std::env::var_os("SANE_CONFIG_DIR")
        .and_then(|v| std::env::split_paths(&v).find(|p| !p.as_os_str().is_empty()))
        .unwrap_or_else(|| PathBuf::from("/etc/sane.d"));
    let mut usual = usual_in(&folder);
    // Spoken to here, without a driver.
    usual.push(brother::BACKEND.to_owned());
    usual
}

/// The backend of a device name such as `airscan:e0:Name`.
pub fn backend(name: &str) -> &str {
    name.split(':').next().unwrap_or_default()
}

/// The part of a device name that stays from one program to the next: `airscan` numbers its
/// scanners in the order it comes to them, as in `airscan:e0:Name`.
pub fn lasting(name: &str) -> (&str, &str) {
    let (backend, rest) = name.split_once(':').unwrap_or((name, ""));
    let rest = match rest.split_once(':') {
        Some((_, own)) if backend == "airscan" => own,
        _ => rest,
    };
    (backend, rest)
}

/// Where a scanner is on the network, when its name or kind says: `airscan` gives `ip=...` as
/// the kind, `escl` has the address in the name.
pub fn address(device: &Device) -> Option<&str> {
    let in_kind = device
        .kind
        .split([' ', ','])
        .find_map(|word| word.strip_prefix("ip="));
    let in_name = || {
        let (_, url) = device.name.strip_prefix("escl:")?.split_once("://")?;
        let host = url.split('/').next()?;
        // Without the port, and without the brackets of an IPv6 address.
        match host.strip_prefix('[') {
            Some(v6) => v6.split(']').next(),
            None => host.split(':').next(),
        }
    };
    in_kind.or_else(in_name).filter(|a| !a.is_empty())
}

/// The one of `listed` that `wanted` was: an earlier search may have numbered or named it
/// otherwise. `None` also when two could be it and nothing tells them apart; see `moved`.
pub fn again<'a>(wanted: &Device, listed: &'a [Device]) -> Option<&'a Device> {
    let kept = lasting(&wanted.name);
    let at = address(wanted);
    // `airscan` hands its numbers out afresh, so its whole name says nothing.
    let numbered = backend(&wanted.name) == "airscan";
    let exact = listed.iter().find(|d| !numbered && d.name == wanted.name);
    let here = || {
        at.is_some()
            .then(|| listed.iter().filter(|d| address(d) == at))
    };
    let named = || listed.iter().filter(|d| lasting(&d.name) == kept);
    exact
        .or_else(|| here()?.find(|d| lasting(&d.name) == kept))
        .or_else(|| match at {
            // Renamed: of the same model at the same address, and none keeps the old name.
            Some(_) if named().next().is_none() => {
                here()?.find(|d| backend(&d.name) == kept.0 && model(d) == model(wanted))
            }
            Some(_) => named().find(|d| address(d).is_none()),
            None => only(named()),
        })
        // Found directly now and through a driver before, or the other way round.
        .or_else(|| {
            if direct(wanted) {
                through_driver(wanted, listed)
            } else {
                listed.iter().find(|d| direct(d) && one_scanner(d, wanted))
            }
        })
}

/// Whether it is spoken to directly, without a driver.
fn direct(device: &Device) -> bool {
    backend(&device.name) == brother::BACKEND
}

/// Whether `other`, a driver's entry, is the scanner of `direct`: it names the model, as an
/// address may have gone to another scanner, and is at the same address. An address of the
/// other family says nothing either way.
fn one_scanner(direct: &Device, other: &Device) -> bool {
    let same_place = match (address(direct), address(other)) {
        (Some(a), Some(b)) => a == b || a.contains(':') != b.contains(':'),
        _ => false,
    };
    same_place && says_model(direct, other)
}

/// Whether `other`, a driver's entry, names the model of `direct`. The words around it differ
/// from backend to backend, so only the model word, such as `ADS-2800W`, is looked for.
fn says_model(direct: &Device, other: &Device) -> bool {
    let words: Vec<&str> = direct.model.split_whitespace().collect();
    let model = words
        .iter()
        .rfind(|w| w.contains(|c: char| c.is_ascii_digit()))
        .or(words.last());
    let all = format!("{} {}", other.vendor, other.model);
    model.is_some_and(|model| {
        all.split(|c: char| !c.is_alphanumeric() && c != '-')
            .any(|w| w.eq_ignore_ascii_case(model))
    })
}

/// The entry in `listed` for the scanner spoken to directly as `wanted`, the one at its very
/// address before one known by its other address.
pub fn through_driver<'a>(wanted: &Device, listed: &'a [Device]) -> Option<&'a Device> {
    let found = || listed.iter().filter(|d| one_scanner(wanted, d));
    let here = found().find(|d| address(d) == address(wanted));
    here.or_else(|| found().next())
}

/// The one scanner of `wanted`'s name, at an address other than the one it had.
pub fn moved<'a>(wanted: &Device, listed: &'a [Device]) -> Option<&'a Device> {
    // The name of a scanner spoken to directly is its address: its model is what stays.
    if direct(wanted) {
        return only(
            listed
                .iter()
                .filter(|d| direct(d) && d.model.eq_ignore_ascii_case(&wanted.model)),
        );
    }
    let kept = lasting(&wanted.name);
    only(listed.iter().filter(|d| lasting(&d.name) == kept))
}

/// The first of these, when all are at one address: one scanner listed under more numbers.
fn only<'a>(mut these: impl Iterator<Item = &'a Device>) -> Option<&'a Device> {
    let first = these.next()?;
    these
        .all(|d| address(d).is_some() && address(d) == address(first))
        .then_some(first)
}

/// How long a network scanner is looked for: discovery may take seconds to hear one.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    pub most: Duration,
    /// Before one of the same name at another address is taken: the one kept may answer yet.
    pub moved: Duration,
    /// Between two looks at the list.
    pub pause: Duration,
}

impl Default for Patience {
    fn default() -> Patience {
        Patience {
            most: Duration::from_secs(10),
            moved: Duration::from_secs(3),
            pause: Duration::from_millis(500),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Looked<T> {
    Found(T),
    Missing,
    Canceled,
}

/// Opens `wanted`, a scanner of a backend that numbers its scanners afresh in each program,
/// looking again until it is listed. The name it was kept under is never passed on:
/// `sane-airscan` can open another scanner for a name it does not list. `open` gives `None`
/// when the name it was handed is gone again.
pub fn open_listed<T>(
    wanted: &Device,
    patience: Patience,
    canceled: impl Fn() -> bool,
    mut list: impl FnMut() -> Vec<Device>,
    mut open: impl FnMut(&str) -> Option<T>,
) -> Looked<T> {
    let started = Instant::now();
    loop {
        if canceled() {
            return Looked::Canceled;
        }
        let listed = list();
        let now = again(wanted, &listed).or_else(|| {
            let waited = started.elapsed() >= patience.moved;
            waited.then(|| moved(wanted, &listed)).flatten()
        });
        if let Some(opened) = now.and_then(|now| open(&now.name)) {
            return Looked::Found(opened);
        }
        if started.elapsed() >= patience.most {
            return Looked::Missing;
        }
        let next = Instant::now() + patience.pause;
        while Instant::now() < next && !canceled() {
            thread::sleep(Duration::from_millis(20).min(patience.pause));
        }
    }
}

/// What is left of a model's name when what drivers add to it is taken away.
fn model(device: &Device) -> String {
    let all = format!("{} {}", device.vendor, device.model).to_lowercase();
    let plain = all.split(['[', '(']).next().unwrap_or_default();
    let words: BTreeSet<&str> = plain
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|w| !matches!(*w, "" | "escl" | "wsd" | "series" | "noname" | "scanner"))
        .collect();
    words.into_iter().collect::<Vec<_>>().join(" ")
}

/// Which backend is preferred for a scanner that several find: the one spoken to directly,
/// `airscan`, then the others in the order asked, `escl` last.
fn rank(backend: &str) -> (u8, usize, &str) {
    let first = match backend {
        brother::BACKEND => 0,
        "airscan" => 1,
        "escl" => 3,
        _ => 2,
    };
    let usual = USUAL.iter().position(|b| *b == backend);
    (first, usual.unwrap_or(USUAL.len()), backend)
}

/// Whether two answers are about one scanner. Where both say where it is, that decides;
/// else one of a maker and model that two backends find is taken for one.
fn same(a: &Device, b: &Device) -> bool {
    if a.name == b.name {
        return true;
    }
    match (address(a), address(b)) {
        (Some(at), Some(other)) => {
            at == other || (direct(a) && one_scanner(a, b)) || (direct(b) && one_scanner(b, a))
        }
        _ => backend(&a.name) != backend(&b.name) && model(a) == model(b),
    }
}

/// Each scanner once. One found more than once is taken from the preferred backend; two of
/// the same model from one backend, or at two addresses, are two scanners.
pub fn once(found: impl IntoIterator<Item = Device>) -> Vec<Device> {
    let all: Vec<Device> = found.into_iter().collect();
    let mut preferred: Vec<usize> = (0..all.len()).collect();
    preferred.sort_by_key(|&i| rank(backend(&all[i].name)));
    let mut taken: Vec<usize> = Vec::new();
    for i in preferred {
        if taken.iter().all(|&t| !same(&all[t], &all[i])) {
            taken.push(i);
        }
    }
    taken.sort_unstable();
    let mut taken = taken.into_iter().peekable();
    let numbered = all.into_iter().enumerate();
    numbered
        .filter_map(|(i, d)| taken.next_if_eq(&i).map(|_| d))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, vendor: &str, model: &str) -> Device {
        Device {
            name: name.into(),
            vendor: vendor.into(),
            model: model.into(),
            kind: String::new(),
        }
    }

    fn names(found: Vec<Device>) -> Vec<String> {
        once(found).into_iter().map(|d| d.name).collect()
    }

    #[test]
    fn two_scanners_of_one_model_stay_two_and_one_listed_twice_is_one() {
        let found = vec![
            device("airscan:e0:one", "eSCL", "MX-4800"),
            device("airscan:e1:two", "eSCL", "MX-4800"),
            device("airscan:e0:one", "eSCL", "MX-4800"),
        ];
        assert_eq!(names(found), ["airscan:e0:one", "airscan:e1:two"]);
    }

    #[test]
    fn another_scanner_at_its_old_address_is_not_taken_for_a_brother() {
        let at = |name: &str, vendor: &str, model: &str| Device {
            kind: "ip=10.0.0.5".into(),
            ..device(name, vendor, model)
        };
        let direct = at("brother-net:10.0.0.5", "Brother", "ADS-0000X");
        let other = [at("airscan:e0:ET", "eSCL", "EPSON ET-0000 Series")];
        assert_eq!(through_driver(&direct, &other), None);
        assert_eq!(again(&direct, &other), None);
        assert_eq!(again(&other[0], std::slice::from_ref(&direct)), None);
        for named in [
            "Brother ADS-0000X [abc]",
            "BRN_00 ADS-0000X",
            "brother ads-0000x",
        ] {
            let listed = [other[0].clone(), at("airscan:w0:One", "WSD", named)];
            assert_eq!(
                through_driver(&direct, &listed),
                Some(&listed[1]),
                "{named}"
            );
        }
        // Part of a longer model is another model.
        let longer = [at("airscan:e0:B", "eSCL", "Brother ADS-0000XN")];
        assert_eq!(through_driver(&direct, &longer), None);
    }

    #[test]
    fn a_scanner_is_found_again_by_its_address_or_its_name() {
        let at = |name: &str, model: &str, ip: &str| Device {
            kind: format!("ip={ip}"),
            ..device(name, "eSCL", model)
        };
        let listed = [
            at("airscan:e0:Desk", "MX-4800", "10.0.0.5"),
            at("airscan:e1:Hall", "MX-4800", "10.0.0.6"),
        ];
        let found = |wanted| again(&wanted, &listed).map(|d| d.name.as_str());
        assert_eq!(
            found(at("airscan:e0:Hall", "MX-4800", "10.0.0.6")),
            Some("airscan:e1:Hall")
        );
        assert_eq!(
            found(at("airscan:e3:Renamed", "mx-4800", "10.0.0.5")),
            Some("airscan:e0:Desk")
        );
        // A name alone, from before anything was known of it.
        assert_eq!(
            found(device("airscan:e9:Desk", "", "")),
            Some("airscan:e0:Desk")
        );
        assert_eq!(found(at("airscan:e0:Gone", "MX-4800", "10.0.0.7")), None);
        assert_eq!(
            address(&device("escl:https://10.0.0.5:443", "", "")),
            Some("10.0.0.5")
        );
    }

    fn quick(most: u64) -> Patience {
        Patience {
            most: Duration::from_millis(most),
            moved: Duration::from_millis(most / 2),
            pause: Duration::from_millis(5),
        }
    }

    #[test]
    fn only_a_name_the_list_holds_is_opened() {
        let kept = device("airscan:w4:Hall", "eSCL", "XP-9");
        let listed = vec![device("airscan:w1:Hall", "eSCL", "XP-9")];
        let open = |name: &str| Some(name.to_owned());
        let found = open_listed(&kept, quick(40), || false, || listed.clone(), open);
        assert_eq!(found, Looked::Found("airscan:w1:Hall".into()));
        let other = vec![device("airscan:w4:Desk", "eSCL", "MX-4800")];
        let found = open_listed(&kept, quick(40), || false, || other.clone(), open);
        assert_eq!(found, Looked::Missing);
    }

    #[test]
    fn cancel_ends_the_looking_at_once() {
        let kept = device("airscan:e0:Hall", "eSCL", "XP-9");
        let started = Instant::now();
        let asked = || started.elapsed() > Duration::from_millis(30);
        let patience = Patience {
            pause: Duration::from_secs(5),
            ..quick(60_000)
        };
        let found = open_listed(&kept, patience, asked, Vec::new, |_| Some(()));
        assert_eq!(found, Looked::Canceled);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_scanner_listed_under_two_numbers_and_again_by_escl_is_shown_once() {
        let at = |name: &str, vendor: &str, model: &str, ip: &str| Device {
            kind: format!("ip={ip}"),
            ..device(name, vendor, model)
        };
        let found = vec![
            at(
                "airscan:e0:MX-4800",
                "eSCL",
                "EXAMPLE MX-4800 Series",
                "10.0.0.5",
            ),
            at(
                "airscan:e2:MX-4800",
                "eSCL",
                "EXAMPLE MX-4800 Series",
                "10.0.0.5",
            ),
            device("escl:https://10.0.0.5:443", "Example", "MX-4800 Series"),
        ];
        assert_eq!(names(found), ["airscan:e0:MX-4800"]);
        // The address decides, whatever each backend calls it.
        let found = vec![
            device("escl:https://10.0.0.5:443", "", "Flatbed"),
            at("airscan:e0:Hall", "eSCL", "MX-4800", "10.0.0.5"),
        ];
        assert_eq!(names(found), ["airscan:e0:Hall"]);
    }
}
