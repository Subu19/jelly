//! The parts every screen is built from, as `docs/design.md` draws them:
//! surfaces (cards, tiles, rows), controls (switches, sliders, choices,
//! buttons, tabs) and pictures of numbers (big values, dials, meters).
//!
//! Each follows the tone through `theme`, uses the user's accent from
//! [`theme::accent`], answers the pointer (lit under it, pressed), shows
//! the keys' place when told it has it (`.focused(true)`, or a [`Group`]),
//! and names itself for screen readers. The controls' glass is drawn here,
//! a rim and a soft inner light ([`glass`]); a control turns to the
//! compositor's real glass only while it is touched or moves ([`lenses`]).
//!
//! Controls hand changes back through callbacks shaped like
//! `cx.listener`'s, so a view writes
//! `switch("wifi", on).on_toggle(cx.listener(|view, on: &bool, _, cx| …))`.

use std::{rc::Rc, sync::Arc, time::Duration, time::Instant};

use crate::door::{self, Knock};
use gpui::{
    AnyElement, AnyView, App, Bounds, BoxShadow, ClickEvent, Context, Div, ElementId, FontWeight,
    Hsla, IntoElement, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent,
    PathBuilder, Pixels, Render, Role, SharedString, Stateful, Toggled, Window, canvas, div, point,
    prelude::*, px, relative,
};
use jelly_core::{
    feel::{self, Press, PressFrame, Thumb, ThumbFrame},
    spring::{Spring, Tuning},
};

use crate::theme::{
    self, BODY, CAPTION, CARD_RADIUS, DISPLAY, HERO, ICON, ICON_SMALL, LABEL, ROW_HIGHLIGHT_RADIUS,
    S1, S2, S3, S4, SIDEBAR_RADIUS, TILE_RADIUS, TITLE, Tone, icon, icons, ink, lit, pressed,
    quiet, rule, sp, tabular, tx, well,
};

mod art;
mod button;
mod choice;
mod dial;
mod dialog;
mod drag;
mod field;
#[path = "../film.rs"]
mod film;
mod glass;
mod keys;
mod lens;
mod menu;
mod meter;
mod motion;
mod pages;
mod part;
mod press;
mod row;
mod sidebar;
mod slider;
mod split;
mod surface;
mod switch;
#[cfg(test)]
mod tests;
mod tile;
mod tip;

pub use art::*;
pub use button::*;
pub use choice::*;
pub use dial::*;
pub use dialog::*;
use drag::*;
pub use field::*;
pub use film::*;
pub use glass::*;
pub use keys::{ringed, tab_keys};
pub use lens::*;
pub use menu::*;
pub use meter::*;
pub use motion::*;
pub use pages::*;
pub use part::*;
pub use press::*;
pub use row::*;
pub use sidebar::*;
pub use slider::*;
pub use split::*;
pub use surface::*;
pub use switch::*;
pub use tile::*;
pub use tip::*;

type Handler<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;

/// The id of a part of the element `id`, for the state it keeps.
fn part(id: &ElementId, name: &'static str) -> ElementId {
    ElementId::NamedChild(Arc::new(id.clone()), name.into())
}

fn light() -> bool {
    theme::tone() == Tone::Light
}

/// Part way from `a` to `b`, `t` 0 to 1, channel by channel.
fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let at = |a: f32, b: f32| a + (b - a) * t.clamp(0.0, 1.0);
    gpui::Rgba { r: at(a.r, b.r), g: at(a.g, b.g), b: at(a.b, b.b), a: at(a.a, b.a) }.into()
}

/// `own` lit `shine` and pressed `amount` (0 to 1) over it, as a tint lies
/// on it: a clear `own` is only the tint.
fn lit_over(own: Hsla, shine: f32, amount: f32) -> Hsla {
    let over = |top: Hsla| {
        let (b, t) = (own.to_rgb(), top.to_rgb());
        let a = t.a + b.a * (1.0 - t.a);
        let at = |bc: f32, tc: f32| (tc * t.a + bc * b.a * (1.0 - t.a)) / a.max(1e-6);
        gpui::Rgba { r: at(b.r, t.r), g: at(b.g, t.g), b: at(b.b, t.b), a }.into()
    };
    mix(over(lit().opacity(shine)), over(pressed()), amount)
}
