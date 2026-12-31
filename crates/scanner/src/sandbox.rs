//! Runs a program that reads an untrusted file: in a bubblewrap sandbox that sees
//! the system's programs and fonts and nothing else (no home, no network, nothing
//! to write to), with limits on processor time and memory, and killed when it
//! takes too long. Without the sandbox nothing runs.

use std::process::Command;
use std::time::Duration;

use scan_core::child;

/// The longest a program may take over one page.
pub const PATIENCE: Duration = Duration::from_secs(60);
const CPU_SECONDS: u32 = 50;
const MEMORY: u64 = 2 * 1024 * 1024 * 1024;
/// Output above this is refused.
const MAX_OUTPUT: u64 = 160 * 1024 * 1024;

/// A command for `program` in the sandbox.
pub fn sandboxed(program: &str, args: &[&str]) -> Command {
    let mut command = Command::new("setsid");
    command.args([
        "bwrap",
        "--unshare-all",
        "--die-with-parent",
        "--clearenv",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/bin",
        "/bin",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--ro-bind-try",
        "/etc/fonts",
        "/etc/fonts",
        "--ro-bind-try",
        "/etc/ld.so.cache",
        "/etc/ld.so.cache",
        "--ro-bind-try",
        "/var/cache/fontconfig",
        "/var/cache/fontconfig",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--remount-ro",
        "/",
        "--",
        "prlimit",
    ]);
    command
        .arg(format!("--cpu={CPU_SECONDS}"))
        .arg(format!("--as={MEMORY}"))
        .args(["--fsize=0", "--core=0", "--", "nice", program])
        .args(args);
    command
}

/// What `command` writes when given `input`, if it ends well and in time.
pub fn run(command: Command, input: &[u8], patience: Duration) -> Option<Vec<u8>> {
    // `setsid` makes a group of its own of the sandbox and all that runs in it.
    child::run(command, input, patience, MAX_OUTPUT, None).ok()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn the_sandbox_sees_no_files_of_ours() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("ours");
        std::fs::write(&file, "private").unwrap();
        let path = file.to_str().unwrap();
        assert_eq!(
            run(sandboxed("cat", &["/usr/bin/true"]), b"", PATIENCE).map(|o| !o.is_empty()),
            Some(true)
        );
        assert_eq!(run(sandboxed("cat", &[path]), b"", PATIENCE), None);
    }

    #[test]
    fn a_program_that_takes_too_long_is_killed() {
        let start = Instant::now();
        let out = run(sandboxed("sleep", &["30"]), b"", Duration::from_millis(300));
        assert_eq!(out, None);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
