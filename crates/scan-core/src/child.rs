//! Runs a program with something on its input and takes what it writes, within a time
//! limit and up to a size. Used for every program that is handed a page or a file
//! from outside.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    NotStarted,
    TimedOut,
    /// The exit code, or -1 after a signal.
    Failed(i32),
    TooMuch,
    Canceled,
}

/// The most memory each process of a text reader may hold.
pub const READER_MEMORY: u64 = 3 << 29;

/// The start of a command for a text reader: a process group of its own, as `run` asks,
/// and no more than `READER_MEMORY`.
pub fn held() -> Command {
    let mut command = Command::new("setsid");
    command.args(["prlimit", &format!("--data={READER_MEMORY}"), "--"]);
    command
}

/// What `command` writes when given `input`, if it ends well, in time and writes no more
/// than `most` bytes, and until `cancel` is set. The command has to make a process group of its own (`setsid`),
/// which is killed with all that is in it when the program ends or takes too long.
pub fn run(
    mut command: Command,
    input: &[u8],
    patience: Duration,
    most: u64,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<u8>, Ended> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // Never kept: it may hold the words on the page.
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Ended::NotStarted)?;
    let mut stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");
    let group = Pid::from_raw(child.id() as i32);
    let kill = || {
        if let Some(group) = group {
            let _ = kill_process_group(group, Signal::KILL);
        }
    };
    thread::scope(|scope| {
        // The program may stop reading early, which ends the writing with an error.
        scope.spawn(move || stdin.write_all(input));
        let output = scope.spawn(move || {
            let mut all = Vec::new();
            stdout
                .take(most + 1)
                .read_to_end(&mut all)
                .map(|_| all)
                .unwrap_or_default()
        });
        let until = Instant::now() + patience;
        let canceled = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < until && !canceled() => {
                    thread::sleep(Duration::from_millis(10))
                }
                _ => {
                    // Killing the child alone leaves what it started running.
                    let _ = child.kill();
                    kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        // Whatever it left behind would hold the output open.
        kill();
        let output = output.join().unwrap_or_default();
        match status {
            None if canceled() => Err(Ended::Canceled),
            _ if output.len() as u64 > most => Err(Ended::TooMuch),
            None => Err(Ended::TimedOut),
            Some(status) if !status.success() => Err(Ended::Failed(status.code().unwrap_or(-1))),
            Some(_) => Ok(output),
        }
    })
}
