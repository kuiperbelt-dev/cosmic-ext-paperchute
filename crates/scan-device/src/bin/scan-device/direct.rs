//! Requests for scanners spoken to without SANE: they are answered here, and the rest go on
//! to the drivers. A scanner that does not open directly, and is not busy, is opened through
//! `airscan`.

use std::io::{self, Write};
use std::sync::atomic::AtomicBool;

use scan_device::brother::{self, find, link};
use scan_device::proto::{self, Device, Reply, Request};
use scan_device::search;

use crate::{sane, trace};

#[derive(Default)]
pub struct Direct {
    /// Where the open scanner is, when it is spoken to here.
    open: Option<String>,
}

/// The same scanner as `airscan` lists it.
fn through_airscan(wanted: &Device) -> Option<Device> {
    let listed: Vec<Device> = sane::devices_of("airscan")
        .unwrap_or_default()
        .into_iter()
        .map(|[name, vendor, model, kind]| Device {
            name,
            vendor,
            model,
            kind,
        })
        .collect();
    search::through_driver(wanted, &listed).cloned()
}

impl Direct {
    /// Answers `request`, or hands back what SANE is to be asked.
    pub fn take(
        &mut self,
        request: Request,
        cancel: &AtomicBool,
        out: &mut impl Write,
    ) -> io::Result<Option<Request>> {
        match &request {
            Request::List {
                backend: Some(backend),
            } if backend == brother::BACKEND => {
                self.open = None;
                let found = find::find();
                trace(format_args!("list brother: {} found", found.len()));
                proto::send(out, &Reply::Devices(found))?;
            }
            Request::Open { device } if search::backend(&device.name) == brother::BACKEND => {
                self.open = None;
                let host = device
                    .name
                    .split_once(':')
                    .map_or("", |(_, host)| host)
                    .to_owned();
                match link::open(&host, link::Patience::opening()) {
                    Ok(offer) => {
                        self.open = Some(host);
                        proto::send(out, &Reply::Opened(offer))?;
                    }
                    Err(failed) => {
                        trace(format_args!("open directly: {failed:?}"));
                        if failed.falls_back()
                            && let Some(device) = through_airscan(device)
                        {
                            return Ok(Some(Request::Open { device }));
                        }
                        let kind = failed.kind();
                        proto::send(out, &Reply::Error { kind, status: 0 })?;
                    }
                }
            }
            Request::Start(settings) if self.open.is_some() => {
                let host = self.open.as_deref().unwrap_or_default();
                let answered = link::scan(
                    host,
                    settings,
                    link::Patience::default(),
                    cancel,
                    out,
                    &mut |what| trace(what),
                )?;
                match answered {
                    Some(wait) => trace(format_args!(
                        "first byte {} ms after the scan request",
                        wait.as_millis()
                    )),
                    None => trace(format_args!(
                        "the scanner sent no byte after the scan request"
                    )),
                }
            }
            Request::List { .. } | Request::Open { .. } => {
                self.open = None;
                return Ok(Some(request));
            }
            _ => return Ok(Some(request)),
        }
        Ok(None)
    }
}
