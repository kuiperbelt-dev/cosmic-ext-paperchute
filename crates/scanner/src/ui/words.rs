//! The words on the page on screen: dragged over to select them, and drawn marked.

use std::time::{Duration, Instant};

use cosmic::iced::widget::canvas;
use cosmic::iced::{Color, Point, Rectangle, Size, Vector, mouse};
use scan_core::ocr::Word;

use super::app::Message;
use crate::doc::PageId;

/// How far the pointer goes before a press is a drag, in pixels of the screen.
const DRAG: f32 = 4.0;
/// Two presses on a word within this are a double click.
const DOUBLE: Duration = Duration::from_millis(400);
/// How much of the accent color lies over a marked word, over one that matches a
/// search, and over the current match.
const SHADE: f32 = 0.35;
const FOUND: f32 = 0.2;
const CURRENT: f32 = 0.55;

/// The words marked on a page: a run of them in reading order.
#[derive(Debug, Clone, PartialEq)]
pub struct Marked {
    pub id: PageId,
    /// Of the reading the places belong to.
    pub key: String,
    /// Where the marking began and where it ends, either way around.
    pub from: usize,
    pub to: usize,
}

impl Marked {
    pub fn range(&self) -> std::ops::RangeInclusive<usize> {
        self.from.min(self.to)..=self.from.max(self.to)
    }
}

/// What is shaded for these words: one box for each run of a line, as left, top, width
/// and height.
fn shades(words: &[Word]) -> Vec<(u32, u32, u32, u32)> {
    words
        .chunk_by(|a, b| a.line == b.line)
        .map(|run| {
            let left = run.iter().map(|w| w.left).min().unwrap_or(0);
            let top = run.iter().map(|w| w.top).min().unwrap_or(0);
            let right = run.iter().map(|w| w.left + w.width).max().unwrap_or(0);
            let bottom = run.iter().map(|w| w.top + w.height).max().unwrap_or(0);
            (left, top, right - left, bottom - top)
        })
        .collect()
}

/// How far a place on the page is from a word. Lines count for more than the distance
/// along them, so that a drag past the end of a line stays on it.
fn far(word: &Word, (x, y): (f32, f32)) -> f32 {
    let off = |at: f32, from: u32, long: u32| (from as f32 - at).max(at - (from + long) as f32);
    off(x, word.left, word.width).max(0.0) + 4.0 * off(y, word.top, word.height).max(0.0)
}

fn nearest(words: &[Word], at: (f32, f32)) -> Option<usize> {
    (0..words.len()).min_by(|&a, &b| far(&words[a], at).total_cmp(&far(&words[b], at)))
}

fn under(words: &[Word], at: (f32, f32)) -> Option<usize> {
    words.iter().position(|w| far(w, at) == 0.0)
}

/// Where a page of `size` lies in `room`, fitted and centered, and the screen pixels
/// one of its pixels takes.
fn fitted((w, h): (u32, u32), room: Size) -> (Vector, f32) {
    let scale = (room.width / w.max(1) as f32).min(room.height / h.max(1) as f32);
    let at = Vector::new(
        (room.width - w as f32 * scale) / 2.0,
        (room.height - h as f32 * scale) / 2.0,
    );
    (at, scale)
}

/// The layer over the page's picture.
pub struct Layer<'a> {
    pub words: &'a [Word],
    /// Of the page, in the pixels the words are placed in.
    pub size: (u32, u32),
    pub id: PageId,
    pub key: &'a str,
    pub marked: Option<&'a Marked>,
    /// What matches a search on this page, and whether it is the current match.
    pub found: Vec<(usize, usize, bool)>,
}

impl Layer<'_> {
    fn on_page(&self, at: Point, room: Size) -> (f32, f32) {
        let (origin, scale) = fitted(self.size, room);
        ((at.x - origin.x) / scale, (at.y - origin.y) / scale)
    }

    fn mark(&self, from: usize, to: usize) -> Message {
        Message::Mark(Some(Marked {
            id: self.id,
            key: self.key.to_owned(),
            from,
            to,
        }))
    }
}

#[derive(Debug, Default)]
pub struct Press {
    /// The word the button went down on and where, while it is down.
    down: Option<(usize, Point)>,
    dragged: bool,
    last: Option<(usize, Instant)>,
}

impl canvas::Program<Message, cosmic::Theme, cosmic::Renderer> for Layer<'_> {
    type State = Press;

    fn update(
        &self,
        press: &mut Press,
        event: &cosmic::iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        use cosmic::iced::Event::Mouse;
        let publish = |message| Some(canvas::Action::publish(message).and_capture());
        match event {
            Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                // A press elsewhere in the window leaves the marking: Copy is in the menu.
                let at = cursor.position_in(bounds)?;
                let Some(word) = under(self.words, self.on_page(at, bounds.size())) else {
                    return self.marked.and_then(|_| publish(Message::Mark(None)));
                };
                let twice = press
                    .last
                    .is_some_and(|(w, when)| w == word && when.elapsed() < DOUBLE);
                press.last = Some((word, Instant::now()));
                press.down = Some((word, at));
                press.dragged = false;
                if twice {
                    publish(self.mark(word, word))
                } else {
                    publish(Message::Mark(None))
                }
            }
            Mouse(mouse::Event::CursorMoved { .. }) => {
                let (word, start) = press.down?;
                // Outside the picture the marking goes on to the nearest word.
                let at = cursor.position()? - Vector::new(bounds.x, bounds.y);
                let at = Point::new(at.x, at.y);
                press.dragged |= at.distance(start) >= DRAG;
                let to = nearest(self.words, self.on_page(at, bounds.size()))?;
                press.dragged.then(|| self.mark(word, to)).and_then(publish)
            }
            Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                press.down = None;
                None
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _press: &Press,
        renderer: &cosmic::Renderer,
        theme: &cosmic::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry<cosmic::Renderer>> {
        let found = self.found.iter().map(|&(from, to, current)| {
            (
                self.words.get(from..=to),
                if current { CURRENT } else { FOUND },
            )
        });
        let marked = self.marked.map(|m| (self.words.get(m.range()), SHADE));
        let mut color: Color = theme.cosmic().accent_color().into();
        let (origin, scale) = fitted(self.size, bounds.size());
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        for (run, shade) in found.chain(marked) {
            color.a = shade;
            for (left, top, width, height) in run.map(shades).unwrap_or_default() {
                let at = Point::new(left as f32 * scale, top as f32 * scale) + origin;
                let size = Size::new(width as f32 * scale, height as f32 * scale);
                frame.fill_rectangle(at, size, color);
            }
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        press: &Press,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        let over = cursor
            .position_in(bounds)
            .is_some_and(|at| under(self.words, self.on_page(at, bounds.size())).is_some());
        if over || press.down.is_some() {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two lines of one paragraph, and one line of the next.
    fn page() -> Vec<Word> {
        let word = |text: &str, left, top, paragraph, line| Word {
            left,
            top,
            width: 40,
            height: 10,
            text: text.into(),
            line: (1, paragraph, line),
            confidence: 1.0,
        };
        vec![
            word("one", 10, 10, 1, 1),
            word("two", 60, 12, 1, 1),
            word("three", 10, 30, 1, 2),
            word("four", 10, 60, 2, 1),
        ]
    }

    #[test]
    fn lines_and_paragraphs_are_kept_in_what_is_copied() {
        use scan_core::ocr::text;
        assert_eq!(text(&page()), "one two\nthree\n\nfour");
        assert_eq!(text(&page()[1..3]), "two\nthree");
    }
}
