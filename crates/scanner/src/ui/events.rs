//! What the engine says, the pictures asked of it, and what is said over the pages.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use cosmic::app::Task;
use cosmic::widget::image::Handle;
use scan_core::look::Mode;
use scan_device::Source;

use super::app::{App, Drawer, Message, Note, Picture};
use super::save::Stage;
use super::scanning::Do;
use super::{drawer, pages, stage};
use crate::doc::{Page, PageId};
use crate::engine::{self, SaveFailure, Size, Trouble, Wanted};
use crate::fl;
use crate::store::Full;

const SAY_FOR: Duration = Duration::from_secs(5);
pub const UNDO_FOR: Duration = Duration::from_secs(15);

impl App {
    pub(super) fn ask(&mut self, what: Do) {
        match what {
            Do::Nothing => {}
            Do::Find(reach) => self.engine.find_scanners(reach),
            Do::Look(device) => self.engine.look_at(*device),
            Do::FindAndLook(reach, device) => {
                self.engine.look_at(*device);
                self.engine.find_scanners(reach);
            }
            Do::Scan(job) => self.engine.scan(*job),
            Do::StopLook => self.engine.stop_look(),
            Do::Stop => self.engine.stop_scan(),
            Do::Finish => self.engine.finish_scan(),
        }
    }

    pub(super) fn say(&mut self, words: String, actions: Vec<(String, Message)>) {
        let stay = if actions.is_empty() {
            SAY_FOR
        } else {
            UNDO_FOR
        };
        self.note = Some(Note {
            words,
            actions,
            until: Instant::now() + stay,
            offered: None,
            files: Vec::new(),
        });
    }

    /// Says what was done, with a button that takes it back.
    pub(super) fn say_undo(&mut self, words: String) {
        self.say(
            words,
            vec![(fl!("undo"), Message::Command(crate::keys::Command::Undo))],
        );
        let depth = self.doc.depth();
        if let Some(note) = &mut self.note {
            note.offered = Some(depth);
        }
    }

    /// Files that could not be opened, one after another, are told in one message.
    fn say_unopened(&mut self, trouble: &Trouble, name: String) {
        let mut files = self.note.take().map(|n| n.files).unwrap_or_default();
        files.push(name);
        let words = if files.len() == 1 {
            trouble_words(trouble, false)
        } else {
            several_unopened(&files)
        };
        self.say(words, Vec::new());
        if let Some(note) = &mut self.note {
            // Long enough to read the names.
            note.until = Instant::now() + UNDO_FOR;
            note.files = files;
        }
    }

    /// More pages are here or on their way: after a save they start the next document.
    pub(super) fn begin_document(&mut self) {
        if self.doc.start_new() {
            self.saving.new_document(self.doc.depth());
            self.screen.all = false;
            self.tidy();
            self.say_undo(fl!("toast-new-document"));
        }
    }

    pub(super) fn look_closer(&self, page: &Page) {
        let (file, edit) = (page.file.clone(), page.edit());
        self.engine.look_closer(page.id, file, page.dpi, edit);
    }

    fn follow_stacks(&mut self) {
        if !self.saving.under_way() && self.doc.follow(self.stack) {
            self.say_turned();
        }
    }

    /// Sides of a sheet take edges from each other, and a dead strip is told of.
    fn follow_sheets(&mut self) {
        self.doc.follow_sheets();
        if let Some(inches) = self.doc.strip_to_tell() {
            let words = match inches {
                Some(inches) => fl!("scan-strip", inches = format!("{inches:.1}")),
                None => fl!("scan-strip-some"),
            };
            self.say(words, Vec::new());
        }
    }

    /// A page has turned by itself, some time after it was shown.
    fn say_turned(&mut self) {
        self.say_undo(fl!("toast-turned-upright"));
    }

    /// What was scanned again takes its place, with a way back.
    fn put_again(&mut self, old: PageId) {
        let number = self.doc.number(old);
        let watched = self.screen.watching || self.screen.cursor == Some(old);
        let Some(id) = self.doc.put_again(old) else {
            return;
        };
        if watched {
            self.screen.pick(id);
        }
        self.tidy();
        self.say_undo(match number {
            Some(number) => fl!("toast-scanned-again", number = number),
            None => fl!("toast-scanned-again-aside"),
        });
    }

