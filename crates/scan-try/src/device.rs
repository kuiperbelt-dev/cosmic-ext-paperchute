//! Tries scanners through the same helper the app uses.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use scan_device::picture::{self, Incoming};
use scan_device::{Client, Color, Device, Failure, Offer, Paper, Settings, Source, Update, search};

pub const HELP: &str = "scan-try device list
scan-try device options [--device NAME]
scan-try device scan --out DIR [--device NAME] [--source glass|feeder|both] [--dpi N]
    [--color color|gray|bw] [--paper letter|legal|a4|a5|full] [--pages N] [--depth N]
    [--set OPTION=VALUE]...

The helper is `scan-device` beside this program, or the one SCAN_DEVICE names.";

fn helper() -> Result<Client, String> {
    let path = match std::env::var_os("SCAN_DEVICE") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("scan-device"),
    };
    Client::start(&path).map_err(|e| format!("{}: {e}", path.display()))
}

fn said(failure: Failure) -> String {
    failure.to_string()
}

/// The device asked for, or the first that is found.
fn name(client: &mut Client, asked: Option<String>) -> Result<String, String> {
    if let Some(name) = asked {
        return Ok(name);
    }
    let first = client.list().map_err(said)?.into_iter().next();
    first
        .map(|d| d.name)
        .ok_or_else(|| "no scanner found".into())
}

struct Args {
    words: Vec<String>,
}

impl Args {
    fn value(&mut self, name: &str) -> Result<Option<String>, String> {
        let Some(i) = self.words.iter().position(|a| a == name) else {
            return Ok(None);
        };
        self.words.remove(i);
        if i < self.words.len() {
            Ok(Some(self.words.remove(i)))
        } else {
            Err(format!("{name} needs a value"))
        }
    }

    fn one_of<T: Copy>(&mut self, name: &str, of: &[(&str, T)]) -> Result<Option<T>, String> {
        let Some(value) = self.value(name)? else {
            return Ok(None);
        };
        let found = of.iter().find(|(word, _)| *word == value);
        match found {
            Some(&(_, v)) => Ok(Some(v)),
            None => Err(format!("{name} cannot be {value}")),
        }
    }

    fn number(&mut self, name: &str) -> Result<Option<u32>, String> {
        self.value(name)?
            .map(|v| v.parse().map_err(|_| format!("{name} needs a number")))
            .transpose()
    }
}

fn line(d: &Device) {
    println!("{}\t{} {}\t{}", d.name, d.vendor, d.model, d.kind);
}

/// Searches as the window does: the usual backends each at once, then all of them. Says when
/// each answered.
fn list() -> Result<(), String> {
    let started = Instant::now();
    let since = || started.elapsed().as_secs_f32();
    let (tx, answers) = std::sync::mpsc::channel();
    let mut found = Vec::new();
    std::thread::scope(|threads| {
        for backend in search::usual() {
            let tx = tx.clone();
            threads.spawn(move || {
                let result = helper().and_then(|mut c| c.list_of(&backend).map_err(said));
                let _ = tx.send((backend, result));
            });
        }
        drop(tx);
        for (backend, result) in &answers {
            match result {
                Ok(devices) => {
                    for d in &devices {
                        println!("after {:.1} s, from {backend}:", since());
                        line(d);
                    }
                    found.extend(devices);
                }
                Err(error) => println!("{backend}: {error}"),
            }
        }
    });
    println!("after {:.1} s the usual backends have answered", since());
    found.extend(helper()?.list().map_err(said)?);
    let devices = search::once(found);
    println!("after {:.1} s all backends have answered:", since());
    if devices.is_empty() {
        println!("no scanner found");
    }
    devices.iter().for_each(line);
    Ok(())
}

fn show(offer: &Offer) {
    for from in &offer.sources {
        println!("source {:?}", from.source);
        println!("  colors: {:?}", from.colors);
        println!("  resolutions: {:?}", from.resolutions);
        println!("  papers: {:?}", from.papers);
    }
    println!("feeder only: {}", offer.feeder_only);
    println!("driver options:");
    for line in &offer.options {
        println!("  {line}");
    }
}

