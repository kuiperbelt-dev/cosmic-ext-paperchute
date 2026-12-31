//! The header, how the window is divided, the message over the pages and the list of keys.

use cosmic::iced::Length;
use cosmic::widget::menu::{self, Item};
use cosmic::widget::{self, button, column, row};
use cosmic::{Element, theme};
use scan_core::look::Mode;

use super::app::{App, MenuAction, Message};
use super::{save, side, stage, start, style};
use crate::fl;
use crate::keys::{self, Command};

/// What libcosmic keeps free at each side of a window's content.
const WINDOW_MARGIN: u16 = 7;

/// The entry of a menu for a command, gray while it cannot be used.
pub fn menu_item(app: &App, command: Command) -> Item<MenuAction, String> {
    if app.enabled(command) {
        Item::Button(command.words(), None, MenuAction(command))
    } else {
        Item::ButtonDisabled(command.words(), None, MenuAction(command))
    }
}

pub fn header_start(app: &App) -> Vec<Element<'_, Message>> {
    let item = |command: Command| menu_item(app, command);
    use Command::*;
    // The menu says what the big button says.
    let scan = match app.doc.held() {
        0 => fl!("scan"),
        _ => fl!("next-page"),
    };
    let scan = if app.enabled(Scan) {
        Item::Button(scan, None, MenuAction(Scan))
    } else {
        Item::ButtonDisabled(scan, None, MenuAction(Scan))
    };
    let file = vec![
        item(StartOver),
        Item::Divider,
        scan,
        item(Add),
        item(Save),
        item(SaveAs),
        item(ShowFolder),
        Item::Divider,
        item(Close),
    ];
    let edit = vec![
        item(Undo),
        Item::Divider,
        item(Copy),
        item(CopyAll),
        item(SelectAll),
        item(Find),
        Item::Divider,
        item(ScanAgain),
        item(RotateLeft),
        item(RotateRight),
        item(Earlier),
        item(Later),
        item(SwapSides),
        item(Reverse),
        Item::Divider,
        item(Corners),
        item(Delete),
    ];
    let words = if app.doc.aside().1 {
        fl!("menu-show-blank")
    } else {
        fl!("menu-show-left-out")
    };
    let blank = if app.enabled(ShowBlank) {
        Item::CheckBox(words, None, app.show_blank, MenuAction(ShowBlank))
    } else {
        Item::ButtonDisabled(words, None, MenuAction(ShowBlank))
    };
    let view = vec![
        item(ZoomIn),
        item(ZoomOut),
        item(ZoomFit),
        Item::Divider,
        blank,
        Item::Divider,
        item(ScanSettings),
        item(Scanners),
        Item::Divider,
        item(Shortcuts),
        Item::Divider,
        item(About),
    ];
    let bar = widget::responsive_menu_bar()
        .item_width(menu::ItemWidth::Uniform(280))
        // Dividers take their own height, not a whole row.
        .item_height(menu::ItemHeight::Dynamic(40));
    let bar = bar.into_element(
        &app.core,
        &app.menu_keys,
        app.menus.id(),
        Message::Surface,
        vec![
            (fl!("menu-file"), file),
            (fl!("menu-edit"), edit),
            (fl!("menu-view"), view),
        ],
    );
    // The side bar can be put away, once there is one.
    let pages = two_panes(app);
    let first: Element<'_, Message> = if pages && !app.narrow() {
        widget::nav_bar_toggle()
            .active(!app.side_hidden)
            .on_toggle(Message::ToggleSide)
            .into()
    } else {
        widget::container(widget::icon::from_name("scanner-symbolic").size(16))
            .padding([0, theme::spacing().space_xxs])
            .into()
    };
    vec![first, bar]
}

/// The longest message that leaves room for its buttons beside it.
const LONGEST_BESIDE: usize = 50;

/// The message over the pages, with what can be done about it.
pub fn note(app: &App) -> Option<Element<'_, Message>> {
    let sp = theme::spacing();
    let note = app.note.as_ref()?;
    let line = || {
        row::with_capacity(4)
            .align_y(cosmic::iced::Alignment::Center)
            .spacing(sp.space_xs)
    };
    let buttons = note
        .actions
        .iter()
        .enumerate()
        .fold(line(), |line, (at, (words, _))| {
            line.push(button::standard(words.clone()).on_press(Message::NoteAction(at)))
        })
        .push(
            button::icon(widget::icon::from_name("window-close-symbolic"))
                .name(fl!("close"))
                .on_press(Message::NoteGone),
        );
    let words = widget::text::body(note.words.clone());
    // Long words would push the buttons out of sight beside them.
    let below_words = app.narrow() || note.words.chars().count() > LONGEST_BESIDE;
    let content: Element<'_, Message> = if below_words && !note.actions.is_empty() {
        column::with_capacity(2)
            .align_x(cosmic::iced::Alignment::Center)
            .spacing(sp.space_xxs)
            .push(words)
            .push(buttons)
            .into()
    } else {
        line().push(words).push(buttons).into()
    };
    // Several lines need room from the rounded corners.
    let stacked = below_words && !note.actions.is_empty();
    let (high, wide) = if note.files.len() > 1 || stacked {
        (sp.space_s, sp.space_m)
    } else {
        (sp.space_xxs, sp.space_s)
    };
    let card = style::raised(content).padding([high, sp.space_xxs, high, wide]);
    // The line about pages left out stays in sight under it.
    let footed = app.doc.aside().0 > 0 || app.waiting() > 0;
    let below = if footed { sp.space_l } else { sp.space_xs };
    Some(
        widget::container(card)
            .center_x(Length::Fill)
            .align_bottom(Length::Fill)
            .padding([sp.space_xs, sp.space_xs, below, sp.space_xs])
            .into(),
    )
}

