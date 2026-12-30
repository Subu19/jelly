//! One toolkit for Jelly's own apps and everyone's: the parts ([`ui`]), the
//! colours, sizes and icons they are drawn with ([`theme`]), and windows
//! that show them all ([`parts`]; [`gallery`] is what the session tests click). The plan is `docs/jelly-ui.md`.

pub mod app;
pub mod appearance;
pub mod art;
pub mod check;
mod door;
pub mod files;
pub mod gallery;
pub mod parts;
pub mod theme;
pub mod ui;

/// The GPUI the parts are built with, so an app never matches versions.
pub use gpui;

/// All that a screen is written with: `use jelly_ui::prelude::*;`.
pub mod prelude {
    pub use gpui::{
        AppContext as _, Context, FontWeight, IntoElement, ParentElement as _, Render,
        SharedString, Styled as _, Window, div, prelude::*, px,
    };

    pub use crate::{
        app::App,
        theme::{self, S1, S2, S3, S4, S5, S6, icons, ink, quiet, sp, tx},
        ui::{
            self, Button, Card, Chip, Field, List, Menu, MenuItem, PopUp, Pressable, Row, Section,
            Sidebar, SidebarItem, Size,
        },
    };
}
