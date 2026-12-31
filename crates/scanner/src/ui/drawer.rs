//! What the context drawer shows: the scanners, the scan settings, and the look of the page.

use cosmic::iced::{Alignment, ContentFit, Length};
use cosmic::widget::{self, button, column, row, segmented_control, settings};
use cosmic::{Element, theme};
use scan_core::look::Mode;

use super::app::{App, Message};
use super::scanning::Choice;
use super::{side, start, style};
use crate::doc::{CROOKED, Page};
use crate::engine::Size;
use crate::fl;
use crate::keys::Command;
use crate::prefs::Automatic;

pub const MODES: [Mode; 4] = [Mode::Color, Mode::Magic, Mode::Gray, Mode::BlackWhite];

pub fn scanners(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let s = &app.scanning;
    let mut column = column::with_capacity(s.devices().len() + 1).spacing(sp.space_xs);
    for at in 0..s.devices().len() {
        let Some((name, kind)) = s.card_of(at) else {
            continue;
        };
        let away = s.is_away(at);
        let chosen = s.chosen() == Some(at);
        let mut words = column::with_capacity(3)
            .width(Length::Fill)
            .push(widget::text::heading(name.clone()))
            // The chosen one's state is the card's.
            .push(if chosen {
                side::state_alone(app)
            } else {
                side::presence(away, s.is_silent(at))
            });
        if let Some(details) = side::details(app, at) {
            words = words.push(style::caption(details));
        }
        let mut content = row::with_capacity(3)
            .align_y(Alignment::Center)
            .spacing(sp.space_s)
            .push(side::art(kind, 84.0, away))
            .push(words);
        if chosen {
            content = content.push(widget::icon(
                widget::icon::from_name("object-select-symbolic")
                    .size(16)
                    .handle(),
            ));
        }
        column = column.push(
            button::custom(content)
                .padding(sp.space_xs)
                .width(Length::Fill)
                .class(style::card_button(chosen, false))
                .name(name)
                .on_press_maybe(
                    (!away && s.running.is_none()).then_some(Message::Scanner(Choice::Scanner(at))),
                ),
        );
    }
    column.push(start::search_again(app, false)).into()
}

fn on(choice: Choice) -> Message {
    Message::Scanner(choice)
}

/// What the scanner is asked for, for documents or photos.
pub fn scan_settings(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let s = &app.scanning;
    let mut list = settings::section();
    let mut add = |words: String, control: Element<'static, Message>| {
        list = std::mem::replace(&mut list, settings::section())
            .add(settings::item::builder(words).control(control));
    };
    let choice = |words: &[String], at, what: fn(usize) -> Choice| -> Element<'static, Message> {
        widget::dropdown(words.to_vec(), at, move |i| on(what(i))).into()
    };
    if let Some(lists) = s.lists() {
        add(
            fl!("color-color"),
            choice(lists.colors.0, lists.colors.1, Choice::Color),
        );
        if let Some((words, at)) = lists.papers {
            add(fl!("scan-size"), choice(words, at, Choice::Paper));
        }
        if !lists.resolutions.0.is_empty() {
            let (words, at) = lists.resolutions;
            add(
                fl!("scan-resolution"),
                choice(words, at, Choice::Resolution),
            );
        }
        if let Some((words, at)) = lists.sources {
            add(fl!("scan-from"), choice(words, at, Choice::Source));
        }
        if let Some(both) = lists.both_sides {
            add(
                fl!("source-both"),
                widget::toggler(both)
                    .on_toggle(move |to| on(Choice::BothSides(to)))
                    .into(),
            );
        }
    }
    let at = MODES.iter().position(|&m| m == s.page_look());
    add(
        fl!("look"),
        widget::dropdown(app.look_names.clone(), at, |i| {
            on(Choice::PageLook(MODES[i.min(3)]))
        })
        .into(),
    );
    if let Some(names) = app.readers.names() {
        let mut item = settings::item::builder(fl!("text-reader"));
        if app.readers.sends_pages() {
            item = item.description(fl!("reader-sends"));
        }
        let pick = widget::dropdown(names.to_vec(), Some(app.readers.at()), Message::Reader);
        list = list.add(item.control(pick));
    }
    let mut column = column::with_capacity(4).spacing(sp.space_s);
    if app.narrow() {
        column = column.push(side::presets(app));
    }
    let auto = s.new_pages();
    let switch = |words: String, now: bool, with: fn(Automatic, bool) -> Automatic| {
        settings::item::builder(words)
            .control(widget::toggler(now).on_toggle(move |to| Message::NewPages(with(auto, to))))
    };
    let steps = settings::section()
        .add(switch(fl!("crop"), auto.crop, |a, crop| Automatic {
            crop,
            ..a
        }))
        .add(switch(
            fl!("straighten"),
            auto.straighten,
            |a, straighten| Automatic { straighten, ..a },
        ))
        .add(switch(fl!("turn-upright"), auto.upright, |a, upright| {
            Automatic { upright, ..a }
        }))
        .add(switch(fl!("leave-blank"), auto.blank, |a, blank| {
            Automatic { blank, ..a }
        }));
    column = column
        .push(list)
        .push(widget::text::caption_heading(fl!("automatic")))
        .push(steps)
        .push(
            settings::section().add(
                settings::item::builder(fl!("show-steps"))
                    .control(widget::toggler(s.steps_chosen()).on_toggle(Message::ShowSteps)),
            ),
        );
    let others = app.engine.other_languages();
    // An add-on reader has languages of its own.
    if !others.is_empty() && app.readers.chosen().is_none() {
        let mut languages = settings::section();
        for &(code, name) in others {
            let read = s.languages().contains(code);
            let toggler = widget::toggler(read).on_toggle(move |to| Message::ReadAlso(code, to));
            languages = languages.add(settings::item::builder(name).control(toggler));
        }
        column = column
            .push(widget::text::caption_heading(fl!("also-read")))
            .push(languages);
    }
    column.into()
}