/// Whether the window is divided into the scanner and pages, and the page. The opening screen
/// is for a window that has neither pages nor had a scan.
pub fn two_panes(app: &App) -> bool {
    !app.doc.pages().is_empty() || app.scanning.has_scanned()
}

/// The opening screen until there is a page or a scan, then the scanner and the pages with
/// the page on screen beside them, or under them in a narrow window.
pub fn content(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    // libcosmic keeps `WINDOW_MARGIN` free at both sides of the window. The content stands
    // `space_xs` further in than that, except at the left of a wide window, where the margin
    // counts toward it, and before a drawer, where the drawer's gap does.
    let left = if app.narrow() {
        sp.space_xs
    } else {
        sp.space_xs.saturating_sub(WINDOW_MARGIN)
    };
    let beside_drawer = !app.narrow() && app.open_drawer().is_some();
    let right = if beside_drawer {
        sp.space_xs.saturating_sub(sp.space_xxs)
    } else {
        sp.space_xs
    };
    let around = [0, right, sp.space_xs, left];
    if !two_panes(app) {
        return widget::container(start::screen(app)).padding(around).into();
    }
    let body: Element<'_, Message> = if app.narrow() {
        column::with_capacity(2)
            .spacing(sp.space_xxs)
            .push(widget::container(stage::stage(app)).height(Length::Fill))
            .push(side::below(app))
            .into()
    } else {
        let mut line = row::with_capacity(2).spacing(sp.space_xs);
        if !app.side_hidden {
            line = line.push(side::bar(app));
        }
        // Without the side bar, or in a low one, saving goes under the page.
        let under = (app.side_hidden || app.short()) && !app.doc.pages().is_empty();
        let page = column::with_capacity(2)
            .spacing(sp.space_xxs)
            .push(widget::container(stage::stage(app)).height(Length::Fill))
            .push_maybe(under.then(|| save::line(app)));
        line.push(page).into()
    };
    widget::container(body)
        .padding(around)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// A line of the shortcuts view: its words, and the commands whose keys it shows.
type Line = (String, Vec<Command>);

/// The keys, from the table the window handles, in groups in the order of the menus. Ones
/// that belong together share a line.
pub fn shortcut_groups() -> Vec<(String, Vec<Line>)> {
    use Command::*;
    let one = |c: Command| (c.words(), vec![c]);
    vec![
        (
            fl!("menu-file"),
            vec![
                one(StartOver),
                one(Scan),
                one(Add),
                one(Save),
                one(SaveAs),
                one(Close),
            ],
        ),
        (
            fl!("menu-edit"),
            vec![
                one(Undo),
                one(Copy),
                one(CopyAll),
                one(SelectAll),
                one(Find),
                (fl!("key-rotate"), vec![RotateLeft, RotateRight]),
                (fl!("key-move-page"), vec![Earlier, Later]),
                one(Corners),
                one(Delete),
                (
                    fl!("key-look"),
                    [Mode::Color, Mode::Magic, Mode::Gray, Mode::BlackWhite]
                        .map(Look)
                        .to_vec(),
                ),
            ],
        ),
        (
            fl!("menu-view"),
            vec![
                (fl!("key-zoom"), vec![ZoomIn, ZoomOut, ZoomFit]),
                one(ScanSettings),
                one(Shortcuts),
            ],
        ),
        (
            fl!("key-group-pages"),
            vec![
                (fl!("key-move"), vec![Left, Right, Up, Down]),
                (fl!("key-ends"), vec![First, Last]),
                (
                    fl!("key-extend"),
                    vec![ExtendLeft, ExtendRight, ExtendUp, ExtendDown],
                ),
                (fl!("key-step"), vec![StepLeft, StepRight]),
                (fl!("key-pick"), vec![Pick]),
            ],
        ),
    ]
}

pub fn shortcuts<'a>() -> Element<'a, Message> {
    let table = keys::table();
    // A long run of keys goes under its words, which it would squeeze.
    let add = |section: widget::settings::Section<'a, Message>, words: String, chords: String| {
        let long = chords.chars().count() > 20;
        let keys = widget::text::body(chords).class(theme::Text::Custom(style::muted));
        let item = widget::settings::item::builder(words);
        if long {
            section.add(item.flex_control(keys))
        } else {
            section.add(item.control(keys))
        }
    };
    let mut groups: Vec<Element<'a, Message>> = Vec::new();
    for (title, lines) in shortcut_groups() {
        let mut section = widget::settings::section().title(title);
        for (words, commands) in lines {
            let chords: Vec<String> = table
                .iter()
                .filter(|(c, _)| commands.contains(c))
                .map(|(_, bind)| keys::shown(bind))
                .collect();
            section = add(section, words, chords.join(", "));
        }
        groups.push(section.into());
    }
    // Keys of the corners editor, which are not commands.
    let mut corners = widget::settings::section().title(fl!("crop-short"));
    corners = add(corners, fl!("key-corner"), fl!("key-name-tab"));
    corners = add(corners, fl!("key-nudge"), "← → ↑ ↓".into());
    corners = add(corners, fl!("key-back"), fl!("key-name-esc"));
    groups.push(corners.into());
    widget::settings::view_column(groups).into()
}
