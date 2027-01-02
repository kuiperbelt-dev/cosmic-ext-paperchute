//! The pages in their order, as small pictures that can be picked and dragged.

use cosmic::iced::widget::{Stack, scrollable};
use cosmic::iced::{Alignment, ContentFit, Length};
use cosmic::widget::image::Handle;
use cosmic::widget::{self, button, column, row};
use cosmic::{Element, theme};
use cosmic_ext_parts::transfer;

use super::app::{ARRIVING, App, Message};
use super::motion;
use super::own_layer::OwnLayer;
use super::style;
use crate::doc::{Page, PageId};
use crate::engine::Size;
use crate::fl;
use crate::keys::Command;

/// A picture in the list: beside the page, and under it in a narrow window.
const BOX: (f32, f32) = (106.0, 132.0);
const SMALL_BOX: (f32, f32) = (56.0, 74.0);
/// The room around a picture inside its frame.
fn pad() -> f32 {
    let sp = theme::spacing();
    f32::from((sp.space_xxxs + sp.space_xxs) / 2)
}

/// The space between two cells.
fn gap() -> f32 {
    f32::from(theme::spacing().space_xxxs)
}

/// Width and height a picture takes beside the page, with its number.
pub fn cell_size() -> (f32, f32) {
    let sp = theme::spacing();
    // Under the picture stands its number, one caption line of 17.
    let label = 17.0 + f32::from(sp.space_xxxs);
    (
        BOX.0 + 2.0 * pad() + f32::from(sp.space_xxs),
        BOX.1 + 2.0 * pad() + label,
    )
}
pub const LIST: &str = "pages";
pub const STRIP: &str = "strip";

/// Where to scroll to so that the page at place `at` is in view, when it is not: down the list,
/// or along the strip of a narrow window. `offset` and `view` are what it shows now.
pub fn scrolled_to(at: usize, narrow: bool, offset: f32, view: f32) -> Option<f32> {
    let (row, cell) = if narrow {
        (at, SMALL_BOX.0 + 2.0 * pad())
    } else {
        (at / 2, cell_size().1)
    };
    let start = row as f32 * (cell + gap());
    let view = if view > 0.0 { view } else { cell };
    if start < offset {
        Some(start)
    } else if start + cell > offset + view {
        Some(start + cell - view)
    } else {
        None
    }
}

fn mark<'a>(icon: widget::icon::Handle) -> widget::Container<'a, Message, cosmic::Theme> {
    style::warning_mark(widget::icon(icon).size(12))
}

/// The icon and the room around it of the buttons on a page.
fn button_size(narrow: bool) -> (u16, u16) {
    if narrow { (14, 5) } else { (16, 6) }
}

/// The check mark that picks a page along with others.
fn check<'a>(id: PageId, picked: bool, number: usize, narrow: bool) -> Element<'a, Message> {
    let (size, room) = button_size(narrow);
    let words = fl!("page-select", number = number);
    let button = button::icon(widget::icon::from_name("object-select-symbolic").size(size))
        .padding(room)
        .class(if picked {
            theme::Button::Suggested
        } else {
            style::dark_button()
        })
        .name(words.clone())
        .tooltip(words)
        .on_press(Message::Check(id));
    style::on_paper(button).into()
}

/// Deletes the page under the pointer.
fn trash<'a>(id: PageId, number: Option<usize>, narrow: bool) -> Element<'a, Message> {
    let words = match number {
        Some(number) => fl!("page-delete", number = number),
        None => fl!("page-delete-aside"),
    };
    let (size, room) = button_size(narrow);
    let button = button::icon(widget::icon::from_name("edit-delete-symbolic").size(size))
        .padding(room)
        .class(style::dark_button())
        .name(words.clone())
        .tooltip(words)
        .on_press(Message::DeletePage(id));
    widget::container(button).align_right(Length::Fill).into()
}

fn cell<'a>(
    app: &'a App,
    page: &'a Page,
    number: Option<usize>,
    narrow: bool,
) -> Element<'a, Message> {
    let id = page.id;
    let current = app.screen.page(app.feeding()) == Some(id);
    let picked = app.screen.selected.contains(&id);
    let size = if narrow { SMALL_BOX } else { BOX };
    let cell_width = if narrow {
        size.0 + 2.0 * pad()
    } else {
        cell_size().0
    };
    let picture: Element<'a, Message> = match app.picture(id, Size::Small) {
        Some(picture) => widget::image(picture.handle.clone())
            .content_fit(ContentFit::Contain)
            .opacity(if page.aside { 0.35_f32 } else { 1.0 })
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        None => style::sheet(style::caption(fl!("page-waiting")))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into(),
    };
    let mut layers = Stack::new().push(
        widget::container(picture)
            .width(Length::Fill)
            .height(Length::Fill),
    );
    if let Some(since) = app.reading_since(page)
        && let Some(small) = app.picture(id, Size::Small)
    {
        let size = (small.width as f32, small.height as f32);
        layers = layers.push(motion::reading(since, size));
    }
    if app.hovered == Some(id) || !app.screen.selected.is_empty() {
        layers = layers.push(check(id, picked, number.unwrap_or_default(), narrow));
    }
    if app.hovered == Some(id) {
        layers = layers.push(trash(id, number, narrow));
    }
    if page.ready && page.uncut && page.outline().is_none() && !page.blank {
        layers = layers.push(
            widget::container(widget::tooltip(
                mark(super::stage::crop_icon()),
                widget::text::caption(fl!("crop-check")),
                widget::tooltip::Position::Bottom,
            ))
            .align_right(Length::Fill)
            .align_bottom(Length::Fill),
        );
    }
    let label = match number {
        Some(n) => n.to_string(),
        None if page.blank => fl!("page-blank"),
        None => fl!("page-left-out"),
    };
    let label = widget::text::caption(label).class(theme::Text::Custom(if current {
        style::accent
    } else {
        style::muted
    }));
    let content = column::with_capacity(2)
        .align_x(Alignment::Center)
        .spacing(theme::spacing().space_xxxs)
        .push(
            widget::container(layers)
                .width(Length::Fixed(size.0))
                .height(Length::Fixed(size.1)),
        )
        .push(label);
    let framed = style::page(content, picked, current)
        .padding([pad() as u16, 0])
        .center_x(Length::Fixed(cell_width));
    let cell = widget::mouse_area(framed)
        .on_press(Message::CellPress(id))
        .on_release(Message::CellRelease(id))
        .on_right_press(Message::CellMenu(id))
        .on_enter(Message::Hover(id))
        .on_exit(Message::Unhover(id));
    widget::context_menu(cell, Some(menu(app)))
        .on_surface_action(Message::Surface)
        .into()
}

