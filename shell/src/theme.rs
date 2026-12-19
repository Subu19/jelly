//! Colors, sizes and icons: one design for the whole shell. The glass itself
//! comes from the compositor, and the sizes both draw with come from
//! `jelly_core::theme`.
//!
//! The rules:
//! - Every space is on a 4 px grid: [`S1`] to [`S6`].
//! - A rounded thing whose corners sit in another's corners takes
//!   [`nested`]: the outer radius less the inset, never larger, never sharp.
//!   So a window (14) holds its sidebar and card at 4 px (10), and those
//!   hold their rows at 4 px (6); a panel (26) holds its rows at 12 px (14).
//! - Something free-standing is a [`CARD_RADIUS`] or, if it is a control (a button,
//!   switch, field, slider or choice), a capsule.
//! - Words on glass are never thin, and never fainter than [`quiet`].
//! - The keys' place is one ring, [`focus_ring`]; what is chosen is one
//!   tint, [`chosen`]; under the pointer and pressed are [`lit`] and
//!   [`pressed`].

use gpui::{
    Bounds, Div, Hsla, IntoElement, PathBuilder, Pixels, Rgba, Styled, canvas, point, px, rgb, svg,
};
pub use jelly_core::theme::{CENTRE_SIZE, PANEL_RADIUS, PILL_HEIGHT, nested};

/// Between the top of the screen and the island.
pub const TOP: f32 = 6.0;

/// The spacing scale.
pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S5: f32 = 20.0;
pub const S6: f32 = 24.0;

/// The corners of Jelly's own windows, as the compositor rounds them by
/// default.
pub const WINDOW_RADIUS: f32 = jelly_core::theme::WINDOW_RADIUS;
/// From a window's edge to its sidebar and card.
pub const WINDOW_INSET: f32 = S1;
/// A sidebar or card that fills a window's corner.
pub const PANE_RADIUS: f32 = nested(WINDOW_RADIUS, WINDOW_INSET);
/// From a sidebar's or card's edge to the rows in it.
pub const LIST_INSET: f32 = S1;
/// A row, or its highlight, in a window's sidebar or card.
pub const ROW_RADIUS: f32 = nested(PANE_RADIUS, LIST_INSET);
/// From a panel's glass to the rows in it.
pub const PANEL_INSET: f32 = S3;
/// A row, or its highlight, in a panel of the island.
pub const PANEL_ROW_RADIUS: f32 = nested(PANEL_RADIUS, PANEL_INSET);
/// Something free-standing: a picture, the monitors' canvas, a question.
pub const CARD_RADIUS: f32 = 12.0;

/// The type scale. Body is what rows say.
pub const DISPLAY: f32 = 38.0;
pub const TITLE: f32 = 26.0;
/// What is typed into a search.
pub const LARGE: f32 = 20.0;
pub const HEADLINE: f32 = 15.0;
pub const BODY: f32 = 14.0;
pub const LABEL: f32 = 13.0;
pub const CAPTION: f32 = 12.0;

/// Icon sizes: beside a caption, beside body text, in a button.
pub const ICON_SMALL: f32 = 16.0;
pub const ICON: f32 = 18.0;
pub const ICON_LARGE: f32 = 20.0;

/// Words: the main ones.
pub fn ink() -> Hsla {
    rgb(0xecf0ee).into()
}

/// Words that say more about something: 3 : 1 on the brightest glass.
pub fn quiet() -> Hsla {
    rgb(0xbac7c8).into()
}

/// What cannot be used now.
pub fn disabled() -> Hsla {
    ink().opacity(0.4)
}

/// Every flat control under the pointer, and under a press: one tint, so
/// the whole shell answers the same way. The shape is always the control's
/// own.
pub fn lit() -> Hsla {
    gpui::white().opacity(0.1)
}

pub fn pressed() -> Hsla {
    gpui::white().opacity(0.18)
}

/// What is chosen in a list, or open.
pub fn chosen(accent: Hsla) -> Hsla {
    accent.opacity(0.22)
}

/// The fill of a field, a track or a resting button.
pub fn well() -> Hsla {
    gpui::white().opacity(0.1)
}

/// A sidebar or card on a window's glass.
pub fn pane() -> Hsla {
    gpui::white().opacity(0.06)
}

/// The line between groups.
pub fn rule() -> Hsla {
    gpui::white().opacity(0.12)
}

/// Where the keys are: one ring, the same everywhere.
pub fn focus_ring(el: Div, on: bool, accent: Hsla) -> Div {
    el.border_2().border_color(if on { accent.opacity(0.9) } else { gpui::transparent_black() })
}

/// Smoke over a window's glass, so words read on any wallpaper.
pub fn smoke() -> Hsla {
    Hsla::from(rgb(0x0f1113)).opacity(0.5)
}

pub fn faint() -> Hsla {
    ink().opacity(0.16)
}

pub fn alarm() -> Hsla {
    rgb(0xff5d6c).into()
}

pub fn color([r, g, b]: [u8; 3]) -> Hsla {
    let part = |v: u8| f32::from(v) / 255.0;
    Rgba { r: part(r), g: part(g), b: part(b), a: 1.0 }.into()
}