    pub(super) fn event(&mut self, event: engine::Event) -> Task<Message> {
        use engine::Event::*;
        match event {
            Text(read) => {
                self.read_now.take_if(|(file, _)| *file == read.file);
                self.texts.insert(read.file.clone(), *read);
                self.search();
                self.suggest_name();
            }
            Waiting(ids) => {
                self.heard += ids.len();
                self.room.files_listed(&ids);
                self.begin_document();
                if let Some(name) = self.take_name.take()
                    && !ids.is_empty()
                    && !self.saving.typed
                {
                    (self.saving.name, self.saving.typed) = (name, true);
                }
                for id in ids {
                    self.doc.add(Page::waiting(id));
                }
            }
            Scanners { found, usb, done } => {
                let what = self.scanning.found(found, done);
                self.scanning.set_usb(usb);
                self.ask(what);
            }
            Unplugged { gone, none_left } => self.scanning.unplugged(&gone, none_left),
            Offered(name, offer) => self.scanning.offered(&name, offer),
            Arriving(shown) => {
                if !self.scanning.dropped() {
                    self.scanning.arriving(shown);
                }
            }
            Came(id, shown) => {
                let handle = Handle::from_rgba(shown.width, shown.height, shown.rgba);
                self.came = Some((id, handle));
            }
            Reading(file) => self.read_now = file.map(|f| (f, Instant::now())),
            Announced(all) => self.scanning.announced(all),
            Scanned {
                id,
                file,
                dpi,
                black_white,
                glass,
                brother,
                short,
            } => {
                self.room.kept(id);
                if self.scanning.dropped() {
                    return Task::none();
                }
                let running = self.scanning.told_of().map(|r| &*r);
                let preview = running.and_then(|r| r.preview.clone());
                let glide = running.map(|r| r.glide).unwrap_or_default();
                let look = running.and_then(|r| r.look);
                let again = self.scanning.told_of().is_some_and(|r| r.again().is_some());
                let sheet = self.scanning.sheet_of(id, glass);
                self.scanning.arrived();
                let mode = if black_white {
                    Mode::BlackWhite
                } else {
                    look.unwrap_or(Page::waiting(id).mode)
                };
                let stack = (!glass && !again).then(|| *self.stack.get_or_insert(id));
                let page = Page {
                    stack,
                    file,
                    dpi,
                    mode,
                    sheet,
                    glass,
                    brother,
                    short,
                    ..Page::waiting(id)
                };
                self.held_preview = preview.map(|p| (id, p));
                self.held_glide = Some((id, glide));
                if again {
                    // Shown once the scan has ended well.
                    self.doc.hold_back(page);
                } else {
                    self.begin_document();
                    self.doc.add(page);
                    self.screen.page_arrived(id);
                }
            }
            Connected => self.scanning.connected(),
            SheetStarted => {
                if self.scanning.sheet_started() {
                    self.say(fl!("scan-done-late"), Vec::new());
                }
            }
            NextSheet => self.scanning.next_sheet(),
            ScanEnded(error) => {
                self.engine.resume_search();
                self.stack = None;
                let canceled = self.scanning.canceled_after();
                match self.scanning.ended(error) {
                    Some((old, true)) => self.put_again(old),
                    Some((_, false)) => self.doc.drop_coming(),
                    None => {}
                }
                if let Some(count) = canceled {
                    self.say(fl!("scan-canceled", count = count), Vec::new());
                }
                self.follow_stacks();
                self.follow_sheets();
            }
            Cleaned(id, cleaned) => {
                self.room.settled(id);
                let before = self.shown();
                self.doc.cleaned(id, &cleaned, self.scanning.new_pages());
                // The glass was only read because the feeder was empty, which may be news.
                let from_glass = self.doc.page(id).is_some_and(|p| p.glass && p.blank);
                if from_glass && self.scanning.settings.source != Source::Glass {
                    self.say(fl!("scan-glass-blank"), Vec::new());
                }
                // A page left out as blank hands the screen to one that counts.
                let after = self.shown();
                if before != after {
                    self.screen.gone(&before, &after);
                }
                if let Some(page) = self.doc.page(id).filter(|p| p.looking) {
                    self.look_closer(page);
                }
                self.follow_stacks();
                self.follow_sheets();
                return self.start_motion(id);
            }
            Looked(id, closer) => {
                // A file being written has the pages as they were when it was asked for.
                if self.saving.under_way() {
                    self.doc.arrived(id, |p| p.looking = false);
                } else if self.doc.looked(id, closer) {
                    self.say_turned();
                }
                self.follow_stacks();
            }
            Failed(id) => {
                self.room.settled(id);
                self.doc.failed(id);
                self.tidy();
            }
            Trouble(trouble) => {
                if trouble == engine::Trouble::Store(Full::Limit) {
                    self.room.filled();
                }
                let again = self.scanning.told_of().is_some_and(|r| r.again().is_some());
                match unopened(&trouble) {
                    Some(name) => self.say_unopened(&trouble, name.to_owned()),
                    None => self.say(trouble_words(&trouble, again), Vec::new()),
                }
            }
            Shown(wanted, shown) => {
                let key = (wanted.id, wanted.size);
                let asked = self.asked.contains_key(&key);
                // The first picture of a page comes unasked, while it is cleaned.
                let first = wanted.size == Size::Small && self.doc.page(wanted.id).is_some();
                let mut upload = None;
                if asked || first {
                    if !asked {
                        self.asked.insert(key, (*wanted).clone());
                    }
                    let handle = Handle::from_rgba(shown.width, shown.height, shown.rgba);
                    // A large picture reaches the renderer late: the motion waits for it
                    // with the small one.
                    let moving = |m: &super::motion::Motion| m.id == key.0 && m.edit == wanted.edit;
                    if key.1 == Size::Large && self.motion.as_ref().is_some_and(moving) {
                        let id = key.0;
                        upload = Some(cosmic::iced::runtime::image::allocate(handle.clone()).map(
                            move |held| cosmic::action::app(Message::Uploaded(id, held.ok())),
                        ));
                    }
                    self.pictures.insert(
                        key,
                        Picture {
                            handle,
                            width: shown.width,
                            height: shown.height,
                            wanted: *wanted,
                        },
                    );
                }
                if let Some(upload) = upload {
                    return upload;
                }
            }
            Saving { done, total } => {
                if self.saving.stage.is_some() {
                    self.saving.stage = Some(Stage::Running { done, total });
                }
            }
            Saved(result) => return self.saved(result),
            Canceled => {
                if self.quitting {
                    return self.quit();
                }
                self.saving.stage = None;
                self.say(fl!("toast-canceled"), Vec::new());
            }
        }
        Task::none()
    }

