//! The thread that renders what is on screen from small proofs it holds.

use cosmic_ext_log::{debug, error};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use scan_core::edit::{PageEdit, Proof, Shape};
use scan_core::look::Picture;
use scan_core::sizing::Fit;

use super::{Event, LARGE_HELD, Shared, Shown, Size, Wanted, ZOOMED_HELD, scan_of};
use crate::doc::PageId;

/// The pages on either side of `id`, the next one first.
pub fn neighbors(shown: &[PageId], id: PageId) -> Vec<PageId> {
    let Some(at) = shown.iter().position(|&p| p == id) else {
        return Vec::new();
    };
    let next = shown.get(at + 1);
    let before = at.checked_sub(1).and_then(|i| shown.get(i));
    next.into_iter().chain(before).copied().collect()
}

/// Which of the waiting pictures to make next.
fn next_in_line(queue: &[(Wanted, bool)]) -> usize {
    // The large view first: it is what is being looked at.
    let looked_at = queue
        .iter()
        .position(|(w, ahead)| !ahead && w.size != Size::Small);
    let on_screen = || queue.iter().position(|(_, ahead)| !ahead);
    looked_at.or_else(on_screen).unwrap_or(0)
}

pub(super) enum ShowMessage {
    /// A picture to make, and whether it is only read ahead.
    Want(Box<Wanted>, bool),
    /// Pages that are gone: what is held of them is let go.
    Forget(Vec<PageId>),
    /// A proof made while cleaning.
    Made(PageId, PageEdit, Arc<Proof>),
}

/// The picture turned by quarter turns, with a fourth byte for every pixel.
pub(super) fn pixels(picture: &Picture, quarters: u8) -> Shown {
    fn four<P: image::Pixel<Subpixel = u8> + 'static>(
        image: &image::ImageBuffer<P, Vec<u8>>,
        quarters: u8,
        put: impl Fn(&[u8], &mut Vec<u8>),
    ) -> Shown {
        let (w, h) = (image.width() as usize, image.height() as usize);
        let (tw, th) = if quarters.is_multiple_of(2) {
            (w, h)
        } else {
            (h, w)
        };
        let channels = P::CHANNEL_COUNT as usize;
        let raw = image.as_raw();
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..th {
            for x in 0..tw {
                // The pixel that a clockwise turn brings here.
                let (sx, sy) = match quarters % 4 {
                    0 => (x, y),
                    1 => (y, h - 1 - x),
                    2 => (w - 1 - x, h - 1 - y),
                    _ => (w - 1 - y, x),
                };
                let at = (sy * w + sx) * channels;
                put(&raw[at..at + channels], &mut rgba);
            }
        }
        Shown {
            width: tw as u32,
            height: th as u32,
            rgba,
        }
    }
    match picture {
        Picture::Color(c) => four(c, quarters, |p, out| {
            out.extend_from_slice(&[p[0], p[1], p[2], 255])
        }),
        Picture::Gray(g) | Picture::BlackWhite(g) => four(g, quarters, |p, out| {
            out.extend_from_slice(&[p[0], p[0], p[0], 255])
        }),
    }
}

struct Held {
    /// The outline and the size the proof was made to.
    shape: Shape,
    fit: Option<Fit>,
    /// The turn the proof was made with.
    turn: u8,
    proof: Arc<Proof>,
}

#[derive(Default)]
struct Proofs {
    small: HashMap<PageId, Held>,
    large: VecDeque<(PageId, Held)>,
    zoomed: VecDeque<(PageId, Held)>,
}

impl Held {
    /// Whether the proof serves a page edited so: a look and a turn are put on it after.
    fn serves(&self, edit: &PageEdit) -> bool {
        (self.shape, self.fit) == (edit.shape, edit.fit)
    }
}

impl Proofs {
    fn get(&self, id: PageId, size: Size, edit: &PageEdit) -> Option<&Held> {
        let list = match size {
            Size::Small | Size::Preview(_) => {
                return self.small.get(&id).filter(|h| h.serves(edit));
            }
            Size::Large => &self.large,
            Size::Zoomed => &self.zoomed,
        };
        let held = list.iter().find(|(i, h)| *i == id && h.serves(edit));
        held.map(|(_, h)| h)
    }

    fn forget(&mut self, ids: &[PageId]) {
        self.small.retain(|id, _| !ids.contains(id));
        self.large.retain(|(id, _)| !ids.contains(id));
        self.zoomed.retain(|(id, _)| !ids.contains(id));
    }

    fn put(&mut self, id: PageId, size: Size, held: Held) {
        let (list, most) = match size {
            Size::Small | Size::Preview(_) => {
                self.small.insert(id, held);
                return;
            }
            Size::Large => (&mut self.large, LARGE_HELD),
            Size::Zoomed => (&mut self.zoomed, ZOOMED_HELD),
        };
        list.retain(|(i, h)| *i != id || (h.shape, h.fit) != (held.shape, held.fit));
        list.push_front((id, held));
        list.truncate(most);
    }
}

fn render(shared: &Shared, proofs: &mut Proofs, wanted: Wanted) {
    let started = Instant::now();
    let Wanted {
        id,
        size,
        edit,
        dpi,
        ..
    } = wanted;
    let was_held = proofs.get(id, size, &edit).is_some();
    if !was_held {
        let Some(mut scan) = scan_of(&shared.store, &wanted.file, dpi, edit) else {
            error!("page-unreadable", "The scan of page {id} cannot be read");
            return;
        };
        let held = Held {
            shape: edit.shape,
            fit: edit.fit,
            turn: edit.turn,
            proof: Arc::new(scan.proof(size.side())),
        };
        proofs.put(id, size, held);
    }
    let Some(held) = proofs.get(id, size, &edit) else {
        return;
    };
    let shown = pixels(
        &held.proof.render(&edit.look),
        (edit.turn + 4 - held.turn % 4) % 4,
    );
    debug!(
        "page-shown",
        "Page {id} {size:?} shown in {} ms{}",
        started.elapsed().as_millis(),
        if was_held { "" } else { ", read again" }
    );
    (shared.send)(Event::Shown(Box::new(wanted), shown));
}

pub(super) fn show_loop(shared: Arc<Shared>, messages: Receiver<ShowMessage>) {
    let mut proofs = Proofs::default();
    let mut queue: Vec<(Wanted, bool)> = Vec::new();
    loop {
        let message = if queue.is_empty() {
            match messages.recv() {
                Ok(m) => Some(m),
                Err(_) => return,
            }
        } else {
            messages.try_recv().ok()
        };
        match message {
            Some(ShowMessage::Want(wanted, ahead)) => {
                // Only the newest wish for a picture counts.
                queue.retain(|(w, _)| w.id != wanted.id || w.size != wanted.size);
                queue.push((*wanted, ahead));
            }
            Some(ShowMessage::Forget(ids)) => {
                queue.retain(|(w, _)| !ids.contains(&w.id));
                proofs.forget(&ids);
            }
            Some(ShowMessage::Made(id, edit, proof)) => {
                let held = Held {
                    shape: edit.shape,
                    fit: edit.fit,
                    turn: edit.turn,
                    proof,
                };
                proofs.put(id, Size::Small, held);
            }
            None => {
                let (wanted, _) = queue.remove(next_in_line(&queue));
                render(&shared, &mut proofs, wanted);
            }
        }
    }
}
