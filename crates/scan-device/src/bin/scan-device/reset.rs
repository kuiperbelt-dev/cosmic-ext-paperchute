//! Opening a USB device node and resetting the device, which its user may do without root.

use std::fs::{self, File};
use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use rustix::ioctl::{self, NoArg, Setter, opcode};
use scan_device::usb::Port;

pub struct Node;

fn interface(file: &File, number: u32, claim: bool) -> io::Result<()> {
    const CLAIM: ioctl::Opcode = opcode::read::<u32>(b'U', 15);
    const RELEASE: ioctl::Opcode = opcode::read::<u32>(b'U', 16);
    // Safety: both take a pointer to an unsigned int, which they only read.
    let done = unsafe {
        if claim {
            ioctl::ioctl(file.as_fd(), Setter::<CLAIM, u32>::new(number))
        } else {
            ioctl::ioctl(file.as_fd(), Setter::<RELEASE, u32>::new(number))
        }
    };
    Ok(done?)
}

impl Port for Node {
    fn open_elsewhere(&mut self, node: &Path) -> bool {
        let own = std::process::id().to_string();
        let processes = fs::read_dir("/proc").into_iter().flatten().flatten();
        processes
            .filter(|p| p.file_name() != *own)
            .flat_map(|p| fs::read_dir(p.path().join("fd")).into_iter().flatten())
            .flatten()
            .any(|fd| fs::read_link(fd.path()).is_ok_and(|to| to == node))
    }

    fn reset(&mut self, node: &Path, interfaces: &[u32]) -> io::Result<()> {
        const RESET: ioctl::Opcode = opcode::none(b'U', 20);
        let file = File::options().read(true).write(true).open(node)?;
        // Taken by a program of another user, or by a driver such as the printer's, one of
        // these fails.
        for &number in interfaces {
            interface(&file, number, true)?;
        }
        for &number in interfaces {
            interface(&file, number, false)?;
        }
        // Safety: USBDEVFS_RESET takes no argument.
        unsafe { ioctl::ioctl(file.as_fd(), NoArg::<RESET>::new()) }?;
        Ok(())
    }
}
