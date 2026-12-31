//! Whether words fit where they are to stand, so that nothing is ever cut off.

use cosmic::iced::core::text::{Paragraph as _, Text};
use cosmic::iced::core::{Pixels, Size};

type Paragraph = <cosmic::Renderer as cosmic::iced::core::text::Renderer>::Paragraph;

/// The size of the words in buttons and headings.
const WORDS: f32 = 14.0;

/// How wide `words` are when written in one line.
pub fn width(words: &str) -> f32 {
    let line = Paragraph::with_text(Text {
        content: words,
        bounds: Size::INFINITE,
        size: Pixels(WORDS),
        line_height: Default::default(),
        font: cosmic::font::semibold(),
        align_x: Default::default(),
        align_y: cosmic::iced::alignment::Vertical::Top,
        shaping: cosmic::iced::core::text::Shaping::Advanced,
        wrapping: cosmic::iced::core::text::Wrapping::None,
        ellipsize: Default::default(),
    });
    line.min_bounds().width
}

/// Whether two switches of equal width can both show a picture before their word.
pub fn pictures_fit(room: f32, words: [f32; 2]) -> bool {
    // The picture, the space after it and a little air on both sides.
    let around = 16.0 + 8.0 + 12.0;
    2.0 * (words[0].max(words[1]) + around) <= room
}

/// Whether a line of a title and buttons fits with words in the buttons: `labelled` are the
/// widths of those words, `plain` the number of buttons that only have a picture.
pub fn words_fit(room: f32, title: f32, labelled: &[f32], plain: usize) -> bool {
    let sp = cosmic::theme::spacing();
    let between = f32::from(sp.space_xxxs);
    // A picture, the space after it and the button's sides.
    let button = 16.0 + between + 2.0 * f32::from(sp.space_s);
    let picture = 16.0 + 2.0 * f32::from(sp.space_xxs);
    let buttons: f32 = labelled.iter().map(|w| w + button + between).sum();
    title + f32::from(sp.space_xxs) + buttons + plain as f32 * (picture + between) <= room
}
