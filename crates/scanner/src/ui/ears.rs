//! Ctrl and Shift as the widgets see them. A click is read by the modifiers last heard, so
//! both come from the events of the widget tree, in the order they happened. A subscription
//! hears of a key only after the click that follows it.

use cosmic::iced::widget::canvas;
use cosmic::iced::{Event, Rectangle, keyboard, mouse};

use super::app::Message;

/// A layer that draws nothing and only listens.
pub struct Ears;

impl canvas::Program<Message, cosmic::Theme, cosmic::Renderer> for Ears {
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                Some(canvas::Action::publish(Message::Modifiers(*m)))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &(),
        _renderer: &cosmic::Renderer,
        _theme: &cosmic::Theme,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        Vec::new()
    }
}