fn looks<'a>(app: &'a App, page: &'a Page) -> Element<'a, Message> {
    let sp = theme::spacing();
    let now = app.same_look();
    let mut line = row::with_capacity(4).spacing(sp.space_xxs);
    for (at, mode) in MODES.into_iter().enumerate() {
        let name = app.look_names[at].clone();
        let picture: Element<'a, Message> = match app.picture(page.id, Size::Preview(mode)) {
            Some(p) => widget::image(p.handle.clone())
                .content_fit(ContentFit::Contain)
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            None => style::sheet(widget::space::horizontal())
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
        };
        let content = column::with_capacity(2)
            .align_x(Alignment::Center)
            .spacing(sp.space_xxxs)
            .push(widget::container(picture).height(Length::Fixed(78.0)))
            .push(style::caption(name.clone()).center());
        line = line.push(
            button::custom(content)
                .padding(sp.space_xxs)
                .width(Length::FillPortion(1))
                .class(style::card_button(now == Some(mode), false))
                .name(name)
                .on_press(Message::Look(mode)),
        );
    }
    line.into()
}

/// The look of the page on screen, of those picked, or of all.
pub fn page(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let Some(page) = app.screen.cursor.and_then(|id| app.doc.page(id)) else {
        return widget::space::horizontal().into();
    };
    let mut column = column::with_capacity(10).spacing(sp.space_s);
    if app.shown().len() > 1 {
        column = column.push(
            segmented_control::horizontal(&app.whom)
                .on_activate(Message::Whom)
                .width(Length::Fill),
        );
    }
    column = column.push(looks(app, page));
    if let Some(strength) = strength(app) {
        column = column.push(
            settings::section().add(settings::item::builder(fl!("strength")).control(strength)),
        );
    }
    let one = app.screen.selected.len() <= 1;
    if one {
        let outline = page.outline();
        let angle = outline.map_or(page.angle, |q| q.angle());
        let mut crop = settings::item::builder(fl!("crop"));
        if outline.is_none() && page.uncut {
            crop = crop.description(fl!("crop-check"));
        } else if page.hand.is_some() {
            crop = crop.description(fl!("crop-hand"));
        }
        let crop = crop.control(
            widget::toggler(page.crop && outline.is_some())
                .on_toggle_maybe(outline.is_some().then_some(Message::Crop)),
        );
        let mut straighten = settings::item::builder(fl!("straighten"));
        if angle.abs() >= CROOKED {
            let degrees = format!("{:.1}", angle.abs());
            straighten = straighten.description(fl!("straightened", degrees = degrees));
        }
        let straighten =
            straighten.control(widget::toggler(page.straighten).on_toggle(Message::Straighten));
        // Nothing to take back where the page stood upright as it came.
        let mut upright = settings::item::builder(fl!("turn-upright"));
        if page.upright == 0 {
            upright = upright.description(if page.upright_known {
                fl!("upright-as-came")
            } else {
                fl!("upright-not-told")
            });
        }
        let upright = upright.control(
            widget::toggler(page.keep_upright)
                .on_toggle_maybe((page.upright != 0).then_some(Message::Upright)),
        );
        column = column
            .push(widget::text::caption_heading(fl!("automatic")))
            .push(settings::section().add(crop).add(straighten).add(upright));
        if page.uncut && page.suggested.is_some() && page.hand.is_none() {
            column = column.push(style::caption(fl!("corners-check")));
        }
        let wide = |words: String, message| {
            button::standard(words)
                .width(Length::Fill)
                .on_press(message)
        };
        let aside = if page.aside {
            wide(fl!("page-keep"), Message::Keep(page.id))
        } else {
            wide(fl!("page-leave-out"), Message::LeaveOut(page.id))
        };
        let again = app
            .enabled(Command::ScanAgain)
            .then_some(Message::Command(Command::ScanAgain));
        column = column
            .push(
                button::standard(fl!("scan-again"))
                    .width(Length::Fill)
                    .on_press_maybe(again),
            )
            .push(wide(fl!("use-original"), Message::UseOriginal))
            .push(aside);
    }
    column.into()
}

/// The slider for black and white, when a page it is for is shown so.
fn strength(app: &App) -> Option<Element<'_, Message>> {
    let targets = app.look_targets();
    let page = targets
        .iter()
        .filter_map(|&id| app.doc.page(id))
        .find(|p| p.mode == Mode::BlackWhite)?;
    let slider = widget::slider(-1.0..=1.0, page.strength, Message::Strength)
        .step(0.05_f32)
        .on_release(Message::StrengthDone)
        .width(Length::Fixed(140.0));
    Some(slider.into())
}
