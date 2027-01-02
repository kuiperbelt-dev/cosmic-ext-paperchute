//! Saving: the block with the name, the choices and Save, which shows the saved file
//! afterwards; where files go by default, and the dialog of a failed save.

use std::path::{Path, PathBuf};

use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit, Wrapping};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, button, column, row, settings};
use cosmic::{Element, theme};
use serde::{Deserialize, Serialize};

use super::app::{App, Message};
use crate::doc::Hold;
use crate::engine::SaveFailure;
use crate::fl;
use crate::keys::Command;
use crate::output::{self, Format};
use crate::prefs::Kind;
use cosmic_ext_parts::named::alone;

/// JPEG quality of the three sizes offered.
pub const QUALITIES: [u8; 3] = [60, 85, 94];
pub const NAME: &str = "save-name";
pub const WHERE: &str = "save-where";
pub const SAVE: &str = "save";
/// The heights of the rows of the block, which are the same whatever it shows.
/// What a single line needs beside the words of the menu, with room to read the name in.
const BESIDE_WORDS: f32 = 380.0;

/// The height of the name field: a line of words with its padding, and never under a button.
fn field_height() -> f32 {
    let sp = theme::spacing();
    (21.0 + 2.0 * f32::from(sp.space_xxs)).max(f32::from(sp.space_l))
}

/// The height of where to save: that of COSMIC's own buttons.
fn place_height() -> f32 {
    f32::from(theme::spacing().space_l)
}

/// The height of Save and the buttons in its place.
fn button_height() -> f32 {
    let sp = theme::spacing();
    f32::from(sp.space_l + sp.space_xxs.min(8))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    Running { done: usize, total: usize },
    Failed(SaveFailure),
}

/// What is written and where, chosen apart for documents and for photos.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub format: Format,
    pub quality: usize,
    pub folder: PathBuf,
}

impl Target {
    /// What a kind starts with, before anything is chosen.
    pub fn first(kind: Kind, folder: PathBuf) -> Target {
        let format = match kind {
            Kind::Document => Format::SearchablePdf,
            Kind::Photo => Format::Jpeg,
        };
        Target {
            format,
            quality: 1,
            folder,
        }
    }
}

/// What of the saving lasts past closing the window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    /// The typed name of the unsaved pages.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub document: Option<Target>,
    #[serde(default)]
    pub photo: Option<Target>,
}

/// What a save wrote: the name asked for, how, and the first file.
#[derive(Debug, Clone, PartialEq)]
pub struct Wrote {
    pub name: String,
    pub target: Target,
    pub file: PathBuf,
}

/// What the next save writes, and where.
#[derive(Debug, Clone)]
pub struct Saving {
    pub format: Format,
    pub name: String,
    /// The name was typed; otherwise it is the day's.
    pub typed: bool,
    /// From what the first page says.
    suggestion: Option<String>,
    pub folder: PathBuf,
    pub quality: usize,
    /// The choices are open.
    pub open: bool,
    /// What the save under way asked for, and what the last one that ended wrote.
    asked: Option<(String, Target)>,
    wrote: Option<Wrote>,
    /// How many files the last save that ended wrote.
    pub files: usize,
    /// The kind that `format`, `quality` and `folder` are for, and the choices of the other.
    kind: Kind,
    other: Target,
    pub stage: Option<Stage>,
    /// A file asked for that cannot be written yet.
    pub wanted: bool,
    /// The name of the document before this one, and the depth of the steps after it was
    /// left, for taking that back.
    before: Option<(usize, String, bool)>,
}

impl Saving {
    /// `documents` and `pictures` are the folders each kind starts with.
    pub fn new(documents: PathBuf, pictures: PathBuf) -> Saving {
        let first = Target::first(Kind::Document, documents);
        Saving {
            format: first.format,
            name: default_name(),
            typed: false,
            suggestion: None,
            folder: first.folder,
            quality: first.quality,
            open: false,
            asked: None,
            wrote: None,
            files: 1,
            kind: Kind::Document,
            other: Target::first(Kind::Photo, pictures),
            stage: None,
            wanted: false,
            before: None,
        }
    }

    /// A save of `name` starts.
    pub fn ask(&mut self, name: &str) {
        self.asked = Some((name.to_owned(), self.target()));
    }

    /// The save has written `file` first.
    pub fn done(&mut self, file: PathBuf) {
        self.wrote = self
            .asked
            .take()
            .map(|(name, target)| Wrote { name, target, file });
    }

