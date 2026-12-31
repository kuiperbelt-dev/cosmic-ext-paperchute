//! Brother network scanners, spoken to over their own port without a driver: what goes over
//! the wire (`wire`), the pictures that come (`jpeg`), the order of the pages (`order`),
//! finding them (`find`) and scanning (`link`). `docs/BROTHER.md` describes the protocol.

#[cfg(feature = "fake")]
pub mod fake;
pub mod find;
pub mod jpeg;
pub mod link;
pub mod order;
pub mod wire;

/// The backend's name, the first part of a device name such as `brother-net:192.0.2.7`.
pub const BACKEND: &str = "brother-net";
