//! The page on screen, large: the bar over it, the arrows beside it, the sheet on its way,
//! and the corners and sides dragged on the scan.

use std::time::Duration;

use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit, Wrapping};
use cosmic::iced::widget::responsive;
use cosmic::iced::widget::{Stack, canvas, scrollable};
use cosmic::iced::{Alignment, ContentFit, Length, Padding};
use cosmic::widget::{self, button, column, row};
use cosmic::{Element, theme};
use scan_core::edit::Shape;

use super::app::{App, Drawer, Message};
use super::scanning::{Ended, advice, error_name, wrong_words};
use super::{corners, style, words};
use super::{fit, measure, motion};
use crate::doc::{Page, PageId};
use crate::engine::{Size, as_scanned};
use crate::fl;
use crate::keys::{self, Command};
use cosmic_ext_parts::empty;

/// Screen pixels to an inch at 100 %.
const INCH: f32 = 96.0;

/// The size of the flattened page in pixels of the scan.
fn flat_size(page: &Page) -> (u32, u32) {
    let (w, h) = match (page.edit().fit, page.shape()) {
        (Some(fit), _) => (fit.width, fit.height),
        (None, Shape::Corners(q)) => q.flat_size(),
        _ => page.size,
    };
    if page.turn.is_multiple_of(2) {
        (w, h)
    } else {
        (h, w)
    }
}

/// The size on screen at `percent` of the paper's own.
fn zoomed(page: &Page, percent: u32) -> (f32, f32) {
    let (w, h) = flat_size(page);
    let scale = INCH / page.dpi.max(1) as f32 * percent as f32 / 100.0;
    (w as f32 * scale, h as f32 * scale)
}

/// Whether the zoom asks for more than the large picture holds.
pub fn needs_every_pixel(app: &App, page: &Page) -> bool {
    match (app.zoom, app.picture(page.id, Size::Large)) {
        (Some(percent), Some(large)) => zoomed(page, percent).0 > large.width as f32 * 1.05,
        _ => false,
    }
}

fn icon_button<'a>(
    app: &App,
    icon: &'static str,
    words: String,
    command: Command,
) -> Element<'a, Message> {
    button::icon(widget::icon::from_name(icon))
        .name(words.clone())
        .tooltip(keys::hinted(&words, command))
        .on_press_maybe(app.enabled(command).then_some(Message::Command(command)))
        .into()
}

/// The half-filled circle for the look of a page, which the icon theme has none of.
fn half_circle() -> widget::icon::Handle {
    let drawn = include_bytes!("../../res/look-symbolic.svg");
    widget::icon::from_svg_bytes(drawn.as_slice()).symbolic(true)
}

/// The crop corners. The icon theme's own has a stray dot.
pub fn crop_icon() -> widget::icon::Handle {
    let drawn = include_bytes!("../../res/crop-symbolic.svg");
    widget::icon::from_svg_bytes(drawn.as_slice()).symbolic(true)
}

/// A button with its word, or with the word as its tooltip where there is no room.
fn labelled<'a>(
    icon: widget::icon::Handle,
    words: String,
    command: Option<Command>,
    short: bool,
    on: Option<Message>,
) -> Element<'a, Message> {
    if short {
        return button::icon(icon)
            .name(words.clone())
            .tooltip(match command {
                Some(command) => keys::hinted(&words, command),
                None => words,
            })
            .on_press_maybe(on)
            .into();
    }
    button::standard(words)
        .leading_icon(icon)
        .on_press_maybe(on)
        .into()
}

/// What is being done to the page on screen, while something is.
fn step(app: &App, page: &Page) -> Option<String> {
    if !page.ready {
        return Some(fl!("page-waiting"));
    }
    if let Some(motion) = app.motion.as_ref().filter(|m| m.id == page.id) {
        return Some(match motion.told {
            motion::Step::Coming => fl!("page-scanning-step"),
            motion::Step::Finding => fl!("page-finding"),
            motion::Step::Straightening => fl!("page-straightening"),
        });
    }
    app.reading_since(page).map(|_| fl!("page-reading"))
}

