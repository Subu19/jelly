//! One toolkit for Jelly's own apps and everyone's: the parts ([`ui`]), the
//! colours, sizes and icons they are drawn with ([`theme`]), and a window
//! that shows them all ([`gallery`]). The plan is `docs/jelly-ui.md`.

pub mod gallery;
pub mod theme;
pub mod ui;

/// The GPUI the parts are built with, so an app never matches versions.
pub use gpui;