    /// The file that holds what a save of `name` would write now, for a document whose pages
    /// have not changed.
    pub fn file_of(&self, name: &str) -> Option<&Path> {
        let wrote = self.wrote.as_ref()?;
        (wrote.name == name && wrote.target == self.target()).then_some(wrote.file.as_path())
    }

    fn target(&self) -> Target {
        Target {
            format: self.format,
            quality: self.quality,
            folder: self.folder.clone(),
        }
    }

    fn take(&mut self, target: Target) {
        (self.format, self.quality, self.folder) = (target.format, target.quality, target.folder);
    }

    /// Documents or photos are scanned from here on, and saved as they were last.
    pub fn set_kind(&mut self, kind: Kind) {
        if kind != self.kind {
            let own = self.target();
            let next = std::mem::replace(&mut self.other, own);
            self.take(next);
            self.kind = kind;
        }
    }

    pub fn kept(&self) -> Kept {
        let (own, other) = (self.target(), self.other.clone());
        let (document, photo) = match self.kind {
            Kind::Document => (own, other),
            Kind::Photo => (other, own),
        };
        Kept {
            name: self.typed.then(|| self.name.clone()),
            document: Some(document),
            photo: Some(photo),
        }
    }

    /// Takes up what was kept. A name belongs to pages: without any it is not brought back.
    pub fn restore(&mut self, kept: &Kept, pages: bool) {
        // A folder that has gone is not taken up.
        let there = |mut target: Target, instead: &Path| {
            if !target.folder.is_dir() {
                target.folder = instead.to_owned();
            }
            target
        };
        let kind = self.kind;
        self.set_kind(Kind::Document);
        if let Some(target) = kept.document.clone() {
            let target = there(target, &self.folder);
            self.take(target);
        }
        if let Some(target) = kept.photo.clone() {
            self.other = there(target, &self.other.folder);
        }
        self.set_kind(kind);
        if let Some(name) = kept.name.as_ref().filter(|_| pages) {
            (self.name, self.typed) = (name.clone(), true);
        }
    }

    /// The next document has a name of its own. `depth` is that of the steps once the
    /// pages of the last one are out.
    pub fn new_document(&mut self, depth: usize) {
        let name = std::mem::replace(&mut self.name, default_name());
        self.before = Some((depth, name, self.typed));
        self.typed = false;
        self.wanted = false;
        self.suggestion = None;
    }

    /// A name made from what the pages say takes the place of one that was not typed.
    /// Nothing changes once a file has been asked for.
    pub fn suggest(&mut self, name: Option<String>) {
        if !self.typed && !self.under_way() {
            self.suggestion = name;
            self.name = self.untyped();
        }
    }

    /// A file chosen in Save as: its folder, and its name without the ending, which the
    /// format adds.
    pub fn choose(&mut self, folder: &Path, file: &str) {
        self.folder = folder.to_path_buf();
        self.name = output::clean_name(file, self.format).unwrap_or_else(default_name);
        self.typed = true;
    }

    /// Whether a file is being written now.
    pub fn running(&self) -> bool {
        matches!(self.stage, Some(Stage::Running { .. }))
    }

    /// What went wrong, while the dialog that says so is open.
    pub fn failure(&self) -> Option<SaveFailure> {
        match &self.stage {
            Some(Stage::Failed(failure)) => Some(failure.clone()),
            _ => None,
        }
    }

    /// The name while none is typed.
    pub fn untyped(&self) -> String {
        self.suggestion.clone().unwrap_or_else(default_name)
    }

    /// The steps back are gone, and with them the way to the last document's name.
    pub fn forget_steps(&mut self) {
        self.before = None;
    }

    /// The step at `depth` is being taken back: the name returns with its pages, unless
    /// another has been typed since.
    pub fn undone(&mut self, depth: usize) {
        if let Some((_, name, typed)) = self.before.take_if(|b| b.0 == depth)
            && !self.typed
        {
            (self.name, self.typed) = (name, typed);
        }
    }

    /// A file is asked for, being written, or failed with the dialog still offering another
    /// try: the pages' scans are needed.
    pub fn under_way(&self) -> bool {
        self.wanted || self.stage.is_some()
    }

    /// Whether the file asked for is to be written now; `held` while pages are still coming
    /// or being cleaned.
    pub fn due(&mut self, held: bool) -> bool {
        let due = self.wanted && !held && self.stage.is_none();
        self.wanted &= !due;
        due
    }
}