/// The height of the line of buttons over the page.
pub fn bar_height() -> f32 {
    let sp = theme::spacing();
    f32::from(sp.space_l + sp.space_xxxs)
}

/// Whether the number fits before the buttons of the corners editor.
fn corners_bar_fits(page: &Page, title: &str, room: f32) -> bool {
    let sp = theme::spacing();
    let button = |words: String| fit::width(&words) + f32::from(2 * sp.space_s + sp.space_xxxs);
    let mut wide = fit::width(title) + button(fl!("corners-reset")) + button(fl!("done"));
    if page.suggested.is_some() && page.hand != page.suggested {
        wide += button(fl!("corners-suggested"));
    }
    wide <= room
}

/// The page number, or what is picked, and what can be done with it, in the room there is.
fn bar(app: &App, narrow: bool, room: f32) -> Element<'_, Message> {
    let sp = theme::spacing();
    let line = row::with_capacity(8)
        .align_y(Alignment::Center)
        .spacing(sp.space_xxxs)
        .height(Length::Fixed(bar_height()));
    // The step a page is in stands where its number does.
    let heading = |words: String| {
        widget::text::heading(words)
            .wrapping(Wrapping::None)
            .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
    };
    if app.screen.arriving(app.feeding()) {
        return line.push(heading(fl!("page-scanning-step"))).into();
    }
    let Some(page) = app.screen.cursor.and_then(|id| app.doc.page(id)) else {
        return line.into();
    };
    let total = app.doc.numbered();
    let picked = app.screen.selected.len();
    // A page left out has no place among those kept.
    let title = match app.doc.number(page.id) {
        _ if picked > 1 => fl!("look-selected", count = picked),
        Some(number) if narrow => fl!("page-of-short", number = number, total = total),
        Some(number) => fl!("page-of", number = number, total = total),
        None if page.blank => fl!("page-blank"),
        None => fl!("page-left-out"),
    };
    let look = fl!("look");
    // A page whose crop is in doubt says so on the button that opens it.
    let doubted = page.uncut && page.outline().is_none() && !page.blank;
    let crop = if doubted {
        fl!("crop-check")
    } else {
        fl!("crop-short")
    };
    let mut words = vec![fit::width(&look)];
    let mut plain = 3;
    if picked <= 1 {
        words.push(fit::width(&crop));
    } else {
        // "Clear" keeps its word.
        plain += 2;
    }
    let title_width = fit::width(&title);
    let short = !fit::words_fit(room, title_width, &words, plain);
    let step = step(app, page).filter(|_| picked <= 1);
    let stepping = step.is_some();
    // The buttons of the corners editor keep their room: the number goes before one is cut.
    let numbered = title.clone();
    let number = (!app.screen.cropping || corners_bar_fits(page, &title, room))
        .then(|| heading(step.unwrap_or(title)));
    let mut line = line.push_maybe(number);
    // As plain as the number, and only where it takes no room from the words of the buttons.
    if picked <= 1
        && !stepping
        && let Some(size) = measure::words(page, app.scanning.inches()).map(|s| format!("· {s}"))
        && fit::words_fit(room, title_width + fit::width(&size), &words, plain)
        && (!app.screen.cropping || corners_bar_fits(page, &format!("{numbered} {size}"), room))
    {
        line = line.push(heading(size));
    }
    if app.screen.cropping {
        line = line.push(widget::space::horizontal()).push(
            button::standard(fl!("corners-reset"))
                .on_press_maybe(page.hand.is_some().then_some(Message::CornersReset)),
        );
        if page.suggested.is_some() && page.hand != page.suggested {
            line = line.push(
                button::standard(fl!("corners-suggested")).on_press(Message::CornersSuggested),
            );
        }
        return line
            .push(button::suggested(fl!("done")).on_press(Message::Command(Command::Corners)))
            .into();
    }
    if picked > 1 {
        line = line
            .push(widget::space::horizontal().width(Length::Fixed(f32::from(sp.space_xxs))))
            .push(button::standard(fl!("clear-selection")).on_press(Message::ClearSelection));
    }
    line = line
        .push(widget::space::horizontal())
        .push(icon_button(
            app,
            "object-rotate-left-symbolic",
            fl!("rotate-left"),
            Command::RotateLeft,
        ))
        .push(icon_button(
            app,
            "object-rotate-right-symbolic",
            fl!("rotate-right"),
            Command::RotateRight,
        ));
    if picked <= 1 {
        let on = app
            .enabled(Command::Corners)
            .then_some(Message::Command(Command::Corners));
        let icon = if doubted {
            widget::icon::from_name("dialog-warning-symbolic").handle()
        } else {
            crop_icon()
        };
        line = line.push(labelled(icon, crop, Some(Command::Corners), short, on));
    }
    line.push(labelled(
        half_circle(),
        look,
        None,
        short,
        Some(Message::Drawer(Drawer::Page)),
    ))
    .push(icon_button(
        app,
        "edit-delete-symbolic",
        fl!("delete"),
        Command::Delete,
    ))
    .into()
}

