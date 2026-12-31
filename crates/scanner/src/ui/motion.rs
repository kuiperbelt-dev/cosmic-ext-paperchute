//! The steps a page goes through, drawn: the light that passes over an empty sheet until some of
//! the page is there, the light at the edge of a sheet coming in, the outline
//! around the sheet found, the sheet turning level, and the light that passes over it while its
//! words are read. Nothing of this is in the window while nothing moves.

use std::time::{Duration, Instant};

use cosmic::iced::advanced::image::Renderer as _;
use cosmic::iced::advanced::widget::Tree;
use cosmic::iced::advanced::{Layout, Renderer as _, Widget, layout, renderer};
use cosmic::iced::core::image;
use cosmic::iced::widget::Stack;
use cosmic::iced::widget::canvas::{self, Path, Stroke, gradient};
use cosmic::iced::{Color, Event, Length, Point, Radians, Rectangle, Size, Vector, mouse, window};
use cosmic::widget::image::Handle;
use cosmic::{Element, Renderer, Theme};
use scan_core::edit::{PageEdit, Shape};
use scan_core::geom::{Quad, point};

use super::app::Message;
use crate::doc::PageId;

/// The outline draws itself.
const FIND: Duration = Duration::from_millis(250);
/// The sheet turns level and what lies outside it fades.
const LEVEL: Duration = Duration::from_millis(300);
/// The light's first pass over a page being read, and the slower ones after it.
const PASS: f32 = 1.2;
const AGAIN: f32 = 2.2;
/// The light that trails behind an edge, as a share of the page's height, and in pixels at most.
const TRAIL: (f32, f32) = (0.12, 60.0);

/// Between frames of a moving light, a little under two of a 60 Hz screen.
const LIGHT_FRAME: Duration = Duration::from_millis(30);

/// The tone of the rows not come yet, as in the picture itself.
const NOT_COME: Color = Color::from_rgba8(128, 128, 128, 40.0 / 255.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Still being uncovered.
    Coming,
    Finding,
    Straightening,
}

/// How long the edge shown takes after rows that have come: the pace of the last gaps between
/// them, this before there is one, never more than `BEHIND`, and `LAST` once the sheet is through.
const PACE: Duration = Duration::from_millis(165);
const BEHIND: Duration = Duration::from_millis(240);
const LAST: Duration = Duration::from_millis(150);
/// For a page that comes all at once.
const WHOLE: Duration = Duration::from_millis(450);

/// The light's pass over an empty sheet, and the rest before the next. It says that the scanner is
/// at work, and not where it is.
const WAIT: Duration = Duration::from_millis(2800);
const REST: Duration = Duration::from_millis(400);
/// The empty sheet has the shape of Letter.
const SHEET: (f32, f32) = (8.5, 11.0);

/// The edge shown on a sheet coming in. It runs after the rows that have come, never past
/// them.
#[derive(Debug, Default, Clone, Copy)]
pub struct Glide {
    from: f32,
    /// How far down the rows have come, 0 to 1.
    to: f32,
    /// When they came.
    came: Option<Instant>,
    take: Duration,
    pace: Option<Duration>,
}

impl Glide {
    pub fn at(&self, now: Instant) -> f32 {
        let Some(came) = self.came else { return 0.0 };
        let past = now.saturating_duration_since(came).as_secs_f32();
        let share = (past / self.take.as_secs_f32().max(0.001)).min(1.0);
        self.from + (self.to - self.from) * share
    }

    /// The edge is still on its way to the rows that have come.
    pub fn gliding(&self, now: Instant) -> bool {
        let under = |came| now.saturating_duration_since(came) < self.take;
        self.from < self.to && self.came.is_some_and(under)
    }

    /// How long the edge is still on its way.
    pub fn left(&self, now: Instant) -> Duration {
        match self.came {
            Some(came) if self.from < self.to => (came + self.take).saturating_duration_since(now),
            _ => Duration::ZERO,
        }
    }

    /// The rows have come down to `to`.
    pub fn come(&mut self, to: f32, now: Instant) {
        if self.came.is_none() && to >= 1.0 {
            (self.from, self.to, self.came, self.take) = (0.0, to, Some(now), WHOLE);
            return;
        }
        let shown = self.at(now).min(to);
        if let Some(came) = self.came {
            let gap = now.saturating_duration_since(came).min(BEHIND);
            self.pace = Some(self.pace.map_or(gap, |pace| (pace + gap) / 2));
        }
        let mut take = self.pace.unwrap_or(PACE);
        // What had come before is still shown in time.
        if let Some(came) = self.came
            && self.gliding(now)
            && self.to > shown
        {
            let left = (came + BEHIND).saturating_duration_since(now);
            take = take.min(left.mul_f32((to - shown) / (self.to - shown)));
        }
        if to >= 1.0 {
            take = take.min(LAST);
        }
        (self.from, self.to, self.came, self.take) = (shown, to, Some(now), take);
    }
}

