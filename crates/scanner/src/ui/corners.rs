//! The corners and sides of the outline dragged on the scan, and the magnifier beside the
//! pointer. Handles 0 to 3 are the corners, 4 to 7 the middles of the sides after them.

use cosmic::iced::core::keyboard::{Key, Modifiers, key::Named};
use cosmic::iced::widget::canvas;
use cosmic::iced::{Color, Point as At, Rectangle, Size, Vector, mouse};
use cosmic::widget::image::Handle;
use scan_core::geom::{Point, Quad, point};

use super::app::Message;

/// How near a press must be to take a corner, in pixels of the screen.
const REACH: f32 = 24.0;
const DOT: f32 = 9.0;
/// Room left around the picture, so that a handle at its very corner is whole.
pub const EDGE: f32 = DOT + 3.0;
/// Pixels of the scan the magnifier shows across, and how much larger.
const AROUND: u32 = 48;
const TIMES: u32 = 4;
pub const MAGNIFIER: f32 = (AROUND * TIMES) as f32;

/// What the magnifier shows past the edge of the scan, unlike paper and unlike the dark.
const BEYOND: [u8; 4] = [128, 128, 128, 255];

pub const HANDLES: usize = 8;

/// Where a handle is, in pixels of the scan.
pub fn handle(quad: &Quad, at: usize) -> Point {
    match at {
        0..4 => quad.0[at],
        _ => {
            let (a, b) = (quad.0[at % 4], quad.0[(at + 1) % 4]);
            point((a.x + b.x) / 2.0, (a.y + b.y) / 2.0)
        }
    }
}

/// The outline with a handle moved to `to`: a corner goes there, a side takes both its
/// corners along. Nothing leaves the picture.
pub fn moved(mut quad: Quad, at: usize, to: Point, size: (u32, u32)) -> Quad {
    if at < 4 {
        quad.0[at] = within(to, size);
        return quad;
    }
    let from = handle(&quad, at);
    let ends = [at % 4, (at + 1) % 4];
    let (w, h) = (size.0 as f32, size.1 as f32);
    let [a, b] = ends.map(|i| quad.0[i]);
    // As far as the nearer corner can go.
    let x = (to.x - from.x).clamp(-a.x.min(b.x), w - a.x.max(b.x));
    let y = (to.y - from.y).clamp(-a.y.min(b.y), h - a.y.max(b.y));
    for i in ends {
        quad.0[i] = point(quad.0[i].x + x, quad.0[i].y + y);
    }
    quad
}

/// What a key does to the outline being edited.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Press {
    /// Moves the chosen handle by this many pixels of the scan.
    Nudge(f32, f32),
    /// Chooses the next handle, or the one before.
    Next(bool),
    Done,
}

/// Nothing while a `dialog` is open.
pub fn press(key: &Key, modifiers: Modifiers, dialog: bool) -> Option<Press> {
    let bare = !modifiers.control() && !modifiers.alt();
    let Key::Named(named) = key else {
        return None;
    };
    if dialog || !bare {
        return None;
    }
    let step = if modifiers.shift() { 10.0 } else { 1.0 };
    Some(match named {
        Named::ArrowLeft => Press::Nudge(-step, 0.0),
        Named::ArrowRight => Press::Nudge(step, 0.0),
        Named::ArrowUp => Press::Nudge(0.0, -step),
        Named::ArrowDown => Press::Nudge(0.0, step),
        Named::Tab => Press::Next(modifiers.shift()),
        Named::Enter => Press::Done,
        _ => return None,
    })
}

#[derive(Debug, Default)]
pub struct Editor {
    /// The handle the arrow keys move.
    pub chosen: usize,
    pub dragging: Option<usize>,
}

