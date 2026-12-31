//! A file name suggested from what a page says: its date and its title. It is only ever
//! a suggestion; a name typed or taken from a file stays.

use chrono::NaiveDate;
use scan_core::ocr::Word;

/// The longest title taken, in characters.
const LONGEST: usize = 60;
/// A title's letters are at least this much taller than those of an ordinary line.
const LARGER: f32 = 1.3;
/// Words the reader is less sure of than this make no title.
const SURE: f32 = 0.7;

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// A month written out or shortened to three letters, or "Sept".
fn month(word: &str) -> Option<u32> {
    let word = word.to_lowercase();
    let at = MONTHS.iter().position(|m| {
        *m == word
            || (word.len() == 3 && m.starts_with(&word))
            || word == "sept" && *m == "september"
    })?;
    Some(at as u32 + 1)
}

fn number(word: &str, digits: std::ops::RangeInclusive<usize>) -> Option<u32> {
    (digits.contains(&word.len()) && word.bytes().all(|b| b.is_ascii_digit()))
        .then(|| word.parse().ok())
        .flatten()
}

fn day(word: &str) -> Option<u32> {
    let lower = word.to_lowercase();
    let bare = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|end| lower.strip_suffix(end));
    number(bare.unwrap_or(&lower), 1..=2)
}

fn valid(year: u32, month: u32, day: u32) -> Option<NaiveDate> {
    // Papers older or newer than this are misreadings.
    (1900..2100)
        .contains(&year)
        .then(|| NaiveDate::from_ymd_opt(year as i32, month, day))
        .flatten()
}

/// Which number comes first in a date like 03/04/2026.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    DayFirst,
    MonthFirst,
}

/// The order of dates in a locale such as "en_US.UTF-8". None where neither is the rule,
/// as with no territory or one that writes the year first.
pub fn order(locale: &str) -> Option<Order> {
    let name = locale.split(['.', '@']).next()?;
    let (language, territory) = name.split_once('_')?;
    match territory {
        "US" | "PH" | "PR" | "GU" | "AS" | "FM" | "MH" | "PW" | "UM" | "VI" => {
            Some(Order::MonthFirst)
        }
        "CA" | "CN" | "HU" | "IR" | "JP" | "KP" | "KR" | "LT" | "MN" | "SE" | "TW" | "ZA" => None,
        // English of Denmark is picked for ISO dates.
        "DK" if language == "en" => None,
        _ => Some(Order::DayFirst),
    }
}

/// How likely a date is the document's own, by the words before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// When something is due, ends or was born.
    Other,
    Plain,
    /// "Date:", "Invoice date".
    Labeled,
}