/// A picture fitted to the stage, or at the zoom chosen.
fn picture<'a>(app: &'a App, id: PageId) -> Element<'a, Message> {
    let Some(page) = app.doc.page(id) else {
        return widget::space::horizontal().into();
    };
    let held = app.held_preview.as_ref().filter(|(i, _)| *i == id);
    // The sheet just through, while its edge catches up.
    if app.scanning.steps()
        && app.zoom.is_none()
        && (app.picture(id, Size::Large).is_none() || app.coming(id) > Duration::ZERO)
        && let Some((_, handle)) = held
        && let Some((_, glide)) = app.held_glide.filter(|(i, _)| *i == id)
    {
        return widget::container(lit(handle.clone(), Some(glide)))
            .padding([f32::from(theme::spacing().space_s), side_room(app)])
            .center(Length::Fill)
            .into();
    }
    let handle = app
        .picture(id, Size::Zoomed)
        .filter(|_| needs_every_pixel(app, page))
        .or_else(|| app.picture(id, Size::Large))
        .map(|p| p.handle.clone())
        // The sheet as it came, until it is cleaned.
        .or_else(|| held.map(|(_, h)| h.clone()))
        .or_else(|| app.picture(id, Size::Small).map(|p| p.handle.clone()));
    let Some(handle) = handle else {
        return widget::container(style::caption(fl!("page-waiting")))
            .center(Length::Fill)
            .into();
    };
    let image = widget::image(handle).content_fit(ContentFit::Contain);
    let found = |find: &super::find::Find| {
        let current = find.current();
        let here = find.matches.iter().filter(|m| m.id == id);
        here.map(|m| (m.from, m.to, current == Some(m))).collect()
    };
    // The words lie over the picture, to be marked once they are read.
    let layer = app.words_of(page).map(|read| words::Layer {
        words: &read.words,
        size: flat_size(page),
        id,
        key: &read.key,
        marked: app
            .marked
            .as_ref()
            .filter(|m| m.id == id && m.key == read.key),
        found: app.find.as_ref().map(found).unwrap_or_default(),
    });
    let size = flat_size(page);
    let light = app
        .reading_since(page)
        .map(|since| (since, (size.0 as f32, size.1 as f32)));
    let with_words = |image: widget::Image<'a>, width: Length, height: Length| {
        let mut stack = Stack::new().push(image.width(width).height(height));
        if let Some((since, size)) = light {
            stack = stack.push(motion::reading(since, size));
        }
        if let Some(layer) = layer {
            stack = stack.push(canvas(layer).width(width).height(height));
        }
        stack.width(width).height(height)
    };
    match app.zoom {
        None => widget::container(with_words(image, Length::Fill, Length::Fill))
            .padding([f32::from(theme::spacing().space_s), side_room(app)])
            .center(Length::Fill)
            .into(),
        Some(percent) => {
            let (w, h) = zoomed(page, percent);
            let page = with_words(image, Length::Fixed(w), Length::Fixed(h));
            widget::scrollable(widget::container(page).padding(theme::spacing().space_s))
                .direction(scrollable::Direction::Both {
                    vertical: scrollable::Scrollbar::new(),
                    horizontal: scrollable::Scrollbar::new(),
                })
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
    }
}

