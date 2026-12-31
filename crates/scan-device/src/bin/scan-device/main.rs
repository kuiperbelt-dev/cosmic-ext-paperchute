//! The helper that talks to scanners. It is asked over its input and answers on its output, one
//! request at a time; while it scans it still listens for Cancel, which it passes to the driver
//! at once, whatever call the driver is in. When its input closes it stops the sheet and ends.
//! With `KUIPERBELT_LOG=debug` it logs what it does: times, states, sizes and SANE status codes,
//! never names, serial numbers or page contents.

mod direct;
mod reset;
mod sane;
mod scanner;
mod sheet;

use std::cell::OnceCell;
use std::fmt::Arguments;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use scan_device::proto::{self, Device, ErrorKind, Frame, Reply, Request};
use scan_device::search::{self, Looked};
use scan_device::usb::Roots;

use sane::{Canceller, Sane, Scanner};
use sheet::Sheet;

/// How long a driver gets to come back once nobody listens any more.
const LAST_CALL: Duration = Duration::from_secs(30);

/// What the helper does, for looking for a fault: numbers and states only.
pub fn trace(what: Arguments) {
    cosmic_ext_log::debug!("helper-step", "{what}");
}

/// The pipe the answers go to, with the program's own output thrown away, so that whatever a
/// driver prints stays out of the answers and of the log.
fn answers() -> io::Result<File> {
    let answers = File::from(rustix::io::dup(rustix::stdio::stdout())?);
    let nowhere = File::options().write(true).open("/dev/null")?;
    rustix::stdio::dup2_stdout(&nowhere)?;
    Ok(answers)
}

/// Hands requests on. Cancel reaches the driver at once, and so does the input closing.
fn listen(
    requests: Sender<Request>,
    cancel: Arc<AtomicBool>,
    driver: Canceller,
    sheet: Arc<Sheet>,
) {
    // Noted first: whatever the driver then answers is an answer to being canceled.
    let stop = || {
        cancel.store(true, Ordering::SeqCst);
        driver.cancel();
    };
    let mut input = BufReader::new(io::stdin().lock());
    while let Ok(Some(Frame::Message(request))) = proto::receive::<Request>(&mut input) {
        match request {
            Request::Cancel => stop(),
            // A sheet going in is left alone.
            Request::Finish => sheet.finish(|| driver.cancel()),
            request => {
                if let Request::Start(_) = request {
                    sheet.clear();
                }
                if let Request::Start(_) | Request::Open { .. } = request {
                    cancel.store(false, Ordering::SeqCst);
                }
                if requests.send(request).is_err() {
                    return;
                }
            }
        }
    }
    stop();
    // Ends `serve` once the call it is in has come back.
    drop(requests);
    thread::sleep(LAST_CALL);
    // A driver that has not come back never will.
    std::process::exit(1);
}

fn listed(found: Result<Vec<[String; 4]>, i32>) -> Reply {
    match found {
        Ok(list) => {
            trace(format_args!("list: {} found", list.len()));
            let devices = list.into_iter().map(|[name, vendor, model, kind]| Device {
                name,
                vendor,
                model,
                kind,
            });
            Reply::Devices(devices.collect())
        }
        Err(status) => scanner::error(status),
    }
}

/// Opens `wanted` with `sane`, whose names lack `prefix`, and says what it offers. A network
/// scanner is found in the list first, and opened under the name it has there.
fn opened<'a>(
    sane: &'a Sane,
    prefix: &str,
    wanted: &Device,
    driver: &Canceller,
    cancel: &AtomicBool,
    open: &mut Option<Scanner<'a>>,
) -> Reply {
    let own = |name: &str| name.strip_prefix(prefix).unwrap_or(name).to_owned();
    let found = if search::backend(&wanted.name) == "airscan" {
        let list = || {
            sane.devices()
                .unwrap_or_default()
                .into_iter()
                .map(|[name, vendor, model, kind]| Device {
                    name: format!("{prefix}{name}"),
                    vendor,
                    model,
                    kind,
                })
                .collect()
        };
        let open_name = |name: &str| match sane.open(&own(name), driver) {
            Err(sane::INVAL) => None,
            found => Some(found),
        };
        let canceled = || cancel.load(Ordering::SeqCst);
        match search::open_listed(wanted, Default::default(), canceled, list, open_name) {
            Looked::Found(found) => found,
            Looked::Missing => Err(sane::INVAL),
            Looked::Canceled => return Reply::Canceled,
        }
    } else {
        sane.open(&own(&wanted.name), driver)
    };
    match found {
        Ok(device) => {
            let offer = scanner::offered(&device);
            *open = Some(device);
            Reply::Opened(offer)
        }
        Err(status) => {
            trace(format_args!("open: status {status}"));
            match scanner::error(status) {
                // A name SANE does not know: the scanner is not there.
                Reply::Error { status, .. } if status == sane::INVAL => Reply::Error {
                    kind: ErrorKind::Gone,
                    status,
                },
                reply => reply,
            }
        }
    }
}

