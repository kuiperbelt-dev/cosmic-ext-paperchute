//! What is pressed: it changes the document and what is on screen.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

use cosmic::app::Task;
use cosmic::iced::core::keyboard::{Key, Modifiers, key::Named};
use cosmic::iced::widget::operation;
use cosmic::widget::Id;
use scan_core::geom::Point;

use super::app::{App, Drawer, Message, ZOOMS};
use super::corners::{self, Corner, Press};
use super::find;
use super::save::{self, QUALITIES, Stage};
use super::scanning::{Again, Choice, Do, first_press};
use crate::doc::{Document, PageId};
use crate::engine::{SaveJob, SavePage};
use crate::keys::{self, Command};
use crate::output::{self, Format};
use crate::prefs::Kind;
use crate::screen::{Back, Screen};
use crate::{fl, input};

impl App {
    fn scanner(&mut self, choice: Choice) {
        let idle = self.scanning.idle();
        let what = self.scanning.choice(choice, self.doc.held());
        if matches!(what, Do::Scan(_)) {
            // What is saved makes way at once, not when the first page is in.
            self.begin_document();
            self.make_room(idle);
            self.screen.watch();
        }
        self.ask(what);
    }

    fn click(&mut self, id: PageId) {
        if self.modifiers.control() {
            self.screen.toggle_pick(id);
        } else if self.modifiers.shift() {
            let shown = self.shown();
            self.screen.extend_to(&shown, id);
        } else if !self.screen.selected.contains(&id) {
            self.screen.pick(id);
        } else {
            // One of several: they may be dragged together.
            self.screen.cursor = Some(id);
        }
    }

    fn walk(&mut self, by: isize, extend: bool) {
        let (shown, feeding) = (self.shown(), self.feeding());
        self.screen.walk(&shown, by, extend, feeding);
    }

    /// Pages in a row of the list, which up and down step over.
    fn columns(&self) -> isize {
        if self.narrow() { 1 } else { 2 }
    }

    fn delete(&mut self, ids: BTreeSet<PageId>) {
        let shown = self.shown();
        let number = ids.first().and_then(|&id| self.doc.number(id));
        // While the message of a deletion is still up, the next one belongs to it.
        let join = self
            .note
            .as_ref()
            .is_some_and(|n| n.offered == Some(self.doc.depth()));
        let Some(taken) = self.doc.delete_in_a_row(&ids, join) else {
            return;
        };
        let left = self.shown();
        self.screen.gone(&shown, &left);
        let words = match (taken, number) {
            (1, Some(number)) => fl!("toast-deleted", number = number),
            (1, None) => fl!("toast-deleted-aside"),
            (count, _) => fl!("toast-deleted-several", count = count),
        };
        self.say_undo(words);
    }

    /// A clean slate: any scan is given up, and the pages and the typed name go.
    fn start_over(&mut self) {
        let stop = self.scanning.abandon();
        self.ask(stop);
        self.screen = Screen::default();
        self.held_preview = None;
        if self.drawer == Some(Drawer::Page) {
            self.drawer = None;
        }
        self.doc.drop_coming();
        if self.doc.start_over() {
            self.saving.new_document(self.doc.depth());
            self.say_undo(fl!("toast-discarded"));
        }
    }

    /// Scans the sheet of the page on screen once more.
    fn scan_again(&mut self) {
        let Some(page) = self.targets().first().and_then(|&id| self.doc.page(id)) else {
            return;
        };
        let again = Again {
            page: page.id,
            number: self.doc.number(page.id),
            both: page.sheet.is_some(),
            glass: page.glass,
        };
        let what = self.scanning.start_again(again, self.doc.held());
        self.screen.watch();
        self.ask(what);
    }

    /// Saving ends the wait for a next sheet, as Done does.
    fn end_wait(&mut self) {
        self.saving.open = false;
        let what = self.scanning.end_wait();
        self.ask(what);
    }

