//! Looks, all from the theme.

use cosmic::iced::{Border, Color};
use cosmic::widget::{self, container};
use cosmic::{Element, Theme, theme};

fn faded(color: impl Into<Color>, alpha: f32) -> Color {
    let mut color = color.into();
    color.a = alpha;
    color
}

pub fn muted(t: &Theme) -> cosmic::iced::widget::text::Style {
    cosmic::iced::widget::text::Style {
        color: Some(faded(t.cosmic().on_bg_color(), 0.7)),
        ..Default::default()
    }
}

pub fn caption<'a>(text: impl Into<std::borrow::Cow<'a, str>> + 'a) -> widget::Text<'a, Theme> {
    widget::text::caption(text).class(theme::Text::Custom(muted))
}

/// The card the pages sit on.
pub fn card<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> widget::Container<'a, M, Theme> {
    widget::container(content).style(|t: &Theme| {
        let cosmic = t.cosmic();
        container::Style {
            background: Some(Color::from(cosmic.primary_container_color()).into()),
            text_color: Some(cosmic.on_primary_container_color().into()),
            border: Border {
                radius: cosmic.corner_radii.radius_s.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    })
}

/// Around a page in the list: tinted when selected, outlined when it is the one on screen.
pub fn page<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    selected: bool,
    current: bool,
) -> widget::Container<'a, M, Theme> {
    widget::container(content).style(move |t: &Theme| {
        let cosmic = t.cosmic();
        container::Style {
            background: (selected || current).then(|| faded(cosmic.accent_color(), 0.18).into()),
            border: Border {
                radius: cosmic.corner_radii.radius_s.into(),
                width: if current { 2.0 } else { 0.0 },
                color: cosmic.accent_color().into(),
            },
            ..Default::default()
        }
    })
}

/// Behind a button that lies on a scan: solid, as buttons let the paper shine through.
pub fn on_paper<'a, M: 'a>(button: impl Into<Element<'a, M>>) -> widget::Container<'a, M, Theme> {
    widget::container(button).style(|t: &Theme| {
        let cosmic = t.cosmic();
        container::Style {
            background: Some(Color::from(cosmic.primary_container_color()).into()),
            border: Border {
                radius: cosmic.corner_radii.radius_xl.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    })
}

/// A dim sheet where a picture is not there, or over a page that is left out.
pub fn sheet<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> widget::Container<'a, M, Theme> {
    widget::container(content).style(|t: &Theme| {
        let cosmic = t.cosmic();
        container::Style {
            background: Some(faded(cosmic.on_bg_color(), 0.12).into()),
            border: Border {
                radius: cosmic.corner_radii.radius_xs.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    })
}

/// A message over the pages, and the arrows beside the page.
pub fn raised<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> widget::Container<'a, M, Theme> {
    widget::container(content).style(|t: &Theme| {
        let cosmic = t.cosmic();
        container::Style {
            background: Some(Color::from(cosmic.background(false).component.base).into()),
            text_color: Some(cosmic.on_bg_color().into()),
            icon_color: Some(cosmic.on_bg_color().into()),
            border: Border {
                radius: cosmic.corner_radii.radius_xl.into(),
                width: 1.0,
                color: faded(cosmic.on_bg_color(), 0.2),
            },
            ..Default::default()
        }
    })
}

/// A dot before the scanner's state: filled when it is ready.
pub fn dot<'a, M: 'a>(ready: bool) -> Element<'a, M> {
    widget::container(widget::space::horizontal())
        .width(8.0)
        .height(8.0)
        .style(move |t: &Theme| {
            let cosmic = t.cosmic();
            container::Style {
                background: ready.then(|| Color::from(cosmic.accent_color()).into()),
                border: Border {
                    radius: 4.0.into(),
                    width: if ready { 0.0 } else { 2.0 },
                    color: faded(cosmic.on_bg_color(), 0.5),
                },
                ..Default::default()
            }
        })
        .into()
}

/// The mark on a small page whose edges were not found.
pub fn warning_mark<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
) -> widget::Container<'a, M, Theme> {
    widget::container(content).padding(3).style(|t: &Theme| {
        let cosmic = t.cosmic();
        container::Style {
            background: Some(Color::from(cosmic.warning_color()).into()),
            icon_color: Some(cosmic.warning.on.into()),
            border: Border {
                radius: cosmic.corner_radii.radius_xl.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    })
}

/// A card to press: the scanner's, or one of several to choose from. `edge` outlines it in the
/// accent color, `wrong` in the warning color.
pub fn card_button(edge: bool, wrong: bool) -> theme::Button {
    let look = move |hover: bool, t: &Theme| {
        let cosmic = t.cosmic();
        let component = &cosmic.background(false).component;
        let base = if hover {
            component.hover
        } else {
            component.base
        };
        let mut style = widget::button::Style::new();
        style.background = Some(Color::from(base).into());
        style.border_radius = cosmic.corner_radii.radius_s.into();
        style.text_color = Some(cosmic.on_bg_color().into());
        style.icon_color = Some(cosmic.on_bg_color().into());
        if wrong {
            style.border_width = 1.0;
            style.border_color = cosmic.warning_color().into();
        } else if edge {
            style.border_width = 2.0;
            style.border_color = cosmic.accent_color().into();
        }
        style
    };
    theme::Button::Custom {
        active: Box::new(move |focused, t| {
            let mut style = look(false, t);
            if focused {
                style.outline_width = 2.0;
                style.outline_color = t.cosmic().accent_color().into();
            }
            style
        }),
        disabled: Box::new(move |t| look(false, t)),
        hovered: Box::new(move |_, t| look(true, t)),
        pressed: Box::new(move |_, t| look(true, t)),
    }
}

/// A round button on a scan, dark in both themes, as paper is white in both. Solid, or the print
/// would show through.
pub fn dark_button() -> theme::Button {
    let look = |lighter: f32, t: &Theme| {
        let cosmic = t.cosmic();
        let (dark, light) = if cosmic.is_dark {
            (cosmic.bg_color(), cosmic.on_bg_color())
        } else {
            (cosmic.on_bg_color(), cosmic.bg_color())
        };
        let (dark, light) = (Color::from(dark), Color::from(light));
        let mix = |from: f32, to: f32| from + (to - from) * lighter;
        let ground = Color::from_rgb(
            mix(dark.r, light.r),
            mix(dark.g, light.g),
            mix(dark.b, light.b),
        );
        let mut style = widget::button::Style::new();
        style.background = Some(ground.into());
        style.border_radius = cosmic.corner_radii.radius_xl.into();
        style.icon_color = Some(light);
        style.text_color = Some(light);
        style
    };
    theme::Button::Custom {
        active: Box::new(move |focused, t| {
            let mut style = look(0.15, t);
            if focused {
                style.outline_width = 2.0;
                style.outline_color = t.cosmic().accent_color().into();
            }
            style
        }),
        disabled: Box::new(move |t| look(0.15, t)),
        hovered: Box::new(move |_, t| look(0.35, t)),
        pressed: Box::new(move |_, t| look(0.45, t)),
    }
}

/// The accent's color for words.
pub fn accent(t: &Theme) -> cosmic::iced::widget::text::Style {
    cosmic::iced::widget::text::Style {
        color: Some(t.cosmic().accent_text_color().into()),
        ..Default::default()
    }
}

pub fn warning(t: &Theme) -> cosmic::iced::widget::text::Style {
    cosmic::iced::widget::text::Style {
        color: Some(t.cosmic().warning_text_color().into()),
        ..Default::default()
    }
}