/// Where the sheet lies in the scan, and how it is turned from there.
#[derive(Debug, Clone, Copy)]
struct Sheet {
    /// Of the scan.
    size: (u32, u32),
    quad: Quad,
    turn: u8,
    /// An edge of the sheet was found inside the scan.
    outline: bool,
}

impl Sheet {
    /// `None` for a page left as scanned.
    fn of(size: (u32, u32), edit: &PageEdit) -> Option<Sheet> {
        let full = Quad::full(size.0, size.1);
        let (quad, outline) = match edit.shape {
            Shape::Corners(quad) => {
                let near = size.0.max(size.1) as f32 * 0.01;
                let inside = (0..4).any(|i| quad.0[i].distance(full.0[i]) > near);
                (quad, inside)
            }
            Shape::Straightened(angle) => (scan_core::warp::canvas(size.0, size.1, angle), false),
            Shape::AsScanned if !edit.turn.is_multiple_of(4) => (full, false),
            Shape::AsScanned => return None,
        };
        Some(Sheet {
            size,
            quad,
            turn: edit.turn % 4,
            outline,
        })
    }
}

/// A page on its way from the scan to what it is made into.
pub struct Motion {
    pub id: PageId,
    /// What the page is made by; anything else ends the motion.
    pub edit: PageEdit,
    started: Instant,
    /// The step the window was last built for.
    pub told: Step,
    scan: Handle,
    sheet: Sheet,
    /// The finished picture at full size, once the renderer holds it.
    pub large: Option<image::Allocation>,
}

impl Motion {
    /// It starts `after` this long.
    pub fn new(
        id: PageId,
        size: (u32, u32),
        edit: PageEdit,
        scan: Handle,
        after: Duration,
    ) -> Option<Motion> {
        let sheet = Sheet::of(size, &edit)?;
        Some(Motion {
            id,
            edit,
            started: Instant::now() + after,
            told: if !after.is_zero() {
                Step::Coming
            } else if sheet.outline {
                Step::Finding
            } else {
                Step::Straightening
            },
            scan,
            sheet,
            large: None,
        })
    }

    fn find(&self) -> Duration {
        if self.sheet.outline {
            FIND
        } else {
            Duration::ZERO
        }
    }

    /// The step at `now`; `None` when all is over.
    pub fn step(&self, now: Instant) -> Option<Step> {
        if now < self.started {
            return Some(Step::Coming);
        }
        let past = now.saturating_duration_since(self.started);
        if past < self.find() {
            Some(Step::Finding)
        } else if past < self.find() + LEVEL {
            Some(Step::Straightening)
        } else {
            None
        }
    }

    /// How far the outline is drawn and how far the sheet is turned, each 0 to 1.
    fn progress(&self) -> (f32, f32) {
        let past = self.started.elapsed();
        let part = |past: Duration, of: Duration| {
            (past.as_secs_f32() / of.as_secs_f32().max(0.001)).min(1.0)
        };
        let found = part(past, self.find());
        let level = part(past.saturating_sub(self.find()), LEVEL);
        (ease(found), ease(level))
    }
}

