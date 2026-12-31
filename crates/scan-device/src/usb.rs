//! A scanner on USB that this user may not open. A driver that is refused lists nothing, so
//! it has to be looked for here: what libsane's device rules mark as a scanner, and whether its
//! node can be written to.

use std::io;
use std::path::{Path, PathBuf};

use rustix::fs::{Access, access};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

/// The machine's three folders that tell of USB devices.
#[derive(Debug, Clone)]
pub struct Roots {
    pub sys: PathBuf,
    pub udev: PathBuf,
    pub nodes: PathBuf,
}

impl Roots {
    pub fn machine() -> Roots {
        Roots {
            sys: "/sys/bus/usb/devices".into(),
            udev: "/run/udev/data".into(),
            nodes: "/dev/bus/usb".into(),
        }
    }

    /// A made-up machine under one folder, for tests and window checks.
    pub fn under(folder: &Path) -> Roots {
        Roots {
            sys: folder.join("sys"),
            udev: folder.join("udev"),
            nodes: folder.join("dev"),
        }
    }

    pub fn node(&self, bus: u32, device: u32) -> PathBuf {
        self.nodes.join(format!("{bus:03}/{device:03}"))
    }
}

/// Makers of scanners, some of whose models libsane's rules do not list: Brother, Canon,
/// Epson, Fujitsu, HP, Plustek, Ricoh and Visioneer.
const MAKERS: &[&str] = &[
    "04f9", "04a9", "1083", "04b8", "04c5", "03f0", "07b3", "05ca", "04a7",
];

/// A USB device that is, or may be, a scanner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plugged {
    /// Where it is plugged in, as `/sys` names it: `1-2`.
    pub port: String,
    pub bus: u32,
    pub device: u32,
    /// libsane's device rules list it. One that is not may be a scanner by its maker.
    pub listed: bool,
    /// This user may open it.
    pub open_to_us: bool,
    pub vendor: String,
    pub product: String,
    /// The numbers of its interfaces.
    pub interfaces: Vec<u32>,
}

/// What is plugged in that is, or may be, a scanner.
pub fn plugged_in(roots: &Roots) -> Vec<Plugged> {
    let entries: Vec<_> = std::fs::read_dir(&roots.sys)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    let read = |of: &Path, file: &str| {
        let text = std::fs::read_to_string(of.join(file)).unwrap_or_default();
        text.trim().to_owned()
    };
    let mut found: Vec<Plugged> = entries
        .iter()
        .filter_map(|entry| {
            let path = entry.path();
            let number = |file| read(&path, file).parse::<u32>().ok();
            // Only a whole device has these; its interfaces do not.
            let (Some(bus @ 1..), Some(device @ 1..)) = (number("busnum"), number("devnum")) else {
                return None;
            };
            // USB devices are character devices of major 189, 128 to a bus.
            let known = roots
                .udev
                .join(format!("c189:{}", (bus - 1) * 128 + device - 1));
            let listed = std::fs::read_to_string(known)
                .is_ok_and(|text| text.lines().any(|l| l == "E:libsane_matched=yes"));
            let port = entry.file_name().to_string_lossy().into_owned();
            let prefix = format!("{port}:");
            let mut interfaces = Vec::new();
            // Of a printer, or of the maker's own kind.
            let mut likely = false;
            for other in &entries {
                let name = other.file_name().to_string_lossy().into_owned();
                let Some(rest) = name.strip_prefix(&prefix) else {
                    continue;
                };
                interfaces.extend(rest.rsplit('.').next().and_then(|n| n.parse::<u32>().ok()));
                let class = read(&other.path(), "bInterfaceClass");
                likely |= class == "07" || class == "ff";
            }
            interfaces.sort_unstable();
            likely &= MAKERS.contains(&read(&path, "idVendor").as_str());
            // Asked without opening it: nothing is sent to the device.
            let open_to_us =
                access(roots.node(bus, device), Access::WRITE_OK) != Err(Errno::ACCESS);
            (listed || likely).then(|| Plugged {
                port,
                bus,
                device,
                listed,
                open_to_us,
                vendor: read(&path, "manufacturer"),
                product: read(&path, "product"),
                interfaces,
            })
        })
        .collect();
    found.sort_by(|a, b| a.port.cmp(&b.port));
    found
}