    fn leave_out(&mut self, id: PageId) {
        let shown = self.shown();
        let number = self.doc.number(id).unwrap_or(1);
        if !self.doc.set_aside(&[id].into(), true) {
            return;
        }
        let left = self.shown();
        self.screen.gone(&shown, &left);
        self.say_undo(fl!("toast-left-out", number = number));
    }

    fn step_zoom(&mut self, by: isize) {
        let now = self.zoom.and_then(|z| ZOOMS.iter().position(|&s| s == z));
        let at = match now {
            Some(at) => at.saturating_add_signed(by).min(ZOOMS.len() - 1),
            None => 1,
        };
        self.zoom = Some(ZOOMS[at]);
    }

    fn command(&mut self, command: Command) -> Task<Message> {
        use Command::*;
        if self.saving.failure().is_some() {
            return Task::none();
        }
        let moves = matches!(
            command,
            Left | Right | Up | Down | First | Last | StepLeft | StepRight | Pick
        );
        if !moves && !self.enabled(command) {
            return Task::none();
        }
        match command {
            Add => return self.choose_files(),
            Scan => self.scanner(Choice::Start),
            // Written by `update`, at once unless the scan waited for is still ending.
            // The file is there already: a second one would hold the same pages.
            Save if self.saved_file().is_some() => {}
            Save => {
                self.end_wait();
                self.saving.wanted = true;
            }
            SaveAs => {
                self.end_wait();
                return self.save_as();
            }
            ShowFolder => {
                if let Some(file) = self.saved_file() {
                    show(file.to_path_buf());
                }
            }
            StartOver => self.start_over(),
            ScanAgain => self.scan_again(),
            Close => return self.quit(),
            Undo => {
                self.saving.undone(self.doc.depth());
                self.doc.undo();
                self.note = None;
                self.tidy();
            }
            Find => {
                self.screen.cropping = false;
                self.find.get_or_insert_default();
                self.search();
                let field = cosmic::widget::Id::new(find::FIELD);
                return Task::batch([
                    cosmic::widget::text_input::focus(field.clone()),
                    cosmic::widget::text_input::select_all(field),
                ]);
            }
            Copy => {
                if let Some(text) = self.copied_text() {
                    return cosmic::iced::clipboard::write(text);
                }
            }
            CopyAll => match self.all_text() {
                Some(text) => return cosmic::iced::clipboard::write(text),
                None => self.say(fl!("find-reading"), Vec::new()),
            },
            SelectAll => {
                let shown = self.shown();
                self.screen.select_all(&shown);
            }
            RotateLeft => {
                self.doc.rotate(&self.targets(), 3);
            }
            RotateRight => {
                self.doc.rotate(&self.targets(), 1);
            }
            Earlier | Later => {
                let ids = self.targets();
                self.doc.shift(&ids, command == Later, self.show_blank);
            }
            SwapSides => {
                self.doc.swap_sides();
            }
            Reverse => {
                self.doc.reverse();
            }
            Corners => {
                if let Some(id) = self.screen.cursor {
                    self.doc.crop_checked(id);
                }
                self.screen.crop();
                self.corners = corners::Editor::default();
            }
            Delete => self.delete(self.targets()),
            ZoomIn => self.step_zoom(1),
            ZoomOut => self.step_zoom(-1),
            ZoomFit => self.zoom = None,
            ShowBlank => {
                self.show_blank = !self.show_blank;
                self.tidy();
            }
            Shortcuts => self.toggle(Drawer::Shortcuts),
            ScanSettings => self.toggle(Drawer::Settings),
            Scanners => self.toggle(Drawer::Scanners),
            About => self.toggle(Drawer::About),
            Look(mode) => {
                self.doc.set_mode(&self.look_targets(), mode);
            }
            First => self.walk(isize::MIN / 2, false),
            Last => self.walk(isize::MAX / 2, false),
            Left => self.walk(-1, false),
            Right => self.walk(1, false),
            ExtendLeft => self.walk(-1, true),
            ExtendRight => self.walk(1, true),
            Up => self.walk(-self.columns(), false),
            ExtendUp => self.walk(-self.columns(), true),
            Down => self.walk(self.columns(), false),
            ExtendDown => self.walk(self.columns(), true),
            StepLeft | StepRight => {
                let shown = self.shown();
                let by = if command == StepLeft { -1 } else { 1 };
                self.screen.step(&shown, by);
            }
            Pick => self.screen.toggle_here(),
        }
        Task::none()
    }