pub fn default_name() -> String {
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    fl!("save-default-name", date = date)
}

/// The person's folder for documents, as their `user-dirs.dirs` names it.
pub fn documents(home: &Path, user_dirs: Option<&str>) -> PathBuf {
    user_folder(home, user_dirs, "XDG_DOCUMENTS_DIR", "Documents")
}

pub fn pictures(home: &Path, user_dirs: Option<&str>) -> PathBuf {
    user_folder(home, user_dirs, "XDG_PICTURES_DIR", "Pictures")
}

fn user_folder(home: &Path, user_dirs: Option<&str>, key: &str, usual: &str) -> PathBuf {
    let named = user_dirs.and_then(|text| {
        let value = text.lines().find_map(|l| {
            let rest = l.trim().strip_prefix(key)?;
            rest.strip_prefix('=')
        })?;
        let value = value.trim_matches('"');
        let path = match value.strip_prefix("$HOME/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(value),
        };
        (path.is_absolute() && path != home).then_some(path)
    });
    named.unwrap_or_else(|| home.join(usual))
}

/// The folder's own name; the whole path only where it has none.
fn folder_name(folder: &Path) -> String {
    folder.file_name().map_or_else(
        || folder.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn kind_word(format: Format) -> &'static str {
    match format {
        Format::SearchablePdf | Format::Pdf => "PDF",
        Format::Jpeg => "JPEG",
        Format::Png => "PNG",
        Format::Text => "TXT",
    }
}

/// What is written and into which folder, in a few words.
fn summary(saving: &Saving) -> String {
    let folder = folder_name(&saving.folder);
    fl!(
        "save-where",
        kind = kind_word(saving.format),
        folder = folder
    )
}

fn choices<'a>(app: &'a App) -> Element<'a, Message> {
    let sp = theme::spacing();
    let saving = &app.saving;
    let radio = |words: String, format: Format| {
        let on = saving.format == format || (format == Format::Jpeg && saving.format.is_picture());
        widget::radio(
            widget::text::body(words),
            format as u8,
            on.then_some(format as u8),
            move |_| Message::SaveFormat(format),
        )
    };
    // A low window has no room for the usual space, and would squeeze the last button.
    let (between, parts) = if app.short() {
        (sp.space_xxs, sp.space_xxs)
    } else {
        (sp.space_xs, sp.space_s)
    };
    let mut kinds = column::with_capacity(5)
        .spacing(between)
        .push(radio(fl!("save-searchable"), Format::SearchablePdf))
        .push(radio(fl!("save-pdf"), Format::Pdf))
        .push(radio(fl!("save-pictures"), Format::Jpeg))
        .push(radio(fl!("save-text"), Format::Text));
    if saving.format.is_picture() {
        let at = usize::from(saving.format == Format::Png);
        kinds = kinds.push(widget::dropdown(&app.picture_names, Some(at), |i| {
            Message::SaveFormat(if i == 1 { Format::Png } else { Format::Jpeg })
        }));
    }
    let folder = row::with_capacity(2)
        .align_y(Alignment::Center)
        .spacing(sp.space_xs)
        .push(
            widget::container(widget::tooltip(
                widget::text::body(folder_name(&saving.folder))
                    .wrapping(Wrapping::None)
                    .ellipsize(Ellipsize::Middle(EllipsizeHeightLimit::Lines(1))),
                widget::text::body(saving.folder.display().to_string()),
                widget::tooltip::Position::Top,
            ))
            .width(Length::Fill),
        )
        .push(button::standard(fl!("save-choose")).on_press(Message::ChooseFolder));
    let mut content = column::with_capacity(5)
        .spacing(parts)
        .push(kinds)
        .push(folder);
    if !matches!(saving.format, Format::Png | Format::Text) {
        let size = widget::dropdown(&app.quality_names, Some(saving.quality), Message::Quality);
        content = content.push(settings::item::builder(fl!("save-size")).control(size));
    }
    content = content.push(
        button::standard(fl!("save-as"))
            .width(Length::Fill)
            .on_press_maybe(app.can_save().then_some(Message::Command(Command::SaveAs))),
    );
    let card = widget::container(content)
        .padding(parts)
        .width(Length::Fixed(300.0))
        .class(theme::Container::Dropdown);
    // The popover closes at a press that nothing takes, and a radio takes only the release.
    widget::mouse_area(card)
        .on_press(Message::SaveChoices(true))
        .into()
}

