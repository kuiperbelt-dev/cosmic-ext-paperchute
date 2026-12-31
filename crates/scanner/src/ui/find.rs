//! Searching the words of the document: what matches, which match is the current one,
//! and the row over the page that asks for it.

use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, button, row};
use cosmic::{Element, theme};
use cosmic_ext_parts::named;
use scan_core::ocr::Word;

use super::app::{App, Message};
use super::style;
use crate::doc::PageId;
use crate::fl;
use crate::keys::{self, Command};

pub const FIELD: &str = "find";
/// The field's width where there is room for what stands beside it.
const WIDE: f32 = 260.0;

/// A run of words on a page that holds what is searched for.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub id: PageId,
    pub from: usize,
    pub to: usize,
}

#[derive(Debug, Default)]
pub struct Find {
    pub query: String,
    /// In the order of the pages and of their words.
    pub matches: Vec<Match>,
    /// The current one.
    pub at: usize,
    /// Some page of the document has not been read yet.
    pub unread: bool,
}

/// A letter without its capital and accent.
fn plain(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ì'..='ï' | 'ī' | 'į' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'š' | 'ś' => 's',
        'ž' | 'ź' | 'ż' => 'z',
        '’' | '‘' => '\'',
        _ => c,
    }
}

fn folded(text: &str) -> String {
    text.chars().map(plain).collect()
}

/// The runs of words that hold `query`, as the first and last word of each. What is
/// searched for may run over several words and lines.
pub fn matching(words: &[Word], query: &str) -> Vec<(usize, usize)> {
    let query = folded(&query.split_whitespace().collect::<Vec<_>>().join(" "));
    if query.is_empty() {
        return Vec::new();
    }
    let mut all = String::new();
    let starts: Vec<usize> = words
        .iter()
        .map(|w| {
            if !all.is_empty() {
                all.push(' ');
            }
            let at = all.len();
            all.push_str(&folded(&w.text));
            at
        })
        .collect();
    let word_at = |byte: usize| starts.partition_point(|&s| s <= byte).saturating_sub(1);
    all.match_indices(&query)
        .map(|(at, found)| (word_at(at), word_at(at + found.len() - 1)))
        .collect()
}

impl Find {
    /// The match `step` further on, around the ends.
    pub fn step(&mut self, step: isize) -> Option<&Match> {
        let count = self.matches.len() as isize;
        if count > 0 {
            self.at = (self.at as isize + step).rem_euclid(count) as usize;
        }
        self.matches.get(self.at)
    }

    pub fn current(&self) -> Option<&Match> {
        self.matches.get(self.at)
    }

    /// Takes what matches now. The current match stays if it is still one; else it is
    /// the first on the page on screen or after it, in the order `pages`.
    pub fn take(&mut self, matches: Vec<Match>, pages: &[PageId], on_screen: Option<PageId>) {
        let current = self.current().cloned();
        let place = |id: PageId| pages.iter().position(|&p| p == id);
        let here = on_screen.and_then(place).unwrap_or(0);
        self.at = current
            .and_then(|c| matches.iter().position(|m| *m == c))
            .or_else(|| matches.iter().position(|m| place(m.id) >= Some(here)))
            .unwrap_or(0);
        self.matches = matches;
    }

    /// What is said beside the field. `never` says that pages are not read before saving.
    fn status(&self, never: bool) -> Option<String> {
        if self.query.trim().is_empty() {
            None
        } else if !self.matches.is_empty() {
            let count = self.matches.len();
            Some(fl!("find-count", number = (self.at + 1), count = count))
        } else if !self.unread {
            Some(fl!("find-none"))
        } else if never {
            Some(fl!("find-not-read"))
        } else {
            Some(fl!("find-reading"))
        }
    }
}

/// The row over the page while searching.
pub fn bar<'a>(app: &'a App, find: &'a Find, narrow: bool) -> Element<'a, Message> {
    // The shared search box has no way to tell of Enter.
    let field = widget::search_input(fl!("find-hint"), &find.query)
        .id(widget::Id::new(FIELD))
        .on_input(Message::Find)
        .on_submit(|_| Message::FindEntered)
        .width(if narrow {
            Length::Fill
        } else {
            Length::Fixed(WIDE)
        });
    let field = if find.query.is_empty() {
        field
    } else {
        field.on_clear(Message::Find(String::new()))
    };
    let field = named::alone(field);
    let step = |icon, words: String, by: isize| {
        button::icon(widget::icon::from_name(icon))
            .name(words.clone())
            .tooltip(words)
            .on_press_maybe((!find.matches.is_empty()).then_some(Message::FindStep(by)))
    };
    let status = find.status(app.readers.sends_pages()).unwrap_or_default();
    let mut line = row::with_capacity(6)
        .align_y(Alignment::Center)
        .spacing(theme::spacing().space_xxs)
        .height(Length::Fixed(super::stage::bar_height()))
        .push(field)
        .push(style::caption(status));
    if !narrow {
        line = line.push(widget::space::horizontal());
    }
    line.push(step("go-up-symbolic", fl!("find-previous"), -1))
        .push(step("go-down-symbolic", fl!("find-next"), 1))
        .push(
            button::standard(fl!("done"))
                .tooltip(keys::hinted(&fl!("close"), Command::Find))
                .on_press(Message::FindClose),
        )
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(all: &str) -> Vec<Word> {
        all.split(' ')
            .map(|text| Word {
                left: 0,
                top: 0,
                width: 1,
                height: 1,
                text: text.into(),
                line: (1, 1, 1),
                confidence: 1.0,
            })
            .collect()
    }

    #[test]
    fn capitals_accents_and_word_breaks_do_not_matter() {
        let page = words("The Café in Zürich, the cafe");
        assert_eq!(matching(&page, "cafe"), [(1, 1), (5, 5)]);
        assert_eq!(matching(&page, "CAFÉ  in zur"), [(1, 3)]);
        assert_eq!(matching(&page, "he"), [(0, 0), (4, 4)]);
        assert_eq!(matching(&page, "  "), []);
        assert_eq!(matching(&page, "tea"), []);
    }
}