fn serve(
    requests: Receiver<Request>,
    cancel: &AtomicBool,
    driver: &Canceller,
    sheet: &Sheet,
    out: &mut impl Write,
) -> io::Result<()> {
    // Loaded when first needed: a search of one backend does without it.
    let loaded: OnceCell<Option<Sane>> = OnceCell::new();
    // `airscan` by itself, for opening a network scanner in a helper that has nothing else.
    let airscan: OnceCell<Option<Sane>> = OnceCell::new();
    let mut open: Option<Scanner> = None;
    let mut direct = direct::Direct::default();
    for request in requests {
        // Whoever answers it, the scanner open before is let go.
        if let Request::Open { .. } = request {
            open = None;
        }
        // Needs no driver, and none may hold a scanner while it is reset.
        if let Request::Reset { bus, device } = request {
            open = None;
            let done = scan_device::usb::reset(&Roots::machine(), bus, device, &mut reset::Node);
            trace(format_args!("reset: {done:?}"));
            proto::send(out, &Reply::WasReset(done))?;
            continue;
        }
        let Some(request) = direct.take(request, cancel, out)? else {
            continue;
        };
        if let Request::List {
            backend: Some(backend),
        } = &request
        {
            trace(format_args!("list {backend}"));
            let reply = listed(sane::devices_of(backend));
            proto::send(out, &reply)?;
            continue;
        }
        if let Request::Open { device } = &request
            && loaded.get().is_none()
            && search::backend(&device.name) == "airscan"
            && let Some(alone) = airscan.get_or_init(|| Sane::load_backend("airscan"))
        {
            open = None;
            trace(format_args!("open with airscan alone"));
            let reply = opened(alone, "airscan:", device, driver, cancel, &mut open);
            proto::send(out, &reply)?;
            continue;
        }
        let Some(sane) = loaded.get_or_init(Sane::load) else {
            trace(format_args!("libsane did not load"));
            let reply = Reply::Error {
                kind: ErrorKind::NoSupport,
                status: 0,
            };
            proto::send(out, &reply)?;
            continue;
        };
        match request {
            Request::List { .. } => {
                open = None;
                trace(format_args!("list"));
                let reply = listed(sane.devices());
                proto::send(out, &reply)?;
            }
            Request::Open { device } => {
                open = None;
                trace(format_args!("open"));
                let reply = opened(sane, "", &device, driver, cancel, &mut open);
                proto::send(out, &reply)?;
            }
            Request::Start(settings) => match &open {
                Some(device) => scanner::scan(device, &settings, cancel, sheet, out)?,
                None => proto::send(out, &scanner::error(sane::INVAL))?,
            },
            Request::Cancel | Request::Finish | Request::Reset { .. } => {}
        }
    }
    Ok(())
}

fn main() {
    cosmic_ext_log::start_quietly("cosmic-ext-paperchute-device", env!("CARGO_PKG_VERSION"));
    let Ok(answers) = answers() else {
        std::process::exit(1);
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let (send, requests) = mpsc::channel();
    let driver = Canceller::default();
    let (flag, stopping) = (cancel.clone(), driver.clone());
    let sheet = Arc::new(Sheet::default());
    let finishing = sheet.clone();
    thread::spawn(move || listen(send, flag, stopping, finishing));
    // Fails only once nobody listens.
    let out = &mut BufWriter::new(answers);
    if serve(requests, &cancel, &driver, &sheet, out).is_err() {
        std::process::exit(1);
    }
}
