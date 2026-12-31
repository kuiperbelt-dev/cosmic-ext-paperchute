//! Tries scan-core on picture files and on made-up pages.

mod accuracy;
mod bench;
mod boxes;
mod device;
mod feeder;
mod files;
mod sheets;
mod skew;
mod turned;
mod upright;

use std::path::PathBuf;

const HELP: &str = "scan-try run PICTURE... [-o OUT.pdf] [--mode color|magic|gray|bw] [--dpi N] [--ocr] [--fed] [--title TEXT]
scan-try accuracy [--dpi N] [--ocr]
scan-try bench [--dpi N]
scan-try sheets DIR [--dpi N]
scan-try skew [DIR] [--seed N]
scan-try feeder [--count N] [--seed N]
scan-try boxes [--count N] [--seed N] [--out DIR]
scan-try crops DIR [--dpi N]
scan-try turned [--count N] [--seed N]
scan-try upright [--count N] [--verbose]
scan-try device list|options|scan
scan-try brother HOST [--out DIR]";

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let command = if args.is_empty() {
        String::new()
    } else {
        args.remove(0)
    };
    if command == "device" || command == "brother" {
        let run = if command == "device" {
            device::run
        } else {
            device::brother
        };
        if let Err(e) = run(args) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let flag = |args: &mut Vec<String>, name: &str| {
        args.iter()
            .position(|a| a == name)
            .map(|i| args.remove(i))
            .is_some()
    };
    let value = |args: &mut Vec<String>, name: &str| {
        let i = args.iter().position(|a| a == name)?;
        args.remove(i);
        (i < args.len()).then(|| args.remove(i))
    };
    let dpi = value(&mut args, "--dpi")
        .and_then(|v| v.parse().ok())
        .unwrap_or(300);
    let result = match command.as_str() {
        "run" => {
            let options = files::Options {
                out: value(&mut args, "-o").map(PathBuf::from),
                mode: value(&mut args, "--mode").unwrap_or_else(|| "magic".into()),
                title: value(&mut args, "--title").unwrap_or_default(),
                ocr: flag(&mut args, "--ocr"),
                fed: flag(&mut args, "--fed"),
                dpi,
            };
            files::run(&args, &options)
        }
        "accuracy" => accuracy::run(dpi, flag(&mut args, "--ocr")),
        "bench" => bench::run(dpi),
        "sheets" if !args.is_empty() => sheets::run(&PathBuf::from(&args[0]), dpi),
        "boxes" => {
            let out = value(&mut args, "--out").map(PathBuf::from);
            let mut number = |name| value(&mut args, name).and_then(|v| v.parse().ok());
            let (count, seed) = (number("--count"), number("--seed"));
            boxes::run(count.unwrap_or(720), seed.unwrap_or(1), out.as_deref())
        }
        "crops" if !args.is_empty() => files::crops(&PathBuf::from(&args[0]), dpi),
        "feeder" => {
            let mut number = |name| value(&mut args, name).and_then(|v| v.parse().ok());
            let (count, seed) = (number("--count"), number("--seed"));
            let (count, seed) = (count.unwrap_or(600), seed.unwrap_or(1));
            feeder::run(count, seed).and_then(|()| feeder::sizes(count, seed))
        }
        "turned" => {
            let mut number = |name| value(&mut args, name).and_then(|v| v.parse().ok());
            let (count, seed) = (number("--count"), number("--seed"));
            turned::run(count.unwrap_or(400), seed.unwrap_or(1))
        }
        "upright" => {
            let verbose = flag(&mut args, "--verbose");
            let count = value(&mut args, "--count").and_then(|v| v.parse().ok());
            upright::run(count.unwrap_or(3), verbose)
        }
        "skew" => {
            let seed = value(&mut args, "--seed").and_then(|v| v.parse().ok());
            skew::run(
                args.first().map(PathBuf::from).as_deref(),
                seed.unwrap_or(1),
            )
        }
        _ => Err(HELP.into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