impl Editor {
    pub fn next(&mut self, back: bool) {
        // Around the outline: a corner, the side after it, the next corner.
        let around = |h: usize| if h < 4 { 2 * h } else { 2 * (h - 4) + 1 };
        let step = if back { HANDLES - 1 } else { 1 };
        let at = (around(self.chosen) + step) % HANDLES;
        self.chosen = at / 2 + 4 * (at % 2);
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Corner {
    Grab(usize),
    /// To this place in pixels of the scan.
    Drag(Point),
    Drop,
}

/// A place kept on a picture of this size.
pub fn within(p: Point, (w, h): (u32, u32)) -> Point {
    point(p.x.clamp(0.0, w as f32), p.y.clamp(0.0, h as f32))
}

/// Where a picture of `size` lies in `room` when fitted and centered, and the
/// screen pixels one of its pixels takes.
pub fn contain((w, h): (u32, u32), room: Size) -> (Vector, f32) {
    let (inner_w, inner_h) = (room.width - 2.0 * EDGE, room.height - 2.0 * EDGE);
    let scale = (inner_w / w.max(1) as f32).min(inner_h / h.max(1) as f32);
    let at = Vector::new(
        (room.width - w as f32 * scale) / 2.0,
        (room.height - h as f32 * scale) / 2.0,
    );
    (at, scale)
}

/// Lines and handles over the scan.
pub struct Outline {
    pub quad: Quad,
    /// The scan's size in pixels.
    pub size: (u32, u32),
    pub chosen: usize,
    pub dragging: bool,
}

impl Outline {
    fn on_screen(&self, room: Size) -> [At; HANDLES] {
        let (at, scale) = contain(self.size, room);
        std::array::from_fn(|h| {
            let p = handle(&self.quad, h);
            At::new(p.x * scale, p.y * scale) + at
        })
    }

    fn on_scan(&self, at: At, room: Size) -> Point {
        let (origin, scale) = contain(self.size, room);
        point((at.x - origin.x) / scale, (at.y - origin.y) / scale)
    }
}

impl canvas::Program<Message, cosmic::Theme, cosmic::Renderer> for Outline {
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        event: &cosmic::iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        use cosmic::iced::Event::Mouse;
        let publish = |corner| Some(canvas::Action::publish(Message::Corner(corner)).and_capture());
        match event {
            Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let at = cursor.position_in(bounds)?;
                let far = |p: At| p.distance(at);
                let corners = self.on_screen(bounds.size());
                // A corner wins over a side as near.
                let near =
                    (0..HANDLES).min_by(|&a, &b| far(corners[a]).total_cmp(&far(corners[b])))?;
                (far(corners[near]) <= REACH)
                    .then_some(near)
                    .and_then(|c| publish(Corner::Grab(c)))
            }
            Mouse(mouse::Event::CursorMoved { .. }) if self.dragging => {
                // Outside the picture the corner stays at its edge.
                let at = cursor.position()? - Vector::new(bounds.x, bounds.y);
                publish(Corner::Drag(
                    self.on_scan(At::new(at.x, at.y), bounds.size()),
                ))
            }
            Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if self.dragging => {
                publish(Corner::Drop)
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &(),
        renderer: &cosmic::Renderer,
        theme: &cosmic::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry<cosmic::Renderer>> {
        let accent: Color = theme.cosmic().accent_color().into();
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let corners = self.on_screen(bounds.size());
        let outline = canvas::Path::new(|path| {
            path.move_to(corners[0]);
            for &corner in &corners[1..4] {
                path.line_to(corner);
            }
            path.close();
        });
        let stroke = canvas::Stroke::default().with_color(accent).with_width(2.0);
        frame.stroke(&outline, stroke);
        for (n, &corner) in corners.iter().enumerate() {
            let dot = canvas::Path::circle(corner, if n < 4 { DOT } else { DOT * 0.66 });
            // The chosen handle is filled.
            if n == self.chosen {
                frame.fill(&dot, accent);
            } else {
                frame.fill(&dot, Color::from(theme.cosmic().bg_color()));
            }
            frame.stroke(&dot, stroke);
        }
        vec![frame.into_geometry()]
    }
}

/// The scan around `at`, enlarged, with a cross where the corner is.
pub fn magnified(pixels: &[u8], (w, h): (u32, u32), at: Point, cross: [u8; 3]) -> Handle {
    let side = AROUND * TIMES;
    let left = at.x.round() as i64 - AROUND as i64 / 2;
    let top = at.y.round() as i64 - AROUND as i64 / 2;
    let mut out = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let (sx, sy) = (left + (x / TIMES) as i64, top + (y / TIMES) as i64);
            let middle = side / 2;
            let on_cross = (x.abs_diff(middle) <= 1 || y.abs_diff(middle) <= 1)
                && x.abs_diff(middle).max(y.abs_diff(middle)) > 6;
            let rim = x.min(y) < 2 || x.max(y) >= side - 2;
            if on_cross || rim {
                out.extend_from_slice(&[cross[0], cross[1], cross[2], 255]);
            } else if sx >= 0 && sy >= 0 && sx < w as i64 && sy < h as i64 {
                let from = (sy as usize * w as usize + sx as usize) * 4;
                out.extend_from_slice(&pixels[from..from + 4]);
            } else {
                out.extend_from_slice(&BEYOND);
            }
        }
    }
    Handle::from_rgba(side, side, out)
}

/// Where the magnifier goes: above the pointer and to the side with more room,
/// never over the corner itself.
pub fn beside(at: At, room: Size) -> At {
    let gap = 28.0;
    let x = if at.x < room.width / 2.0 {
        at.x + gap
    } else {
        at.x - gap - MAGNIFIER
    };
    let above = at.y - gap - MAGNIFIER;
    let y = if above >= 0.0 { above } else { at.y + gap };
    At::new(
        x.clamp(0.0, (room.width - MAGNIFIER).max(0.0)),
        y.clamp(0.0, (room.height - MAGNIFIER).max(0.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_key_touches_the_outline_while_the_file_is_written() {
        let keys = [
            Named::ArrowLeft,
            Named::ArrowRight,
            Named::ArrowUp,
            Named::ArrowDown,
            Named::Tab,
            Named::Enter,
        ];
        for named in keys {
            let key = Key::Named(named);
            assert!(
                press(&key, Modifiers::empty(), false).is_some(),
                "{named:?}"
            );
            assert_eq!(press(&key, Modifiers::empty(), true), None, "{named:?}");
        }
        let right = Key::Named(Named::ArrowRight);
        assert_eq!(
            press(&right, Modifiers::SHIFT, false),
            Some(Press::Nudge(10.0, 0.0))
        );
        assert_eq!(press(&right, Modifiers::CTRL, false), None);
    }
}