fn ease(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

/// Where a picture of this size lies in `room`, fitted and centered, as the image widget
/// puts it.
fn contain((w, h): (f32, f32), room: Size) -> Rectangle {
    let scale = (room.width / w.max(1.0)).min(room.height / h.max(1.0));
    let size = Size::new(w * scale, h * scale);
    Rectangle::new(
        Point::new(
            (room.width - size.width) / 2.0,
            (room.height - size.height) / 2.0,
        ),
        size,
    )
}

/// A rectangle turned about its middle.
#[derive(Debug, Clone, Copy)]
struct Pose {
    middle: Point,
    size: Size,
    /// Radians, clockwise.
    angle: f32,
}

impl Pose {
    fn rectangle(&self) -> Rectangle {
        let half = Vector::new(self.size.width / 2.0, self.size.height / 2.0);
        Rectangle::new(self.middle - half, self.size)
    }

    /// Top left, top right, bottom right, bottom left.
    fn corners(&self) -> [Point; 4] {
        let (w, h) = (self.size.width / 2.0, self.size.height / 2.0);
        [(-w, -h), (w, -h), (w, h), (-w, h)]
            .map(|(x, y)| self.middle + turned(Vector::new(x, y), self.angle))
    }
}

fn turned(v: Vector, angle: f32) -> Vector {
    let (sin, cos) = angle.sin_cos();
    Vector::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
}

/// The poses of the finished picture and of the scan at one moment, and the sheet's corners
/// in the scan as it is first shown.
struct Scene {
    scan: Pose,
    page: Pose,
    corners: [Point; 4],
}

impl Motion {
    /// `scan` and `page` are the pixel sizes of the two pictures.
    fn scene(&self, level: f32, scan: (f32, f32), page: Option<(f32, f32)>, room: Size) -> Scene {
        let sheet = self.sheet;
        let shown = contain(scan, room);
        let scale = shown.width / sheet.size.0.max(1) as f32;
        let on_screen =
            |p: scan_core::geom::Point| Point::new(shown.x + p.x * scale, shown.y + p.y * scale);
        let corners = sheet.quad.0.map(on_screen);
        let q = sheet.quad.0;
        let middle = on_screen(point(
            q.iter().map(|p| p.x).sum::<f32>() / 4.0,
            q.iter().map(|p| p.y).sum::<f32>() / 4.0,
        ));
        let across = (q[0].distance(q[1]) + q[3].distance(q[2])) / 2.0 * scale;
        let down = (q[0].distance(q[3]) + q[1].distance(q[2])) / 2.0 * scale;
        let size = if sheet.turn % 2 == 1 {
            Size::new(down, across)
        } else {
            Size::new(across, down)
        };
        // The shortest way round from how the sheet lies to level.
        let lies = sheet.quad.angle() - 90.0 * f32::from(sheet.turn);
        let lies = ((lies + 180.0).rem_euclid(360.0) - 180.0).to_radians();
        let first = Pose {
            middle,
            size,
            angle: lies,
        };
        let finished = contain(page.unwrap_or((size.width, size.height)), room);
        let mix = |a: f32, b: f32| a + (b - a) * level;
        let mut now = Pose {
            middle: Point::new(
                mix(first.middle.x, finished.center_x()),
                mix(first.middle.y, finished.center_y()),
            ),
            size: Size::new(
                mix(first.size.width, finished.width),
                mix(first.size.height, finished.height),
            ),
            angle: first.angle * (1.0 - level),
        };
        // A sheet turned a long way is made smaller on the way, to stay in its room.
        let (sin, cos) = now.angle.sin_cos();
        let (w, h) = (now.size.width, now.size.height);
        let across = 2.0 * now.middle.x.min(room.width - now.middle.x);
        let down = 2.0 * now.middle.y.min(room.height - now.middle.y);
        let fits = (across / (w * cos.abs() + h * sin.abs()).max(1.0))
            .min(down / (w * sin.abs() + h * cos.abs()).max(1.0))
            .clamp(0.0, 1.0);
        if sheet.turn != 0 {
            now.size = Size::new(w * fits, h * fits);
        }
        // The scan goes where the sheet in it goes.
        let grown =
            ((now.size.width * now.size.height) / (size.width * size.height).max(1.0)).sqrt();
        let from = turned(shown.center() - middle, now.angle - lies);
        let scan = Pose {
            middle: now.middle + Vector::new(from.x * grown, from.y * grown),
            size: Size::new(shown.width * grown, shown.height * grown),
            angle: now.angle - lies,
        };
        Scene {
            scan,
            page: now,
            corners,
        }
    }
}

/// The finished picture, and the size it is laid out by.
#[derive(Clone)]
pub struct Finished {
    pub handle: Handle,
    pub size: (f32, f32),
}

struct Layer<'a> {
    motion: &'a Motion,
    scan: (f32, f32),
    page: Option<Finished>,
    /// The outline, which lies over the pictures and moves the motion on.
    lines: bool,
}

/// One line per frame drawn, for measuring how smooth it is.
fn measured(words: impl FnOnce() -> String) {
    if std::env::var_os("SCANNER_FRAMES").is_some() {
        cosmic_ext_log::debug!("frame", "Frame {}", words());
    }
}

