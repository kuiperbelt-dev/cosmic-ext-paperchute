//! The window: what it holds and how the application is put together. What is pressed is
//! handled in `handle.rs`, what the engine says in `events.rs`.

use cosmic_ext_log::{debug, error, info, warning};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cosmic::app::{Core, Task};
use cosmic::iced::core::keyboard::{Key, Modifiers};
use cosmic::iced::event::{self, Event};
use cosmic::iced::futures::StreamExt;
use cosmic::iced::futures::channel::mpsc;
use cosmic::iced::widget::{Stack, canvas};
use cosmic::iced::{Length, Subscription, keyboard, mouse, window};
use cosmic::widget::image::Handle;
use cosmic::widget::menu::{self, KeyBind};
use cosmic::widget::segmented_button::{self, SingleSelectModel};
use cosmic::{Application, ApplicationExt, Element, widget};
use cosmic_ext_parts::drawer as parts_drawer;
use cosmic_ext_parts::feedback::feedback_link;
use cosmic_ext_parts::menus::Menus;
use cosmic_ext_parts::transfer::{self, Given, Wants};
use scan_core::geom::Quad;
use scan_core::look::Mode;

use super::corners::{self, Corner};
use super::drag_out::{self, Out};
use super::find::{self, Find, Match};
use super::motion::{Glide, Motion};
use super::readers::{self, Readers};
use super::room::{Room, Using};
use super::save::{self, Saving};
use super::scanning::{Choice, Scanning};
use super::words::Marked;
use super::{drawer, view};
use crate::doc::{Document, Hold, Page, PageId, Written};
use crate::engine::{self, Engine, Reach, Size, Wanted};
use crate::engine::{PageText, SaveFailure, SavePage};
use crate::fl;
use crate::keys::{self, Command};
use crate::naming;
use crate::output::Format;
use crate::prefs::Automatic;
use crate::prefs::Kind;
use crate::screen::Screen;
use crate::store::{Limits, Store};
use scan_core::ocr::text;
use scan_device::hotplug::{self, Events, Every};

/// The place among the pages of the one being scanned.
pub const ARRIVING: PageId = PageId::MAX;
/// How often scanners are looked for: more often while there is none.
const LOOK_AGAIN: (Duration, Duration) = (Duration::from_secs(60), Duration::from_secs(10));
/// How often the network is heard again while the scanners to choose from are on show, or
/// the chosen one is not there.
const BROWSE_AGAIN: Duration = Duration::from_secs(10);
/// The action a second start asks this window for, with the files to open.
const OPEN_FILES: &str = "open-files";
/// Zoom steps in percent of the paper's own size.
pub const ZOOMS: [u32; 5] = [50, 100, 150, 200, 300];
/// Under this width the scanner and the pages go under the page.
const NARROW: f32 = 760.0;

#[derive(Debug, Clone)]
pub struct Flags {
    /// The folder of the unsaved pages.
    folder: PathBuf,
    files: Vec<String>,
}

