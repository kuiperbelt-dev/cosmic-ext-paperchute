//! What kind of scanner one is, from what it says of itself: what it offers, what it announces
//! on the network and, on USB, how it is powered. It picks the picture. How a feeder takes its
//! sheets is also seen by scanning, which counts only where power and network say nothing.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use scan_device::mdns::{self, Service};
use scan_device::{Device, Offer, Source, search};

use crate::prefs::Art;

/// How a scanner is connected, where its driver's words tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    Usb,
    Network,
}

pub fn connection(device: &Device) -> Option<Connection> {
    let name = device.name.to_ascii_lowercase();
    let local = name.contains("//localhost") || name.contains("//127.");
    if local || name.contains("libusb") || name.contains("usb:") || device.model.contains("(USB)") {
        Some(Connection::Usb)
    } else if name.starts_with("net:")
        || name.starts_with("brother-net:")
        || name.starts_with("airscan:")
        || name.contains("http")
        || device.kind.to_ascii_lowercase().contains("network")
    {
        Some(Connection::Network)
    } else {
        None
    }
}

/// What is known of one scanner. `None` is what nobody has told.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Clues {
    pub glass: Option<bool>,
    pub feeder: bool,
    pub both_sides: bool,
    /// It prints too.
    pub printer: bool,
    pub network: bool,
    /// On USB: whether it has a power supply of its own, or runs from the cable.
    pub own_power: Option<bool>,
}

/// The kind of picture for these clues, or `None` when they say nothing. `before` is the
/// picture it had, which holds what a scan or an announcement taught.
pub fn art(clues: &Clues, before: Option<Art>) -> Option<Art> {
    if clues.glass != Some(false) && (clues.printer || before == Some(Art::AllInOne)) {
        return Some(Art::AllInOne);
    }
    Some(match clues.glass? {
        true if clues.feeder => Art::Both,
        true => Art::Glass,
        false => match clues.own_power {
            Some(true) => Art::Stack,
            Some(false) => Art::Sheet,
            None if clues.network => Art::Stack,
            None => before.filter(|a| *a == Art::Stack).unwrap_or(Art::Sheet),
        },
    })
}

/// What one scanner announces over mDNS.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Announced {
    pub name: String,
    pub address: String,
    pub glass: bool,
    pub feeder: bool,
    pub both_sides: bool,
    /// The same machine announces a printer that scans.
    pub printer: bool,
}

/// The mDNS services that tell something of a scanner.
const SERVICES: [&str; 3] = ["_uscan._tcp", "_uscans._tcp", "_ipp._tcp"];

/// The scanners among what is announced of the services, taken together.
pub fn announced(records: &[Service]) -> Vec<Announced> {
    let prints = |of: &Service| {
        records.iter().any(|r| {
            r.kind == "_ipp._tcp"
                && r.value("Scan") == Some("T")
                && match (r.value("UUID"), of.value("UUID")) {
                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                    _ => r.address == of.address,
                }
        })
    };
    let scanners = records.iter().filter(|r| r.kind.starts_with("_uscan"));
    let mut found: Vec<Announced> = Vec::new();
    for record in scanners {
        let from: Vec<&str> = record.value("is").unwrap_or_default().split(',').collect();
        let one = Announced {
            name: record.name.clone(),
            address: record.address.clone(),
            glass: from.contains(&"platen"),
            feeder: from.contains(&"adf"),
            both_sides: record.value("duplex") == Some("T"),
            printer: prints(record),
        };
        if !found.contains(&one) {
            found.push(one);
        }
    }
    found
}

/// Which announcement is this scanner's: by its address where `airscan` gives one, else by name.
pub fn of<'a>(device: &Device, all: &'a [Announced]) -> Option<&'a Announced> {
    let address = search::address(device);
    all.iter()
        .find(|a| address == Some(a.address.as_str()))
        .or_else(|| {
            let named = |a: &&Announced| a.name == device.model || device.name.ends_with(&a.name);
            all.iter().find(named)
        })
}

/// How a USB device is made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Usb {
    pub own_power: bool,
    /// It has a printer interface.
    pub printer: bool,
}

/// What `/sys/bus/usb/devices`, given as `root`, says of the device a name like
/// `driver:libusb:001:004` points at.
pub fn usb(root: &Path, sane_name: &str) -> Option<Usb> {
    let mut numbers = sane_name.split_once("libusb:")?.1.split(':');
    let bus: u32 = numbers.next()?.parse().ok()?;
    let device: u32 = numbers.next()?.parse().ok()?;
    let read =
        |of: &Path, file: &str| Some(fs::read_to_string(of.join(file)).ok()?.trim().to_owned());
    let entries: Vec<_> = fs::read_dir(root).ok()?.flatten().collect();
    let whole = entries.iter().find(|e| {
        let number = |file| read(&e.path(), file)?.parse::<u32>().ok();
        number("busnum") == Some(bus) && number("devnum") == Some(device)
    })?;
    let attributes = u8::from_str_radix(&read(&whole.path(), "bmAttributes")?, 16).ok()?;
    let interfaces = format!("{}:", whole.file_name().to_string_lossy());
    let printer = entries.iter().any(|e| {
        e.file_name().to_string_lossy().starts_with(&interfaces)
            && read(&e.path(), "bInterfaceClass").as_deref() == Some("07")
    });
    Some(Usb {
        own_power: attributes & 0x40 != 0,
        printer,
    })
}

/// The same for every one of `devices` that is on USB, by SANE's name for it. A device's
/// numbers change when it is plugged in again, and reading them can wait for one that is busy.
pub fn usb_of(root: &Path, devices: &[Device]) -> BTreeMap<String, Usb> {
    let read = |d: &Device| Some((d.name.clone(), usb(root, &d.name)?));
    devices.iter().filter_map(read).collect()
}

/// What to know of a listed scanner from where it is and what is announced, before it is opened.
pub fn clues(device: &Device, offer: Option<&Offer>, all: &[Announced], usb: Option<Usb>) -> Clues {
    let said = of(device, all);
    let from = |s: Source| offer.is_some_and(|o| o.source(s).is_some());
    // Only Brothers with a feeder and no glass are spoken to directly.
    let fed = device.name.starts_with("brother-net:");
    Clues {
        glass: match offer {
            Some(_) => Some(from(Source::Glass)),
            None => said.map(|a| a.glass).or(fed.then_some(false)),
        },
        feeder: fed
            || from(Source::Feeder)
            || from(Source::BothSides)
            || said.is_some_and(|a| a.feeder),
        both_sides: from(Source::BothSides) || said.is_some_and(|a| a.both_sides),
        printer: said.is_some_and(|a| a.printer) || usb.is_some_and(|u| u.printer),
        network: match connection(device) {
            Some(by) => by == Connection::Network,
            None => said.is_some(),
        },
        own_power: usb.map(|u| u.own_power),
    }
}

/// Asks the machine's mDNS responder what is announced. It takes as long as it takes, so it is
/// called from a thread of its own.
pub fn browse() -> Vec<Announced> {
    let made_up = std::env::var_os("SCANNER_MDNS_BROWSE").is_some_and(|p| !p.is_empty());
    // A replaced scanner helper means made-up scanners, and nothing is asked of the network.
    if !made_up && std::env::var_os("SCAN_DEVICE").is_some() {
        return Vec::new();
    }
    announced(&mdns::heard(&SERVICES))
}