pub fn icon(data: &'static [u8], size: f32, color: Hsla) -> impl IntoElement {
    svg().data(data).size(px(size)).flex_none().text_color(color)
}

/// Bars that dance to the music: one per band, low to high.
pub fn meter(levels: [f32; 8], color: Hsla, tall: f32) -> impl IntoElement {
    use gpui::ParentElement;
    let mut row = gpui::div().flex().items_center().gap(px(tall / 9.0)).h(px(tall));
    for level in levels {
        let height = (tall * (0.18 + 0.82 * level)).max(2.0);
        row = row
            .child(gpui::div().w(px(tall / 6.0)).h(px(height)).rounded(px(tall / 12.0)).bg(color));
    }
    row
}

/// A line that ripples as far as the level goes.
pub fn wave(level: f32, color: Hsla) -> impl IntoElement + Styled {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            let (left, middle) = (bounds.left(), bounds.center().y);
            let (width, level) = (f32::from(bounds.size.width), level.clamp(0.0, 1.0));
            let split = width * level;
            let height = |x: f32| {
                // Calm at both ends, so it joins the still part.
                let ends = (x / 10.0).min((split - x) / 10.0).clamp(0.0, 1.0);
                (x / 5.2).sin() * 4.2 * ends
            };
            let mut still = PathBuilder::stroke(px(2.0));
            still.move_to(point(left + px(split), middle));
            still.line_to(point(left + px(width), middle));
            let mut rippling = PathBuilder::stroke(px(2.6));
            rippling.move_to(point(left, middle));
            for step in 1..=split as usize {
                let x = step as f32;
                rippling.line_to(point(left + px(x), middle + px(height(x))));
            }
            if let Ok(path) = still.build() {
                window.paint_path(path, faint());
            }
            if split >= 1.0
                && let Ok(path) = rippling.build()
            {
                window.paint_path(path, color);
            }
        },
    )
}

