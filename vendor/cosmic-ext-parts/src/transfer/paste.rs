//! What is on the clipboard, taken as a drop is: the same [`Wants`], the same [`Given`].
//!
//! With the feature `clipboard` the read runs on a thread of its own and gives up on a program that stops handing
//! over. It needs the app's copy of the patched `smithay-clipboard`. Without the feature the toolkit reads, on the
//! window's thread: a program that never answers stops the window, unless the app's copy of the library is the
//! patched one, and a file handed over with its name is not seen, only the picture formats beside it.

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;

use cosmic::iced::Task;
use cosmic::iced::clipboard::mime::AllowedMimeTypes;

use super::{Given, TEXT, Wants};

/// The other names plain text goes by on a clipboard.
const TEXT_ALSO: [&str; 2] = ["UTF8_STRING", "text/plain"];

/// The program that holds the clipboard stopped handing over, and the read was given up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooSlow;

type Answer<M> = Arc<dyn Fn(Result<Given, TooSlow>) -> M + Send + Sync>;

/// Reads the clipboard and answers with what `wants` takes of it, [`Given::Nothing`] where there is nothing.
///
/// Formats are asked for in a drop's order, with one difference: where `wants` takes text and pictures, words win
/// over a picture of the words. [`Wants::not`] is for drags and is not looked at.
pub fn paste<M: Send + 'static>(
    wants: Wants,
    answer: impl Fn(Result<Given, TooSlow>) -> M + Send + Sync + 'static,
) -> Task<M> {
    let reading = Reading::new(wants);
    if reading.left.is_empty() {
        return Task::done(answer(Ok(Given::Nothing)));
    }
    read(reading, Arc::new(answer))
}

/// A paste under way: one format is read at a time until one of them is what was wanted.
#[derive(Clone)]
struct Reading {
    wants: Wants,
    /// The formats not yet read, the most wanted first.
    left: Vec<String>,
    /// What is handed over when nothing better follows.
    weak: Option<Given>,
}

impl Reading {
    fn new(wants: Wants) -> Self {
        let mut left = Vec::new();
        for format in wants.formats(true) {
            if format.starts_with('!') {
                continue;
            }
            left.push(format.to_string());
            if format == TEXT {
                left.extend(TEXT_ALSO.map(String::from));
            }
        }
        Self {
            wants,
            left,
            weak: None,
        }
    }

    /// Takes what came of asking for [`Self::left`]. `None`: ask again.
    fn took(&mut self, got: Option<(Vec<u8>, String)>) -> Option<Given> {
        let end = |weak: &mut Option<Given>| Some(weak.take().unwrap_or(Given::Nothing));
        let Some((bytes, mut mime)) = got else {
            return end(&mut self.weak);
        };
        let asked = self.left.iter().position(|f| match f.strip_suffix(";*") {
            Some(kind) => mime
                .split(';')
                .next()
                .is_some_and(|m| m.trim().eq_ignore_ascii_case(kind)),
            None => *f == mime,
        });
        let Some(at) = asked else {
            return end(&mut self.weak);
        };
        // The library takes the first of these that is offered, so those before this one are not.
        self.left.drain(..=at);
        if TEXT_ALSO.contains(&mime.as_str()) {
            mime = TEXT.to_string();
        }
        if mime == TEXT {
            self.left.retain(|f| !TEXT_ALSO.contains(&f.as_str()));
        }
        let what = self.wants.read(&mime, bytes);
        let weak = match &what {
            // A list of web addresses names no file. What follows it may be the thing itself.
            Given::Links(_) => true,
            // A picture's own web address is not words, and neither is white space.
            Given::Text(text) if self.wants.pictures => {
                let text = text.trim();
                (text.starts_with("http://") || text.starts_with("https://") || text.is_empty())
                    && !text.contains(char::is_whitespace)
            }
            _ => false,
        };
        if weak {
            self.weak.get_or_insert(what);
        } else if what != Given::Nothing {
            return Some(what);
        }
        if self.left.is_empty() {
            return end(&mut self.weak);
        }
        None
    }
}

#[cfg(feature = "clipboard")]
fn read<M: Send + 'static>(reading: Reading, answer: Answer<M>) -> Task<M> {
    let (send, receive) = cosmic::iced::futures::channel::oneshot::channel();
    let asked = reading.clone();
    std::thread::spawn(move || {
        let _ = send.send(elsewhere(asked));
    });
    Task::future(receive).then(move |read| match read {
        Ok(Some(what)) => Task::done(answer(what)),
        // No Wayland clipboard.
        Ok(None) => toolkit(reading.clone(), answer.clone()),
        Err(_) => Task::done(answer(Ok(Given::Nothing))),
    })
}

/// Reads on this thread. `None` where the process has no Wayland clipboard.
#[cfg(feature = "clipboard")]
fn elsewhere(mut reading: Reading) -> Option<Result<Given, TooSlow>> {
    use smithay_clipboard::mime::MimeType;
    loop {
        let formats = reading
            .left
            .iter()
            .map(|f| MimeType::from(Cow::Owned(f.clone())))
            .collect();
        let got = match smithay_clipboard::load_mime_elsewhere(formats)? {
            Ok((bytes, mime)) => Some((bytes, mime.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => return Some(Err(TooSlow)),
            Err(_) => None,
        };
        if let Some(what) = reading.took(got) {
            return Some(Ok(what));
        }
    }
}

#[cfg(not(feature = "clipboard"))]
fn read<M: Send + 'static>(reading: Reading, answer: Answer<M>) -> Task<M> {
    toolkit(reading, answer)
}

thread_local! {
    /// The formats of the read being asked for: the toolkit learns them from a type alone.
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct Got(Vec<u8>, String);

impl AllowedMimeTypes for Got {
    fn allowed() -> Cow<'static, [String]> {
        Cow::Owned(ASKED.with_borrow(Clone::clone))
    }
}

impl TryFrom<(Vec<u8>, String)> for Got {
    type Error = ();

    fn try_from((bytes, mime): (Vec<u8>, String)) -> Result<Self, ()> {
        Ok(Got(bytes, mime))
    }
}

fn toolkit<M: Send + 'static>(reading: Reading, answer: Answer<M>) -> Task<M> {
    ASKED.set(reading.left.clone());
    // The types are taken from `ASKED` here, as the task is made.
    cosmic::iced::clipboard::read_data::<Got>().then(move |got| {
        let mut reading = reading.clone();
        match reading.took(got.map(|Got(bytes, mime)| (bytes, mime))) {
            Some(what) => Task::done(answer(Ok(what))),
            None => toolkit(reading, answer.clone()),
        }
    })
}