/// The bus and device numbers in a name such as `driver:libusb:001:004`.
pub fn numbers(sane_name: &str) -> Option<(u32, u32)> {
    let mut numbers = sane_name.split_once("libusb:")?.1.split(':');
    Some((numbers.next()?.parse().ok()?, numbers.next()?.parse().ok()?))
}

/// What opening and resetting a device node takes, so that no test touches a real device.
pub trait Port {
    /// Another program has the node open.
    fn open_elsewhere(&mut self, node: &Path) -> bool;
    /// Claims every interface and resets the device; `ResourceBusy` when one is taken.
    fn reset(&mut self, node: &Path, interfaces: &[u32]) -> io::Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reset {
    Done,
    /// Another program or a kernel driver has it: it is left alone.
    InUse,
    /// Not there, not a scanner libsane knows, or the reset failed.
    Refused,
}

/// Resets the scanner at these numbers, if it is one and nobody has it.
pub fn reset(roots: &Roots, bus: u32, device: u32, port: &mut impl Port) -> Reset {
    let there = plugged_in(roots)
        .into_iter()
        .find(|p| (p.bus, p.device) == (bus, device) && p.listed && p.open_to_us);
    let Some(scanner) = there else {
        return Reset::Refused;
    };
    let node = roots.node(bus, device);
    if port.open_elsewhere(&node) {
        return Reset::InUse;
    }
    match port.reset(&node, &scanner.interfaces) {
        Ok(()) => Reset::Done,
        Err(e) if e.kind() == io::ErrorKind::ResourceBusy => Reset::InUse,
        Err(_) => Reset::Refused,
    }
}

/// Whether a scanner is plugged into this machine that this user may not open.
pub fn denied() -> bool {
    denied_in(&Roots::machine())
}

/// As `denied`, on the machine these folders tell of.
pub fn denied_in(roots: &Roots) -> bool {
    plugged_in(roots).iter().any(|p| p.listed && !p.open_to_us)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// One USB device on bus 1: its number, whether libsane knows it, its node's mode.
    fn machine(number: u32, scanner: bool, mode: u32) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        let device = at.join("sys/1-2");
        fs::create_dir_all(&device).unwrap();
        fs::write(device.join("busnum"), "1\n").unwrap();
        fs::write(device.join("devnum"), format!("{number}\n")).unwrap();
        // An interface of the device, which has no numbers of its own.
        fs::create_dir_all(at.join("sys/1-2:1.0")).unwrap();
        fs::create_dir(at.join("udev")).unwrap();
        let mark = if scanner {
            "E:libsane_matched=yes\n"
        } else {
            ""
        };
        fs::write(
            at.join(format!("udev/c189:{}", number - 1)),
            format!("E:ID_VENDOR=Example\n{mark}"),
        )
        .unwrap();
        fs::create_dir_all(at.join("dev/001")).unwrap();
        let node = at.join(format!("dev/001/{number:03}"));
        fs::write(&node, "").unwrap();
        fs::set_permissions(&node, fs::Permissions::from_mode(mode)).unwrap();
        dir
    }

    struct Made {
        held: bool,
        claimed: bool,
        resets: Vec<Vec<u32>>,
    }

    impl Port for Made {
        fn open_elsewhere(&mut self, _node: &Path) -> bool {
            self.held
        }

        fn reset(&mut self, _node: &Path, interfaces: &[u32]) -> io::Result<()> {
            if self.claimed {
                return Err(io::ErrorKind::ResourceBusy.into());
            }
            self.resets.push(interfaces.to_vec());
            Ok(())
        }
    }

    #[test]
    fn only_a_listed_scanner_that_nobody_has_is_reset() {
        let port = |held, claimed| Made {
            held,
            claimed,
            resets: Vec::new(),
        };
        let asked =
            |dir: &tempfile::TempDir, port: &mut Made| reset(&Roots::under(dir.path()), 1, 7, port);
        let known = machine(7, true, 0o644);
        let mut free = port(false, false);
        assert_eq!(asked(&known, &mut free), Reset::Done);
        assert_eq!(free.resets, [vec![0]]);
        for mut taken in [port(true, false), port(false, true)] {
            assert_eq!(asked(&known, &mut taken), Reset::InUse);
            assert!(taken.resets.is_empty());
        }
        for other in [
            machine(7, false, 0o644),
            machine(7, true, 0o444),
            machine(8, true, 0o644),
        ] {
            let mut free = port(false, false);
            assert_eq!(asked(&other, &mut free), Reset::Refused);
            assert!(free.resets.is_empty());
        }
    }
}
