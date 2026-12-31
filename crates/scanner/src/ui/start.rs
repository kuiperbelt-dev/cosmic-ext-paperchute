//! The window before the first page: the scanner large, or the scanners to choose from.

use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, button, column, row};
use cosmic::{Element, theme};

use super::app::{App, Message};
use super::scanning::{Choice, Status};
use super::{side, style};
use crate::fl;
use crate::keys::Command;

const WIDE: f32 = 320.0;

fn add_pictures<'a>() -> Element<'a, Message> {
    button::standard(fl!("add-pictures"))
        .on_press(Message::Command(Command::Add))
        .into()
}

pub fn search_again<'a>(app: &App, main: bool) -> Element<'a, Message> {
    let words = if app.scanning.searching() {
        fl!("scanner-searching")
    } else {
        fl!("search-again")
    };
    let button = if main {
        button::suggested(words)
    } else {
        button::standard(words)
    };
    button
        .on_press_maybe(
            (!app.scanning.searching()).then_some(Message::Scanner(Choice::SearchAgain)),
        )
        .into()
}

fn change<'a>(words: String) -> Element<'a, Message> {
    button::standard(words)
        .on_press(Message::Drawer(super::app::Drawer::Scanners))
        .into()
}

/// The cards of several scanners, none of them chosen yet.
fn choose(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let s = &app.scanning;
    let narrow = app.narrow();
    let (width, art_width) = if narrow {
        (200.0, 100.0)
    } else {
        (230.0, 140.0)
    };
    let devices = 0..s.devices().len();
    // A card without the line keeps its room, so that the cards stay one height.
    let detailed = devices.clone().any(|at| side::details(app, at).is_some());
    let cards: Vec<Element<'_, Message>> = devices
        .filter_map(|at| {
            let (name, kind) = s.card_of(at)?;
            let away = s.is_away(at);
            let mut content = column::with_capacity(4)
                .align_x(Alignment::Center)
                .spacing(sp.space_xxxs)
                .width(Length::Fill)
                .push(side::art(kind, art_width, away))
                .push(widget::text::heading(name.clone()).center())
                .push(side::presence(away, s.is_silent(at)));
            if detailed {
                let details = side::details(app, at).unwrap_or_else(|| " ".into());
                content = content.push(style::caption(details));
            }
            Some(
                button::custom(content)
                    .padding([sp.space_m, sp.space_xs])
                    .width(Length::Fixed(width))
                    .class(style::card_button(false, false))
                    .name(name)
                    .on_press_maybe((!away).then_some(Message::Scanner(Choice::Scanner(at))))
                    .into(),
            )
        })
        .collect();
    let content = column::with_capacity(4)
        .align_x(Alignment::Center)
        .spacing(sp.space_s)
        .push(widget::text::title3(fl!("scanner-choose")))
        .push(
            widget::flex_row(cards)
                .spacing(sp.space_xs)
                .justify_items(Alignment::Center),
        )
        .push(search_again(app, false))
        .push(add_pictures());
    let content = widget::container(content)
        .center_x(Length::Fill)
        .padding(sp.space_s);
    widget::container(widget::scrollable(content))
        .center(Length::Fill)
        .into()
}

/// The one scanner, or that there is none.
fn scanner(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let s = &app.scanning;
    let status = s.status();
    let narrow = app.narrow();
    let mut content = column::with_capacity(8)
        .align_x(Alignment::Center)
        .spacing(sp.space_s);
    let art_width = if narrow { 170.0 } else { 230.0 };
    if s.chosen().is_none() {
        content = content
            .push(side::art(crate::prefs::Art::Glass, 200.0, true))
            .push(widget::text::title3(side::status_words(app)));
        if status == Status::NotFound {
            content = content.push(style::caption(fl!("scanner-none-hint")));
        }
        if let Status::Looking = status {
            return content.push(add_pictures()).into();
        }
        let add = button::standard(fl!("add-pictures")).on_press(Message::Command(Command::Add));
        return content
            .push(
                row::with_capacity(2)
                    .spacing(sp.space_xs)
                    .push(search_again(app, true))
                    .push(add),
            )
            .into();
    }
    let name = s
        .chosen()
        .and_then(|at| s.card_of(at))
        .map_or_else(String::new, |c| c.0);
    content = content.push(side::picture(app, art_width)).push(
        column::with_capacity(2)
            .align_x(Alignment::Center)
            .push(widget::text::title2(name))
            .push(side::state(app)),
    );
    if status == Status::NotConnected {
        return content
            .push(
                row::with_capacity(2)
                    .spacing(sp.space_xs)
                    .push(search_again(app, true))
                    .push(
                        button::standard(fl!("scanner-change"))
                            .on_press(Message::Drawer(super::app::Drawer::Scanners)),
                    ),
            )
            .push(add_pictures())
            .into();
    }
    if status == Status::NotResponding {
        let again = button::suggested(fl!("try-again"))
            .on_press_maybe((!s.searching()).then_some(Message::Scanner(Choice::SearchAgain)));
        return content
            .push(
                row::with_capacity(2).spacing(sp.space_xs).push(again).push(
                    button::standard(fl!("scanner-change"))
                        .on_press(Message::Drawer(super::app::Drawer::Scanners)),
                ),
            )
            .push(add_pictures())
            .into();
    }
    let width = Length::Fixed(if narrow { 280.0 } else { WIDE });
    content
        .push(widget::container(side::presets(app)).width(width))
        .push(widget::container(side::scan_button(app, 56.0)).width(width))
        .push(
            row::with_capacity(2)
                .spacing(sp.space_xs)
                .push(change(fl!("scanner-change")))
                .push(add_pictures()),
        )
        .into()
}

pub fn screen(app: &App) -> Element<'_, Message> {
    let content = if app.scanning.must_choose() {
        choose(app)
    } else {
        widget::container(scanner(app)).center(Length::Fill).into()
    };
    let card = style::card(content)
        .width(Length::Fill)
        .height(Length::Fill);
    let mut layers = cosmic::iced::widget::Stack::new()
        .push(card)
        .width(Length::Fill)
        .height(Length::Fill);
    if let Some(note) = super::view::note(app) {
        layers = layers.push(note);
    }
    layers.into()
}