/// How far the save under way is.
fn progress(done: usize, total: usize) -> String {
    if done < total {
        fl!("saving-progress", number = (done + 1), total = total)
    } else {
        fl!("saving-finishing")
    }
}

/// One line of words that ends in an ellipsis where there is no room.
fn line_of<'a>(words: widget::Text<'a, cosmic::Theme>) -> widget::Text<'a, cosmic::Theme> {
    words
        .wrapping(Wrapping::None)
        .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
}

/// `words` such as "PDF in Documents", which open the choices. They take `width`, with the
/// arrow at its end.
fn place<'a>(app: &'a App, words: String, width: Length) -> Element<'a, Message> {
    let content = row::with_capacity(2)
        .align_y(Alignment::Center)
        // The button puts its content at its top.
        .height(Length::Fill)
        .spacing(theme::spacing().space_xxs)
        .push(line_of(widget::text::body(words.clone())).width(width))
        .push(widget::icon(
            widget::icon::from_name("pan-down-symbolic")
                .size(16)
                .handle(),
        ));
    let button = button::custom(content)
        .class(theme::Button::Text)
        .padding([0, theme::spacing().space_xxs])
        .height(Length::Fixed(place_height()))
        .width(width)
        .name(words)
        .on_press(Message::SaveChoices(!app.saving.open))
        .id(widget::Id::new(WHERE));
    let mut popover = widget::popover(alone(button));
    if app.saving.open {
        popover = popover
            .popup(choices(app))
            .position(widget::popover::Position::Top)
            .on_close(Message::SaveChoices(false));
    }
    popover.into()
}

fn name<'a>(app: &'a App) -> Element<'a, Message> {
    let field = widget::text_input(fl!("save-name"), &app.saving.name)
        .id(widget::Id::new(NAME))
        .on_input(Message::SaveName)
        .on_submit(|_| Message::NameEntered)
        .on_unfocus(Message::NameLeft)
        // The dense spacing leaves the words against the edge.
        .padding([
            theme::spacing().space_xxs,
            theme::spacing().space_xs.max(10),
        ])
        .width(Length::Fill);
    alone(field)
}

/// A button of the block, its words in the middle.
fn wide_button<'a>(
    words: String,
    class: theme::Button,
    width: Length,
    press: Option<Message>,
) -> button::Button<'a, Message> {
    button::custom(
        // A container of the usual class would give the words the window's text color, not the button's.
        widget::container(line_of(widget::text::body(words.clone())))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .class(theme::Container::custom(|_| Default::default())),
    )
    .class(class)
    .width(width)
    .height(Length::Fixed(button_height()))
    .name(words)
    .on_press_maybe(press)
}

/// The width of a button that is as wide as its words ask.
fn button_width(words: &str) -> f32 {
    let sides = 2 * theme::spacing().space_s + 8;
    (super::fit::width(words) + f32::from(sides)).max(90.0)
}

/// Save, and while a save is under way how far it is and Cancel.
fn action<'a>(app: &'a App, width: Length) -> Element<'a, Message> {
    if let Some(Stage::Running { done, total }) = app.saving.stage {
        let cancel = button::standard(fl!("cancel")).on_press(Message::SaveClose);
        let words = widget::text::body(progress(done, total));
        return row::with_capacity(2)
            .align_y(Alignment::Center)
            .spacing(theme::spacing().space_xs)
            .height(Length::Fixed(button_height()))
            .push(words.width(width))
            .push(alone(cancel.id(widget::Id::new(SAVE))))
            .into();
    }
    let press = app.can_save().then_some(Message::Command(Command::Save));
    let button =
        wide_button(fl!("save"), theme::Button::Suggested, width, press).id(widget::Id::new(SAVE));
    let Some(hold) = app.hold() else {
        return alone(button);
    };
    let why = match hold {
        Hold::Scanning => fl!("save-scanning"),
        Hold::Cleaning => fl!("save-cleaning"),
    };
    alone(widget::tooltip(
        button,
        widget::text::body(why),
        widget::tooltip::Position::Top,
    ))
}

/// The saved file's name, or how many files there are, over the folder they are in.
fn written<'a>(app: &App, file: &Path) -> Element<'a, Message> {
    let folder = file.parent().unwrap_or(file);
    let name = match app.saving.files {
        0 | 1 => file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        count => fl!("saved-files", count = count),
    };
    let whole = |words: widget::Text<'a, cosmic::Theme>, whole: String| {
        widget::tooltip(
            words,
            widget::text::body(whole),
            widget::tooltip::Position::Top,
        )
    };
    let saved = fl!("saved-in", folder = folder_name(folder));
    column::with_capacity(2)
        .width(Length::Fill)
        .push(whole(line_of(widget::text::heading(name.clone())), name))
        .push(whole(
            line_of(widget::text::caption(saved)).class(theme::Text::Custom(super::style::muted)),
            folder.display().to_string(),
        ))
        .into()
}