    fn toggle(&mut self, drawer: Drawer) {
        if self.open_drawer() == Some(drawer) {
            self.drawer = None;
        } else {
            self.drawer = Some(drawer);
        }
    }

    fn choose_files(&self) -> Task<Message> {
        cosmic::task::future(async {
            use cosmic::dialog::file_chooser;
            let mut filter = file_chooser::FileFilter::new(&fl!("chooser-filter"));
            for ending in input::EXTENSIONS {
                filter = filter
                    .glob(&format!("*.{ending}"))
                    .glob(&format!("*.{}", ending.to_uppercase()));
            }
            let chosen = file_chooser::open::Dialog::new()
                .title(fl!("chooser-title"))
                .filter(filter)
                .open_files()
                .await;
            let files = match chosen {
                Ok(chosen) => chosen
                    .urls()
                    .iter()
                    .filter_map(|u| u.to_file_path().ok())
                    .collect(),
                Err(e) => {
                    match e {
                        file_chooser::Error::Cancelled => {
                            cosmic_ext_log::debug!("chooser-canceled", "No files were chosen");
                        }
                        _ => cosmic_ext_log::warning!("chooser-failed", "The file chooser failed"),
                    }
                    Vec::new()
                }
            };
            Message::Chosen(files)
        })
    }

    fn choose_folder(&self, then: fn(Option<PathBuf>) -> Message) -> Task<Message> {
        cosmic::task::future(async move {
            use cosmic::dialog::file_chooser;
            let chosen = file_chooser::open::Dialog::new()
                .title(fl!("save-folder"))
                .open_folder()
                .await;
            then(chosen.ok().and_then(|r| r.url().to_file_path().ok()))
        })
    }

    fn save_as(&self) -> Task<Message> {
        let folder = self.saving.folder.clone();
        let name = format!("{}.{}", self.file_name(), self.saving.format.extension());
        cosmic::task::future(async move {
            use cosmic::dialog::file_chooser;
            let chosen = file_chooser::save::Dialog::new()
                .title(fl!("save-title"))
                .directory(folder)
                .file_name(name)
                .save_file()
                .await;
            let path = chosen
                .ok()
                .and_then(|r| r.url().and_then(|u| u.to_file_path().ok()));
            Message::SaveTo(path)
        })
    }

    /// The name the next save starts from.
    pub(super) fn file_name(&self) -> String {
        let format = self.saving.format;
        output::clean_name(&self.saving.name, format).unwrap_or_else(save::default_name)
    }

    /// Writes the document under the first name from the one given that is free.
    pub(super) fn start_save(&mut self) {
        let pages: Vec<SavePage> = self
            .doc
            .kept()
            .into_iter()
            .map(|p| SavePage {
                file: p.file.clone(),
                dpi: p.dpi,
                edit: p.edit(),
            })
            .collect();
        if pages.is_empty() {
            self.saving.stage = None;
            return;
        }
        let total = pages.len();
        let (format, folder) = (self.saving.format, self.saving.folder.clone());
        let job = SaveJob {
            name: self.file_name(),
            pages,
            format,
            folder,
            replace: false,
            reader: self.readers.chosen(),
            quality: QUALITIES[self.saving.quality.min(2)],
        };
        self.saving.ask(&job.name);
        self.saving.stage = Some(Stage::Running { done: 0, total });
        self.writing = self.doc.to_write();
        self.engine.save(job);
    }