impl Flags {
    pub fn new(folder: PathBuf, files: Vec<PathBuf>) -> Flags {
        // Names that are not text cannot be passed to a window already open.
        let files = files.iter().map(|f| f.to_string_lossy().into_owned());
        Flags {
            folder,
            files: files.collect(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct OpenFiles;

impl std::fmt::Display for OpenFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(OPEN_FILES)
    }
}

impl cosmic::app::CosmicFlags for Flags {
    type SubCommand = OpenFiles;
    type Args = Vec<String>;

    fn action(&self) -> Option<&OpenFiles> {
        (!self.files.is_empty()).then_some(&OpenFiles)
    }

    fn args(&self) -> Vec<&str> {
        self.files.iter().map(String::as_str).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawer {
    Scanners,
    Settings,
    Page,
    Shortcuts,
    About,
}

#[derive(Clone, Debug)]
pub enum Message {
    /// Events are not `Clone`, which messages have to be: each is taken out once.
    Engine(Arc<Mutex<Option<engine::Event>>>),
    Scanner(Choice),
    Command(Command),
    Key {
        key: Key,
        modifiers: Modifiers,
        captured: bool,
    },
    /// A key press, and whether the name field had the keyboard.
    KeyFor {
        key: Key,
        modifiers: Modifiers,
        captured: bool,
        in_name: bool,
    },
    /// Enter in the name field.
    NameEntered,
    /// The name field gave up the keyboard, or was not pressed by a press elsewhere.
    NameLeft,
    /// A mouse button went down, anywhere.
    Pressed,
    Modifiers(Modifiers),
    Chosen(Vec<PathBuf>),
    /// What was let go over the window; `None` when nothing of it can be used.
    Dropped(Given),
    CellPress(PageId),
    /// The button went up on a page without having dragged it.
    CellRelease(PageId),
    /// A press on the list of pages has taken the pointer out of the window, or back into it.
    LeftWindow,
    BackInWindow,
    /// The files of the pages dragged out are written, and of which press.
    DragWritten(u64, Result<Option<Vec<Vec<PathBuf>>>, SaveFailure>),
    /// The same with the portal's key for them.
    DragReady(u64, Vec<Vec<PathBuf>>, Option<String>),
    /// The pages are on the pointer.
    DragOut,
    /// The right button went down on a page.
    CellMenu(PageId),
    /// The check mark on a page was pressed.
    Check(PageId),
    /// The trash button on a page was pressed: that page goes, whatever is picked.
    DeletePage(PageId),
    /// The sheet on its way was pressed: it is to be shown again.
    Watch,
    /// The window got or lost the keyboard.
    InUse(bool),
    Hover(PageId),
    Unhover(PageId),
    ClearSelection,
    /// The pages shown, in the order a drag has left them.
    Reordered(Vec<PageId>),
    Released,
    /// The list or strip of pages was scrolled: how far, and how much of it shows.
    Scrolled(f32, f32),
    Keep(PageId),
    LeaveOut(PageId),
    Drawer(Drawer),
    CloseDrawer,
    ToggleSide,
    Kind(segmented_button::Entity),
    /// The looks are for the pages picked, or for all.
    Whom(segmented_button::Entity),
    Look(Mode),
    Strength(f32),
    StrengthDone,
    Straighten(bool),
    Upright(bool),
    /// The automatic steps of pages to come.
    NewPages(Automatic),
    ShowSteps(bool),
    Crop(bool),
    UseOriginal,
    Corner(Corner),
    /// What is typed to be searched for.
    Find(String),
    /// Enter in the search field.
    FindEntered,
    FindStep(isize),
    FindClose,
    /// The words marked on the page on screen, if any.
    Mark(Option<Marked>),
    CornersReset,
    CornersSuggested,
    SaveName(String),
    SaveChoices(bool),
    SaveFormat(Format),
    Quality(usize),
    ChooseFolder,
    /// From the failed save: choose a folder and write there.
    SaveElsewhere,
    Elsewhere(Option<PathBuf>),
    Folder(Option<PathBuf>),
    SaveTo(Option<PathBuf>),
    WithoutText,
    SaveClose,
    /// The text reader picked in the list.
    Reader(usize),
    /// Whether the reader asked about is turned on.
    ReaderAnswer(bool),
    /// A language is added to those read, or taken out.
    ReadAlso(&'static str, bool),
    ShowFile(PathBuf),
    OpenFile(PathBuf),
    /// A button of the message over the pages.
    NoteAction(usize),
    NoteGone,
    Tick,
    /// The motion of the page on screen has come to its next step, or to its end.
    Motion,
    /// The renderer holds the finished picture of the page in motion.
    Uploaded(PageId, Option<cosmic::iced::core::image::Allocation>),
    Link(String),
    Surface(cosmic::surface::Action<Message>),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuAction(pub Command);

impl menu::Action for MenuAction {
    type Message = Message;

    fn message(&self) -> Message {
        Message::Command(self.0)
    }
}

/// A picture held for the screen.
pub struct Picture {
    pub wanted: Wanted,
    pub handle: Handle,
    pub width: u32,
    pub height: u32,
}

/// What is said over the pages for a while.
pub struct Note {
    pub words: String,
    pub actions: Vec<(String, Message)>,
    pub until: Instant,
    /// The depth of the steps when Undo was offered.
    pub offered: Option<usize>,
    /// The files it says could not be opened.
    pub files: Vec<String>,
}

pub struct App {
    pub(super) core: Core,
    /// Where a dropped picture that came without a file is written.
    dropped: PathBuf,
    pub(super) engine: Engine,
    pub(super) doc: Document,
    pub(super) pictures: HashMap<(PageId, Size), Picture>,
    pub(super) asked: HashMap<(PageId, Size), Wanted>,
    pub(super) screen: Screen,
    pub(super) hovered: Option<PageId>,
    /// The pages the last refresh saw, to tell which have gone since.
    pub(super) known: BTreeSet<PageId>,
    /// The sheet as it came, shown until its page is cleaned.
    pub(super) held_preview: Option<(PageId, Handle)>,
    /// The edge still on its way down that sheet.
    pub(super) held_glide: Option<(PageId, Glide)>,
    /// The last added file as it came, until its page is cleaned.
    pub(super) came: Option<(PageId, Handle)>,
    /// What is done to the page just cleaned, while it is shown.
    pub(super) motion: Option<Motion>,
    /// The scan whose words are being read, and since when.
    pub(super) read_now: Option<(String, Instant)>,
    /// The stack of the scan under way, once a sheet of it has come.
    pub(super) stack: Option<PageId>,
    pub(super) show_blank: bool,
    /// Percent of the paper's size, or fitted to the window.
    pub(super) zoom: Option<u32>,
    /// The button is down on a page.
    pub(super) held: bool,
    /// The press that may take pages out of the window.
    pub(super) out: Out,
    /// The name field has given up the keyboard and no key or press has been heard since: an
    /// Escape that comes now was the field's, which does not mark it as taken.
    pub(super) name_left: bool,
    /// Escape was pressed during a drag: what it leaves is not taken.
    pub(super) canceled: bool,
    pub(super) modifiers: Modifiers,
    /// Where the list of pages is scrolled to, and how much of it shows.
    pub(super) scrolled: (f32, f32),
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) corners: corners::Editor,
    pub(super) saving: Saving,
    pub(super) scanning: Scanning,
    /// Places for pages of files the engine has named, in all.
    pub(super) heard: usize,
    /// The page on screen was picked in the list with the pointer.
    pub(super) clicked: bool,
    /// When a delete button was last pressed.
    pub(super) delete_pressed: Option<Instant>,
    /// The name of the PDF an empty window was given, until its pages are listed.
    pub(super) take_name: Option<String>,
    pub(super) room: Room,
    /// The ids of the pages a running save writes.
    pub(super) writing: Written,
    /// The file of what is kept of the saving, and what it holds.
    saving_file: (PathBuf, save::Kept),
    /// The last try to keep the choices for saving failed.
    choices_unkept: bool,
    pub(super) drawer: Option<Drawer>,
    pub(super) readers: Readers,
    /// The words read, by the name of the scan.
    pub(super) texts: HashMap<String, PageText>,
    pub(super) marked: Option<Marked>,
    pub(super) find: Option<Find>,
    /// The window has the keyboard.
    pub(super) in_use: bool,
    about: cosmic::widget::about::About,
    pub(super) menu_keys: HashMap<KeyBind, MenuAction>,
    pub(super) menus: Menus<Message>,
    pub(super) note: Option<Note>,
    pub(super) kinds: SingleSelectModel,
    pub(super) whom: SingleSelectModel,
    pub(super) side_hidden: bool,
    /// What was last written down.
    kept: (Vec<Page>, bool),
    pub(super) quitting: bool,
    pub(super) look_names: Vec<String>,
    pub(super) quality_names: Vec<String>,
    pub(super) picture_names: Vec<String>,
    /// The page on screen whose large picture is still to come, and since when.
    pub(super) opening: Option<(PageId, Instant)>,
}

fn about() -> cosmic::widget::about::About {
    cosmic::widget::about::About::default()
        .name(crate::APP_NAME)
        .icon(widget::icon::from_svg_bytes(
            include_bytes!("../../res/dev.kuiperbelt.Paperchute.svg").as_slice(),
        ))
        .author("Preston Brown")
        .version(env!("CARGO_PKG_VERSION"))
        .comments(fl!("about-comments"))
        .license(env!("CARGO_PKG_LICENSE"))
        .license_url("https://spdx.org/licenses/GPL-3.0-only.html")
        .links([(
            fl!("about-feedback"),
            feedback_link("paperchute", env!("CARGO_PKG_VERSION")),
        )])
}

/// The folders for documents and for pictures.
fn user_folders() -> (PathBuf, PathBuf) {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let dirs = std::fs::read_to_string(config.join("user-dirs.dirs")).ok();
    let dirs = dirs.as_deref();
    (save::documents(&home, dirs), save::pictures(&home, dirs))
}

fn kinds(chosen: Kind) -> SingleSelectModel {
    let mut model = SingleSelectModel::default();
    let room = super::side::width() - 44.0;
    let words = [fl!("kind-document"), fl!("kind-photo")];
    let pictures = super::fit::pictures_fit(room, words.map(|w| super::fit::width(&w)));
    for (kind, words, icon) in [
        (
            Kind::Document,
            fl!("kind-document"),
            "x-office-document-symbolic",
        ),
        (Kind::Photo, fl!("kind-photo"), "image-x-generic-symbolic"),
    ] {
        let mut entry = model.insert().text(words).data(kind);
        if pictures {
            entry = entry.icon(widget::icon::from_name(icon).size(16).icon());
        }
        let id = entry.id();
        if kind == chosen {
            model.activate(id);
        }
    }
    model
}

/// This page or All, for the looks.
fn whom() -> SingleSelectModel {
    let mut model = SingleSelectModel::default();
    let first = model.insert().text(fl!("this-page")).data(false).id();
    model.insert().text(fl!("look-all")).data(true);
    model.activate(first);
    model
}

/// Width of the drawer where it stands beside the page.
pub(super) const DRAWER: f32 = 360.0;

impl Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = crate::APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, flags: Flags) -> (Self, Task<Message>) {
        // The app has no navigation bar, which would keep its margin at the left all the same.
        core.nav_bar_set_toggled(false);
        let keys = keys::table()
            .into_iter()
            .map(|(command, bind)| (bind, MenuAction(command)))
            .collect();
        let store = match Store::open(flags.folder.clone(), Limits::default()) {
            Ok(store) => store,
            Err(e) => {
                error!(
                    "no-data-folder",
                    "The app's data folder cannot be used: {}",
                    e.kind()
                );
                std::process::exit(1);
            }
        };
        let doc = store.load();
        let next = doc.pages().iter().map(|p| p.id).max().unwrap_or(0) + 1;
        let (send, receive) = mpsc::unbounded();
        let engine = Engine::start(store, next, move |event| {
            let _ = send.unbounded_send(event);
        });
        let events = Task::run(
            receive.map(|event| Message::Engine(Arc::new(Mutex::new(Some(event))))),
            cosmic::Action::App,
        );
        let (menus, menu_actions) = Menus::new("scanner-menu");
        // Where an earlier version wrote the folder of documents.
        let earlier = std::fs::read_to_string(flags.folder.with_file_name("folder"))
            .ok()
            .map(PathBuf::from)
            .filter(|p| p.is_dir());
        let (documents, pictures) = user_folders();
        let saving_file = flags.folder.with_file_name("saving.json");
        let kept_saving: save::Kept = std::fs::read(&saving_file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let readers = Readers::new(
            readers::own_folder(&flags.folder),
            flags.folder.with_file_name("reader.json"),
        );
        let scanning = Scanning::new(flags.folder.with_file_name("scanners.json"));
        let mut saving = Saving::new(earlier.unwrap_or(documents), pictures);
        saving.set_kind(scanning.kind());
        saving.restore(&kept_saving, !doc.pages().is_empty());
        let mut app = App {
            core,
            dropped: crate::store::dropped(&flags.folder),
            engine,
            kept: (doc.pages().to_vec(), doc.saved),
            doc,
            pictures: HashMap::new(),
            asked: HashMap::new(),
            screen: Screen::default(),
            hovered: None,
            known: BTreeSet::new(),
            held_preview: None,
            held_glide: None,
            came: None,
            motion: None,
            read_now: None,
            stack: None,
            show_blank: false,
            zoom: None,
            held: false,
            out: Out::default(),
            canceled: false,
            name_left: false,
            modifiers: Modifiers::empty(),
            scrolled: (0.0, 0.0),
            width: 1100.0,
            height: 720.0,
            corners: corners::Editor::default(),
            saving,
            kinds: kinds(scanning.kind()),
            whom: whom(),
            side_hidden: false,
            scanning,
            heard: 0,
            clicked: false,
            delete_pressed: None,
            take_name: None,
            room: Room::default(),
            writing: Vec::new(),
            saving_file: (saving_file, kept_saving),
            choices_unkept: false,
            drawer: None,
            readers,
            texts: HashMap::new(),
            marked: None,
            find: None,
            in_use: true,
            about: about(),
            menu_keys: cosmic_menu_keys(keys),
            menus,
            note: None,
            quitting: false,
            look_names: [
                fl!("look-original"),
                fl!("look-magic"),
                fl!("look-gray"),
                fl!("look-bw"),
            ]
            .into(),
            quality_names: [fl!("save-small"), fl!("save-balanced"), fl!("save-best")].into(),
            picture_names: ["JPEG".into(), "PNG".into()].into(),
            opening: None,
        };
        app.set_header_title(String::new());
        let title = match app.core.main_window_id() {
            Some(id) => app.set_window_title(crate::APP_NAME.into(), id),
            None => Task::none(),
        };
        if !app.doc.pages().is_empty() && !app.doc.saved {
            app.say(fl!("toast-recovered"), Vec::new());
        }
        let files: Vec<PathBuf> = flags.files.iter().map(PathBuf::from).collect();
        app.open(files);
        // Scans kept when the app ended before they were cleaned.
        let unclean = app.doc.pages().iter().filter(|p| !p.ready);
        let unclean: Vec<_> = unclean
            .map(|p| engine::Unclean {
                id: p.id,
                file: p.file.clone(),
                dpi: p.dpi,
                fed: !p.glass,
                brother: p.brother,
                short: p.short,
            })
            .collect();
        unclean.iter().for_each(|p| app.room.kept(p.id));
        app.engine.clean_kept(unclean);
        app.engine.read_with(app.readers.chosen());
        app.engine.also_read(app.scanning.languages());
        app.engine.read_text(&app.doc);
        let pages = app.doc.pages().iter().filter(|p| p.ready && p.looking);
        pages.for_each(|p| app.look_closer(p));
        app.scanning.started(Instant::now());
        let what = app.scanning.remembered();
        app.ask(what);
        app.engine.find_scanners(Reach::IfNone);
        if let Some(roots) = engine::usb_roots() {
            // A made-up machine sends no news: it is looked at again and again.
            let events: Box<dyn Events + Send> = match std::env::var_os("SCANNER_USB") {
                Some(_) => Box::new(Every(Duration::from_millis(200))),
                None => hotplug::events(),
            };
            app.engine.watch_usb(roots, events);
        }
        app.tidy();
        app.refresh();
        debug!(
            "window-started",
            "The window started with {} pages",
            app.doc.pages().len()
        );
        (app, Task::batch([menu_actions, title, events]))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let depth = self.doc.depth();
        let on_screen = self.screen.cursor;
        let task = self.handle(message);
        // Once something else has been done, the Undo on offer would undo that.
        if self
            .note
            .as_ref()
            .and_then(|n| n.offered)
            .is_some_and(|at| at != self.doc.depth())
        {
            self.note = None;
        }
        if depth != self.doc.depth() || self.screen.cursor.is_none() {
            self.tidy();
        }
        let page_drawer = self.open_drawer() == Some(Drawer::Page);
        self.screen.keep_all(page_drawer);
        let this_page = self.whom.iter().next();
        if !self.screen.all
            && let Some(first) = this_page
        {
            self.whom.activate(first);
        }
        // A file asked for while pages were still coming is written once they are in.
        let held = self.hold().is_some() || self.scanning.unfinished();
        if self.saving.due(held) {
            self.start_save();
        }
        self.refresh();
        self.time_opening(on_screen);
        self.check_motion();
        let all = fl!("look-all-count", count = self.shown().len());
        let these = match self.screen.selected.len() {
            0 | 1 => fl!("this-page"),
            count => fl!("look-selected", count = count),
        };
        let entities: Vec<_> = self.whom.iter().collect();
        for (entity, words) in entities.into_iter().zip([these, all]) {
            self.whom.text_set(entity, words);
        }
        let changed = self.kept.0 != self.doc.pages() || self.kept.1 != self.doc.saved;
        if changed {
            self.kept = (self.doc.pages().to_vec(), self.doc.saved);
            self.engine
                .keep(Document::new(self.kept.0.clone(), self.kept.1));
        }
        self.engine.read_with(self.readers.chosen());
        self.engine.also_read(self.scanning.languages());
        if changed {
            if self.find.is_some() {
                self.search();
            }
            self.suggest_name();
        }
        let saving = self.saving.kept();
        if self.saving_file.1 != saving {
            let written =
                serde_json::to_vec(&saving).map(|b| std::fs::write(&self.saving_file.0, b));
            let unkept = !matches!(written, Ok(Ok(())));
            if unkept != self.choices_unkept {
                match unkept {
                    true => warning!("choices-not-saved", "The choices for saving were not kept"),
                    false => info!("choices-saved", "The choices for saving are kept again"),
                }
                self.choices_unkept = unkept;
            }
            self.saving_file.1 = saving;
        }
        // A page clicked is under the pointer: a list that moved would put another there for
        // the second click of a double click.
        let clicked = std::mem::take(&mut self.clicked);
        let reveal = if self.screen.cursor != on_screen && !clicked {
            self.reveal()
        } else {
            Task::none()
        };
        Task::batch([task, reveal])
    }

    fn on_window_resize(&mut self, _id: window::Id, width: f32, height: f32) {
        // The list beside the page and the strip under it scroll each in its own way.
        if (self.width < NARROW) != (width < NARROW) {
            self.scrolled = (0.0, 0.0);
        }
        self.width = width;
        self.height = height;
    }

    fn on_app_exit(&mut self) -> Option<Message> {
        Some(Message::Quit)
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        self.menus.closed(id);
        (self.core.main_window_id() == Some(id)).then_some(Message::Quit)
    }

    fn subscription(&self) -> Subscription<Message> {
        let every = if self.scanning.any() {
            LOOK_AGAIN.0
        } else {
            LOOK_AGAIN.1
        };
        // Nothing is looked for while the window is out of use; what is plugged in is
        // followed all the same, as that costs nothing until it happens.
        let look = if self.in_use {
            cosmic::iced::time::every(every).map(|_| Message::Scanner(Choice::Watch))
        } else {
            Subscription::none()
        };
        let choosing = self.open_drawer() == Some(Drawer::Scanners)
            || self.scanning.must_choose()
            || self.scanning.waiting_for_it();
        let browse = if self.in_use && choosing {
            cosmic::iced::time::every(BROWSE_AGAIN).map(|_| Message::Scanner(Choice::Browse))
        } else {
            Subscription::none()
        };
        let tick = match (&self.note, &self.scanning.running) {
            (None, None) if !self.scanning.telling() => Subscription::none(),
            _ => cosmic::iced::time::every(Duration::from_millis(500)).map(|_| Message::Tick),
        };
        let events = event::listen_with(|event, status, _| match event {
            // Heard after what the widgets say of the same press.
            Event::Mouse(mouse::Event::ButtonPressed(_)) => Some(Message::Pressed),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                Some(Message::Released)
            }
            // A held Delete deletes one page, not all of them.
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Delete),
                repeat: true,
                ..
            }) => None,
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                Some(Message::Key {
                    key,
                    modifiers,
                    captured: status == event::Status::Captured,
                })
            }
            Event::Window(window::Event::Focused) => Some(Message::InUse(true)),
            Event::Window(window::Event::Unfocused) => Some(Message::InUse(false)),
            _ => None,
        });
        Subscription::batch([events, look, browse, tick])
    }

    fn dbus_activation(&mut self, message: cosmic::dbus_activation::Message) -> Task<Message> {
        if let cosmic::dbus_activation::Details::ActivateAction { action, args } = message.msg
            && action == OPEN_FILES
        {
            self.open(args.iter().map(PathBuf::from).collect());
        }
        match self.core.main_window_id() {
            Some(id) => window::gain_focus(id),
            None => Task::none(),
        }
    }

    fn header_start(&self) -> Vec<Element<'_, Message>> {
        view::header_start(self)
    }

    fn dialog(&self) -> Option<Element<'_, Message>> {
        let saving = self.saving.failure().map(save::dialog);
        saving.or_else(|| self.readers.dialog())
    }

    fn view(&self) -> Element<'_, Message> {
        // Beside the page in a wide window; a narrow one has no room for both.
        let place = if self.narrow() {
            parts_drawer::place(self.width, self.width)
        } else {
            parts_drawer::Place::Beside(DRAWER)
        };
        let window = parts_drawer::with(view::content(self), self.pane(), place);
        // Around the drawer too.
        let takes = Wants::new().files().pictures().not(drag_out::FORMAT);
        let window = transfer::area(window, takes, Message::Dropped);
        // A layer the size of the window: one of no size would be left out of the stack.
        let ears = canvas(super::ears::Ears)
            .width(Length::Fill)
            .height(Length::Fill);
        Stack::new().push(window).push(ears).into()
    }
}

