//! The scanner and what it is asked for: its card, Document or Photo, Scan, and the pages
//! under them.

use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit, Wrapping};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, button, column, row, segmented_control};
use cosmic::{Element, theme};
use cosmic_ext_parts::device_art::{self, Device, Scanner};
use cosmic_ext_parts::named::alone;

use super::app::{App, Drawer, Message};
use super::scanning::{Button, Status, card_words};
use super::{pages, save, style};
use crate::fl;
use crate::keys::Command;
use crate::kind::Connection;
use crate::prefs::Art;

/// The width of the side bar: two columns of pages and their scrollbar fit in it.
pub fn width() -> f32 {
    let between = f32::from(theme::spacing().space_xxxs);
    (2.0 * super::pages::cell_size().0 + between + 8.0).max(264.0)
}
pub const SCAN: &str = "scan";

/// The state of the chosen scanner in words, the same wherever it is shown.
fn state_words(app: &App) -> String {
    let s = &app.scanning;
    match s.status() {
        Status::Looking => fl!("scanner-looking"),
        Status::NotFound => fl!("scanner-none"),
        Status::Choose => fl!("scanner-choose"),
        Status::NotConnected => fl!("scanner-away"),
        Status::NotResponding => fl!("scanner-silent"),
        Status::Connecting => fl!("scanner-connecting"),
        Status::Ready if s.one_side() => fl!("scan-one-side"),
        Status::Ready => fl!("scanner-ready"),
        Status::Scanning => {
            if let Some(count) = s.so_far() {
                return fl!("scanner-so-far", count = count);
            }
            let again = s.again().and_then(|a| a.number);
            fl!(
                "scanner-scanning",
                number = again.unwrap_or(app.doc.held() + 1)
            )
        }
        Status::Canceling => fl!("scan-canceling"),
        Status::Silence => fl!("scan-silence"),
        Status::NextSheet => match s.again().map(|a| a.number) {
            Some(Some(number)) => fl!("scan-put-again", number = number),
            Some(None) => fl!("scan-put-again-aside"),
            None => fl!("scan-next"),
        },
        Status::Wrong(kind) => {
            let pages = !app.doc.pages().is_empty();
            card_words(kind, &button_label(app), pages)
        }
    }
}

/// The state, and how the scanner is connected when nothing is wrong.
pub fn status_words(app: &App) -> String {
    let s = &app.scanning;
    let words = state_words(app);
    let by = s
        .chosen()
        .filter(|_| matches!(s.status(), Status::Ready | Status::Connecting) && !s.one_side())
        .and_then(|at| s.connection(at));
    match by {
        Some(by) => format!("{words} · {}", connection_words(by)),
        None => words,
    }
}

/// How it is connected and what more it says it can do, for a card.
pub fn details(app: &App, at: usize) -> Option<String> {
    let s = &app.scanning;
    let by = s.connection(at).map(connection_words);
    let both = s.both_sides(at).then(|| fl!("source-both"));
    let words: Vec<String> = by.into_iter().chain(both).collect();
    (!words.is_empty()).then(|| words.join(" · "))
}

pub fn connection_words(by: Connection) -> String {
    match by {
        Connection::Usb => "USB".into(),
        Connection::Network => fl!("connection-network"),
    }
}

/// The state with its mark, as the card and the opening screen show it.
pub fn state<'a>(app: &App) -> Element<'a, Message> {
    marked(app, status_words(app))
}

/// The same without how it is connected, for a row that says that of every scanner.
pub fn state_alone<'a>(app: &App) -> Element<'a, Message> {
    marked(app, state_words(app))
}

fn marked<'a>(app: &App, words: String) -> Element<'a, Message> {
    let status = app.scanning.status();
    let words = widget::text::caption(words);
    match status {
        Status::Ready if app.scanning.one_side() => {
            words.class(theme::Text::Custom(style::warning)).into()
        }
        Status::Wrong(_) | Status::NotResponding => {
            words.class(theme::Text::Custom(style::warning)).into()
        }
        Status::NextSheet => words.class(theme::Text::Custom(style::accent)).into(),
        Status::Ready | Status::NotConnected => row::with_capacity(2)
            .align_y(Alignment::Center)
            .spacing(status_gap())
            .push(style::dot(status == Status::Ready))
            .push(words.class(theme::Text::Custom(style::muted)))
            .into(),
        _ => words.class(theme::Text::Custom(style::muted)).into(),
    }
}

/// The space between the state's dot and its words.
fn status_gap() -> u16 {
    let sp = theme::spacing();
    (sp.space_xxxs + sp.space_xxs) / 2
}

/// A scanner of a list: there, not there, or there and silent.
pub fn presence<'a>(away: bool, silent: bool) -> Element<'a, Message> {
    let words = match (away, silent) {
        (true, _) => fl!("scanner-away"),
        (false, true) => fl!("scanner-silent"),
        (false, false) => fl!("scanner-ready"),
    };
    row::with_capacity(2)
        .align_y(Alignment::Center)
        .spacing(status_gap())
        .push(style::dot(!away && !silent))
        .push(style::caption(words))
        .into()
}