    fn saved(&mut self, result: Result<engine::Written, SaveFailure>) -> Task<Message> {
        if self.quitting {
            return self.quit();
        }
        match result {
            Ok(written) => {
                self.doc.written(&self.writing, self.scanning.sheet_due());
                self.saving.stage = None;
                let first = written.files.first().cloned().unwrap_or_default();
                self.saving.done(first.clone());
                self.saving.files = written.files.len();
                let name = first
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                // The block with the saved file says that it is saved; only what did not go as
                // asked is told over the pages.
                let words = if written.unread > 0 {
                    Some(fl!(
                        "toast-saved-unread",
                        name = name,
                        count = written.unread
                    ))
                } else {
                    written
                        .fell_back
                        .map(|reader| fl!("toast-saved-fallback", name = name, reader = reader))
                };
                self.note = None;
                if let Some(words) = words {
                    self.say(
                        words,
                        vec![
                            (fl!("toast-open"), Message::OpenFile(first.clone())),
                            (fl!("toast-show"), Message::ShowFile(first)),
                        ],
                    );
                }
            }
            // A file of that name has appeared meanwhile: the next free one is taken.
            Err(SaveFailure::Exists) => {
                self.saving.stage = None;
                self.saving.wanted = true;
            }
            Err(failure) => self.saving.stage = Some(Stage::Failed(failure)),
        }
        Task::none()
    }

    /// The pictures the screen needs now.
    fn wanted(&self) -> Vec<Wanted> {
        let want = |page: &Page, size, edit| Wanted {
            id: page.id,
            file: page.file.clone(),
            dpi: page.dpi,
            size,
            edit,
        };
        let ready = self.doc.pages().iter().filter(|p| p.ready);
        let mut wanted: Vec<Wanted> = ready.map(|p| want(p, Size::Small, p.edit())).collect();
        let Some(page) = self
            .screen
            .cursor
            .and_then(|id| self.doc.page(id))
            .filter(|p| p.ready)
        else {
            return wanted;
        };
        if self.screen.cropping {
            wanted.push(want(page, Size::Large, engine::as_scanned()));
            wanted.push(want(page, Size::Zoomed, engine::as_scanned()));
        } else {
            wanted.push(want(page, Size::Large, page.edit()));
            if stage::needs_every_pixel(self, page) {
                wanted.push(want(page, Size::Zoomed, page.edit()));
            }
        }
        if self.open_drawer() == Some(Drawer::Page) {
            for mode in drawer::MODES {
                let mut edit = page.edit();
                edit.look = Page {
                    mode,
                    ..page.clone()
                }
                .look();
                wanted.push(want(page, Size::Preview(mode), edit));
            }
        }
        wanted
    }

    /// The large pictures likely to be asked for next: of the pages beside the one on screen.
    fn ahead(&self) -> Vec<Wanted> {
        let Some(id) = self.screen.cursor else {
            return Vec::new();
        };
        let pages = engine::neighbors(&self.shown(), id)
            .into_iter()
            .filter_map(|id| self.doc.page(id));
        pages
            .filter(|p| p.ready)
            .map(|p| Wanted {
                id: p.id,
                file: p.file.clone(),
                dpi: p.dpi,
                size: Size::Large,
                edit: p.edit(),
            })
            .collect()
    }

