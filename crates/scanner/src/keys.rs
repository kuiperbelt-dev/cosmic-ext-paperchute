//! Every key the window handles. The handler looks keys up here.

use cosmic::iced::core::keyboard::{Key, Modifiers, key::Named};
use cosmic::widget::menu::KeyBind;
use cosmic::widget::menu::key_bind::Modifier::{self, Alt, Ctrl, Shift};
use scan_core::look::Mode;

use crate::fl;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    Add,
    Scan,
    /// The sheet of the page on screen is scanned once more.
    ScanAgain,
    Save,
    SaveAs,
    /// The folder of the saved file is opened.
    ShowFolder,
    StartOver,
    Close,
    Undo,
    /// The words marked on the page.
    Copy,
    /// The words of every page.
    CopyAll,
    /// The words of the document are searched.
    Find,
    SelectAll,
    RotateLeft,
    RotateRight,
    Earlier,
    Later,
    /// The two sides of each sheet change places.
    SwapSides,
    Reverse,
    Corners,
    Delete,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    ShowBlank,
    Shortcuts,
    /// The drawer with how pages are scanned.
    ScanSettings,
    Scanners,
    About,
    First,
    Last,
    Left,
    Right,
    Up,
    Down,
    ExtendLeft,
    ExtendRight,
    ExtendUp,
    ExtendDown,
    /// The keyboard moves and the pages picked stay as they are.
    StepLeft,
    StepRight,
    /// The page the keyboard is on is picked, or taken out of those picked.
    Pick,
    Look(Mode),
}

impl Command {
    /// The words a menu shows; arrows and looks are in no menu.
    pub fn words(self) -> String {
        match self {
            Command::Add => fl!("menu-add"),
            Command::Scan => fl!("scan"),
            Command::ScanAgain => fl!("scan-again"),
            Command::Save => fl!("menu-save"),
            Command::SaveAs => fl!("menu-save-as"),
            Command::ShowFolder => fl!("toast-show"),
            Command::StartOver => fl!("discard"),
            Command::Close => fl!("menu-close"),
            Command::Undo => fl!("undo"),
            Command::Copy => fl!("menu-copy"),
            Command::CopyAll => fl!("menu-copy-all"),
            Command::Find => fl!("menu-find"),
            Command::SelectAll => fl!("menu-select-all"),
            Command::RotateLeft => fl!("menu-rotate-left"),
            Command::RotateRight => fl!("menu-rotate-right"),
            Command::Earlier => fl!("menu-earlier"),
            Command::Later => fl!("menu-later"),
            Command::SwapSides => fl!("menu-swap-sides"),
            Command::Reverse => fl!("menu-reverse"),
            Command::Corners => fl!("menu-corners"),
            Command::Delete => fl!("menu-delete"),
            Command::ZoomIn => fl!("menu-zoom-in"),
            Command::ZoomOut => fl!("menu-zoom-out"),
            Command::ZoomFit => fl!("menu-zoom-fit"),
            Command::ShowBlank => fl!("menu-show-blank"),
            Command::Shortcuts => fl!("menu-shortcuts"),
            Command::ScanSettings => fl!("menu-scan-settings"),
            Command::Scanners => fl!("menu-scanners"),
            Command::About => fl!("menu-about", name = crate::APP_NAME),
            _ => String::new(),
        }
    }
}

fn chord(modifiers: &[Modifier], key: Key) -> KeyBind {
    KeyBind {
        modifiers: modifiers.to_vec(),
        key,
    }
}

pub fn table() -> Vec<(Command, KeyBind)> {
    use Command::*;
    let ch = |c: &str| Key::Character(c.into());
    let named = Key::Named;
    vec![
        (StartOver, chord(&[Ctrl], ch("n"))),
        (Add, chord(&[Ctrl], ch("o"))),
        (Scan, chord(&[Ctrl], named(Named::Enter))),
        (Save, chord(&[Ctrl], ch("s"))),
        (SaveAs, chord(&[Ctrl, Shift], ch("s"))),
        (Close, chord(&[Ctrl], ch("q"))),
        (Close, chord(&[Ctrl], ch("w"))),
        (Undo, chord(&[Ctrl], ch("z"))),
        (Copy, chord(&[Ctrl], ch("c"))),
        (CopyAll, chord(&[Ctrl, Shift], ch("c"))),
        (Find, chord(&[Ctrl], ch("f"))),
        (SelectAll, chord(&[Ctrl], ch("a"))),
        (RotateRight, chord(&[Ctrl], ch("r"))),
        (RotateLeft, chord(&[Ctrl, Shift], ch("r"))),
        (Earlier, chord(&[Alt], named(Named::ArrowLeft))),
        (Later, chord(&[Alt], named(Named::ArrowRight))),
        (Corners, chord(&[Ctrl], ch("k"))),
        (Delete, chord(&[], named(Named::Delete))),
        (ZoomIn, chord(&[Ctrl], ch("="))),
        (ZoomOut, chord(&[Ctrl], ch("-"))),
        (ZoomFit, chord(&[Ctrl], ch("0"))),
        (StepLeft, chord(&[Ctrl], named(Named::ArrowLeft))),
        (StepRight, chord(&[Ctrl], named(Named::ArrowRight))),
        (Pick, chord(&[], ch(" "))),
        (Look(Mode::Color), chord(&[Ctrl], ch("1"))),
        (Look(Mode::Magic), chord(&[Ctrl], ch("2"))),
        (Look(Mode::Gray), chord(&[Ctrl], ch("3"))),
        (Look(Mode::BlackWhite), chord(&[Ctrl], ch("4"))),
        (Shortcuts, chord(&[Ctrl], ch("?"))),
        (ScanSettings, chord(&[Ctrl], ch(","))),
        (First, chord(&[], named(Named::Home))),
        (Last, chord(&[], named(Named::End))),
        (Left, chord(&[], named(Named::PageUp))),
        (Right, chord(&[], named(Named::PageDown))),
        (Left, chord(&[], named(Named::ArrowLeft))),
        (Right, chord(&[], named(Named::ArrowRight))),
        (Up, chord(&[], named(Named::ArrowUp))),
        (Down, chord(&[], named(Named::ArrowDown))),
        (ExtendLeft, chord(&[Shift], named(Named::ArrowLeft))),
        (ExtendRight, chord(&[Shift], named(Named::ArrowRight))),
        (ExtendUp, chord(&[Shift], named(Named::ArrowUp))),
        (ExtendDown, chord(&[Shift], named(Named::ArrowDown))),
    ]
}