impl canvas::Program<Message, Theme, Renderer> for Layer<'_> {
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        if !self.lines {
            None
        } else if self.motion.step(*now) == Some(self.motion.told) {
            Some(canvas::Action::request_redraw())
        } else {
            Some(canvas::Action::publish(Message::Motion))
        }
    }

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let (found, level) = self.motion.progress();
        let size = self.page.as_ref().map(|p| p.size);
        let scene = self.motion.scene(level, self.scan, size, bounds.size());
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        if !self.lines {
            let picture = |pose: Pose, handle: &Handle, opacity: f32| {
                canvas::Image::new(handle.clone())
                    .rotation(Radians(pose.angle))
                    .opacity(opacity)
            };
            if level < 1.0 {
                let image = picture(scene.scan, &self.motion.scan, 1.0 - level);
                frame.draw_image(scene.scan.rectangle(), image);
            }
            if level > 0.0
                && let Some(page) = &self.page
            {
                let image = picture(scene.page, &page.handle, (level * 3.0).min(1.0));
                frame.draw_image(scene.page.rectangle(), image);
            }
            measured(|| {
                let r = scene.page.rectangle();
                format!(
                    "motion {} found={found:.3} level={level:.3} x={:.2} y={:.2} w={:.2} h={:.2} angle={:.3}",
                    self.motion.id,
                    r.x,
                    r.y,
                    r.width,
                    r.height,
                    scene.page.angle.to_degrees()
                )
            });
        } else if self.motion.sheet.outline {
            let corners = if level > 0.0 {
                scene.page.corners()
            } else {
                scene.corners
            };
            let mut color: Color = theme.cosmic().accent_color().into();
            color.a = 1.0 - ((level - 0.6) / 0.4).clamp(0.0, 1.0);
            let round = [corners[0], corners[1], corners[2], corners[3], corners[0]];
            let long = |w: &[Point]| w[0].distance(w[1]);
            let mut left = round.windows(2).map(long).sum::<f32>() * found;
            let path = Path::new(|path| {
                path.move_to(round[0]);
                for side in round.windows(2) {
                    let share = (left / long(side).max(0.001)).min(1.0);
                    if share <= 0.0 {
                        break;
                    }
                    path.line_to(Point::new(
                        side[0].x + (side[1].x - side[0].x) * share,
                        side[0].y + (side[1].y - side[0].y) * share,
                    ));
                    left -= long(side);
                }
            });
            frame.stroke(&path, Stroke::default().with_width(2.0).with_color(color));
        }
        vec![frame.into_geometry()]
    }
}

/// The motion in the room the large picture takes. `page` is the finished picture, once
/// there is one.
pub fn view(motion: &Motion, page: Option<Finished>) -> Element<'_, Message> {
    let Handle::Rgba { width, height, .. } = motion.scan else {
        return cosmic::widget::space::horizontal().into();
    };
    let layer = |lines, page| {
        canvas::Canvas::new(Layer {
            motion,
            scan: (width as f32, height as f32),
            page,
            lines,
        })
        .width(Length::Fill)
        .height(Length::Fill)
    };
    Stack::new()
        .push(layer(false, page.clone()))
        .push(layer(true, page))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// A sheet coming in, down to the edge shown: below it, what has not come. A layer cuts the
/// picture off there: the software renderer draws a canvas's pictures whole.
struct Uncovered {
    picture: Handle,
    size: (f32, f32),
    glide: Glide,
}

impl Widget<Message, Theme, Renderer> for Uncovered {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let page = contain(self.size, bounds.size()) + (bounds.position() - Point::ORIGIN);
        let shown = page.height * self.glide.at(Instant::now()).clamp(0.0, 1.0);
        let top = Rectangle::new(page.position(), Size::new(page.width, shown));
        if shown >= 1.0 {
            renderer.with_layer(top, |renderer| {
                renderer.draw_image(image::Image::new(self.picture.clone()), page, top);
            });
        }
        let below = Rectangle {
            y: page.y + shown,
            height: page.height - shown,
            ..page
        };
        if below.height > 0.0 {
            let quad = renderer::Quad {
                bounds: below,
                ..Default::default()
            };
            renderer.fill_quad(quad, NOT_COME);
        }
    }
}

/// The light over a picture of a page: at the edge of a sheet coming in, or passing over one
/// being read, or over an empty one.
#[derive(Clone, Copy)]
enum Light {
    Edge(Glide),
    Reading(Instant),
    Waiting,
}

struct Over {
    light: Light,
    /// The pixel size of the picture under it.
    size: (f32, f32),
}

/// How far down the page the light is, `past` seconds after the reading began.
fn sweep(past: f32) -> f32 {
    if past < PASS {
        past / PASS
    } else {
        ((past - PASS) / AGAIN).fract()
    }
}

