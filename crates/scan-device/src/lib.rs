//! Scanners, reached through SANE by the `scan-device` helper program, so that a driver that
//! crashes or hangs never takes the program that asked with it. This library is the side that
//! asks: what goes over the pipes (`proto`), starting and listening to the helper (`client`),
//! and writing the pages that arrive to picture files (`picture`).

pub mod brother;
pub mod client;
#[cfg(feature = "fake")]
pub mod fake;
pub mod hotplug;
pub mod mdns;
pub mod offer;
pub mod picture;
pub mod proto;
pub mod search;
pub mod usb;

pub use client::{Client, Failure, Update};
pub use proto::{Color, Device, ErrorKind, Format, Offer, Paper, Settings, Source, SourceOffer};