/// Open and Show in Files, of one width.
fn opening<'a>(file: &Path, width: Length) -> [Element<'a, Message>; 2] {
    let button = |words: String, message: Message| -> Element<'a, Message> {
        wide_button(words, theme::Button::Standard, width, Some(message)).into()
    };
    [
        button(fl!("toast-open"), Message::OpenFile(file.to_path_buf())),
        button(fl!("toast-show"), Message::ShowFile(file.to_path_buf())),
    ]
}

/// The saved file, unless another is being written.
fn shown_file(app: &App) -> Option<&Path> {
    app.saved_file().filter(|_| !app.saving.running())
}

/// Whether the name field is on screen, for a window with pages.
pub fn has_name_field(app: &App) -> bool {
    shown_file(app).is_none()
}

/// How high `block` is.
pub fn block_height() -> f32 {
    let sp = theme::spacing();
    let gaps = f32::from(sp.space_xxxs + 2 * sp.space_xxs);
    field_height() + place_height() + button_height() + gaps + 1.0
}

/// The block at the bottom of the side bar.
pub fn block(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let (top, bottom): (Element<'_, Message>, Element<'_, Message>) = match shown_file(app) {
        Some(file) => {
            let [open, show] = opening(file, Length::Fill);
            let buttons = row::with_capacity(2).spacing(sp.space_xxs);
            (
                widget::container(written(app, file))
                    .padding([0, sp.space_xxs])
                    .into(),
                buttons.push(open).push(show).into(),
            )
        }
        None => (
            column::with_capacity(2)
                .spacing(sp.space_xxxs)
                .push(widget::container(name(app)).height(Length::Fixed(field_height())))
                .push(
                    widget::container(place(app, summary(&app.saving), Length::Fill))
                        .height(Length::Fixed(place_height())),
                )
                .into(),
            action(app, Length::Fill),
        ),
    };
    let height = field_height() + f32::from(sp.space_xxxs) + place_height();
    column::with_capacity(3)
        .spacing(sp.space_xxs)
        .push(widget::divider::horizontal::default())
        .push(widget::container(top).height(Length::Fixed(height)))
        .push(bottom)
        .into()
}

/// The same in one line: under the page where the side bar is put away, and at the bottom of
/// a narrow window.
pub fn line(app: &App) -> Element<'_, Message> {
    let line = row::with_capacity(3)
        .align_y(Alignment::Center)
        .spacing(theme::spacing().space_xxs)
        .height(Length::Fixed(button_height()));
    if let Some(file) = shown_file(app) {
        let wide = button_width(&fl!("toast-open")).max(button_width(&fl!("toast-show")));
        let [open, show] = opening(file, Length::Fixed(wide));
        return line.push(written(app, file)).push(open).push(show).into();
    }
    let drawer = match app.open_drawer() {
        Some(_) if !app.narrow() => super::app::DRAWER,
        _ => 0.0,
    };
    let words = summary(&app.saving);
    let words = if app.width - drawer - super::fit::width(&words) < BESIDE_WORDS {
        kind_word(app.saving.format).to_owned()
    } else {
        words
    };
    let save = if app.saving.running() {
        Length::Shrink
    } else {
        Length::Fixed(button_width(&fl!("save")))
    };
    line.push(name(app))
        .push(place(app, words, Length::Shrink))
        .push(action(app, save))
        .into()
}

/// What Enter does in the dialog of a failed save: what its main button does.
pub fn main_action(failure: &SaveFailure) -> Message {
    match failure {
        SaveFailure::NoTextReader => Message::WithoutText,
        f if f.folder_may_help() => Message::SaveElsewhere,
        _ => Message::SaveClose,
    }
}

pub fn failure_words(failure: &SaveFailure) -> String {
    match failure {
        SaveFailure::NoTextReader => fl!("failed-no-text"),
        SaveFailure::NoSpace => fl!("failed-space"),
        SaveFailure::NotAllowed => fl!("failed-allowed"),
        SaveFailure::Page => fl!("failed-page"),
        SaveFailure::Exists | SaveFailure::Other => fl!("failed-other"),
    }
}

