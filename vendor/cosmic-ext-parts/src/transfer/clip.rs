//! Cuts the places for drops to what can be seen of them.

use cosmic::Element;
use cosmic::iced::advanced::widget::{Operation, Tree, tree};
use cosmic::iced::core::clipboard::DndDestinationRectangles;
use cosmic::iced::core::layout::{self, Layout};
use cosmic::iced::core::{Clipboard, Shell, overlay, renderer};
use cosmic::iced::{Event, Length, Rectangle, Size, Vector, mouse};
use cosmic::widget::{Id, Widget};

/// `content`, with the drop areas inside it ending where it ends. It goes around a scrolled page with areas in it:
/// a scrollable names the places of its whole content, also of what is scrolled out of sight, and such a place
/// takes drops over whatever is drawn there instead.
pub fn clip<'a, Message: 'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    Element::new(Clip {
        content: content.into(),
    })
}

struct Clip<'a, Message> {
    content: Element<'a, Message>,
}

impl<Message> Widget<Message, cosmic::Theme, cosmic::Renderer> for Clip<'_, Message> {
    // The content's own state and children: to the tree this widget is not there.
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&mut self, tree: &mut Tree) {
        self.content.as_widget_mut().diff(tree);
    }

    fn id(&self) -> Option<Id> {
        self.content.as_widget().id()
    }

    fn set_id(&mut self, id: Id) {
        self.content.as_widget_mut().set_id(id);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &cosmic::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        operation: &mut dyn Operation,
    ) {
        let content = self.content.as_widget_mut();
        content.operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &cosmic::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &cosmic::Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut cosmic::Renderer,
        theme: &cosmic::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &cosmic::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, cosmic::Theme, cosmic::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }

    fn drag_destinations(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        places: &mut DndDestinationRectangles,
    ) {
        let mut inside = DndDestinationRectangles::new();
        self.content
            .as_widget()
            .drag_destinations(tree, layout, renderer, &mut inside);
        let b = layout.bounds();
        let (left, top) = (f64::from(b.x), f64::from(b.y));
        let (right, bottom) = (f64::from(b.x + b.width), f64::from(b.y + b.height));
        for mut place in inside.into_rectangles() {
            let r = &mut place.rectangle;
            let (x, y) = (r.x.max(left), r.y.max(top));
            r.width = (r.x + r.width).min(right) - x;
            r.height = (r.y + r.height).min(bottom) - y;
            (r.x, r.y) = (x, y);
            if r.width > 0.0 && r.height > 0.0 {
                places.push(place);
            }
        }
    }

    #[cfg(feature = "a11y")]
    fn a11y_nodes(
        &self,
        layout: Layout<'_>,
        tree: &Tree,
        cursor: mouse::Cursor,
    ) -> iced_accessibility::A11yTree {
        self.content.as_widget().a11y_nodes(layout, tree, cursor)
    }
}
