#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

#[macro_use]
mod say;

use std::path::PathBuf;

use cosmic_ext_log::{error, warning};
use cosmic_ext_paperchute::ui::{App, Flags};
use cosmic_ext_paperchute::{carried, fl};

const PROGRAM: &str = "cosmic-ext-paperchute";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const USAGE: &str = "usage: cosmic-ext-paperchute [FILE...]
       cosmic-ext-paperchute --version | --help";

fn data_home() -> Option<PathBuf> {
    cosmic_ext_new_id::xdg("XDG_DATA_HOME", ".local/share")
}

fn main() {
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let first = args.first().and_then(|a| a.to_str());
    if matches!(first, Some(o) if o != "--" && o.starts_with('-')) {
        cosmic_ext_log::start_quietly(PROGRAM, VERSION);
    } else {
        cosmic_ext_log::start(PROGRAM, VERSION);
    }
    match first {
        Some("--version" | "-V") => {
            answer!("cosmic-ext-paperchute {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("--help" | "-h") => {
            answer!("{USAGE}");
            return;
        }
        Some("--") => {
            args.remove(0);
        }
        Some(option) if option.starts_with('-') => {
            say!("{USAGE}");
            std::process::exit(2);
        }
        _ => {}
    }
    // A window already open may stand elsewhere, so it is given whole paths.
    let files: Vec<PathBuf> = args
        .into_iter()
        .map(|a| std::path::absolute(&a).unwrap_or_else(|_| a.into()))
        .collect();
    fl::init();
    let Some(data) = data_home() else {
        error!("no-data-home", "No home folder for the app's own files");
        std::process::exit(1);
    };
    let config = cosmic_ext_new_id::xdg("XDG_CONFIG_HOME", ".config");
    let state = cosmic_ext_new_id::xdg("XDG_STATE_HOME", ".local/state");
    let others: Vec<PathBuf> = config.iter().cloned().chain(state).collect();
    let (folder, failed) = carried::folders(&data, &others);
    if let Some(e) = failed {
        warning!(
            "carry-failed",
            "The files of the earlier version were not taken over: {}",
            e.kind()
        );
    }
    if let Some(Err(e)) = config.map(|c| carried::ids(&c)) {
        warning!(
            "ids-not-moved",
            "The choices of default apps were not moved: {}",
            e.kind()
        );
    }
    let flags = Flags::new(folder, files);
    let settings = cosmic::app::Settings::default()
        .size(cosmic::iced::Size::new(1100.0, 720.0))
        .size_limits(
            cosmic::iced::Limits::NONE
                .min_width(420.0)
                .min_height(360.0),
        );
    cosmic_ext_parts::motion::follow_preference();
    if cosmic::app::run_single_instance::<App>(settings, flags).is_err() {
        error!("window-failed", "The window stopped with an error");
        std::process::exit(1);
    }
}
