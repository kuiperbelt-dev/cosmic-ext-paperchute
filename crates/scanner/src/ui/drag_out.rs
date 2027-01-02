//! Pages dragged out of the list into another program. When the pointer of such a drag leaves the
//! window, the pages are written as files, as saving would write them, and hung on the pointer.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cosmic::app::Task;
use cosmic_ext_parts::transfer::{self, Load};

use super::app::{App, Message};
use super::save::{self, QUALITIES};
use crate::doc::PageId;
use crate::engine::{SaveFailure, SaveJob, SavePage, Size};
use crate::output::Format;

/// Only this app offers it: its own pages are not added to it again.
pub const FORMAT: &str = "application/vnd.kuiperbelt.paperchute-pages";
/// A portal that does not answer holds the drag up for this long at most.
const PORTAL_WAIT: Duration = Duration::from_millis(500);

/// The press on a page of the list, as far as it may become a drag out.
#[derive(Default)]
pub struct Out {
    /// The page the button went down on.
    page: Option<PageId>,
    /// The pointer is out of the window: where it lets go says nothing about the order.
    pub away: bool,
    /// Counts the presses, so that what was written for an earlier one is not taken.
    serial: u64,
    /// Set to give up the writing under way.
    cancel: Option<Arc<AtomicBool>>,
    /// What goes on the pointer, once the files are there.
    load: Option<Load>,
}

impl Out {
    pub fn press(&mut self, page: Option<PageId>) {
        self.end();
        *self = Out {
            page,
            serial: self.serial + 1,
            ..Out::default()
        };
    }

    /// The button went up outside the window before there was anything to give.
    pub fn too_early(&self) -> bool {
        self.away && self.cancel.is_some() && self.load.is_none()
    }