/// The button to the scan settings, shown as pressed while they are open.
fn settings_button(app: &App) -> Element<'_, Message> {
    button::icon(widget::icon::from_name("preferences-system-symbolic"))
        .name(fl!("scan-settings"))
        .tooltip(crate::keys::hinted(
            &fl!("scan-settings"),
            crate::keys::Command::ScanSettings,
        ))
        .selected(app.open_drawer() == Some(Drawer::Settings))
        .on_press(Message::Drawer(Drawer::Settings))
        .into()
}

/// The picture of the chosen scanner, `width` wide.
pub fn picture<'a>(app: &App, width: f32) -> Element<'a, Message> {
    let s = &app.scanning;
    let at = s.chosen();
    let kind = at.and_then(|at| s.card_of(at)).map_or(Art::Sheet, |c| c.1);
    let off = at.is_none_or(|at| s.is_away(at) || s.is_silent(at));
    art(kind, width, off)
}

/// The picture of a kind of scanner `width` wide; `off` when it is not there.
pub fn art<'a>(kind: Art, width: f32, off: bool) -> Element<'a, Message> {
    let scanner = match kind {
        Art::Glass => Scanner::Glass,
        Art::Both => Scanner::Both,
        Art::Stack => Scanner::Stack,
        Art::Sheet => Scanner::Sheet,
        Art::AllInOne => Scanner::AllInOne,
    };
    device_art::picture(&Device::Scanner(scanner), width, off)
}

fn card<'a>(app: &'a App) -> Element<'a, Message> {
    let sp = theme::spacing();
    let s = &app.scanning;
    let name = s
        .chosen()
        .and_then(|at| s.card_of(at))
        .map_or_else(|| fl!("scanner"), |c| c.0);
    let full = name.clone();
    let words = column::with_capacity(2)
        .push(
            widget::text::heading(name)
                .wrapping(Wrapping::None)
                .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1))),
        )
        .push(state(app))
        .width(Length::Fill);
    let content = row::with_capacity(3)
        .align_y(Alignment::Center)
        .spacing(sp.space_xs)
        .push(picture(app, 52.0))
        .push(words)
        .push(widget::icon(
            widget::icon::from_name("go-next-symbolic")
                .size(16)
                .handle(),
        ));
    let status = s.status();
    let card = button::custom(content)
        .padding([sp.space_xxs, sp.space_xs])
        .width(Length::Fill)
        .class(style::card_button(
            status == Status::NextSheet,
            matches!(status, Status::Wrong(_)),
        ))
        .name(fl!("scanner-pick"))
        .on_press(Message::Drawer(Drawer::Scanners));
    // The name in full, where the card beside the page is too narrow for it.
    if app.narrow() || super::fit::width(&full) <= width() - 108.0 {
        return card.into();
    }
    widget::tooltip(
        card,
        widget::text::body(full),
        widget::tooltip::Position::Bottom,
    )
    .into()
}

/// Document or Photo, and the button to the other settings.
pub fn presets(app: &App) -> Element<'_, Message> {
    row::with_capacity(2)
        .align_y(Alignment::Center)
        .spacing(theme::spacing().space_xxs)
        .push(
            segmented_control::horizontal(&app.kinds)
                .on_activate(Message::Kind)
                .button_padding([0, 0, 0, 0])
                .button_spacing(theme::spacing().space_xxxs)
                .width(Length::Fill),
        )
        .push(settings_button(app))
        .into()
}

pub fn button_words(button: Button) -> String {
    match button {
        Button::Scan => fl!("scan"),
        Button::NextPage => fl!("next-page"),
        Button::Cancel => fl!("cancel"),
        Button::Done => fl!("done"),
        Button::TryAgain => fl!("try-again"),
        Button::SearchAgain => fl!("search-again"),
    }
}

/// What the big button says.
pub fn button_label(app: &App) -> String {
    let (kind, _) = app.scanning.button(app.doc.held());
    // After a save the pages shown are done with, and a scan starts the next document.
    if kind == Button::Scan && !app.doc.pages().is_empty() && app.doc.saved {
        fl!("new-scan")
    } else if kind == Button::SearchAgain && app.scanning.searching() {
        fl!("scanner-searching")
    } else {
        button_words(kind)
    }
}

