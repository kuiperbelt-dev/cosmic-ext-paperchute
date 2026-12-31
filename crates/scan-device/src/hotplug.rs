//! Scanners plugged in and pulled out. The kernel's device manager says when something on the
//! machine changed; what is there now is then read from `/sys`.

use std::io;
use std::os::fd::OwnedFd;
use std::thread;
use std::time::Duration;

use rustix::net::netlink::{KOBJECT_UEVENT, SocketAddrNetlink};
use rustix::net::{AddressFamily, RecvFlags, SocketFlags, SocketType, bind, recv, socket_with};

use crate::usb::Plugged;

/// How often `/sys` is read where there is no news to listen to.
const POLL: Duration = Duration::from_secs(2);

/// Says when to look again.
pub trait Events {
    /// Waits for news; `false` when none will ever come.
    fn wait(&mut self) -> bool;
}

/// What udev says once it has set a device up, its marks and permissions in place.
pub struct Udev(OwnedFd);

impl Udev {
    pub fn listen() -> io::Result<Udev> {
        let socket = socket_with(
            AddressFamily::NETLINK,
            SocketType::DGRAM,
            SocketFlags::CLOEXEC,
            Some(KOBJECT_UEVENT),
        )?;
        // Group 2 is udev's; 1 is the kernel's, which comes before the device is ready.
        bind(&socket, &SocketAddrNetlink::new(0, 2))?;
        Ok(Udev(socket))
    }
}

impl Events for Udev {
    fn wait(&mut self) -> bool {
        let mut message = [0; 64];
        // What it says is not needed; too much at once is news as well.
        match recv(&self.0, &mut message[..], RecvFlags::empty()) {
            Ok(_) | Err(rustix::io::Errno::NOBUFS | rustix::io::Errno::INTR) => true,
            Err(_) => false,
        }
    }
}

/// Looks now and then, where `Udev` cannot be had.
pub struct Every(pub Duration);

impl Events for Every {
    fn wait(&mut self) -> bool {
        thread::sleep(self.0);
        true
    }
}

/// The machine's news, or a look every other second.
pub fn events() -> Box<dyn Events + Send> {
    match Udev::listen() {
        Ok(udev) => Box::new(udev),
        Err(_) => Box::new(Every(POLL)),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub came: Vec<Plugged>,
    pub went: Vec<Plugged>,
    /// How many are there now.
    pub left: usize,
}

/// Calls `changed` each time the scanners that are plugged in are other than before.
/// `before` is what was there at the start.
pub fn follow(
    events: &mut (impl Events + ?Sized),
    mut before: Vec<Plugged>,
    mut read: impl FnMut() -> Vec<Plugged>,
    mut changed: impl FnMut(Change),
) {
    while events.wait() {
        let now = read();
        let same = |a: &Plugged, b: &Plugged| (&a.port, a.device) == (&b.port, b.device);
        let came: Vec<Plugged> = now
            .iter()
            // One whose permissions came late counts as new.
            .filter(|n| {
                !before
                    .iter()
                    .any(|b| same(b, n) && b.open_to_us == n.open_to_us)
            })
            .cloned()
            .collect();
        let went: Vec<Plugged> = before
            .iter()
            .filter(|b| !now.iter().any(|n| same(b, n)))
            .cloned()
            .collect();
        if !came.is_empty() || !went.is_empty() {
            changed(Change {
                came,
                went,
                left: now.len(),
            });
        }
        before = now;
    }
}