/// The page on its way from the scan to the finished picture, in the room `picture` takes.
fn moving<'a>(app: &'a App, motion: &'a motion::Motion) -> Element<'a, Message> {
    let held = |size| {
        app.picture(motion.id, size)
            .filter(|p| p.wanted.edit == motion.edit)
    };
    let large = held(Size::Large);
    let small = held(Size::Small);
    // The large picture's own size, so that the motion ends where it will lie.
    let size = large.or(small).map(|p| (p.width as f32, p.height as f32));
    let handle = match &motion.large {
        Some(uploaded) => Some(uploaded.handle().clone()),
        None => small.map(|p| p.handle.clone()),
    };
    let page = handle
        .zip(size)
        .map(|(handle, size)| motion::Finished { handle, size });
    widget::container(motion::view(motion, page))
        .padding([f32::from(theme::spacing().space_s), side_room(app)])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// The room at each side of the page, where the arrows stand beside it.
fn side_room(app: &App) -> f32 {
    let sp = theme::spacing();
    if app.narrow() {
        f32::from(sp.space_s)
    } else {
        16.0 + 2.0 * f32::from(arrow_padding() + sp.space_xxs)
    }
}

/// Around the icon of an arrow beside the page: a larger target than a stock button.
fn arrow_padding() -> u16 {
    (theme::spacing().space_l.saturating_sub(16) / 2).max(10)
}

fn arrow<'a>(
    icon: &'static str,
    words: String,
    command: Command,
    on: Option<Message>,
) -> Element<'a, Message> {
    let button = button::icon(widget::icon::from_name(icon))
        .padding(arrow_padding())
        .name(words.clone())
        .tooltip(keys::hinted(&words, command))
        .on_press_maybe(on);
    style::raised(button).into()
}

/// The arrows to the pages beside the one on screen.
fn arrows<'a>(app: &App, id: PageId) -> Option<Element<'a, Message>> {
    let shown = app.shown();
    let at = shown.iter().position(|&p| p == id)?;
    if shown.len() < 2 {
        return None;
    }
    let before = (at > 0).then_some(Message::Command(Command::Left));
    let after = (at + 1 < shown.len()).then_some(Message::Command(Command::Right));
    let line = row::with_capacity(3)
        .align_y(Alignment::Center)
        .push(arrow(
            "go-previous-symbolic",
            fl!("page-previous"),
            Command::Left,
            before,
        ))
        .push(widget::space::horizontal())
        .push(arrow(
            "go-next-symbolic",
            fl!("page-next"),
            Command::Right,
            after,
        ));
    Some(
        widget::container(line)
            .padding([0, theme::spacing().space_xxs])
            .center_y(Length::Fill)
            .into(),
    )
}

/// The sheet on its way, filling in from the top, and an empty one before any of it has come.
fn feed<'a>(
    preview: Option<widget::image::Handle>,
    edge: Option<motion::Glide>,
    at_work: bool,
) -> Element<'a, Message> {
    let picture: Element<'a, Message> = match preview {
        Some(handle) => lit(handle, edge),
        None if at_work && edge.is_some() => motion::waiting(),
        None => widget::container(style::caption(fl!("page-scanning")))
            .center(Length::Fill)
            .into(),
    };
    widget::container(picture)
        .padding(theme::spacing().space_s)
        .center(Length::Fill)
        .into()
}

/// A sheet on its way. With `edge`, uncovered down to there with the light at the edge.
pub fn lit<'a>(handle: widget::image::Handle, edge: Option<motion::Glide>) -> Element<'a, Message> {
    let size = match handle {
        widget::image::Handle::Rgba { width, height, .. } => (width as f32, height as f32),
        _ => (1.0, 1.0),
    };
    match edge {
        Some(glide) => motion::coming(handle, size, glide),
        None => widget::image(handle)
            .content_fit(ContentFit::Contain)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
    }
}