    fn save_to(&mut self, path: PathBuf) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let (Some(folder), Some(name)) = (path.parent(), name) else {
            return;
        };
        self.saving.choose(folder, &name);
        // Written by `update`, at once unless a page is still on its way.
        self.saving.wanted = true;
    }

    fn escape(&mut self) -> Task<Message> {
        if std::mem::take(&mut self.saving.open) {
            return Task::none();
        }
        if self.saving.failure().is_some() {
            return self.handle(Message::SaveClose);
        }
        if self.readers.asking() {
            return self.handle(Message::ReaderAnswer(false));
        }
        // The page being dragged goes back when it is let go.
        if std::mem::take(&mut self.held) {
            self.canceled = true;
            return Task::none();
        }
        // Escape empties the search field, and a second one closes it.
        if let Some(find) = &mut self.find {
            if find.query.is_empty() {
                self.find = None;
            } else {
                find.query.clear();
                self.search();
            }
            return Task::none();
        }
        if self.marked_text().is_some() {
            self.marked = None;
            return Task::none();
        }
        match self.screen.back(self.drawer.is_some()) {
            Some(Back::Drawer) => self.drawer = None,
            Some(Back::Crop | Back::Selection) => {}
            None if self.saving.running() => return self.handle(Message::SaveClose),
            None if self.scanning.running.is_some() => self.scanner(Choice::Stop),
            None => {}
        }
        Task::none()
    }

    /// A key was pressed. Where the name field is on screen, it is asked first whether it has
    /// the keyboard.
    fn pressed(&self, key: Key, modifiers: Modifiers, captured: bool) -> Task<Message> {
        let press = move |in_name| Message::KeyFor {
            key: key.clone(),
            modifiers,
            captured,
            in_name,
        };
        // A field that is not on screen cannot be asked, and would leave the key unheard.
        let field = !self.doc.pages().is_empty() && save::has_name_field(self);
        // Under a dialog the name field cannot be asked, and would leave the key unheard.
        if self.saving.failure().is_none() && self.find.is_some() {
            // The search field takes keys as the name field does.
            let again = press.clone();
            operation::is_focused(Id::new(find::FIELD)).then(move |in_find| {
                if in_find || !field {
                    cosmic::task::message(again(in_find))
                } else {
                    let press = again.clone();
                    operation::is_focused(Id::new(save::NAME))
                        .map(move |in_name| cosmic::Action::App(press(in_name)))
                }
            })
        } else if field && self.saving.failure().is_none() {
            operation::is_focused(Id::new(save::NAME))
                .map(move |in_name| cosmic::Action::App(press(in_name)))
        } else {
            cosmic::task::message(press(false))
        }
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) -> Task<Message> {
        if key == Key::Named(Named::Escape) {
            return self.escape();
        }
        if key == Key::Named(Named::Enter)
            && modifiers.is_empty()
            && let Some(Stage::Failed(failure)) = &self.saving.stage
        {
            let action = save::main_action(failure);
            return self.handle(action);
        }
        if self.screen.cropping
            && let Some(id) = self.screen.cursor
            && let Some(press) = corners::press(&key, modifiers, self.saving.failure().is_some())
        {
            match press {
                Press::Nudge(x, y) => self.nudge(id, x, y),
                Press::Next(back) => self.corners.next(back),
                Press::Done => self.screen.cropping = false,
            }
            return Task::none();
        }
        match keys::command(&key, modifiers) {
            Some(command) => self.command(command),
            None => Task::none(),
        }
    }

    fn move_handle(&mut self, id: PageId, handle: usize, to: Point) {
        let Some(page) = self.doc.page(id) else {
            return;
        };
        let quad = corners::moved(self.outline(page), handle, to, page.size);
        // Corners that cross outline no page.
        if quad.is_convex() {
            self.doc.set_corners(id, Some(quad));
        }
    }

    fn nudge(&mut self, id: PageId, x: f32, y: f32) {
        let Some(page) = self.doc.page(id) else {
            return;
        };
        let handle = self.corners.chosen;
        let mut to = corners::handle(&self.outline(page), handle);
        (to.x, to.y) = (to.x + x, to.y + y);
        self.move_handle(id, handle, to);
    }

    pub(super) fn quit(&mut self) -> Task<Message> {
        // A save under way is stopped first, so that it leaves nothing half written.
        if matches!(self.saving.stage, Some(Stage::Running { .. })) && !self.quitting {
            self.quitting = true;
            self.engine.cancel_save();
            return Task::none();
        }
        self.engine
            .keep(Document::new(self.doc.pages().to_vec(), self.doc.saved));
        self.engine.flush();
        self.engine.stop_reading();
        // Steps back end with the window, and so do the scans only they needed.
        let left = Document::new(self.doc.pages().to_vec(), false);
        // While a scan runs, a page may be kept that the window has not heard of yet.
        if self.scanning.running.is_none() {
            self.engine.store().sweep(&left.files());
        }
        cosmic::iced::exit()
    }

    pub(super) fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Engine(event) => {
                let event = event.lock().ok().and_then(|mut e| e.take());
                match event {
                    Some(event) => return self.event(event),
                    None => return Task::none(),
                }
            }
            // A delete button: keys have their repeat ignored instead.
            Message::Command(Command::Delete)
                if !first_press(&mut self.delete_pressed, Instant::now()) => {}
            Message::Command(command) => return self.command(command),
            Message::Key {
                key,
                modifiers,
                captured,
            } => {
                self.motion = None;
                // An Escape for an open menu or for the name field is nothing else's.
                let fields = std::mem::take(&mut self.name_left);
                if key == Key::Named(Named::Escape) && (self.menus.escape(captured) || fields) {
                    return Task::none();
                }
                return self.pressed(key, modifiers, captured);
            }
            Message::KeyFor {
                key,
                modifiers,
                captured,
                in_name,
            } => {
                if keys::for_window(&key, modifiers, captured, in_name) {
                    return self.key(key, modifiers);
                }
            }
            // With Ctrl, Enter starts a scan, which its own key press does.
            Message::NameEntered => {
                if !self.modifiers.control() {
                    return self.command(Command::Save);
                }
            }
            Message::Modifiers(modifiers) => self.modifiers = modifiers,
            Message::Chosen(files) => self.open(files),
            Message::Dropped(dropped) => self.take_drop(dropped),
            Message::CellPress(id) => {
                self.click(id);
                self.clicked = true;
                (self.held, self.canceled) = (true, false);
                self.out.press(Some(id));
            }
            Message::CellRelease(id) => {
                self.clicked = true;
                if !self.modifiers.control() && !self.modifiers.shift() {
                    self.screen.pick(id);
                }
            }
            Message::Check(id) => self.screen.toggle_pick(id),
            // The next page is under the pointer by now: the second click of a double click
            // is not for it.
            Message::DeletePage(id) => {
                if first_press(&mut self.delete_pressed, Instant::now()) {
                    self.delete([id].into());
                }
            }
            Message::Watch => self.screen.watch(),
            Message::InUse(to) => {
                let back = to && !self.in_use;
                self.in_use = to;
                // Nothing was looked for meanwhile, and a scanner may have been switched on.
                if back {
                    let what = self.scanning.choice(Choice::Browse, 0);
                    self.ask(what);
                }
            }
            // A right click picks the page its menu is for.
            Message::CellMenu(id) => {
                if self.screen.selected.contains(&id) {
                    self.screen.cursor = Some(id);
                } else {
                    self.screen.pick(id);
                }
            }
            Message::Hover(id) => self.hovered = Some(id),
            Message::Unhover(id) => {
                if self.hovered == Some(id) {
                    self.hovered = None;
                }
            }
            Message::ClearSelection => self.screen.selected.clear(),
            Message::Scanner(Choice::Start | Choice::Stop | Choice::TryAgain)
                if !self.scanning.press(Instant::now()) => {}
            Message::Scanner(choice) => {
                self.scanner(choice.clone());
                if let Choice::Scanner(_) = choice {
                    self.drawer = None;
                }
            }
            Message::Reordered(mut order) => {
                order.retain(|&id| id != super::app::ARRIVING);
                if !std::mem::take(&mut self.canceled) && !self.out.away {
                    self.doc
                        .drop_in(&order, &self.screen.selected, self.show_blank);
                }
            }
            Message::NameLeft => self.name_left = true,
            // The field also reports a press outside it, which is no Escape of its own.
            Message::Pressed => {
                self.name_left = false;
                self.motion = None;
            }
            Message::Motion => {
                let step = self.motion.as_ref().and_then(|m| m.step(Instant::now()));
                match (step, &mut self.motion) {
                    (Some(step), Some(motion)) => motion.told = step,
                    _ => self.motion = None,
                }
            }
            Message::Uploaded(id, held) => {
                if let Some(motion) = self.motion.as_mut().filter(|m| m.id == id) {
                    motion.large = held;
                }
            }
            Message::Released => {
                self.doc.settle();
                self.corners.dragging = None;
                if self.held && self.out.too_early() {
                    self.say(fl!("drag-too-early"), Vec::new());
                }
                self.held = false;
                self.out.end();
            }
            Message::LeftWindow => return self.drag_away(),
            Message::BackInWindow => self.out.away = false,
            Message::DragWritten(serial, files) => return self.drag_written(serial, files),
            Message::DragReady(serial, files, key) => self.drag_ready(serial, &files, key),
            // The window hears nothing more of this press.
            Message::DragOut => {
                (self.held, self.hovered) = (false, None);
                self.out.press(None);
            }
            Message::Scrolled(offset, height) => self.scrolled = (offset, height),
            Message::Keep(id) => {
                self.doc.set_aside(&[id].into(), false);
            }
            Message::LeaveOut(id) => self.leave_out(id),
            Message::Drawer(drawer) => self.toggle(drawer),
            Message::CloseDrawer => self.drawer = None,
            Message::ToggleSide => self.side_hidden = !self.side_hidden,
            Message::Kind(entity) => {
                if let Some(&kind) = self.kinds.data::<Kind>(entity) {
                    self.kinds.activate(entity);
                    self.scanner(Choice::Kind(kind));
                    self.saving.set_kind(kind);
                }
            }
            Message::Whom(entity) => {
                if let Some(&all) = self.whom.data::<bool>(entity) {
                    self.whom.activate(entity);
                    self.screen.all = all;
                }
            }
            Message::Look(mode) => {
                self.doc.set_mode(&self.look_targets(), mode);
            }
            Message::Strength(strength) => {
                self.doc.set_strength(&self.look_targets(), strength);
            }
            Message::StrengthDone => self.doc.settle(),
            Message::Straighten(on) => {
                if let Some(id) = self.screen.cursor {
                    self.doc.set_straighten(id, on);
                }
            }
            Message::ShowSteps(on) => self.scanning.set_steps(on),
            Message::NewPages(auto) => self.scanning.set_new_pages(auto),
            Message::Upright(on) => {
                if let Some(id) = self.screen.cursor {
                    self.doc.set_upright(id, on);
                }
            }
            Message::Crop(on) => {
                if let Some(id) = self.screen.cursor {
                    self.doc.set_crop(id, on);
                }
            }
            Message::UseOriginal => {
                if let Some(id) = self.screen.cursor {
                    self.doc.use_original(id);
                }
            }
            Message::Mark(marked) => self.marked = marked,
            Message::Find(query) => {
                if let Some(find) = &mut self.find {
                    find.query = query;
                    // Looked for afresh from the page on screen.
                    find.matches.clear();
                    self.search();
                    self.show_match();
                }
            }
            Message::FindEntered => {
                let step = if self.modifiers.shift() { -1 } else { 1 };
                return self.handle(Message::FindStep(step));
            }
            Message::FindStep(step) => {
                if let Some(find) = &mut self.find {
                    find.step(step);
                    self.show_match();
                }
            }
            Message::FindClose => self.find = None,
            Message::Corner(corner) => {
                if let (true, Some(id)) = (self.screen.cropping, self.screen.cursor) {
                    match corner {
                        Corner::Grab(at) => {
                            self.corners.chosen = at;
                            self.corners.dragging = Some(at);
                        }
                        Corner::Drag(to) => {
                            if let Some(at) = self.corners.dragging {
                                self.move_handle(id, at, to);
                            }
                        }
                        Corner::Drop => {
                            self.corners.dragging = None;
                            self.doc.settle();
                        }
                    }
                }
            }
            Message::CornersReset => {
                if let Some(id) = self.screen.cursor {
                    self.doc.settle();
                    self.doc.set_corners(id, None);
                    self.doc.settle();
                }
            }
            Message::CornersSuggested => {
                if let Some(id) = self.screen.cursor
                    && let Some(suggested) = self.doc.page(id).and_then(|p| p.suggested)
                {
                    self.doc.settle();
                    self.doc.set_corners(id, Some(suggested));
                    self.doc.settle();
                }
            }
            Message::SaveName(name) => {
                self.saving.name = name;
                self.saving.typed = true;
            }
            Message::SaveChoices(open) => {
                // A day may have passed since the name was made.
                if !self.saving.typed {
                    self.saving.name = self.saving.untyped();
                }
                self.saving.open = open;
            }
            Message::SaveFormat(format) => self.saving.format = format,
            Message::Quality(at) => self.saving.quality = at,
            Message::ChooseFolder => {
                self.saving.open = false;
                return self.choose_folder(Message::Folder);
            }
            Message::Reader(at) => self.readers.pick(at),
            Message::ReaderAnswer(on) => self.readers.answer(on),
            Message::ReadAlso(code, on) => self.scanning.set_language(code, on),
            Message::Folder(folder) => {
                if let Some(folder) = folder {
                    self.saving.folder = folder;
                }
                self.saving.open = true;
            }
            Message::SaveElsewhere => return self.choose_folder(Message::Elsewhere),
            // Without a choice the dialog stays as it was.
            Message::Elsewhere(folder) => {
                if let Some(folder) = folder {
                    self.saving.folder = folder;
                    self.saving.stage = None;
                    self.saving.wanted = true;
                }
            }
            Message::SaveTo(path) => {
                if let Some(path) = path {
                    self.save_to(path);
                }
            }
            Message::WithoutText => {
                self.saving.format = Format::Pdf;
                self.start_save();
            }
            Message::SaveClose => match &self.saving.stage {
                // The dialog goes when the engine has stopped.
                Some(Stage::Running { .. }) => self.engine.cancel_save(),
                _ => self.saving.stage = None,
            },
            Message::ShowFile(file) => show(file),
            Message::OpenFile(file) => open(file.as_os_str()),
            Message::NoteAction(at) => {
                let action = self.note.take().and_then(|n| n.actions.into_iter().nth(at));
                if let Some((_, message)) = action {
                    return self.handle(message);
                }
            }
            Message::NoteGone => self.note = None,
            Message::Tick => {
                self.scanning.tick(Instant::now());
                if self
                    .note
                    .as_ref()
                    .is_some_and(|n| Instant::now() >= n.until)
                {
                    self.note = None;
                }
            }
            Message::Link(url) => open(url.as_ref()),
            Message::Surface(action) => self.menus.send(action),
            Message::Quit => return self.quit(),
        }
        Task::none()
    }
}

/// The file, picked out in the file manager.
fn show(file: std::path::PathBuf) {
    std::thread::spawn(move || {
        if let Err(e) = cosmic_ext_parts::reveal::show(&file) {
            cosmic_ext_log::warning!("show-failed", "Nothing could show the file: {}", e.kind());
        }
    });
}

fn open(what: &std::ffi::OsStr) {
    match std::process::Command::new("xdg-open").arg(what).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(e) => cosmic_ext_log::warning!("open-failed", "Nothing could open it: {}", e.kind()),
    }
}