/// Our own icons: round strokes with a wave or a drop wherever one fits.
pub mod icons {
    macro_rules! icons {
        ($($name:ident = $body:literal;)*) => {
            $(pub const $name: &[u8] = concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" fill="none" "#,
                r#"stroke="black" stroke-width="1.7" stroke-linecap="round" "#,
                r#"stroke-linejoin="round">"#, $body, "</svg>"
            ).as_bytes();)*
        };
    }
    icons! {
        SPEAKER = r#"<path d="M3 10c1.3 0 2.2-3.8 3.5-3.8S8.700 15 10 15s2.200-11 3.500-11S15.700 10 17 10"/>"#;
        MUTED = r#"<path d="M3 10h14"/><path d="M6 5l8 10"/>"#;
        MIC = r#"<path d="M10 2.500c2 2.700 3 4.500 3 6.200a3 3 0 0 1-6 0c0-1.700 1-3.500 3-6.200z"/><path d="M4.500 9.500c0 3 2.300 5 5.500 5s5.500-2 5.500-5M10 14.500v3"/>"#;
        MIC_OFF = r#"<path d="M10 2.500c2 2.700 3 4.500 3 6.200a3 3 0 0 1-6 0c0-1.700 1-3.500 3-6.200z"/><path d="M10 14.500v3M3.500 3.500l13 13"/>"#;
        SUN = r#"<path d="M5 12a5 5 0 0 1 10 0"/><path d="M2 15.500c1.300-1.200 2.700-1.200 4 0s2.700 1.200 4 0 2.700-1.200 4 0 2.700 1.200 4 0M10 2.500v2M3.700 5.200l1.300 1.300M16.300 5.200L15 6.500"/>"#;
        PICTURE = r#"<path d="M3 7V5.500A2.500 2.500 0 0 1 5.500 3H7M13 3h1.500A2.500 2.500 0 0 1 17 5.500V7M17 13v1.500a2.500 2.500 0 0 1-2.500 2.500H13M7 17H5.500A2.500 2.500 0 0 1 3 14.500V13M6 11c1.300-1.500 2.700-1.500 4 0s2.700 1.500 4 0"/>"#;
        DECK = r#"<path d="M6 4h8M4.500 7h11"/><rect x="3" y="10" width="14" height="7" rx="2.500"/>"#;
        LOCK = r#"<path d="M10 3c3 3.600 5 6.300 5 9a5 5 0 0 1-10 0c0-2.700 2-5.400 5-9z"/><path d="M10 11v2.500"/>"#;
        SLEEP = r#"<path d="M3 8c1.200-1.300 2.500-1.300 3.700 0s2.500 1.300 3.700 0 2.400-1.300 3.600 0 2 1.300 3 .4M5 13c1-1 2-1 3 0s2 1 3 0 2-1 3 0"/>"#;
        LEAVE = r#"<path d="M8 3.500H5.500A2.500 2.500 0 0 0 3 6v8a2.500 2.500 0 0 0 2.500 2.500H8M8 10h9M13.500 6.500L17 10l-3.500 3.500"/>"#;
        RESTART = r#"<path d="M16.500 10A6.500 6.500 0 1 1 14 4.900M14.500 1.800V5.300H11"/>"#;
        POWER = r#"<path d="M6 5a6.500 6.500 0 1 0 8 0M10 2.500V9"/>"#;
        RUN = r#"<path d="M4 5.500L8.500 10 4 14.500M10.500 15H16"/>"#;
        SUM = r#"<path d="M4 7.500h12M4 12.500h12"/>"#;
        WINDOW = r#"<rect x="3" y="4" width="14" height="12" rx="3"/><path d="M10 4v12"/>"#;
        COPY = r#"<rect x="3" y="3" width="10" height="10" rx="3"/><path d="M16 7.500c.600.500 1 1.200 1 2V14a3 3 0 0 1-3 3H9.500c-.800 0-1.500-.400-2-1"/>"#;
        CLOCK = r#"<circle cx="10" cy="10" r="7"/><path d="M10 6v4l2.500 2"/>"#;
        BELL = r#"<path d="M4 13.500c2-1.500 1-9.500 6-9.500s4 8 6 9.500c-2 1.200-3 0-4 0s-1 2.500-2 2.500-1-2.500-2-2.500-2 1.200-4 0z"/>"#;
        FIND = r#"<circle cx="9" cy="9" r="5.500"/><path d="M13.200 13.200L17 17"/>"#;
        WIFI = r#"<path d="M2.500 8a10.500 10.500 0 0 1 15 0M5.200 11a6.700 6.700 0 0 1 9.600 0M7.900 14a3 3 0 0 1 4.200 0"/><circle cx="10" cy="16.600" r=".6"/>"#;
        BLUETOOTH = r#"<path d="M5.500 6.500l9 7L10 17.500v-15l4.500 4-9 7"/>"#;
        CAPS = r#"<path d="M5 10.500L10 4l5 6.500h-3V13H8v-2.500z"/><path d="M7.500 16.500h5"/>"#;
        CHECK = r#"<path d="M4.500 10.500l3.500 3.500 7.500-8"/>"#;
        CHARGE = r#"<path d="M11 2.500L5.500 11H10l-1 6.500L14.500 9H10z"/>"#;
        FOLDER = r#"<path d="M2.500 6.500a2 2 0 0 1 2-2h3l2 2h6a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2h-11a2 2 0 0 1-2-2z"/>"#;
        FILE = r#"<path d="M5 2.500h6l4 4v11H5z"/><path d="M11 2.500v4h4"/>"#;
        PLAY = r#"<path d="M6.500 4.500v11l9-5.500z"/>"#;
        PAUSE = r#"<path d="M7 4.500v11M13 4.500v11"/>"#;
        PREVIOUS = r#"<path d="M15 5v10l-7-5zM5 5v10"/>"#;
        NEXT = r#"<path d="M5 5v10l7-5zM15 5v10"/>"#;
        SETTINGS = r#"<path d="M3 6h7M14 6h3M3 14h3M10 14h7"/><circle cx="12" cy="6" r="2"/><circle cx="8" cy="14" r="2"/>"#;
        // The screenshot tool.
        CROP = r#"<path d="M5 2.500V13a2 2 0 0 0 2 2h10.500M2.500 5H13a2 2 0 0 1 2 2v10.500"/>"#;
        PEN = r#"<path d="M3 17l1-4L13.500 3.500a2.100 2.100 0 0 1 3 3L7 16z"/><path d="M12 5l3 3"/>"#;
        ARROW = r#"<path d="M4 16L16 4M8 4h8v8"/>"#;
        BOX = r#"<rect x="3" y="4.500" width="14" height="11" rx="2.500"/>"#;
        MARKER = r#"<path d="M3 15c3-1 5-6 8-6s2 5 6 3"/><path d="M3 15c3-1 5-6 8-6s2 5 6 3" stroke-width="4.500" stroke-opacity=".35"/>"#;
        TEXT = r#"<path d="M4 5V3.500h12V5M10 3.500v13M7.500 16.500h5"/>"#;
        PIXELS = r#"<rect x="3" y="3" width="6" height="6" rx="1"/><rect x="11" y="11" width="6" height="6" rx="1"/><path d="M11 6h6M6 11v6"/>"#;
        UNDO = r#"<path d="M7 5L3.500 8.500 7 12"/><path d="M3.500 8.500h9a4 4 0 0 1 0 8H9"/>"#;
        REDO = r#"<path d="M13 5l3.500 3.500L13 12"/><path d="M16.500 8.500h-9a4 4 0 0 0 0 8H11"/>"#;
        SAVE = r#"<path d="M10 3v9M6 8.500l4 4 4-4"/><path d="M3.500 13.500v1A2.500 2.500 0 0 0 6 17h8a2.500 2.500 0 0 0 2.500-2.500v-1"/>"#;
        CLOSE = r#"<path d="M5 5l10 10M15 5L5 15"/>"#;
        // The tray's menus: into one, and back out.
        MORE = r#"<path d="M8 5l5 5-5 5"/>"#;
        BACK = r#"<path d="M12 5l-5 5 5 5"/>"#;
    }
}