/// What the stage says when there is no page to show.
fn nothing(app: &App) -> Element<'_, Message> {
    if let Some(ended) = failed_empty(app) {
        let label = super::side::button_label(app);
        let title = error_name(ended.error);
        let page = empty::page("scanner-symbolic", title);
        return match advice(ended.error, &label) {
            Some(line) => page.line(line).view(),
            None => page.view(),
        };
    }
    let sp = theme::spacing();
    let mut content = column::with_capacity(3)
        .align_x(Alignment::Center)
        .spacing(sp.space_s);
    let (aside, blank) = app.doc.aside();
    if app.scanning.running.is_some() {
        content = content
            .push(super::side::picture(app, 180.0))
            .push(widget::text::title3(fl!("scan-next")));
    } else if aside > 0 {
        let title = if blank {
            fl!("only-blank-title")
        } else {
            fl!("all-left-out-title")
        };
        let show = (fl!("status-show"), Message::Command(Command::ShowBlank));
        return empty::page("x-office-document-symbolic", title)
            .buttons([show])
            .view();
    } else if app.doc.pages().is_empty() {
        return empty::page("scanner-symbolic", fl!("no-pages")).view();
    }
    widget::container(content).center(Length::Fill).into()
}

/// Pages left out or still being cleaned, when there are any.
fn footer(app: &App) -> Option<Element<'_, Message>> {
    let sp = theme::spacing();
    let (aside, blank) = app.doc.aside();
    let mut words = Vec::new();
    if aside > 0 {
        words.push(match (app.show_blank, blank) {
            (false, true) => fl!("status-blank", count = aside),
            (false, false) => fl!("status-left-out", count = aside),
            (true, true) => fl!("status-blank-shown"),
            (true, false) => fl!("status-left-out-shown"),
        });
    }
    if app.waiting() > 0 {
        words.push(fl!("status-working", count = app.waiting()));
    }
    if words.is_empty() {
        return None;
    }
    let mut line = row::with_capacity(2)
        .align_y(Alignment::Center)
        .spacing(sp.space_xs)
        .push(style::caption(words.join(" · ")));
    if aside > 0 {
        let show = if app.show_blank {
            fl!("status-hide")
        } else {
            fl!("status-show")
        };
        line = line.push(
            button::link(show)
                .font_size(12)
                .padding(0)
                .on_press(Message::Command(Command::ShowBlank)),
        );
    }
    Some(widget::container(line).center_x(Length::Fill).into())
}

fn content(app: &App) -> Element<'_, Message> {
    if app.screen.watching
        && let Some(preview) = app.scanning.running_feed()
    {
        let edge = app.scanning.steps().then(|| app.scanning.glide());
        return feed(preview, edge, app.scanning.at_work());
    }
    let Some(id) = app.screen.cursor.filter(|id| app.shown().contains(id)) else {
        return nothing(app);
    };
    if app.screen.cropping
        && let Some(page) = app.doc.page(id)
    {
        return editor(app, page);
    }
    let shown = match &app.motion {
        Some(motion) if motion.id == id && motion.told != motion::Step::Coming => {
            moving(app, motion)
        }
        _ => picture(app, id),
    };
    let mut layers = Stack::new()
        .push(shown)
        .width(Length::Fill)
        .height(Length::Fill);
    if let Some(arrows) = arrows(app, id) {
        layers = layers.push(arrows);
    }
    layers.into()
}

/// A scan that ended with an error and no page, where there is none to show: the stage
/// says it in place of one.
fn failed_empty(app: &App) -> Option<Ended> {
    let ended = app.scanning.broke?;
    (app.doc.pages().is_empty() && app.scanning.running.is_none()).then_some(ended)
}

/// What broke off the last scan, above the page: the pages shown are not all of them.
fn broke<'a>(app: &App) -> Option<Element<'a, Message>> {
    let ended = app.scanning.broke?;
    // A try that brought no page is told by the scanner's card, where that is on screen.
    let card = app.narrow() || !app.side_hidden;
    if failed_empty(app).is_some() || ended.pages == 0 && card {
        return None;
    }
    let mut words = wrong_words(ended.error, &super::side::button_label(app));
    if ended.pages > 0 {
        let count = fl!("scan-broke-after", count = ended.pages);
        words = format!("{words}. {count}");
    }
    let line = row::with_capacity(2)
        .align_y(Alignment::Center)
        .spacing(theme::spacing().space_xxs)
        .push(widget::icon::from_name("dialog-warning-symbolic").size(16))
        .push(widget::text::body(words).class(theme::Text::Custom(style::warning)));
    let line = widget::container(line)
        .center_x(Length::Fill)
        .padding([theme::spacing().space_xs, theme::spacing().space_xxs]);
    Some(line.into())
}