fn cosmic_menu_keys(keys: HashMap<KeyBind, MenuAction>) -> HashMap<KeyBind, MenuAction> {
    // The menu bar prints the key's own character.
    keys.into_iter()
        // Ctrl+W closes too.
        .filter(|(bind, action)| {
            !action.0.words().is_empty() && bind.key != Key::Character("w".into())
        })
        .collect()
}

impl App {
    /// What the drawer holds, when one is open.
    fn pane(&self) -> Option<parts_drawer::Drawer<'_, Message>> {
        let plain = |content| parts_drawer::drawer(content, fl!("close"), Message::CloseDrawer);
        Some(match self.open_drawer()? {
            Drawer::Scanners => plain(drawer::scanners(self)).title(fl!("scanners-title")),
            Drawer::Settings => plain(drawer::scan_settings(self)).title(fl!("scan-settings")),
            Drawer::Page => {
                let line = widget::row::with_capacity(3)
                    .push(
                        widget::button::standard(fl!("page-previous-short"))
                            .on_press(Message::Command(Command::Left)),
                    )
                    .push(widget::space::horizontal())
                    .push(
                        widget::button::standard(fl!("page-next-short"))
                            .on_press(Message::Command(Command::Right)),
                    );
                plain(drawer::page(self)).title(fl!("look")).footer(line)
            }
            Drawer::Shortcuts => plain(view::shortcuts()).title(fl!("shortcuts-title")),
            // COSMIC's About has no title.
            Drawer::About => plain(widget::about(&self.about, |url| {
                Message::Link(url.to_string())
            })),
        })
    }

    /// A picture or PDF that came without a file is written down first, then opened like a
    /// chosen one.
    pub(super) fn take_drop(&mut self, dropped: Given) {
        match dropped {
            Given::Files(files) => self.open(files),
            Given::File { stem, ext, bytes } => {
                match transfer::save(&self.dropped, stem.as_deref(), ext, &bytes) {
                    Ok(file) => self.open(vec![file]),
                    Err(e) => {
                        error!(
                            "page-not-added",
                            "A dropped file could not be kept: {}",
                            e.kind()
                        );
                        self.say(fl!("trouble-write"), Vec::new());
                    }
                }
            }
            _ => self.say(fl!("trouble-drop"), Vec::new()),
        }
    }

    pub(super) fn open(&mut self, files: Vec<PathBuf>) {
        if !files.is_empty() {
            self.make_room(self.scanning.idle());
            self.take_name = save::name_from(&files).filter(|_| self.doc.pages().is_empty());
            self.room.files_asked();
            self.engine.open(files, self.doc.held(), self.heard);
        }
    }

    /// Before new pages are asked for. `idle` when no scan was under way or still ending.
    pub(super) fn make_room(&mut self, idle: bool) {
        let using = Using {
            scanning: !idle,
            saving: self.saving.under_way(),
        };
        let freed = self.room.free(&mut self.doc, self.engine.store(), using);
        let Some(saved) = freed else {
            return;
        };
        if saved {
            self.saving.new_document(0);
            self.screen.all = false;
        }
        self.saving.forget_steps();
        // An Undo still on offer has nothing to take back.
        self.note.take_if(|n| n.offered.is_some());
        self.tidy();
    }

    /// The file that holds the document as it stands, when one does.
    pub(super) fn saved_file(&self) -> Option<&std::path::Path> {
        self.saving
            .file_of(&self.file_name())
            .filter(|_| self.doc.saved)
    }

    /// The motion is for one page as it is, seen whole; anything else ends it.
    fn check_motion(&mut self) {
        let Some(motion) = &self.motion else { return };
        let page = self
            .screen
            .page(self.feeding())
            .filter(|&id| id == motion.id);
        let same = page
            .and_then(|id| self.doc.page(id))
            .is_some_and(|p| p.edit() == motion.edit);
        if !same || !self.seen_whole() {
            self.motion = None;
        }
    }

    /// The large view shows a page and nothing of it is being set.
    fn seen_whole(&self) -> bool {
        self.zoom.is_none() && !self.screen.cropping && self.screen.selected.is_empty()
    }

    /// Shows what was done to a page just cleaned, when it is the one looked at.
    /// A page still being uncovered is left to that first.
    pub(super) fn start_motion(&mut self, id: PageId) -> Task<Message> {
        let came = self.came.take_if(|(of, _)| *of == id);
        if !self.scanning.steps() || !self.seen_whole() {
            return Task::none();
        }
        if self.screen.page(self.feeding()) != Some(id) {
            return Task::none();
        }
        let after = self.coming(id);
        // The window is built anew once it is uncovered, also for a page nothing is done to.
        let next = if after.is_zero() {
            Task::none()
        } else {
            cosmic::task::future(async move {
                tokio::time::sleep(after + Duration::from_millis(1)).await;
                Message::Motion
            })
        };
        let held = self.held_preview.clone().filter(|(of, _)| *of == id);
        let Some((_, scan)) = came.or(held) else {
            return next;
        };
        let Some(page) = self.doc.page(id).filter(|p| !p.aside) else {
            return next;
        };
        self.motion = Motion::new(id, page.size, page.edit(), scan, after);
        next
    }

    /// How long the page is still being uncovered.
    pub(super) fn coming(&self, id: PageId) -> Duration {
        let held = self.held_glide.filter(|(of, _)| *of == id);
        held.map_or(Duration::ZERO, |(_, glide)| glide.left(Instant::now()))
    }

    /// The scan of the page whose words are being read, to be shown.
    pub(super) fn reading_since(&self, page: &Page) -> Option<Instant> {
        let (file, since) = self.read_now.as_ref()?;
        let moving = self.motion.as_ref().is_some_and(|m| m.id == page.id);
        (self.scanning.steps() && !moving && *file == page.file).then_some(*since)
    }

    pub(super) fn narrow(&self) -> bool {
        self.width < NARROW
    }

    /// Whether the window is too low for all that stands beside or under the page.
    pub(super) fn short(&self) -> bool {
        self.height < super::side::full_height()
    }

    pub(super) fn open_drawer(&self) -> Option<Drawer> {
        // The page's drawer is for the page shown, which the sheet on its way is not.
        let arriving = self.screen.arriving(self.feeding());
        self.drawer.filter(|&d| d != Drawer::Page || !arriving)
    }

    /// A sheet is going through.
    pub(super) fn feeding(&self) -> bool {
        self.scanning.running_feed().is_some()
    }

    pub(super) fn shown(&self) -> Vec<PageId> {
        self.doc.shown(self.show_blank)
    }

    pub(super) fn picture(&self, id: PageId, size: Size) -> Option<&Picture> {
        self.pictures.get(&(id, size))
    }

    /// The pages still being cleaned.
    pub(super) fn waiting(&self) -> usize {
        self.doc.pages().iter().filter(|p| !p.ready).count()
    }

    /// The pages a command is for: those picked together, or the one on screen.
    pub(super) fn targets(&self) -> BTreeSet<PageId> {
        self.screen.targets(self.feeding())
    }

    /// The pages a look is for.
    pub(super) fn look_targets(&self) -> BTreeSet<PageId> {
        let every: Vec<PageId> = self.doc.pages().iter().map(|p| p.id).collect();
        self.screen.look_targets(&every, self.feeding())
    }

    /// The look of the pages a look is for, when they agree.
    pub(super) fn same_look(&self) -> Option<Mode> {
        let targets = self.look_targets();
        let mut modes = targets
            .iter()
            .filter_map(|&id| self.doc.page(id))
            .map(|p| p.mode);
        let first = modes.next();
        first.filter(|&f| modes.all(|m| m == f))
    }

    pub(super) fn hold(&self) -> Option<Hold> {
        self.doc.hold(self.scanning.sheet_due())
    }

    pub(super) fn can_save(&self) -> bool {
        self.hold().is_none() && !self.doc.kept().is_empty() && self.saving.stage.is_none()
    }

    /// The words of a page as it is now, once they are read, and their key.
    pub(super) fn words_of(&self, page: &Page) -> Option<&PageText> {
        let text = self.texts.get(&page.file)?;
        let now = self.engine.text_key(&SavePage {
            file: page.file.clone(),
            dpi: page.dpi,
            edit: page.edit(),
        });
        (text.key == now).then_some(text)
    }

    /// Names the document after its first two pages, both sides of a sheet, as they are read. A
    /// saved one keeps the name it was written under.
    pub(super) fn suggest_name(&mut self) {
        if self.doc.saved || self.scanning.kind() != Kind::Document {
            return;
        }
        let kept = self.doc.kept();
        let read = |page: &&Page| Some((self.words_of(page)?.words.as_slice(), page.dpi));
        let pages: Vec<_> = kept.iter().take(2).filter_map(read).collect();
        if pages.is_empty() {
            return;
        }
        let today = chrono::Local::now().date_naive();
        let locale = ["LC_ALL", "LC_TIME", "LANG"]
            .iter()
            .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()));
        let order = locale.and_then(|l| naming::order(&l));
        let name = naming::suggested(&pages, today, order);
        self.saving.suggest(name);
    }

    /// Looks through the pages of the document for what is typed.
    pub(super) fn search(&mut self) {
        let Some(query) = self.find.as_ref().map(|f| f.query.clone()) else {
            return;
        };
        let (mut matches, mut unread) = (Vec::new(), false);
        for page in self.doc.pages().iter().filter(|p| !p.aside) {
            let Some(read) = self.words_of(page) else {
                unread = true;
                continue;
            };
            let found = find::matching(&read.words, &query);
            let id = page.id;
            matches.extend(found.into_iter().map(|(from, to)| Match { id, from, to }));
        }
        let pages = self.shown();
        let on_screen = self.screen.cursor;
        if let Some(find) = &mut self.find {
            find.unread = unread;
            find.take(matches, &pages, on_screen);
        }
    }

    /// Brings the page of the current match on screen.
    pub(super) fn show_match(&mut self) {
        let current = self.find.as_ref().and_then(|f| f.current());
        if let Some(id) = current.map(|m| m.id)
            && self.screen.cursor != Some(id)
        {
            self.screen.pick(id);
        }
    }

    /// What Copy takes: the marked words, or all of the page on screen.
    pub(super) fn copied_text(&self) -> Option<String> {
        self.marked_text().or_else(|| {
            let page = self.doc.page(self.screen.page(self.feeding())?)?;
            Some(text(&self.words_of(page)?.words))
        })
    }

    /// The words of every page of the document, once all are read.
    pub(super) fn all_text(&self) -> Option<String> {
        let pages = self.doc.kept().into_iter();
        let pages: Option<Vec<String>> = pages
            .map(|p| Some(text(&self.words_of(p)?.words)))
            .collect();
        let pages = pages?.into_iter().filter(|t| !t.is_empty());
        Some(pages.collect::<Vec<_>>().join("\n\n"))
    }

    /// The marked words of the page on screen, as text.
    pub(super) fn marked_text(&self) -> Option<String> {
        let marked = self.marked.as_ref()?;
        if self.screen.cursor != Some(marked.id) || self.screen.cropping {
            return None;
        }
        let read = self.words_of(self.doc.page(marked.id)?)?;
        let run = read.words.get(marked.range())?;
        (read.key == marked.key).then(|| text(run))
    }

    pub(super) fn enabled(&self, command: Command) -> bool {
        use Command::*;
        let some = !self.targets().is_empty();
        match command {
            Save => self.can_save() && self.saved_file().is_none(),
            SaveAs => self.can_save(),
            ShowFolder => self.saved_file().is_some(),
            Scan => self.scanning.ready(),
            // A saved document is not discarded: the next scan or page starts a new one.
            StartOver => {
                let pages = !self.doc.pages().is_empty() && !self.doc.saved;
                pages || self.scanning.running.is_some()
            }
            Undo => self.doc.can_undo(),
            Find => !self.doc.pages().is_empty(),
            Copy => {
                let here = self.screen.page(self.feeding());
                let here = here.and_then(|id| self.doc.page(id));
                !self.screen.cropping && here.is_some_and(|p| self.words_of(p).is_some())
            }
            // Cheap, since it is asked each time the window is drawn.
            CopyAll => {
                let kept = self.doc.kept();
                !kept.is_empty() && kept.iter().all(|p| self.texts.contains_key(&p.file))
            }
            SelectAll => !self.shown().is_empty(),
            RotateLeft | RotateRight | Delete | Earlier | Later => some,
            SwapSides => self.scanning.running.is_none() && self.doc.has_sheets(),
            Reverse => self.scanning.running.is_none() && self.doc.kept().len() > 1,
            ScanAgain => {
                self.scanning.ready()
                    && self.screen.selected.len() <= 1
                    && self
                        .screen
                        .page(self.feeding())
                        .and_then(|id| self.doc.page(id))
                        .is_some_and(|p| p.ready)
            }
            Corners => {
                self.screen.selected.len() <= 1
                    && self
                        .screen
                        .page(self.feeding())
                        .and_then(|id| self.doc.page(id))
                        .is_some_and(|p| p.ready)
            }
            ZoomIn | ZoomOut | ZoomFit => self.screen.page(self.feeding()).is_some(),
            ShowBlank => self.doc.pages().iter().any(|p| p.aside),
            _ => true,
        }
    }

    /// The corners in use, or the whole scan.
    pub(super) fn outline(&self, page: &Page) -> Quad {
        page.outline()
            .unwrap_or_else(|| Quad::full(page.size.0, page.size.1))
    }
}