/// What the right button offers for the page picked.
fn menu(app: &App) -> Vec<widget::menu::Tree<Message>> {
    use Command::*;
    let item = |command| super::view::menu_item(app, command);
    let mut items = vec![
        item(ScanAgain),
        widget::menu::Item::Divider,
        item(RotateLeft),
        item(RotateRight),
        item(Corners),
    ];
    if app.enabled(SwapSides) {
        items.push(item(SwapSides));
    }
    items.extend([widget::menu::Item::Divider, item(Delete)]);
    widget::menu::items(&app.menu_keys, items)
}

/// The page being scanned, filling in from the top.
fn arriving<'a>(
    preview: Option<Handle>,
    number: usize,
    narrow: bool,
    watched: bool,
    edge: Option<motion::Glide>,
) -> Element<'a, Message> {
    let size = if narrow { SMALL_BOX } else { BOX };
    let picture: Element<'a, Message> = match preview {
        Some(handle) => super::stage::lit(handle, edge),
        None => style::sheet(widget::space::horizontal())
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
    };
    let content = column::with_capacity(2)
        .align_x(Alignment::Center)
        .spacing(theme::spacing().space_xxxs)
        .push(
            widget::container(picture)
                .width(Length::Fixed(size.0))
                .height(Length::Fixed(size.1)),
        )
        .push(style::caption(number.to_string()));
    let framed = style::page(content, watched, watched)
        .padding([pad() as u16, 0])
        .center_x(Length::Fixed(if narrow {
            size.0 + 2.0 * pad()
        } else {
            cell_size().0
        }));
    widget::mouse_area(framed).on_press(Message::Watch).into()
}

/// The list: two columns beside the page, or one row under it.
pub fn list(app: &App, narrow: bool) -> Element<'_, Message> {
    let shown = app.shown();
    // A page scanned again gets no place of its own.
    let feed = app.scanning.running_feed();
    let feed = feed.filter(|_| app.scanning.again().is_none());
    let cells = shown.len() + usize::from(feed.is_some());
    let width = if narrow {
        cells as f32 * (SMALL_BOX.0 + 2.0 * pad() + gap())
    } else {
        2.0 * cell_size().0 + gap()
    };
    // Pages set aside have no number.
    let mut number = 0;
    // A dragged page floats under the pointer while the others make room.
    let mut pages = widget::reorderable_flex_row(Message::Reordered)
        .spacing(gap())
        .width(Length::Fixed(width));
    for &id in &shown {
        let Some(page) = app.doc.page(id) else {
            continue;
        };
        let n = (!page.aside).then(|| {
            number += 1;
            number
        });
        pages = pages.push(id, Element::new(OwnLayer(cell(app, page, n, narrow))));
    }
    if let Some(preview) = feed {
        // After a save the pages in the list make way once this one is in.
        let number = if app.doc.saved {
            app.doc.held()
        } else {
            number
        };
        let edge = app.scanning.steps().then(|| app.scanning.glide());
        let card = arriving(preview, number + 1, narrow, app.screen.watching, edge);
        pages = pages.push(ARRIVING, Element::new(OwnLayer(card)));
    }
    let list: Element<'_, Message> = if narrow {
        // Room for the scrollbar under the numbers.
        widget::scrollable(row::with_capacity(1).push(pages).padding([0, 0, 10, 0]))
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new(),
            ))
            .id(widget::Id::new(STRIP))
            .on_scroll(|view| Message::Scrolled(view.absolute_offset().x, view.bounds().width))
            .width(Length::Fill)
            .into()
    } else {
        widget::scrollable(pages)
            .id(widget::Id::new(LIST))
            .on_scroll(|view| Message::Scrolled(view.absolute_offset().y, view.bounds().height))
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
    };
    // Inside the window a page is dragged to another place in the list; out of it, it is copied.
    transfer::source(list, app.core.main_window_id(), || app.out_load())
        .on_leave(Message::LeftWindow, Message::BackInWindow)
        .on_start(Message::DragOut)
        .into()
}