/// The big button: scan or the next page, which becomes Cancel, Done or Try again in the
/// same place. It is `height` high, or more where COSMIC's own buttons are large.
pub fn scan_button<'a>(app: &'a App, height: f32) -> Element<'a, Message> {
    let sp = theme::spacing();
    let height = height.max(f32::from(sp.space_l + sp.space_xs));
    let (kind, choice) = app.scanning.button(app.doc.held());
    let words = button_label(app);
    let (icon, main) = match kind {
        Button::Done => ("object-select-symbolic", true),
        Button::Cancel => ("window-close-symbolic", false),
        Button::Scan | Button::NextPage | Button::TryAgain | Button::SearchAgain => {
            ("scanner-symbolic", true)
        }
    };
    let press = choice.map(Message::Scanner);
    let content = row::with_capacity(2)
        .align_y(Alignment::Center)
        .spacing(theme::spacing().space_xxs)
        .push(widget::icon(widget::icon::from_name(icon).size(20).handle()).size(20))
        .push(widget::text::title4(words.clone()));
    let button = button::custom(
        // A container of the usual class would give the words the window's text color, not the button's.
        widget::container(content)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .class(theme::Container::custom(|_| Default::default())),
    )
    .class(if main {
        theme::Button::Suggested
    } else {
        theme::Button::Standard
    })
    .width(Length::Fill)
    .height(Length::Fixed(height))
    .name(words)
    .on_press_maybe(press)
    .id(widget::Id::new(SCAN));
    alone(button)
}

/// How many pages there are, with Swap sides where sheets were read on both, and Discard.
fn pages_line(app: &App) -> Option<Element<'_, Message>> {
    if app.doc.pages().is_empty() {
        return None;
    }
    let count = fl!("page-count", count = app.doc.numbered());
    let discard = app
        .enabled(Command::StartOver)
        .then(|| button::standard(fl!("discard")).on_press(Message::Command(Command::StartOver)));
    let words = [&count, &fl!("swap-sides"), &fl!("discard")].map(|w| super::fit::width(w));
    let sp = theme::spacing();
    // Two buttons with their sides, the space before the count and between the three.
    let around = f32::from(4 * sp.space_s + sp.space_xxs + 2 * sp.space_xxxs);
    let room = if app.narrow() {
        app.width - f32::from(2 * sp.space_xs)
    } else {
        width()
    };
    // Where the three do not fit, the count goes, which the pages' numbers tell too. The
    // menus have Swap sides where even the two buttons do not fit.
    let counted = words.iter().sum::<f32>() + around <= room;
    let fits = words[1] + words[2] + around <= room;
    let swap = (fits && app.enabled(Command::SwapSides)).then(|| {
        button::standard(fl!("swap-sides"))
            .tooltip(fl!("menu-swap-sides"))
            .on_press(Message::Command(Command::SwapSides))
    });
    let line = row::with_capacity(4)
        .align_y(Alignment::Center)
        .spacing(theme::spacing().space_xxxs)
        .push_maybe((counted || swap.is_none()).then(|| widget::text::body(count)))
        .push(widget::space::horizontal())
        .push_maybe(swap)
        .push_maybe(discard);
    Some(line.padding([0, 0, 0, theme::spacing().space_xxs]).into())
}

/// The window height from which the side bar holds its pages and saving. In a lower window
/// saving goes under the page, and a narrow one leaves out the card and the pages.
pub fn full_height() -> f32 {
    let sp = theme::spacing();
    // The header, a little of the page list and the space under it all.
    let around = 48.0 + 60.0 + f32::from(sp.space_xs);
    let card = f32::from(2 * sp.space_xxs) + 42.0;
    let scan = 44.0_f32.max(f32::from(sp.space_l + sp.space_xs));
    // Document or Photo, and the line of the pages.
    let lines = f32::from(2 * sp.space_l);
    around + card + scan + lines + save::block_height() + f32::from(6 * sp.space_xxs)
}

/// The side bar beside the page.
pub fn bar(app: &App) -> Element<'_, Message> {
    column::with_capacity(6)
        .spacing(theme::spacing().space_xxs)
        .width(Length::Fixed(width()))
        .height(Length::Fill)
        .push(card(app))
        .push(presets(app))
        .push(scan_button(app, 44.0))
        .push_maybe(pages_line(app))
        .push(pages::list(app, false))
        .push_maybe((!app.doc.pages().is_empty() && !app.short()).then(|| save::block(app)))
        .into()
}

/// The same under the page, in a narrow window.
pub fn below(app: &App) -> Element<'_, Message> {
    let has = !app.doc.pages().is_empty();
    let mut column = column::with_capacity(5).spacing(theme::spacing().space_xxs);
    // A low window keeps the scan and Save buttons; the arrows still turn the pages.
    let short = has && app.short();
    if !short && (has || app.scanning.running_feed().is_some()) {
        column = column
            .push_maybe(pages_line(app))
            .push(pages::list(app, true));
    }
    column = column.push_maybe((!short).then(|| card(app)));
    if !has {
        return column
            .push(presets(app))
            .push(scan_button(app, 44.0))
            .into();
    }
    column
        .push(
            row::with_capacity(2)
                .align_y(Alignment::Center)
                .spacing(theme::spacing().space_xxs)
                .push(scan_button(app, 44.0))
                .push(settings_button(app)),
        )
        .push(save::line(app))
        .into()
}