/// Whether the window acts on a key press. `captured` says that a widget had it, and
/// `in_name` that the keyboard is in the name field, where only the keys that are about the
/// whole document go through. Escape there only leaves the field.
pub fn for_window(key: &Key, modifiers: Modifiers, captured: bool, in_name: bool) -> bool {
    use Command::*;
    if *key == Key::Named(Named::Escape) {
        !captured
    } else if in_name {
        let command = command(key, modifiers);
        matches!(
            command,
            Some(Save | SaveAs | Scan | Add | Close | StartOver | Find)
        )
    } else {
        !captured || modifiers.control() || modifiers.alt()
    }
}

/// A binding as the shortcuts view writes it.
pub fn shown(bind: &KeyBind) -> String {
    let mut words: Vec<String> = Vec::new();
    for (modifier, name) in [
        (Ctrl, fl!("key-name-ctrl")),
        (Alt, fl!("key-name-alt")),
        (Shift, fl!("key-name-shift")),
    ] {
        if bind.modifiers.contains(&modifier) {
            words.push(name);
        }
    }
    let key = match &bind.key {
        Key::Character(c) if c == " " => fl!("key-name-space"),
        Key::Character(c) => c.to_uppercase(),
        Key::Named(Named::ArrowLeft) => "←".into(),
        Key::Named(Named::ArrowRight) => "→".into(),
        Key::Named(Named::ArrowUp) => "↑".into(),
        Key::Named(Named::ArrowDown) => "↓".into(),
        Key::Named(Named::PageUp) => fl!("key-name-page-up"),
        Key::Named(Named::PageDown) => fl!("key-name-page-down"),
        Key::Named(Named::Enter) => fl!("key-name-enter"),
        Key::Named(Named::Delete) => fl!("key-name-delete"),
        Key::Named(Named::Home) => fl!("key-name-home"),
        Key::Named(Named::End) => fl!("key-name-end"),
        Key::Named(named) => format!("{named:?}"),
        _ => String::new(),
    };
    words.push(key);
    words.join("+")
}

/// A tooltip's words with the key that does the same.
pub fn hinted(words: &str, command: Command) -> String {
    match table().iter().find(|(c, _)| *c == command) {
        Some((_, bind)) => format!("{words} ({})", shown(bind)),
        None => words.to_owned(),
    }
}

pub fn command(key: &Key, modifiers: Modifiers) -> Option<Command> {
    // "?" is Shift and "/" on many keyboards, "+" is Shift and "=".
    if let Key::Character(c) = key
        && modifiers.control()
        && !modifiers.alt()
        && !modifiers.logo()
    {
        match c.as_str() {
            "?" | "/" => return Some(Command::Shortcuts),
            "+" | "=" => return Some(Command::ZoomIn),
            _ => {}
        }
    }
    table()
        .into_iter()
        .find(|(_, bind)| {
            // Exact: Shift or Super held makes it another key.
            modifiers.control() == bind.modifiers.contains(&Ctrl)
                && modifiers.alt() == bind.modifiers.contains(&Alt)
                && modifiers.shift() == bind.modifiers.contains(&Shift)
                && !modifiers.logo()
                && match (&bind.key, key) {
                    (Key::Character(a), Key::Character(b)) => a.eq_ignore_ascii_case(b),
                    (a, b) => a == b,
                }
        })
        .map(|(command, _)| command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_typed_in_the_name_stay_there() {
        let ch = |c: &str| Key::Character(c.into());
        let named = Key::Named;
        let ctrl = Modifiers::CTRL;
        for key in [ch("a"), ch("z"), ch("r"), ch("k"), ch("4")] {
            assert!(!for_window(&key, ctrl, false, true), "{key:?}");
            assert!(for_window(&key, ctrl, false, false), "{key:?}");
        }
        for key in [ch("n"), ch("s"), ch("o"), ch("w"), named(Named::Enter)] {
            assert!(for_window(&key, ctrl, true, true), "{key:?}");
        }
        assert!(for_window(&ch("s"), ctrl | Modifiers::SHIFT, false, true));
        let delete = named(Named::Delete);
        assert!(!for_window(&delete, Modifiers::empty(), false, true));
        // The field takes Escape to let go of the keyboard, and that is all it does.
        let escape = named(Named::Escape);
        assert!(!for_window(&escape, Modifiers::empty(), true, false));
        assert!(for_window(&escape, Modifiers::empty(), false, false));
    }
}
