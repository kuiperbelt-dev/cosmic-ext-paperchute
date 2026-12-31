//! A scanner app for the COSMIC desktop: pictures of pages become clean documents.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

pub mod carried;
pub mod doc;
pub mod engine;
pub mod fl;
pub mod input;
pub mod keys;
pub mod kind;
pub mod naming;
pub mod output;
pub mod prefs;
pub mod sandbox;
pub mod screen;
pub mod store;
pub mod ui;

pub use scan_core::APP_NAME;

/// The application id. libcosmic turns it into an object path, so it holds no hyphen.
pub const APP_ID: &str = "dev.kuiperbelt.Paperchute";