/// Scans into `out` as page-001 and so on, at most `most` pages.
fn scan(client: &mut Client, settings: &Settings, out: &Path, most: u32) -> Result<u32, String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    client.scan(settings).map_err(said)?;
    let stopper = client.stopper();
    let started = Instant::now();
    let mut incoming: Option<Incoming> = None;
    let mut pages = 0;
    loop {
        match client.update() {
            Ok(Update::Page {
                format,
                width,
                lines,
                dpi,
            }) => {
                println!(
                    "page {}: {format:?}, {width} x {lines:?} at {dpi} dpi",
                    pages + 1
                );
                let raw = out.join("page.raw");
                incoming =
                    Some(Incoming::create(raw, format, width, dpi).map_err(|e| e.to_string())?);
            }
            Ok(Update::Strip(strip)) => {
                if let Some(page) = &mut incoming {
                    page.add(&strip).map_err(|e| e.to_string())?;
                }
            }
            Ok(Update::PageDone { lines }) => {
                let Some(page) = incoming.take() else {
                    continue;
                };
                pages += 1;
                let file = out.join(format!(
                    "page-{pages:03}.{}",
                    picture::extension(page.format)
                ));
                page.finish(lines, &file, picture::whole)
                    .map_err(|e| e.to_string())?;
                // Readable by others, so that pages made as root in a container can be looked at.
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644))
                    .map_err(|e| e.to_string())?;
                println!(
                    "{} ({lines} rows, {} ms)",
                    file.display(),
                    started.elapsed().as_millis()
                );
                if pages == most {
                    stopper.cancel();
                }
            }
            Ok(Update::Started) => {}
            Ok(Update::Done) => return Ok(pages),
            Err(Failure::Canceled) => return Ok(pages),
            Err(failure) => return Err(format!("after {pages} pages: {failure}")),
        }
    }
}

/// Scans from the Brother at an address or a name, spoken to directly: both sides of what is
/// in the feeder, unless told otherwise.
pub fn brother(mut words: Vec<String>) -> Result<(), String> {
    if words.first().is_none_or(|w| w.starts_with('-')) {
        return Err(BROTHER_HELP.into());
    }
    let device = format!("brother-net:{}", words.remove(0));
    for (name, usual) in [("--out", "brother-pages"), ("--source", "both")] {
        if !words.iter().any(|w| w == name) {
            words.extend([name.to_owned(), usual.to_owned()]);
        }
    }
    words.extend(["scan".into(), "--device".into(), device]);
    run(words)
}

const BROTHER_HELP: &str =
    "scan-try brother HOST [--out DIR] [--source feeder|both] [--dpi 100|200|300|600]
    [--color color|gray] [--paper letter|legal|a4|a5|full]";

pub fn run(words: Vec<String>) -> Result<(), String> {
    let mut args = Args { words };
    let device = args.value("--device")?;
    let out = args.value("--out")?.map(PathBuf::from);
    let mut settings = Settings::default();
    let source = args.one_of(
        "--source",
        &[
            ("glass", Source::Glass),
            ("feeder", Source::Feeder),
            ("both", Source::BothSides),
        ],
    )?;
    settings.color = args
        .one_of(
            "--color",
            &[
                ("color", Color::Color),
                ("gray", Color::Gray),
                ("bw", Color::BlackWhite),
            ],
        )?
        .unwrap_or(Color::Color);
    settings.paper = args
        .one_of(
            "--paper",
            &[
                ("letter", Paper::Letter),
                ("legal", Paper::Legal),
                ("a4", Paper::A4),
                ("a5", Paper::A5),
                ("full", Paper::Full),
            ],
        )?
        .unwrap_or(Paper::Full);
    settings.dpi = args.number("--dpi")?.unwrap_or(300);
    settings.depth = args.number("--depth")?.map(|d| d.min(255) as u8);
    let most = args.number("--pages")?.unwrap_or(u32::MAX);
    while let Some(set) = args.value("--set")? {
        let (name, value) = set.split_once('=').ok_or("--set takes OPTION=VALUE")?;
        settings.set.push((name.into(), value.into()));
    }
    let command = args.words.first().map(String::as_str);
    if args.words.len() != 1 || !matches!(command, Some("list" | "options" | "scan")) {
        return Err(HELP.into());
    }
    let mut client = helper()?;
    if command == Some("list") {
        list()?;
        return Ok(());
    }
    let name = name(&mut client, device)?;
    let offer = client.open(&name).map_err(said)?;
    if command == Some("options") {
        show(&offer);
        return Ok(());
    }
    let out = out.ok_or("scan needs --out DIR")?;
    settings.source = source
        .or_else(|| offer.sources.first().map(|s| s.source))
        .unwrap_or(Source::Glass);
    let pages = scan(&mut client, &settings, &out, most)?;
    println!("{pages} pages");
    Ok(())
}