/// What the words just before a date on its line say it is.
fn rank(words: &[Word], at: usize) -> Rank {
    let before: Vec<String> = words[at.saturating_sub(3)..at]
        .iter()
        .filter(|w| w.line == words[at].line)
        .map(|w| {
            w.text
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .collect();
    let says = |any: &[&str]| before.iter().any(|w| any.contains(&w.as_str()));
    if says(&[
        "due",
        "birth",
        "born",
        "expiry",
        "expires",
        "expiration",
        "until",
        "delivery",
        "end",
    ]) {
        Rank::Other
    } else if says(&["date", "dated", "datum", "fecha"]) {
        Rank::Labeled
    } else {
        Rank::Plain
    }
}

/// The date of the page: one labeled as the date, or else the first written on it. None
/// where there is none, or the labeled one can be read two ways.
pub fn date(words: &[Word], order: Option<Order>) -> Option<NaiveDate> {
    let texts: Vec<&str> = words
        .iter()
        .map(|w| w.text.trim_matches(|c: char| !c.is_alphanumeric()))
        .collect();
    let mut best: Option<(Rank, Option<NaiveDate>)> = None;
    for at in 0..texts.len() {
        let [a, b, c] = [0, 1, 2].map(|i| texts.get(at + i).copied().unwrap_or(""));
        let year = |w| number(w, 4..=4);
        let found = written(a, order).or_else(|| {
            // "March 4, 2026" and "4 March 2026".
            let named = |m: &str, d: &str| valid(year(c)?, month(m)?, day(d)?);
            named(a, b).or_else(|| named(b, a)).map(Some)
        });
        let Some(found) = found else {
            continue;
        };
        let rank = rank(words, at);
        // A date that cannot be read counts only where it is said to be the date.
        if (found.is_some() || rank == Rank::Labeled) && best.is_none_or(|b| rank > b.0) {
            best = Some((rank, found));
        }
    }
    best?.1
}

/// A date written as one word: 2026-03-04, 4.3.2026, 25/12/2026. `Some(None)` is a date
/// whose day and month cannot be told apart.
fn written(word: &str, order: Option<Order>) -> Option<Option<NaiveDate>> {
    let parts: Vec<&str> = word.split(['-', '/', '.']).collect();
    let [a, b, c] = parts[..] else {
        return None;
    };
    if let Some(year) = number(a, 4..=4) {
        return valid(year, number(b, 1..=2)?, number(c, 1..=2)?).map(Some);
    }
    let (a, b, year) = (number(a, 1..=2)?, number(b, 1..=2)?, number(c, 4..=4)?);
    let (day, month) = match (a > 12, b > 12) {
        (true, false) => (a, b),
        (false, true) => (b, a),
        _ if a == b => (a, b),
        _ => match order {
            Some(Order::DayFirst) => (a, b),
            // Dots are written day first, so here they say nothing sure.
            Some(Order::MonthFirst) if !word.contains('.') => (b, a),
            _ => return valid(year, a, b).map(|_| None),
        },
    };
    valid(year, month, day).map(Some)
}

/// The line set largest in the upper part of the page, if one is clearly larger than the
/// rest, and the height of its letters.
fn title(words: &[Word]) -> Option<(u32, String)> {
    let lines: Vec<&[Word]> = words.chunk_by(|a, b| a.line == b.line).collect();
    let tall = |line: &[Word]| line.iter().map(|w| w.height).max().unwrap_or(0);
    let mut heights: Vec<u32> = lines.iter().map(|l| tall(l)).collect();
    heights.sort_unstable();
    let usual = *heights.get(heights.len() / 2)? as f32;
    let bottom = words.iter().map(|w| w.top + w.height).max()?;
    let fit = |line: &&&[Word]| {
        let top = line.iter().map(|w| w.top).min().unwrap_or(0);
        let letters = line
            .iter()
            .flat_map(|w| w.text.chars())
            .filter(|c| c.is_alphabetic())
            .count();
        top <= bottom * 2 / 5
            && tall(line) as f32 >= usual * LARGER
            && letters >= 4
            && line.iter().all(|w| w.confidence >= SURE)
    };
    // Of two as large, the upper one.
    let best = lines.iter().filter(fit).rev().max_by_key(|l| tall(l))?;
    let height = tall(best);
    let mut title = String::new();
    for word in best.iter() {
        if title.chars().count() + word.text.chars().count() >= LONGEST {
            break;
        }
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(&word.text);
    }
    let title = title.trim_matches(|c: char| !c.is_alphanumeric() && c != ')');
    // A title set in capitals is written as a sentence in a file name.
    let title = if title.chars().any(char::is_lowercase) {
        title.to_owned()
    } else {
        title.to_lowercase()
    };
    let mut letters = title.chars();
    let first = letters.next()?;
    Some((height, first.to_uppercase().chain(letters).collect()))
}

/// The name for a document whose first two pages say this, each with its resolution: the title
/// and the date of the page that has it, or `today` when it has none. The second page has it
/// where its title is clearly the larger: the sheet went in with its back to the front. None
/// without a title.
pub fn suggested(
    pages: &[(&[Word], u32)],
    today: NaiveDate,
    order: Option<Order>,
) -> Option<String> {
    let mut best: Option<(f32, String, &[Word])> = None;
    for &(words, dpi) in pages {
        let Some((height, title)) = title(words) else {
            continue;
        };
        let height = height as f32 / dpi.max(1) as f32;
        if best.as_ref().is_none_or(|b| height >= b.0 * LARGER) {
            best = Some((height, title, words));
        }
    }
    let (_, title, words) = best?;
    let date = date(words, order).unwrap_or(today);
    Some(format!("{} {title}", date.format("%Y-%m-%d")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of words, each line with the height of its letters.
    fn page(lines: &[(u32, &str)]) -> Vec<Word> {
        let mut top = 0;
        let mut words = Vec::new();
        for (number, &(height, line)) in lines.iter().enumerate() {
            for (at, text) in line.split(' ').enumerate() {
                words.push(Word {
                    left: at as u32 * 100,
                    top,
                    width: 90,
                    height,
                    text: text.into(),
                    line: (1, 1, number as u32),
                    confidence: 0.9,
                });
            }
            top += height * 2;
        }
        words
    }

    fn ymd(y: i32, m: u32, d: u32) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(y, m, d)
    }

    #[test]
    fn dates_are_read_in_the_ways_they_are_written() {
        let of = |text| date(&page(&[(10, text)]), None);
        assert_eq!(of("Due 2026-03-04 at noon"), ymd(2026, 3, 4));
        assert_eq!(of("March 4th, 2026."), ymd(2026, 3, 4));
        assert_eq!(of("on 4 Sept 2026"), ymd(2026, 9, 4));
        assert_eq!(of("25/12/2026"), ymd(2026, 12, 25));
        assert_eq!(of("12.25.2026"), ymd(2026, 12, 25));
        // Day and month cannot be told apart, or there is no such day.
        assert_eq!(of("03/04/2026"), None);
        assert_eq!(of("February 30, 2026"), None);
        assert_eq!(of("mar the 2026 room 4"), None);
    }

    #[test]
    fn numbers_that_could_go_either_way_follow_the_desktops_order() {
        use Order::*;
        let of = |text, order| date(&page(&[(10, text)]), order);
        assert_eq!(of("03/04/2026", Some(MonthFirst)), ymd(2026, 3, 4));
        assert_eq!(of("03/04/2026", Some(DayFirst)), ymd(2026, 4, 3));
        assert_eq!(of("03-04-2026", Some(DayFirst)), ymd(2026, 4, 3));
        assert_eq!(of("03.04.2026", Some(DayFirst)), ymd(2026, 4, 3));
        assert_eq!(of("03.04.2026", Some(MonthFirst)), None);
        // A day past 12 says itself which it is.
        assert_eq!(of("25/12/2026", Some(MonthFirst)), ymd(2026, 12, 25));
        assert_eq!(order("en_US.UTF-8"), Some(MonthFirst));
        assert_eq!(order("en_GB.UTF-8"), Some(DayFirst));
        assert_eq!(order("de_DE@euro"), Some(DayFirst));
        assert_eq!(order("sv_SE.UTF-8"), None);
        assert_eq!(order("en_DK.UTF-8"), None);
        assert_eq!(order("C.UTF-8"), None);
        assert_eq!(order(""), None);
    }

    #[test]
    fn a_date_said_to_be_the_date_wins() {
        let of = |lines: &[&str]| {
            let lines: Vec<(u32, &str)> = lines.iter().map(|l| (10, *l)).collect();
            date(&page(&lines), None)
        };
        let bill = ["Paid 1 May 2026", "Invoice date: 14 March 2026"];
        assert_eq!(of(&bill), ymd(2026, 3, 14));
        assert_eq!(
            of(&["Due date: 2026-05-01", "Date: 2026-03-14"]),
            ymd(2026, 3, 14)
        );
        assert_eq!(
            of(&["Due date: 2026-05-01", "printed 2026-03-14"]),
            ymd(2026, 3, 14)
        );
        assert_eq!(
            of(&["Date of birth 2 May 1980", "seen 2026-03-14"]),
            ymd(2026, 3, 14)
        );
        assert_eq!(of(&["Due 2026-05-01"]), ymd(2026, 5, 1));
        // A label on the line above belongs to no date below it.
        assert_eq!(
            of(&["1 May 2026", "our date", "14 March 2026"]),
            ymd(2026, 5, 1)
        );
        // The labeled date cannot be read: no other date stands in for it.
        assert_eq!(of(&["Date: 03/04/2026", "Due 2026-05-01"]), None);
        assert_eq!(of(&["room 03/04/2026", "on 2026-05-01"]), ymd(2026, 5, 1));
    }
}
