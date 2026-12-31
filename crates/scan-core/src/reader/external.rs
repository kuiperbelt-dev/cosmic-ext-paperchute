//! A reader that is a program of its own. It runs at low priority, with a time limit and
//! a bound on what it writes. Where bubblewrap is installed it runs in a sandbox that
//! sees the system, its own folder and the page, and has no network unless its manifest
//! says that it sends pages away.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{Answer, PROTOCOL, Reader, Request};
use crate::child;
use crate::ocr::{OcrError, Word};

/// The longest a reader may take over one page.
const PATIENCE: Duration = Duration::from_secs(120);
/// An answer above this is refused. A dense page takes about a tenth of a megabyte.
const MOST: u64 = 8 * 1024 * 1024;
/// Longest word taken, in bytes.
const LONGEST_WORD: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct External {
    pub name: String,
    /// The folder of its manifest.
    pub folder: PathBuf,
    /// A program and its arguments. A program named with a relative path lies in `folder`.
    pub command: Vec<String>,
    pub sends_pages: bool,
    pub limit: Duration,
    /// Bubblewrap, where it is installed.
    pub sandbox: Option<PathBuf>,
}

#[derive(Serialize)]
struct Asked<'a> {
    version: u32,
    picture: &'a Path,
    dpi: u32,
    languages: &'a [String],
}

#[derive(Deserialize)]
struct Answered {
    version: u32,
    words: Vec<AnsweredWord>,
    #[serde(default)]
    orientation: Option<u8>,
}

#[derive(Deserialize)]
struct AnsweredWord {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    text: String,
    line: u32,
    confidence: f32,
}

/// Where bubblewrap is, if it is.
pub(super) fn bubblewrap() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join("bwrap"))
        .find(|p| p.is_file())
}

impl External {
    pub fn new(name: String, folder: PathBuf, command: Vec<String>, sends_pages: bool) -> External {
        External {
            name,
            folder,
            command,
            sends_pages,
            limit: PATIENCE,
            sandbox: bubblewrap(),
        }
    }

    fn program(&self) -> Option<PathBuf> {
        let first = Path::new(self.command.first()?);
        if first.components().count() == 1 {
            // Looked for on the PATH when started.
            return Some(first.to_path_buf());
        }
        let program = self.folder.join(first);
        program.is_file().then_some(program)
    }

    /// The command that starts the reader, with `page` the folder of the picture.
    fn command(&self, page: &Path) -> Result<Command, OcrError> {
        let program = self.program().ok_or(OcrError::Unavailable)?;
        let mut command = child::held();
        command.env_clear();
        command.env("PATH", "/usr/local/bin:/usr/bin:/bin");
        if let Some(bwrap) = &self.sandbox {
            command.arg(bwrap).arg("--unshare-all");
            if self.sends_pages {
                command.arg("--share-net");
                for file in ["resolv.conf", "hosts", "nsswitch.conf", "ssl"] {
                    let file = Path::new("/etc").join(file);
                    command.arg("--ro-bind-try").arg(&file).arg(&file);
                }
            }
            command.args(["--die-with-parent", "--ro-bind", "/usr", "/usr"]);
            for (to, link) in [("usr/bin", "/bin"), ("usr/sbin", "/sbin")] {
                command.args(["--symlink", to, link]);
            }
            for lib in ["lib", "lib64"] {
                command.args(["--symlink", &format!("usr/{lib}"), &format!("/{lib}")]);
            }
            for system in ["/opt", "/etc/ld.so.cache", "/etc/alternatives"] {
                command.args(["--ro-bind-try", system, system]);
            }
            command.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
            // After the empty /tmp, so that folders under it are still there.
            for folder in [self.folder.as_path(), page] {
                command.arg("--ro-bind").arg(folder).arg(folder);
            }
            command.args(["--remount-ro", "/", "--setenv", "HOME", "/tmp"]);
            command.arg("--chdir").arg(&self.folder).arg("--");
        } else {
            command.env("HOME", page).current_dir(&self.folder);
        }
        command.args(["nice", "-n", "10"]).arg(program);
        command.args(&self.command[1..]);
        Ok(command)
    }
}

impl Reader for External {
    fn read(&self, request: &Request<'_>) -> Result<Answer, OcrError> {
        // Only the person can open the folder, and it goes with the page in it.
        let page = tempfile::tempdir().map_err(|_| OcrError::Unavailable)?;
        let picture = page.path().join("page.png");
        request
            .picture
            .save(&picture)
            .map_err(|_| OcrError::Unavailable)?;
        let asked = serde_json::to_vec(&Asked {
            version: PROTOCOL,
            picture: &picture,
            dpi: request.dpi,
            languages: request.languages,
        })
        .map_err(|_| OcrError::Unavailable)?;
        let out = child::run(
            self.command(page.path())?,
            &asked,
            self.limit,
            MOST,
            request.cancel,
        )?;
        answer(&out, request.picture.dimensions()).ok_or(OcrError::Malformed)
    }

    fn languages(&self) -> Vec<String> {
        vec!["eng".into()]
    }
}

/// The answer, if all of it makes sense for a picture of this size.
fn answer(json: &[u8], (width, height): (u32, u32)) -> Option<Answer> {
    let answered: Answered = serde_json::from_slice(json).ok()?;
    if answered.version != PROTOCOL || answered.orientation.is_some_and(|turn| turn > 3) {
        return None;
    }
    let words = answered
        .words
        .into_iter()
        .filter(|w| !w.text.trim().is_empty())
        .map(|w| {
            let text = w.text.trim();
            let fits = w.left < width
                && w.top < height
                && w.width > 0
                && w.height > 0
                && text.len() <= LONGEST_WORD
                && !text.chars().any(char::is_control)
                && (0.0..=1.0).contains(&w.confidence);
            fits.then(|| Word {
                left: w.left,
                top: w.top,
                // A box worked out from a slanted line may reach a little past the edge.
                width: w.width.min(width - w.left),
                height: w.height.min(height - w.top),
                text: text.to_string(),
                line: (1, 1, w.line),
                confidence: w.confidence,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Answer {
        words,
        orientation: answered.orientation,
    })
}