/// The dialog of a save that failed. One under way has none: the window stays in use.
pub fn dialog<'a>(failure: SaveFailure) -> Element<'a, Message> {
    let dialog = widget::dialog().max_width(520.0);
    let close = |words: String| button::standard(words).on_press(Message::SaveClose);
    let body = failure_words(&failure);
    let dialog = dialog.title(fl!("failed-title")).body(body);
    if failure == SaveFailure::NoTextReader {
        dialog
            .primary_action(
                button::suggested(fl!("failed-without-text")).on_press(Message::WithoutText),
            )
            .secondary_action(close(fl!("close")))
    } else if failure.folder_may_help() {
        dialog
            .primary_action(
                button::suggested(fl!("failed-other-folder")).on_press(Message::SaveElsewhere),
            )
            .secondary_action(close(fl!("cancel")))
    } else {
        dialog.primary_action(close(fl!("close")))
    }
    .into()
}

/// The name a document takes from the files it is begun with: that of a PDF, which the
/// person then only adds to.
pub fn name_from(files: &[PathBuf]) -> Option<String> {
    let first = files.first()?;
    let pdf = first.extension()?.eq_ignore_ascii_case("pdf");
    let name = first.file_stem()?.to_str()?;
    pdf.then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_asked_for_while_a_page_is_cleaned_is_written_once_it_is() {
        let mut saving = Saving::new(PathBuf::new(), PathBuf::new());
        assert!(!saving.due(false));
        saving.wanted = true;
        assert!(!saving.due(true));
        assert!(saving.due(false));
        assert!(!saving.due(false));
    }

    #[test]
    fn a_typed_name_goes_with_the_document_and_comes_back_with_it() {
        let mut saving = Saving::new(PathBuf::new(), PathBuf::new());
        (saving.name, saving.typed) = ("Lease".into(), true);
        saving.new_document(4);
        assert!(!saving.typed);
        assert_ne!(saving.name, "Lease");
        // Another step is taken back first.
        saving.undone(5);
        assert!(!saving.typed);
        saving.undone(4);
        assert_eq!((saving.name.as_str(), saving.typed), ("Lease", true));
        // A name typed for the new document is not overwritten.
        saving.new_document(4);
        (saving.name, saving.typed) = ("Receipt".into(), true);
        saving.undone(4);
        assert_eq!(saving.name, "Receipt");
    }

    #[test]
    fn a_suggested_name_never_replaces_a_typed_one_or_one_being_written() {
        let mut saving = Saving::new(PathBuf::new(), PathBuf::new());
        saving.suggest(Some("Lease".into()));
        assert_eq!((saving.name.as_str(), saving.typed), ("Lease", false));
        assert_eq!(saving.kept().name, None);
        saving.wanted = true;
        saving.suggest(Some("Receipt".into()));
        assert_eq!(saving.name, "Lease");
        saving.wanted = false;
        saving.suggest(None);
        assert_eq!(saving.name, default_name());
        (saving.name, saving.typed) = ("Mine".into(), true);
        saving.suggest(Some("Receipt".into()));
        assert_eq!(saving.name, "Mine");
    }

    #[test]
    fn a_save_counts_until_something_it_was_asked_for_changes() {
        let mut saving = Saving::new(PathBuf::from("/d"), PathBuf::from("/p"));
        assert_eq!(saving.file_of("lease"), None);
        saving.ask("lease");
        assert_eq!(saving.file_of("lease"), None);
        saving.done(PathBuf::from("/d/lease (2).pdf"));
        assert_eq!(saving.file_of("lease"), Some(Path::new("/d/lease (2).pdf")));
        assert_eq!(saving.file_of("rent"), None);
        saving.format = Format::Jpeg;
        assert_eq!(saving.file_of("lease"), None);
        saving.format = Format::SearchablePdf;
        saving.folder = PathBuf::from("/e");
        assert_eq!(saving.file_of("lease"), None);
    }

    #[test]
    fn a_save_is_under_way_from_the_asking_until_its_dialog_is_gone() {
        let mut saving = Saving::new(PathBuf::from("/nowhere"), PathBuf::new());
        assert!(!saving.under_way());
        saving.wanted = true;
        assert!(saving.under_way());
        saving.wanted = false;
        for stage in [
            Stage::Running { done: 0, total: 1 },
            Stage::Failed(SaveFailure::Other),
        ] {
            saving.stage = Some(stage);
            assert!(saving.under_way());
        }
    }
}