    /// The button is up, or the drag is on its way.
    pub fn end(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Of the files written for each job, those dragged: the PDF, or else every picture. The picture
/// written beside a PDF is not one of them.
fn dragged_files(written: &[Vec<PathBuf>]) -> Vec<PathBuf> {
    let pdf = |files: &&Vec<PathBuf>| {
        let mut ends = files.iter().filter_map(|f| f.extension());
        ends.any(|e| e == "pdf")
    };
    match written.first().filter(pdf) {
        Some(files) => files.clone(),
        None => written.concat(),
    }
}

impl App {
    pub(super) fn out_load(&self) -> Option<Load> {
        self.out.load.clone().filter(|_| self.held)
    }

    /// The pages a drag of `page` takes, in their order: all those picked when it is one of them.
    fn dragged(&self, page: PageId) -> Vec<PageId> {
        let picked = &self.screen.selected;
        if picked.len() > 1 && picked.contains(&page) {
            let shown = self.shown().into_iter();
            shown.filter(|id| picked.contains(id)).collect()
        } else {
            vec![page]
        }
    }

    /// One PDF of the pages when the document is saved as one, and the picture of a single page
    /// beside it; else a picture of each page.
    fn jobs(&self, ids: &[PageId]) -> Option<Vec<SaveJob>> {
        let mut pages = Vec::new();
        for &id in ids {
            let page = self.doc.page(id).filter(|p| p.ready)?;
            let save = SavePage {
                file: page.file.clone(),
                dpi: page.dpi,
                edit: page.edit(),
            };
            pages.push((self.doc.number(id), save));
        }
        let name = self.file_name();
        let width = self.doc.numbered().to_string().len();
        let numbered = |number: Option<usize>| match number {
            Some(n) if self.doc.numbered() > 1 => format!("{name}-{n:0width$}"),
            _ => name.clone(),
        };
        let job = |pages: Vec<SavePage>, format, name| SaveJob {
            pages,
            format,
            name,
            folder: PathBuf::new(),
            replace: false,
            reader: self.readers.chosen(),
            quality: QUALITIES[self.saving.quality.min(2)],
        };
        let format = self.saving.format;
        if format.is_pdf() {
            let one = match &pages[..] {
                [(number, page)] => Some((numbered(*number), page.clone())),
                _ => None,
            };
            let named = one.as_ref().map_or_else(|| name.clone(), |o| o.0.clone());
            let all = pages.into_iter().map(|p| p.1).collect();
            let picture = one.map(|(name, page)| job(vec![page], Format::Png, name));
            Some(
                std::iter::once(job(all, format, named))
                    .chain(picture)
                    .collect(),
            )
        } else {
            // A document saved as text alone is given as pictures.
            let format = match format {
                Format::Png => Format::Png,
                _ => Format::Jpeg,
            };
            let each = |(number, page)| job(vec![page], format, numbered(number));
            Some(pages.into_iter().map(each).collect())
        }
    }

    /// The pointer has left the window with a page of the list.
    pub(super) fn drag_away(&mut self) -> Task<Message> {
        self.out.away = true;
        let Some(page) = self.out.page.filter(|_| self.held) else {
            return Task::none();
        };
        if self.out.cancel.is_some() {
            return Task::none();
        }
        let Some(jobs) = self.jobs(&self.dragged(page)) else {
            return Task::none();
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.out.cancel = Some(cancel.clone());
        let serial = self.out.serial;
        let written = self.engine.drag_out(jobs, serial, cancel);
        cosmic::task::future(async move {
            Message::DragWritten(serial, written.await.unwrap_or(Ok(None)))
        })
    }

    pub(super) fn drag_written(
        &mut self,
        serial: u64,
        written: Result<Option<Vec<Vec<PathBuf>>>, SaveFailure>,
    ) -> Task<Message> {
        if serial != self.out.serial || !self.held {
            return Task::none();
        }
        let written = match written {
            Ok(Some(written)) => written,
            Ok(None) => return Task::none(),
            Err(why) => {
                self.out.cancel = None;
                self.say(save::failure_words(&why), Vec::new());
                return Task::none();
            }
        };
        let without = written.clone();
        Task::batch([
            transfer::portal_key(dragged_files(&written)).map(move |key| {
                cosmic::Action::App(Message::DragReady(serial, written.clone(), key))
            }),
            cosmic::task::future(async move {
                tokio::time::sleep(PORTAL_WAIT).await;
                Message::DragReady(serial, without, None)
            }),
        ])
    }

    /// The files are ready to be put on the pointer. The first answer for a press counts.
    pub(super) fn drag_ready(
        &mut self,
        serial: u64,
        written: &[Vec<PathBuf>],
        key: Option<String>,
    ) {
        if serial != self.out.serial || self.out.load.is_some() {
            return;
        }
        let files = dragged_files(written);
        let Some(page) = self.out.page.filter(|_| !files.is_empty()) else {
            return;
        };
        let names: Vec<_> = files
            .iter()
            .filter_map(|f| f.file_name())
            .map(|n| n.to_string_lossy())
            .collect();
        let mut load = Load::new(names.first().cloned().unwrap_or_default())
            .own(FORMAT, "1")
            .files(&files)
            .portal(key)
            .text(names.join("\n"));
        // One page is offered as a picture too.
        let all: Vec<&PathBuf> = written.iter().flatten().collect();
        if self.dragged(page).len() == 1
            && let Some(picture) = all.iter().find_map(|f| {
                let format = match f.extension()?.to_str()? {
                    "png" => "image/png",
                    "jpg" => "image/jpeg",
                    _ => return None,
                };
                Some((format, f))
            })
        {
            // Under its name it goes before the files: an app that takes pictures alone need not open a PDF, and
            // one that saves it keeps a copy of its own.
            load = load.named_file(picture.1).own_file(picture.0, picture.1);
        }
        let first = self.dragged(page).first().copied();
        if let Some(small) = first.and_then(|id| self.picture(id, Size::Small)) {
            load = load.looks(small.handle.clone());
        }
        self.out.load = Some(load);
    }
}
