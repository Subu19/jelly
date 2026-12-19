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
//! - Colours follow the [`tone`]: call the functions while drawing, never
//!   keep what they return.
//! - The keys' place is one ring, [`focus_ring`]; what is chosen is one
//!   tint, [`chosen`]; under the pointer and pressed are [`lit`] and
//!   [`pressed`].

use std::sync::{
    OnceLock, RwLock,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

use gpui::{
    App, Div, FontFeatures, Hsla, IntoElement, Pixels, Rgba, SharedString, Styled, px, rgb, svg,
};
pub use jelly_core::config::Tone;
use jelly_core::config::Ui;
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
/// Something free-standing: a card of rows, a picture, the monitors'
/// canvas, a question.
pub const CARD_RADIUS: f32 = 14.0;
/// The new design's nest: a Settings-style sidebar, a bento tile, and a
/// row's highlight inside a card.
pub const SIDEBAR_RADIUS: f32 = 18.0;
pub const TILE_RADIUS: f32 = 22.0;
pub const ROW_HIGHLIGHT_RADIUS: f32 = nested(CARD_RADIUS, S1);

/// The user's density, as `f32` bits: how much every space of the scale is.
static SPACE: AtomicU32 = AtomicU32::new(0x3f80_0000);
/// The user's text size, as `f32` bits: how much every size of the type
/// scale is.
static TEXT: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// A space of the scale, [`S1`] to [`S6`], at the user's density. Use it
/// for every gap and padding: `.gap(sp(S2))`.
pub fn sp(space: f32) -> Pixels {
    px(spaced(space, f32::from_bits(SPACE.load(Ordering::Relaxed))))
}

/// A size of the type scale at the user's text size: `.text_size(tx(BODY))`.
pub fn tx(size: f32) -> Pixels {
    px(text_size(size))
}

/// [`tx`] as a number, for sizes worked out from it.
pub fn text_size(size: f32) -> f32 {
    spaced(size, f32::from_bits(TEXT.load(Ordering::Relaxed)))
}

/// A token at the user's scale, on whole pixels so text and edges stay
/// sharp; as designed at 1.
fn spaced(token: f32, scale: f32) -> f32 {
    if scale == 1.0 { token } else { (token * scale).round() }
}

/// The type scale. Body is what rows say. Big numbers ([`DISPLAY`],
/// [`HUGE`]) are always [`tabular`].
pub const HUGE: f32 = 64.0;
pub const DISPLAY: f32 = 38.0;
/// A page's title.
pub const TITLE: f32 = 26.0;
/// What is typed into a search.
pub const LARGE: f32 = 20.0;
/// A hero row's name, a dialog's title.
pub const HERO: f32 = 16.0;
pub const HEADLINE: f32 = 15.0;
pub const BODY: f32 = 14.0;
/// A section heading, a control's words.
pub const LABEL: f32 = 13.0;
pub const CAPTION: f32 = 12.0;

/// Icon sizes: beside a caption, beside body text, in a button.
pub const ICON_SMALL: f32 = 16.0;
pub const ICON: f32 = 18.0;
pub const ICON_LARGE: f32 = 20.0;

/// Dark or light: every colour below follows it. Set from the compositor's
/// state (see `Model::hear`), which reads `tone` from the config; a window
/// drawn before then is dark.
static LIGHT: AtomicBool = AtomicBool::new(false);
/// The user's accent, as `[r, g, b]` in one number, for the components.
static ACCENT: AtomicU32 = AtomicU32::new(0xf2a65a);

/// Changes the tone and the accent; true if either changed, and the windows
/// need drawing again.
pub fn set_tone(tone: Tone, [r, g, b]: [u8; 3]) -> bool {
    let light = LIGHT.swap(tone == Tone::Light, Ordering::Relaxed) != (tone == Tone::Light);
    let rgb = u32::from_be_bytes([0, r, g, b]);
    light | (ACCENT.swap(rgb, Ordering::Relaxed) != rgb)
}

/// Nothing can be seen: screens off, or locked (`State.unseen`).
static UNSEEN: AtomicBool = AtomicBool::new(false);

/// Wakes the threads parked in [`wait_seen`].
static SEEN: (std::sync::Mutex<()>, std::sync::Condvar) =
    (std::sync::Mutex::new(()), std::sync::Condvar::new());

/// Takes `State.unseen`; true if it changed and windows need drawing again.
pub fn set_unseen(unseen: bool) -> bool {
    let changed = UNSEEN.swap(unseen, Ordering::Relaxed) != unseen;
    if changed && !unseen {
        let _held = SEEN.0.lock();
        SEEN.1.notify_all();
    }
    changed
}

/// For a background thread: returns at once while the screens are on and
/// unlocked, else sleeps until they are.
pub fn wait_seen() {
    let mut held = SEEN.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while unseen() {
        held = SEEN.1.wait(held).unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

pub fn unseen() -> bool {
    UNSEEN.load(Ordering::Relaxed)
}

pub fn tone() -> Tone {
    if LIGHT.load(Ordering::Relaxed) { Tone::Light } else { Tone::Dark }
}

/// The user's accent: the chosen thing, a switch that is on, the main action.
pub fn accent() -> Hsla {
    let [_, r, g, b] = ACCENT.load(Ordering::Relaxed).to_be_bytes();
    color([r, g, b])
}

/// `dark` or `light`, by the tone now.
fn by_tone(dark: Hsla, light: Hsla) -> Hsla {
    match tone() {
        Tone::Dark => dark,
        Tone::Light => light,
    }
}

/// Words: the main ones.
pub fn ink() -> Hsla {
    by_tone(rgb(0xecf0ee).into(), rgb(0x1b1e24).into())
}

/// Words that say more about something: 3 : 1 on the brightest glass, and
/// 4.5 : 1 on a light card.
pub fn quiet() -> Hsla {
    by_tone(rgb(0xbac7c8).into(), rgb(0x4f5560).into())
}

/// What cannot be used now.
pub fn disabled() -> Hsla {
    ink().opacity(0.4)
}

/// Every flat control under the pointer, and under a press: one tint, so
/// the whole shell answers the same way. The shape is always the control's
/// own.
pub fn lit() -> Hsla {
    by_tone(gpui::white().opacity(0.1), gpui::black().opacity(0.06))
}

pub fn pressed() -> Hsla {
    by_tone(gpui::white().opacity(0.18), gpui::black().opacity(0.11))
}

/// What is chosen in a list, or open.
pub fn chosen(accent: Hsla) -> Hsla {
    accent.opacity(0.22)
}

/// The fill of a field, a track or a resting button.
pub fn well() -> Hsla {
    by_tone(gpui::white().opacity(0.1), Hsla::from(rgb(0x788296)).opacity(0.2))
}

/// A sidebar or card on a window's glass.
pub fn pane() -> Hsla {
    by_tone(gpui::white().opacity(0.06), gpui::white().opacity(0.55))
}

/// Where words are: a content card, near solid (design.md, "Solid content"),
/// or frosted when the user asks, so the window's glass shows through.
pub fn card_fill() -> Hsla {
    match FROSTED.load(Ordering::Relaxed) {
        false => by_tone(Hsla::from(rgb(0x202329)).opacity(0.92), gpui::white().opacity(0.82)),
        true => by_tone(gpui::white().opacity(0.07), gpui::white().opacity(0.45)),
    }
}

/// Cards are frosted, not near solid.
static FROSTED: AtomicBool = AtomicBool::new(false);

/// The line between groups, and between the rows of a card.
pub fn rule() -> Hsla {
    by_tone(gpui::white().opacity(0.08), gpui::black().opacity(0.07))
}

/// Where the keys are: one ring, the same everywhere.
pub fn focus_ring(el: Div, on: bool, accent: Hsla) -> Div {
    el.border_2().border_color(if on { accent.opacity(0.9) } else { gpui::transparent_black() })
}

/// The frost over a window's glass, so words read on any wallpaper: smoke
/// in the dark, mist in the light. Without the Liquid look no glass lies
/// behind the window, so it is the Solid panel's fill, opaque.
pub fn smoke() -> Hsla {
    match crate::ui::liquid() {
        true => {
            by_tone(Hsla::from(rgb(0x0f1113)).opacity(0.5), Hsla::from(rgb(0xf6f7fa)).opacity(0.72))
        }
        false => by_tone(rgb(0x0e161b).into(), rgb(0xedeff3).into()),
    }
}

pub fn faint() -> Hsla {
    ink().opacity(0.16)
}

/// Danger, in words: red text, never a red fill.
pub fn alarm() -> Hsla {
    by_tone(rgb(0xff5d6c).into(), rgb(0xd92d3f).into())
}

/// The accent as words: as it is on dark, deeper on light so it still
/// reads at 4.5 : 1.
pub fn accent_text(accent: Hsla) -> Hsla {
    by_tone(accent, Hsla { l: accent.l * 0.62, ..accent })
}

/// Words on a fill that stays dark in both tones (the screenshot tool's
/// labels over the frozen screen).
pub fn on_dark() -> Hsla {
    rgb(0xecf0ee).into()
}

/// Words that sit on the accent, or on any light fill: always dark.
pub fn on_accent() -> Hsla {
    rgb(0x2a1a0e).into()
}

/// The island's activities, one colour each, as on a phone: the screen is
/// seen, the microphone is on, another computer has the keys, and a level
/// that is live. Meanings only, never decoration.
pub fn recording() -> Hsla {
    rgb(0xff453a).into()
}

pub fn microphone() -> Hsla {
    rgb(0xff9f0a).into()
}

pub fn remote() -> Hsla {
    rgb(0x0a84ff).into()
}

pub fn live() -> Hsla {
    rgb(0x34c759).into()
}

/// Jelly's own palette: each page's colour in the sidebar and on tiles,
/// the one place colour means "which", and the accents to choose from.
/// Amber is the default accent.
pub const AMBER: [u8; 3] = [0xf2, 0xa6, 0x5a];
pub const ROSE: [u8; 3] = [0xef, 0x6f, 0x8a];
pub const LILAC: [u8; 3] = [0xa9, 0x8b, 0xf0];
pub const SKY: [u8; 3] = [0x5a, 0xa9, 0xf2];
pub const MINT: [u8; 3] = [0x52, 0xc7, 0xb0];
pub const LEAF: [u8; 3] = [0x7c, 0xc4, 0x6a];
pub const HONEY: [u8; 3] = [0xe3, 0xbd, 0x4e];
pub const SLATE: [u8; 3] = [0x8b, 0x96, 0xa3];
pub const PALETTE: [[u8; 3]; 8] = [AMBER, ROSE, LILAC, SKY, MINT, LEAF, HONEY, SLATE];

/// Jelly's own typeface, as [`choose_font`] found it.
static OWN_FONT: OnceLock<SharedString> = OnceLock::new();
/// The typeface in use: Jelly's own, or the user's.
static FONT: RwLock<Option<SharedString>> = RwLock::new(None);
/// Every font family installed, as GPUI found them at start.
static INSTALLED: OnceLock<Vec<String>> = OnceLock::new();
/// Fonts offered instead of Jelly's own, found when first asked.
static FONTS: OnceLock<Vec<String>> = OnceLock::new();

/// Sans fonts with real weights worth offering, where installed.
const OFFERED: &[&str] = &[
    "Inter",
    "Noto Sans",
    "Cantarell",
    "Roboto",
    "Ubuntu",
    "Fira Sans",
    "Open Sans",
    "Source Sans 3",
    "IBM Plex Sans",
    "Lato",
    "DejaVu Sans",
];

/// Picks the shell's typeface once, at start: Inter where it is installed,
/// else a common sans with real weights. GPUI's own default on Linux is
/// IBM Plex Sans, and where that is missing its stand-in draws every
/// weight as regular, so titles would not stand out. Also finds the fonts
/// the user may choose instead.
pub fn choose_font(cx: &App) {
    let installed = cx.text_system().all_font_names();
    let has = |name: &str| installed.iter().any(|font| font == name);
    let chosen = ["Inter", "Noto Sans", "DejaVu Sans"].into_iter().find(|name| has(name));
    let _ = OWN_FONT.set(chosen.unwrap_or(".SystemUIFont").into());
    let _ = INSTALLED.set(installed);
}

fn installed() -> &'static [String] {
    INSTALLED.get().map_or(&[], Vec::as_slice)
}

/// Fonts offered instead of Jelly's own, where installed: the system's
/// sans first. Asked of fontconfig only once Settings shows them.
pub fn fonts() -> &'static [String] {
    FONTS.get_or_init(|| {
        let has = |name: &str| installed().iter().any(|font| font == name);
        let system = std::process::Command::new("fc-match")
            .args(["-f", "%{family[0]}", "sans-serif"])
            .output()
            .ok()
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .filter(|name| has(name));
        let mut fonts: Vec<String> = system.into_iter().collect();
        for name in OFFERED.iter().filter(|name| has(name)) {
            if !fonts.iter().any(|f| f == name) {
                fonts.push(name.to_string());
            }
        }
        fonts
    })
}

/// The typeface every window's root sets, with `.font_family(font())`.
pub fn font() -> SharedString {
    let own = || OWN_FONT.get().cloned().unwrap_or_else(|| ".SystemUIFont".into());
    FONT.read().ok().and_then(|font| font.clone()).unwrap_or_else(own)
}

/// Takes the user's text size, density, font and motion; true if the
/// windows need drawing again. A font not installed is Jelly's own.
pub fn set_ui(ui: &Ui) -> bool {
    jelly_core::spring::set_motion(ui.motion, ui.reduce_motion);
    let text = ui.text.scale().to_bits();
    let space = ui.density.scale().to_bits();
    let font = Some(ui.font.clone()).filter(|f| installed().contains(f)).map(SharedString::from);
    let changed = TEXT.swap(text, Ordering::Relaxed) != text;
    let changed = SPACE.swap(space, Ordering::Relaxed) != space || changed;
    let frosted = ui.cards == jelly_core::config::Cards::Frosted;
    let changed = FROSTED.swap(frosted, Ordering::Relaxed) != frosted || changed;
    let Ok(mut now) = FONT.write() else { return changed };
    let changed = *now != font || changed;
    *now = font;
    changed
}

/// Digits all as wide, so a counting number does not shake.
pub fn tabular() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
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
        // Solid, as media controls are everywhere else.
        PLAY = r#"<path d="M6.500 4.500v11l9-5.500z" fill="black"/>"#;
        PAUSE = r#"<rect x="5.500" y="4.500" width="3" height="11" rx="1" fill="black"/><rect x="11.500" y="4.500" width="3" height="11" rx="1" fill="black"/>"#;
        PREVIOUS = r#"<path d="M17 6v8l-6.500-4zM10 6v8L3.500 10z" fill="black"/>"#;
        NEXT = r#"<path d="M3 6v8l6.500-4zM10 6v8l6.500-4z" fill="black"/>"#;
        KEYBOARD = r#"<rect x="2.500" y="5" width="15" height="10" rx="2.500"/><path d="M7 12h6M6 8.500h0M10 8.500h0M14 8.500h0"/>"#;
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
        // Round buttons and the sidebar of the new design.
        PLUS = r#"<path d="M10 4.500v11M4.500 10h11"/>"#;
        MINUS = r#"<path d="M4.500 10h11"/>"#;
        HOME = r#"<path d="M3.500 9L10 3.500 16.500 9v6.500a1.500 1.500 0 0 1-1.500 1.500H5a1.500 1.500 0 0 1-1.500-1.500z"/>"#;
        GRID = r#"<rect x="3.500" y="3.500" width="5" height="5" rx="1.200"/><rect x="11.500" y="3.500" width="5" height="5" rx="1.200"/><rect x="3.500" y="11.500" width="5" height="5" rx="1.200"/><rect x="11.500" y="11.500" width="5" height="5" rx="1.200"/>"#;
        SCREEN = r#"<rect x="2.500" y="3.500" width="15" height="10" rx="2"/><path d="M7 16.500h6"/>"#;
        INFO = r#"<circle cx="10" cy="10" r="7"/><path d="M10 9v4.500"/><circle cx="10" cy="6.500" r=".6"/>"#;
        SAVED = r#"<path d="M5.500 3h9v14L10 13.500 5.500 17z"/>"#;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_opaque_without_liquid_glass_behind_it() {
        let was = crate::ui::liquid();
        crate::ui::set_lenses(false);
        assert_eq!(smoke().a, 1.0, "Solid and Minimal: nothing shows through");
        crate::ui::set_lenses(true);
        assert!(smoke().a < 1.0, "Liquid: the glass shows");
        crate::ui::set_lenses(was);
    }

    #[test]
    fn tokens_are_as_designed_until_the_user_scales_them() {
        for token in [S1, S2, S3, S4, S5, S6, CAPTION, LABEL, BODY, HERO, TITLE, DISPLAY, HUGE] {
            assert_eq!(spaced(token, 1.0), token);
        }
        assert_eq!(spaced(BODY, 1.1), 15.0, "larger, on a whole pixel");
        assert_eq!(spaced(S4, 0.75), 12.0, "compact");
        assert_eq!(spaced(HUGE, 0.92), 59.0);
        // Within reach: never so small that words or gaps go, nor so large
        // that a row of fixed height cannot hold them.
        use jelly_core::config::{Density, TextSize};
        for size in [TextSize::Smaller, TextSize::Default, TextSize::Larger] {
            assert!((0.9..=1.1).contains(&size.scale()), "{size:?}");
            assert!(spaced(CAPTION, size.scale()) >= 11.0);
        }
        for density in [Density::Compact, Density::Comfortable] {
            assert!(spaced(S1, density.scale()) >= 3.0, "{density:?}");
        }
    }

    #[test]
    fn the_tone_flips_every_colour_and_says_when_it_changed() {
        let dark = ink();
        assert!(set_tone(Tone::Light, AMBER));
        assert!(!set_tone(Tone::Light, AMBER));
        assert_ne!(ink(), dark);
        assert_eq!(accent(), color(AMBER));
        assert!(set_tone(Tone::Dark, AMBER));
        assert_eq!(ink(), dark);
        assert!(set_tone(Tone::Dark, ROSE));
        set_tone(Tone::Dark, AMBER);
    }
}
