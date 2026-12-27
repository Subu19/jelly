//! One toolkit for Jelly's own apps and everyone's: the parts ([`ui`]), the
//! colours, sizes and icons they are drawn with ([`theme`]), and windows
//! that show them all ([`parts`]; [`gallery`] has the functions they replace). The plan is `docs/jelly-ui.md`.

pub mod appearance;
mod door;
pub mod files;
pub mod gallery;
pub mod parts;
pub mod theme;
pub mod ui;

/// The GPUI the parts are built with, so an app never matches versions.
pub use gpui;