    /// Asks for every picture that is wanted or read ahead and not yet asked for, and lets
    /// go of those no longer of use.
    pub(super) fn refresh(&mut self) {
        // A page taken back is read again from its scan.
        let pages: BTreeSet<PageId> = self.doc.pages().iter().map(|p| p.id).collect();
        let gone: Vec<PageId> = self.known.difference(&pages).copied().collect();
        if !gone.is_empty() {
            self.engine.forget(gone);
        }
        self.known = pages;
        let wanted = self.wanted();
        let ahead = self.ahead();
        let needed: std::collections::HashSet<(PageId, Size)> = wanted
            .iter()
            .chain(&ahead)
            .map(|w| (w.id, w.size))
            .collect();
        let doc = &self.doc;
        let still = |key: &(PageId, Size)| {
            needed.contains(key) || (key.1 == Size::Small && doc.page(key.0).is_some())
        };
        self.pictures.retain(|key, _| still(key));
        self.asked.retain(|key, _| still(key));
        for want in wanted {
            let key = (want.id, want.size);
            if self.asked.get(&key) != Some(&want) {
                self.asked.insert(key, want.clone());
                self.engine.want(want);
            }
        }
        for want in ahead {
            let key = (want.id, want.size);
            if self.asked.get(&key) != Some(&want) {
                self.asked.insert(key, want.clone());
                self.engine.want_ahead(want);
            }
        }
        let coming = |id| self.coming(id) > Duration::ZERO;
        if let Some((id, _)) = self.held_preview
            && !coming(id)
            && self.pictures.contains_key(&(id, Size::Large))
        {
            self.held_preview = None;
        }
    }

    /// Selection and screen keep only pages that are still there.
    pub(super) fn tidy(&mut self) {
        let shown = self.shown();
        self.screen.tidy(&shown);
    }

    /// Scrolls the list so that the page on screen is in it.
    pub(super) fn reveal(&self) -> Task<Message> {
        let shown = self.shown();
        let at = self
            .screen
            .cursor
            .and_then(|c| shown.iter().position(|&p| p == c));
        let (offset, view) = self.scrolled;
        let narrow = self.narrow();
        let Some(to) = at.and_then(|at| pages::scrolled_to(at, narrow, offset, view)) else {
            return Task::none();
        };
        let (id, x, y) = if narrow {
            (pages::STRIP, Some(to), None)
        } else {
            (pages::LIST, None, Some(to))
        };
        cosmic::iced::widget::scrollable::scroll_to(
            cosmic::widget::Id::new(id),
            cosmic::iced::widget::scrollable::AbsoluteOffset { x, y },
        )
    }

    /// Logs how long a page took to be on screen at full size. `before` is the page that
    /// was up.
    pub(super) fn time_opening(&mut self, before: Option<PageId>) {
        match self.screen.cursor {
            Some(id) if self.screen.cursor != before => self.opening = Some((id, Instant::now())),
            Some(_) => {}
            None => self.opening = None,
        }
        if let Some((id, since)) = self.opening
            && self.pictures.contains_key(&(id, Size::Large))
        {
            cosmic_ext_log::debug!(
                "page-sharp",
                "Page {id} sharp after {} ms",
                since.elapsed().as_millis()
            );
            self.opening = None;
        }
    }
}

/// The file that could not be opened.
fn unopened(trouble: &Trouble) -> Option<&str> {
    match trouble {
        Trouble::Unreadable(name) | Trouble::Damaged(name) | Trouble::BadPdf(name) => Some(name),
        _ => None,
    }
}

/// Names listed under the count, before the rest are left out.
const NAMED: usize = 6;

fn several_unopened(files: &[String]) -> String {
    let mut words = fl!("trouble-several", count = files.len());
    for name in files.iter().take(NAMED) {
        words.push('\n');
        words.push_str(name);
    }
    if files.len() > NAMED {
        words.push_str("\n…");
    }
    words
}

/// `again` while a page is scanned again, which makes no room: saving or starting over would
/// take the page to be replaced.
fn trouble_words(trouble: &Trouble, again: bool) -> String {
    match trouble {
        Trouble::Unreadable(name) => fl!("trouble-unreadable", name = name.as_str()),
        Trouble::Damaged(name) => fl!("trouble-damaged", name = name.as_str()),
        Trouble::BadPdf(name) => fl!("trouble-pdf", name = name.as_str()),
        Trouble::FirstPageOnly(name) => fl!("trouble-first-page", name = name.as_str()),
        Trouble::TooManyPages => fl!("trouble-too-many"),
        Trouble::Store(Full::Limit) if again => fl!("trouble-limit-again"),
        Trouble::Store(Full::Limit) => fl!("trouble-limit"),
        Trouble::Store(Full::Disk) => fl!("trouble-disk"),
        Trouble::Store(Full::Write) => fl!("trouble-write"),
    }
}
