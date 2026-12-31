//! The sizes paper, photos and cards come in: the one table of them.

/// A size sheets commonly have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Size {
    Letter,
    Legal,
    HalfLetter,
    Executive,
    A4,
    A5,
    A6,
    B5,
    Photo4x6,
    Photo5x7,
    Photo8x10,
    /// A bank or identity card.
    Card,
    /// A business card of 3.5 by 2 inches.
    BusinessCard,
}

impl Size {
    pub const ALL: [Size; 13] = [
        Size::Letter,
        Size::Legal,
        Size::HalfLetter,
        Size::Executive,
        Size::A4,
        Size::A5,
        Size::A6,
        Size::B5,
        Size::Photo4x6,
        Size::Photo5x7,
        Size::Photo8x10,
        Size::Card,
        Size::BusinessCard,
    ];

    /// The shorter and the longer side in millimeters.
    pub const fn millimeters(self) -> (f32, f32) {
        match self {
            Size::Letter => (215.9, 279.4),
            Size::Legal => (215.9, 355.6),
            Size::HalfLetter => (139.7, 215.9),
            Size::Executive => (184.15, 266.7),
            Size::A4 => (210.0, 297.0),
            Size::A5 => (148.0, 210.0),
            Size::A6 => (105.0, 148.0),
            Size::B5 => (176.0, 250.0),
            Size::Photo4x6 => (101.6, 152.4),
            Size::Photo5x7 => (127.0, 177.8),
            Size::Photo8x10 => (203.2, 254.0),
            Size::Card => (53.98, 85.6),
            Size::BusinessCard => (50.8, 88.9),
        }
    }
}