impl canvas::Program<Message, Theme, Renderer> for Over {
    /// When the light first passed over an empty sheet.
    type State = Option<Instant>;

    fn update(
        &self,
        state: &mut Option<Instant>,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        let moving = match self.light {
            Light::Edge(glide) => glide.gliding(*now),
            Light::Reading(_) => true,
            Light::Waiting => {
                let since = *state.get_or_insert(*now);
                let into = waited(now.saturating_duration_since(since));
                // It covers more ground than the others, at every frame.
                return Some(match (WAIT + REST).checked_sub(into) {
                    Some(left) if into >= WAIT => canvas::Action::request_redraw_at(*now + left),
                    _ => canvas::Action::request_redraw(),
                });
            }
        };
        if let Light::Edge(glide) = self.light
            && moving
            && glide.take == WHOLE
        {
            return Some(canvas::Action::request_redraw());
        }
        // The lights move slowly: half the frames do, at less of the processor's time.
        moving.then(|| canvas::Action::request_redraw_at(*now + LIGHT_FRAME))
    }

    fn draw(
        &self,
        state: &Option<Instant>,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let page = contain(self.size, bounds.size());
        let (at, strength) = match self.light {
            // All of the sheet is there and shown: the light has nothing left to follow.
            Light::Edge(glide) if glide.at(Instant::now()) >= 1.0 => return Vec::new(),
            Light::Edge(glide) => (glide.at(Instant::now()), 0.55),
            Light::Reading(since) => (sweep(since.elapsed().as_secs_f32()), 0.4),
            Light::Waiting => {
                let into = waited(state.map_or(Duration::ZERO, |since| since.elapsed()));
                if into >= WAIT {
                    return Vec::new();
                }
                (ease(into.as_secs_f32() / WAIT.as_secs_f32()), 0.4)
            }
        };
        let y = page.y + page.height * at.clamp(0.0, 1.0);
        let top = (y - (page.height * TRAIL.0).min(TRAIL.1)).max(page.y);
        let mut clear: Color = theme.cosmic().accent_color().into();
        let mut full = clear;
        (clear.a, full.a) = (0.0, strength);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        if y - top > 0.5 {
            let trail = gradient::Linear::new(Point::new(page.x, top), Point::new(page.x, y))
                .add_stop(0.0, clear)
                .add_stop(1.0, full);
            frame.fill_rectangle(
                Point::new(page.x, top),
                Size::new(page.width, y - top),
                canvas::Gradient::Linear(trail),
            );
        }
        full.a = 1.0;
        let line = Path::line(Point::new(page.x, y), Point::new(page.x + page.width, y));
        frame.stroke(&line, Stroke::default().with_width(2.0).with_color(full));
        if let Light::Reading(since) = self.light {
            measured(|| {
                let past = since.elapsed().as_secs_f32();
                format!("read room={:.0} t={past:.3} at={at:.4}", bounds.width)
            });
        } else if let Light::Edge(glide) = self.light {
            let to = glide.to;
            measured(|| format!("edge room={:.0} at={at:.4} to={to:.4}", bounds.width));
        }
        vec![frame.into_geometry()]
    }
}

fn over<'a>(light: Light, size: (f32, f32)) -> Element<'a, Message> {
    canvas::Canvas::new(Over { light, size })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// A sheet coming in, uncovered down to the edge shown, with the light at that edge.
pub fn coming<'a>(picture: Handle, size: (f32, f32), glide: Glide) -> Element<'a, Message> {
    let under = Uncovered {
        picture,
        size,
        glide,
    };
    Stack::new()
        .push(Element::new(under))
        .push(over(Light::Edge(glide), size))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// The light passing over a page whose words are being read since `since`.
pub fn reading<'a>(since: Instant, size: (f32, f32)) -> Element<'a, Message> {
    over(Light::Reading(since), size)
}

/// How far into its pass and rest the light over an empty sheet is.
fn waited(past: Duration) -> Duration {
    Duration::from_secs_f32(past.as_secs_f32() % (WAIT + REST).as_secs_f32())
}

struct Empty;

impl Widget<Message, Theme, Renderer> for Empty {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let quad = renderer::Quad {
            bounds: contain(SHEET, bounds.size()) + (bounds.position() - Point::ORIGIN),
            ..Default::default()
        };
        renderer.fill_quad(quad, NOT_COME);
    }
}

/// An empty sheet with the light passing over it, while nothing of the page has come.
pub fn waiting<'a>() -> Element<'a, Message> {
    Stack::new()
        .push(Element::new(Empty))
        .push(over(Light::Waiting, SHEET))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