pub fn stage(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let card = style::card(
        column::with_capacity(3)
            .push_maybe(broke(app).filter(|_| !app.screen.cropping))
            .push(widget::container(content(app)).height(Length::Fill))
            .push_maybe(footer(app).filter(|_| !app.screen.cropping)),
    )
    .width(Length::Fill)
    .height(Length::Fill);
    let mut layers = Stack::new()
        .push(card)
        .width(Length::Fill)
        .height(Length::Fill);
    if let Some(note) = super::view::note(app) {
        layers = layers.push(note);
    }
    // With no page there is nothing for the bar, and the stage starts where the card does.
    let coming = app.screen.watching && app.feeding();
    let over = (!app.doc.pages().is_empty() || coming).then(|| {
        widget::container(responsive(move |size| match &app.find {
            Some(find) => super::find::bar(app, find, app.narrow()),
            None => bar(app, app.narrow(), size.width),
        }))
        .height(Length::Fixed(bar_height()))
    });
    column::with_capacity(2)
        .spacing(sp.space_xxs)
        .width(Length::Fill)
        .push_maybe(over)
        .push(layers)
        .into()
}

fn editor<'a>(app: &'a App, page: &'a Page) -> Element<'a, Message> {
    let id = page.id;
    let large = app
        .picture(id, Size::Large)
        .filter(|p| p.wanted.edit == as_scanned());
    let Some(large) = large else {
        return widget::container(style::caption(fl!("page-waiting")))
            .center(Length::Fill)
            .into();
    };
    let outline = corners::Outline {
        quad: app.outline(page),
        size: page.size,
        chosen: app.corners.chosen,
        dragging: app.corners.dragging.is_some(),
    };
    let full = app
        .picture(id, Size::Zoomed)
        .filter(|p| p.wanted.edit == as_scanned());
    let handle = large.handle.clone();
    let layers = widget::responsive(move |room| {
        let image = widget::image(handle.clone())
            .content_fit(ContentFit::Contain)
            .width(Length::Fill)
            .height(Length::Fill);
        let image = widget::container(image).padding(corners::EDGE as u16);
        let lines = canvas(corners::Outline { ..outline })
            .width(Length::Fill)
            .height(Length::Fill);
        let mut layers = Stack::new().push(image).push(lines);
        let dragging = app.corners.dragging;
        if let Some(at_handle) = dragging
            && let Some(full) = full
            && let cosmic::widget::image::Handle::Rgba { pixels, .. } = &full.handle
        {
            let p = corners::handle(&outline.quad, at_handle);
            let (origin, scale) = corners::contain(outline.size, room);
            let on_screen = cosmic::iced::Point::new(p.x * scale, p.y * scale) + origin;
            let at = corners::beside(on_screen, room);
            let accent = cosmic::theme::active().cosmic().accent_color();
            let cross = [accent.red, accent.green, accent.blue].map(|v| (v * 255.0) as u8);
            // The picture held may be smaller than the scan.
            let held = full.width as f32 / outline.size.0.max(1) as f32;
            let p = scan_core::geom::point(p.x * held, p.y * held);
            let glass = corners::magnified(pixels, (full.width, full.height), p, cross);
            layers = layers.push(
                widget::container(
                    widget::image(glass)
                        .width(Length::Fixed(corners::MAGNIFIER))
                        .height(Length::Fixed(corners::MAGNIFIER)),
                )
                .padding(Padding {
                    left: at.x,
                    top: at.y,
                    ..Padding::ZERO
                }),
            );
        }
        layers.into()
    });
    widget::container(layers)
        .padding([f32::from(theme::spacing().space_xxs), side_room(app)])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
