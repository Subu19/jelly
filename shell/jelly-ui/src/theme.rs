//! Colors, sizes and icons: one design for the whole shell. The glass itself
//! comes from the compositor, and the sizes both draw with come from
//! `jelly_core::theme`.
//!
//! The rules:
//! - Every space is on a 4 px grid: [`S1`] to [`S6`].
//! - A rounded thing whose corners sit in another's corners takes
//!   [`nested`]: the outer radius less the inset, never larger, never sharp.
//!   So a panel (26) holds its rows at 12 px (14).
//! - Something free-standing is a [`CARD_RADIUS`] or, if it is a control (a button,
//!   switch, field, slider or choice), a capsule.
//! - Words on glass are never thin, and never fainter than [`quiet`].
//! - Colours follow the [`tone`]: call the functions while drawing, never
//!   keep what they return.
//! - The keys' place is one ring ([`ring_edge`]); what is chosen is one
//!   tint, [`chosen`]; under the pointer and pressed are [`lit`] and
//!   [`pressed`].
//! - Every colour and shadow is made here or in `ui`: `dev/check` refuses
//!   one typed into a screen.

use std::sync::{
    OnceLock, RwLock,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

use gpui::{
    App, BoxShadow, FontFeatures, Hsla, IntoElement, Pixels, Rgba, SharedString, Styled, px, rgb,
    svg,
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

/// Heights of controls (docs/design.md, "Shapes"): a capsule in a toolbar,
/// a field, one inline, and the smaller rounds beside a sidebar's rows, in
/// the tab strip and on a notice.
pub const CONTROL: f32 = 40.0;
pub const FIELD_HEIGHT: f32 = CONTROL;
/// The large height: a field the keys type into now, a tab bar.
pub const CONTROL_LARGE: f32 = 44.0;
pub const INLINE: f32 = 32.0;
pub const TAB_ROUND: f32 = 34.0;
pub const SMALL: f32 = 28.0;

/// Small corners: a meter's tick, a bar or a marked word, a field laid over
/// a name, a title under the pointer, and the little pictures of the desktop.
pub const TICK_RADIUS: f32 = 1.0;
pub const BAR_RADIUS: f32 = 4.0;
pub const NAME_RADIUS: f32 = 6.0;
pub const TITLE_RADIUS: f32 = 8.0;
pub const SKETCH_INNER_RADIUS: f32 = 7.0;
pub const SKETCH_RADIUS: f32 = 10.0;

fn white(alpha: f32) -> Hsla {
    gpui::white().opacity(alpha)
}

fn black(alpha: f32) -> Hsla {
    gpui::black().opacity(alpha)
}

fn light() -> bool {
    tone() == Tone::Light
}

/// White at its fullest: a glyph or words on a colour, a knob or a bead.
pub fn pure_white() -> Hsla {
    gpui::white()
}

/// Words on a white knob or pill: dark in either tone.
pub fn on_white() -> Hsla {
    rgb(0x1b1e24).into()
}

/// Words a step back from [`ink`]: a section's heading, a resting level.
pub fn soft_ink() -> Hsla {
    ink().opacity(0.8)
}

/// The words of what is not chosen, beside what is.
pub fn unchosen() -> Hsla {
    ink().opacity(0.6)
}

/// A signal's bar that is not reached.
pub fn unlit() -> Hsla {
    ink().opacity(0.3)
}

// The drawn imitation of glass, `ui::glass`.

pub fn glass_fill() -> Hsla {
    glass_fill_lit(0.0)
}

/// [`glass_fill`] with `more` light: under the pointer, or pressed.
pub fn glass_fill_lit(more: f32) -> Hsla {
    by_tone(white(0.12 + more), white(0.74 + more))
}

/// Edge and shadow of the compositor's lens (`Material::Control`), measured
/// from it: light all round the edge, most at the foot, where it shines in.
/// The lens is the model: change it there first, then these to match. The
/// session test `drawn_glass_looks_like_the_real_one` holds them together.
pub fn glass_shadows() -> Vec<BoxShadow> {
    let shade =
        |y: f32, blur: f32, colour| BoxShadow::new(px(0.0), px(y), colour).blur_radius(px(blur));
    if light() {
        return vec![
            shade(0.0, 0.0, black(0.05)).spread_radius(px(1.0)).inset(),
            shade(4.0, 9.0, black(0.07)).inset(),
            shade(3.0, 8.0, black(0.11)),
        ];
    }
    vec![
        shade(0.0, 0.0, white(0.05)).spread_radius(px(1.0)).inset(),
        shade(1.0, 0.0, white(0.06)).inset(),
        BoxShadow::new(px(-0.7), px(-1.0), white(0.13)).inset(),
        BoxShadow::new(px(-2.0), px(-3.0), white(0.15)).blur_radius(px(7.0)).inset(),
        shade(3.0, 8.0, black(0.14)),
    ]
}

/// The faint fill of a control under a real lens, which has its own rim.
pub fn under_lens() -> f32 {
    if light() { 0.16 } else { 0.08 }
}

/// [`under_lens`] with `more` light: under the pointer, or pressed.
pub fn lens_fill(more: f32) -> Hsla {
    white(under_lens() + more)
}

/// A sidebar's fill, on a window's glass.
pub fn sidebar_fill() -> Hsla {
    by_tone(white(0.06), white(0.55))
}

/// The Panel's rim as the shell draws it, on a sidebar and a popover.
pub fn panel_rim() -> Vec<BoxShadow> {
    let rim = if light() { 0.85 } else { 0.22 };
    vec![
        BoxShadow::new(px(0.0), px(1.0), white(rim)).inset(),
        BoxShadow::new(px(0.0), px(0.0), white(rim * 0.35)).spread_radius(px(1.0)).inset(),
    ]
}

/// A card floating over other things (a popover with no glass behind it, a
/// dialog): nearly solid, so they never show through it.
pub fn float_fill() -> Hsla {
    by_tone(rgb(0x202329).into(), white(0.97))
}

/// The dimming behind a dialog inside a window.
pub fn scrim() -> Hsla {
    by_tone(black(0.4), black(0.18))
}

/// A switch's track when off.
pub fn switch_off() -> Hsla {
    by_tone(well(), Hsla::from(rgb(0x788296)).opacity(0.28))
}

/// A slider's track.
pub fn slider_track() -> Hsla {
    by_tone(well(), Hsla::from(rgb(0x788296)).opacity(0.25))
}

/// A knob, a bead or a pill in motion with no lens on it: its drawn glass.
pub fn knob_moving() -> f32 {
    if light() { 0.55 } else { 0.38 }
}

pub fn bead_moving() -> f32 {
    if light() { 0.4 } else { 0.18 }
}

pub fn pill_moving() -> f32 {
    if light() { 0.6 } else { 0.25 }
}

/// The edge of a white knob or bead: on a white card its shadow alone does
/// not show it.
fn knob_edge() -> BoxShadow {
    BoxShadow::new(px(0.0), px(0.0), black(if light() { 0.24 } else { 0.0 }))
        .spread_radius(px(0.75))
}

pub fn knob_shadows() -> Vec<BoxShadow> {
    vec![
        knob_edge(),
        BoxShadow::new(px(0.0), px(2.0), black(0.2)).blur_radius(px(5.0)),
        BoxShadow::new(px(0.0), px(1.0), pure_white()).inset(),
    ]
}

pub fn bead_shadows() -> Vec<BoxShadow> {
    vec![knob_edge(), BoxShadow::new(px(0.0), px(2.0), black(0.2)).blur_radius(px(6.0))]
}

/// The shadow of a chosen pill, and of a sheet of paper.
pub fn pill_shadows() -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.0), px(1.0), black(0.12)).blur_radius(px(3.0))]
}

/// The primary button's rim and coloured drop.
pub fn accent_shadows(accent: Hsla) -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.0), px(1.5), white(0.5)).inset(),
        BoxShadow::new(px(0.0), px(6.0), accent.opacity(0.38)).blur_radius(px(16.0)),
    ]
}

/// The accent button, held or lit under the pointer by `lit` (0 to 1).
pub fn accent_fill(accent: Hsla, held: bool, lit: f32) -> Hsla {
    accent.opacity(if held { 0.8 } else { 1.0 - 0.08 * lit })
}

/// The fill of a field that is typed into.
pub fn field_fill() -> Hsla {
    by_tone(well(), white(0.75))
}

/// In the light a white field needs its edge, or it melts into the glass.
pub fn search_shadows() -> Vec<BoxShadow> {
    by_light(vec![BoxShadow::new(px(0.0), px(1.0), black(0.05)).blur_radius(px(3.0))])
}

pub fn typing_shadows() -> Vec<BoxShadow> {
    by_light(vec![BoxShadow::new(px(0.0), px(1.0), black(0.1)).blur_radius(px(6.0))])
}

fn by_light(shadows: Vec<BoxShadow>) -> Vec<BoxShadow> {
    if light() { shadows } else { Vec::new() }
}

/// The shadow of the chosen row's white pill, in the light.
pub fn raised_shadows() -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.0), px(2.0), black(0.08)).blur_radius(px(8.0))]
}

/// The light in the chosen row's pill of glass, in the dark.
pub fn raised_glass() -> Hsla {
    white(0.16)
}

// Files.

/// What a drag is over: a place or a tab, and (stronger) a file's folder.
pub fn drop_tint(accent: Hsla) -> Hsla {
    accent.opacity(0.35)
}

pub fn drop_tint_item(accent: Hsla) -> Hsla {
    accent.opacity(0.4)
}

/// The edge of the pane that has the keys, when there are two.
pub fn split_edge(accent: Hsla) -> Hsla {
    accent.opacity(0.45)
}

/// The box dragged round files.
pub fn band_fill(accent: Hsla) -> Hsla {
    accent.opacity(0.14)
}

pub fn band_edge(accent: Hsla) -> Hsla {
    accent.opacity(0.6)
}

/// The part of a name that typing would replace.
pub fn selection(accent: Hsla, typing: bool) -> Hsla {
    accent.opacity(if typing { 0.45 } else { 0.2 })
}

// Settings' little pictures of the desktop: the same in either tone.

/// Where a wallpaper has no picture yet.
pub fn sketch_wall() -> Hsla {
    accent().opacity(0.35)
}

/// The Liquid pill in the picture of a look, and in the overview's tile.
pub fn sketch_glass() -> Hsla {
    white(0.4)
}

pub fn sketch_glass_small() -> Hsla {
    white(0.45)
}

pub fn sketch_solid() -> Hsla {
    rgb(0x2a2d33).into()
}

pub fn sketch_solid_edge() -> Hsla {
    white(0.25)
}

pub fn sketch_minimal_edge() -> Hsla {
    white(0.85)
}

pub fn sketch_window() -> Hsla {
    rgb(0x202329).into()
}

/// The edge of a window or a monitor in a picture.
pub fn sketch_edge() -> Hsla {
    white(0.3)
}

/// The monitor chosen on the canvas of displays.
pub fn monitor_chosen(accent: Hsla) -> Hsla {
    accent.opacity(0.32)
}

/// The screenshot tool, over the frozen screen.
pub mod shot {
    use gpui::Hsla;

    use super::{black, white};

    /// The pen's colours, red first.
    pub const COLOURS: [u32; 5] = [0xff5d6c, 0xffc94d, 0x5be3a8, 0x5ab0ff, 0xf4f6f5];

    /// Around the part, `shown` 0 to 1 as it fades in.
    pub fn shade(shown: f32) -> Hsla {
        black(0.45 * shown)
    }

    /// The outline of what is being blocked out.
    pub fn block_edge() -> Hsla {
        white(0.8)
    }

    /// The chosen part's outline, its handles and the flash of taking it.
    pub fn edge(shown: f32) -> Hsla {
        white(0.92 * shown)
    }

    pub fn handle(shown: f32) -> Hsla {
        white(shown)
    }

    /// Behind the part's size, and behind the words that say what to do.
    pub fn size_fill(shown: f32) -> Hsla {
        black(0.55 * shown)
    }

    pub fn hint_fill(shown: f32) -> Hsla {
        black(0.5 * shown)
    }

    /// The tool in hand, and the ring round the colour in hand.
    pub fn tool_on() -> Hsla {
        white(0.2)
    }

    pub fn dot_ring() -> Hsla {
        white(0.9)
    }

    /// The highlighter's see-through, and the line under words being typed.
    pub fn marker(colour: Hsla) -> Hsla {
        colour.opacity(0.4)
    }

    pub fn underline(colour: Hsla) -> Hsla {
        colour.opacity(0.6)
    }
}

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

/// The accent as it was given.
pub(crate) fn accent_rgb() -> [u8; 3] {
    let [_, r, g, b] = ACCENT.load(Ordering::Relaxed).to_be_bytes();
    [r, g, b]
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

/// Where words are: a content card, near solid (design.md, "Solid content"),
/// or, as the user slides it clear, see-through so the window's glass shows.
pub fn card_fill() -> Hsla {
    let solid = by_tone(Hsla::from(rgb(0x202329)).opacity(0.92), gpui::white().opacity(0.82));
    let clear = by_tone(gpui::white().opacity(0.07), gpui::white().opacity(0.45));
    let t = f32::from_bits(CLEAR.load(Ordering::Relaxed)).clamp(0.0, 1.0);
    let (a, b) = (Rgba::from(solid), Rgba::from(clear));
    let mix = |from: f32, to: f32| from + (to - from) * t;
    Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: mix(a.a, b.a) }.into()
}

/// How clear cards are: 0 solid to 1 clear, as f32 bits.
static CLEAR: AtomicU32 = AtomicU32::new(0);

/// The line between groups, and between the rows of a card.
pub fn rule() -> Hsla {
    by_tone(gpui::white().opacity(0.08), gpui::black().opacity(0.07))
}

/// Where the keys are: one ring, the same everywhere.
pub fn ring_edge(accent: Hsla) -> Hsla {
    accent.opacity(0.9)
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
    // fontconfig is asked once, on a thread, so Settings never waits for it.
    std::thread::spawn(ask_fontconfig);
}

fn installed() -> &'static [String] {
    INSTALLED.get().map_or(&[], Vec::as_slice)
}

/// Fonts offered instead of Jelly's own, where installed: the system's
/// sans first. Until the thread from [`choose_font`] has asked fontconfig, the ones
/// offered that are installed: never waits.
pub fn fonts() -> &'static [String] {
    static FOUND: OnceLock<Vec<String>> = OnceLock::new();
    FONTS.get().unwrap_or_else(|| FOUND.get_or_init(|| offered(None)))
}

/// The system's sans first, then the ones offered, where installed.
fn offered(system: Option<String>) -> Vec<String> {
    let has = |name: &str| installed().iter().any(|font| font == name);
    let mut fonts: Vec<String> = system.filter(|name| has(name)).into_iter().collect();
    for name in OFFERED.iter().filter(|name| has(name)) {
        if !fonts.iter().any(|f| f == name) {
            fonts.push(name.to_string());
        }
    }
    fonts
}

fn ask_fontconfig() {
    let system = std::process::Command::new("fc-match")
        .args(["-f", "%{family[0]}", "sans-serif"])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok());
    let _ = FONTS.set(offered(system));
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
    let clear = ui.clear().to_bits();
    let changed = CLEAR.swap(clear, Ordering::Relaxed) != clear || changed;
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

/// Icons from Phosphor (phosphoricons.com, MIT; the licence is in
/// `shell/jelly-ui/PHOSPHOR-LICENSE`), Regular weight on Phosphor's 256 square.
/// Each is one filled shape, so `icon()` tints it like text.
pub mod icons {
    #[macro_export]
    macro_rules! phosphor {
        ($($name:ident = $body:literal;)*) => {
            $(pub const $name: &[u8] = concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="black">"#,
                $body, "</svg>"
            ).as_bytes();)*
        };
    }
    phosphor! {
        SPEAKER = r#"<path d="M155.51,24.81a8,8,0,0,0-8.42.88L77.25,80H32A16,16,0,0,0,16,96v64a16,16,0,0,0,16,16H77.25l69.84,54.31A8,8,0,0,0,160,224V32A8,8,0,0,0,155.51,24.81ZM32,96H72v64H32ZM144,207.64,88,164.09V91.91l56-43.55Zm54-106.08a40,40,0,0,1,0,52.88,8,8,0,0,1-12-10.58,24,24,0,0,0,0-31.72,8,8,0,0,1,12-10.58ZM248,128a79.9,79.9,0,0,1-20.37,53.34,8,8,0,0,1-11.92-10.67,64,64,0,0,0,0-85.33,8,8,0,1,1,11.92-10.67A79.83,79.83,0,0,1,248,128Z"/>"#; // speaker-high
        MUTED = r#"<path d="M53.92,34.62A8,8,0,1,0,42.08,45.38L73.55,80H32A16,16,0,0,0,16,96v64a16,16,0,0,0,16,16H77.25l69.84,54.31A8,8,0,0,0,160,224V175.09l42.08,46.29a8,8,0,1,0,11.84-10.76ZM32,96H72v64H32ZM144,207.64,88,164.09V95.89l56,61.6Zm42-63.77a24,24,0,0,0,0-31.72,8,8,0,1,1,12-10.57,40,40,0,0,1,0,52.88,8,8,0,0,1-12-10.59Zm-80.16-76a8,8,0,0,1,1.4-11.23l39.85-31A8,8,0,0,1,160,32v74.83a8,8,0,0,1-16,0V48.36l-26.94,21A8,8,0,0,1,105.84,67.91ZM248,128a79.9,79.9,0,0,1-20.37,53.34,8,8,0,0,1-11.92-10.67,64,64,0,0,0,0-85.33,8,8,0,1,1,11.92-10.67A79.83,79.83,0,0,1,248,128Z"/>"#; // speaker-slash
        MIC = r#"<path d="M128,176a48.05,48.05,0,0,0,48-48V64a48,48,0,0,0-96,0v64A48.05,48.05,0,0,0,128,176ZM96,64a32,32,0,0,1,64,0v64a32,32,0,0,1-64,0Zm40,143.6V240a8,8,0,0,1-16,0V207.6A80.11,80.11,0,0,1,48,128a8,8,0,0,1,16,0,64,64,0,0,0,128,0,8,8,0,0,1,16,0A80.11,80.11,0,0,1,136,207.6Z"/>"#; // microphone
        MIC_OFF = r#"<path d="M213.92,218.62l-160-176A8,8,0,0,0,42.08,53.38L80,95.09V128a48,48,0,0,0,69.11,43.12l11.1,12.2A63.41,63.41,0,0,1,128,192a64.07,64.07,0,0,1-64-64,8,8,0,0,0-16,0,80.11,80.11,0,0,0,72,79.6V240a8,8,0,0,0,16,0V207.59a78.83,78.83,0,0,0,35.16-12.22l30.92,34a8,8,0,1,0,11.84-10.76ZM128,160a32,32,0,0,1-32-32V112.69l41.66,45.82A32,32,0,0,1,128,160Zm57.52-3.91A63.32,63.32,0,0,0,192,128a8,8,0,0,1,16,0,79.16,79.16,0,0,1-8.11,35.12,8,8,0,0,1-7.19,4.49,7.88,7.88,0,0,1-3.51-.82A8,8,0,0,1,185.52,156.09ZM84,44.87A48,48,0,0,1,176,64v64a49.19,49.19,0,0,1-.26,5,8,8,0,0,1-8,7.17,8.13,8.13,0,0,1-.84,0,8,8,0,0,1-7.12-8.79c.11-1.1.17-2.24.17-3.36V64A32,32,0,0,0,98.64,51.25,8,8,0,1,1,84,44.87Z"/>"#; // microphone-slash
        SUN = r#"<path d="M120,40V16a8,8,0,0,1,16,0V40a8,8,0,0,1-16,0Zm72,88a64,64,0,1,1-64-64A64.07,64.07,0,0,1,192,128Zm-16,0a48,48,0,1,0-48,48A48.05,48.05,0,0,0,176,128ZM58.34,69.66A8,8,0,0,0,69.66,58.34l-16-16A8,8,0,0,0,42.34,53.66Zm0,116.68-16,16a8,8,0,0,0,11.32,11.32l16-16a8,8,0,0,0-11.32-11.32ZM192,72a8,8,0,0,0,5.66-2.34l16-16a8,8,0,0,0-11.32-11.32l-16,16A8,8,0,0,0,192,72Zm5.66,114.34a8,8,0,0,0-11.32,11.32l16,16a8,8,0,0,0,11.32-11.32ZM48,128a8,8,0,0,0-8-8H16a8,8,0,0,0,0,16H40A8,8,0,0,0,48,128Zm80,80a8,8,0,0,0-8,8v24a8,8,0,0,0,16,0V216A8,8,0,0,0,128,208Zm112-88H216a8,8,0,0,0,0,16h24a8,8,0,0,0,0-16Z"/>"#; // sun
        PICTURE = r#"<path d="M216,40H40A16,16,0,0,0,24,56V200a16,16,0,0,0,16,16H216a16,16,0,0,0,16-16V56A16,16,0,0,0,216,40Zm0,16V158.75l-26.07-26.06a16,16,0,0,0-22.63,0l-20,20-44-44a16,16,0,0,0-22.62,0L40,149.37V56ZM40,172l52-52,80,80H40Zm176,28H194.63l-36-36,20-20L216,181.38V200ZM144,100a12,12,0,1,1,12,12A12,12,0,0,1,144,100Z"/>"#; // image
        DECK = r#"<path d="M184,72H40A16,16,0,0,0,24,88V200a16,16,0,0,0,16,16H184a16,16,0,0,0,16-16V88A16,16,0,0,0,184,72Zm0,128H40V88H184V200ZM232,56V176a8,8,0,0,1-16,0V56H64a8,8,0,0,1,0-16H216A16,16,0,0,1,232,56Z"/>"#; // cards
        LOCK = r#"<path d="M208,80H176V56a48,48,0,0,0-96,0V80H48A16,16,0,0,0,32,96V208a16,16,0,0,0,16,16H208a16,16,0,0,0,16-16V96A16,16,0,0,0,208,80ZM96,56a32,32,0,0,1,64,0V80H96ZM208,208H48V96H208V208Zm-68-56a12,12,0,1,1-12-12A12,12,0,0,1,140,152Z"/>"#; // lock
        SLEEP = r#"<path d="M233.54,142.23a8,8,0,0,0-8-2,88.08,88.08,0,0,1-109.8-109.8,8,8,0,0,0-10-10,104.84,104.84,0,0,0-52.91,37A104,104,0,0,0,136,224a103.09,103.09,0,0,0,62.52-20.88,104.84,104.84,0,0,0,37-52.91A8,8,0,0,0,233.54,142.23ZM188.9,190.34A88,88,0,0,1,65.66,67.11a89,89,0,0,1,31.4-26A106,106,0,0,0,96,56,104.11,104.11,0,0,0,200,160a106,106,0,0,0,14.92-1.06A89,89,0,0,1,188.9,190.34Z"/>"#; // moon
        LEAVE = r#"<path d="M120,216a8,8,0,0,1-8,8H48a8,8,0,0,1-8-8V40a8,8,0,0,1,8-8h64a8,8,0,0,1,0,16H56V208h56A8,8,0,0,1,120,216Zm109.66-93.66-40-40a8,8,0,0,0-11.32,11.32L204.69,120H112a8,8,0,0,0,0,16h92.69l-26.35,26.34a8,8,0,0,0,11.32,11.32l40-40A8,8,0,0,0,229.66,122.34Z"/>"#; // sign-out
        RESTART = r#"<path d="M240,56v48a8,8,0,0,1-8,8H184a8,8,0,0,1,0-16H211.4L184.81,71.64l-.25-.24a80,80,0,1,0-1.67,114.78,8,8,0,0,1,11,11.63A95.44,95.44,0,0,1,128,224h-1.32A96,96,0,1,1,195.75,60L224,85.8V56a8,8,0,1,1,16,0Z"/>"#; // arrow-clockwise
        TIMER = r#"<path d="M128,40a96,96,0,1,0,96,96A96.11,96.11,0,0,0,128,40Zm0,176a80,80,0,1,1,80-80A80.09,80.09,0,0,1,128,216ZM173.66,90.34a8,8,0,0,1,0,11.32l-40,40a8,8,0,0,1-11.32-11.32l40-40A8,8,0,0,1,173.66,90.34ZM96,16a8,8,0,0,1,8-8h48a8,8,0,0,1,0,16H104A8,8,0,0,1,96,16Z"/>"#; // timer
        SEND = r#"<path d="M227.32,28.68a16,16,0,0,0-15.66-4.08l-.15,0L19.57,82.84a16,16,0,0,0-2.49,29.8L102,154l41.3,84.87A15.86,15.86,0,0,0,157.74,248q.69,0,1.38-.06a15.88,15.88,0,0,0,14-11.51l58.2-191.94c0-.05,0-.1,0-.15A16,16,0,0,0,227.32,28.68ZM157.83,231.85l-.05.14,0-.07-40.06-82.3,48-48a8,8,0,0,0-11.31-11.31l-48,48L24.08,98.25l-.07,0,.14,0L216,40Z"/>"#; // paper-plane-tilt
        PHONE = r#"<path d="M176,16H80A24,24,0,0,0,56,40V216a24,24,0,0,0,24,24h96a24,24,0,0,0,24-24V40A24,24,0,0,0,176,16ZM72,64H184V192H72Zm8-32h96a8,8,0,0,1,8,8v8H72V40A8,8,0,0,1,80,32Zm96,192H80a8,8,0,0,1-8-8v-8H184v8A8,8,0,0,1,176,224Z"/>"#; // device-mobile
        LAPTOP = r#"<path d="M232,168h-8V72a24,24,0,0,0-24-24H56A24,24,0,0,0,32,72v96H24a8,8,0,0,0-8,8v16a24,24,0,0,0,24,24H216a24,24,0,0,0,24-24V176A8,8,0,0,0,232,168ZM48,72a8,8,0,0,1,8-8H200a8,8,0,0,1,8,8v96H48ZM224,192a8,8,0,0,1-8,8H40a8,8,0,0,1-8-8v-8H224ZM152,88a8,8,0,0,1-8,8H112a8,8,0,0,1,0-16h32A8,8,0,0,1,152,88Z"/>"#; // laptop
        CAMERA = r#"<path d="M251.77,73a8,8,0,0,0-8.21.39L208,97.05V72a16,16,0,0,0-16-16H32A16,16,0,0,0,16,72V184a16,16,0,0,0,16,16H192a16,16,0,0,0,16-16V159l35.56,23.71A8,8,0,0,0,248,184a8,8,0,0,0,8-8V80A8,8,0,0,0,251.77,73ZM192,184H32V72H192V184Zm48-22.95-32-21.33V116.28L240,95Z"/>"#; // video-camera
        HEADPHONES = r#"<path d="M201.89,54.66A103.43,103.43,0,0,0,128.79,24H128A104,104,0,0,0,24,128v56a24,24,0,0,0,24,24H64a24,24,0,0,0,24-24V144a24,24,0,0,0-24-24H40.36A88,88,0,0,1,128,40h.67a87.71,87.71,0,0,1,87,80H192a24,24,0,0,0-24,24v40a24,24,0,0,0,24,24h16a24,24,0,0,0,24-24V128A103.41,103.41,0,0,0,201.89,54.66ZM64,136a8,8,0,0,1,8,8v40a8,8,0,0,1-8,8H48a8,8,0,0,1-8-8V136Zm152,48a8,8,0,0,1-8,8H192a8,8,0,0,1-8-8V144a8,8,0,0,1,8-8h24Z"/>"#; // headphones
        TRAY = r#"<path d="M208,32H48A16,16,0,0,0,32,48V208a16,16,0,0,0,16,16H208a16,16,0,0,0,16-16V48A16,16,0,0,0,208,32Zm0,16V152h-28.7A15.86,15.86,0,0,0,168,156.69L148.69,176H107.31L88,156.69A15.86,15.86,0,0,0,76.69,152H48V48Zm0,160H48V168H76.69L96,187.31A15.86,15.86,0,0,0,107.31,192h41.38A15.86,15.86,0,0,0,160,187.31L179.31,168H208v40Z"/>"#; // tray
        POWER = r#"<path d="M120,128V48a8,8,0,0,1,16,0v80a8,8,0,0,1-16,0Zm60.37-78.7a8,8,0,0,0-8.74,13.4C194.74,77.77,208,101.57,208,128a80,80,0,0,1-160,0c0-26.43,13.26-50.23,36.37-65.3a8,8,0,0,0-8.74-13.4C47.9,67.38,32,96.06,32,128a96,96,0,0,0,192,0C224,96.06,208.1,67.38,180.37,49.3Z"/>"#; // power
        RUN = r#"<path d="M117.31,134l-72,64a8,8,0,1,1-10.63-12L100,128,34.69,70A8,8,0,1,1,45.32,58l72,64a8,8,0,0,1,0,12ZM216,184H120a8,8,0,0,0,0,16h96a8,8,0,0,0,0-16Z"/>"#; // terminal
        SUM = r#"<path d="M224,160a8,8,0,0,1-8,8H40a8,8,0,0,1,0-16H216A8,8,0,0,1,224,160ZM40,104H216a8,8,0,0,0,0-16H40a8,8,0,0,0,0,16Z"/>"#; // equals
        WINDOW = r#"<path d="M216,40H40A16,16,0,0,0,24,56V200a16,16,0,0,0,16,16H216a16,16,0,0,0,16-16V56A16,16,0,0,0,216,40Zm0,160H40V56H216V200ZM80,84A12,12,0,1,1,68,72,12,12,0,0,1,80,84Zm40,0a12,12,0,1,1-12-12A12,12,0,0,1,120,84Z"/>"#; // app-window
        COPY = r#"<path d="M216,32H88a8,8,0,0,0-8,8V80H40a8,8,0,0,0-8,8V216a8,8,0,0,0,8,8H168a8,8,0,0,0,8-8V176h40a8,8,0,0,0,8-8V40A8,8,0,0,0,216,32ZM160,208H48V96H160Zm48-48H176V88a8,8,0,0,0-8-8H96V48H208Z"/>"#; // copy
        CLOCK = r#"<path d="M128,24A104,104,0,1,0,232,128,104.11,104.11,0,0,0,128,24Zm0,192a88,88,0,1,1,88-88A88.1,88.1,0,0,1,128,216Zm64-88a8,8,0,0,1-8,8H128a8,8,0,0,1-8-8V72a8,8,0,0,1,16,0v48h48A8,8,0,0,1,192,128Z"/>"#; // clock
        BELL = r#"<path d="M221.8,175.94C216.25,166.38,208,139.33,208,104a80,80,0,1,0-160,0c0,35.34-8.26,62.38-13.81,71.94A16,16,0,0,0,48,200H88.81a40,40,0,0,0,78.38,0H208a16,16,0,0,0,13.8-24.06ZM128,216a24,24,0,0,1-22.62-16h45.24A24,24,0,0,1,128,216ZM48,184c7.7-13.24,16-43.92,16-80a64,64,0,1,1,128,0c0,36.05,8.28,66.73,16,80Z"/>"#; // bell
        FIND = r#"<path d="M229.66,218.34l-50.07-50.06a88.11,88.11,0,1,0-11.31,11.31l50.06,50.07a8,8,0,0,0,11.32-11.32ZM40,112a72,72,0,1,1,72,72A72.08,72.08,0,0,1,40,112Z"/>"#; // magnifying-glass
        WIFI = r#"<path d="M140,204a12,12,0,1,1-12-12A12,12,0,0,1,140,204ZM237.08,87A172,172,0,0,0,18.92,87,8,8,0,0,0,29.08,99.37a156,156,0,0,1,197.84,0A8,8,0,0,0,237.08,87ZM205,122.77a124,124,0,0,0-153.94,0A8,8,0,0,0,61,135.31a108,108,0,0,1,134.06,0,8,8,0,0,0,11.24-1.3A8,8,0,0,0,205,122.77Zm-32.26,35.76a76.05,76.05,0,0,0-89.42,0,8,8,0,0,0,9.42,12.94,60,60,0,0,1,70.58,0,8,8,0,1,0,9.42-12.94Z"/>"#; // wifi-high
        BLUETOOTH = r#"<path d="M196.8,169.6,141.33,128,196.8,86.4a8,8,0,0,0,0-12.8l-64-48A8,8,0,0,0,120,32v80L68.8,73.6a8,8,0,0,0-9.6,12.8L114.67,128,59.2,169.6a8,8,0,1,0,9.6,12.8L120,144v80a8,8,0,0,0,12.8,6.4l64-48a8,8,0,0,0,0-12.8ZM136,48l42.67,32L136,112Zm0,160V144l42.67,32Z"/>"#; // bluetooth
        CAPS = r#"<path d="M229.66,114.34l-96-96a8,8,0,0,0-11.32,0l-96,96A8,8,0,0,0,32,128H72v56a8,8,0,0,0,8,8h96a8,8,0,0,0,8-8V128h40a8,8,0,0,0,5.66-13.66ZM176,112a8,8,0,0,0-8,8v56H88V120a8,8,0,0,0-8-8H51.31L128,35.31,204.69,112Zm8,104a8,8,0,0,1-8,8H80a8,8,0,0,1,0-16h96A8,8,0,0,1,184,216Z"/>"#; // arrow-fat-line-up
        CHECK = r#"<path d="M229.66,77.66l-128,128a8,8,0,0,1-11.32,0l-56-56a8,8,0,0,1,11.32-11.32L96,188.69,218.34,66.34a8,8,0,0,1,11.32,11.32Z"/>"#; // check
        CHARGE = r#"<path d="M215.79,118.17a8,8,0,0,0-5-5.66L153.18,90.9l14.66-73.33a8,8,0,0,0-13.69-7l-112,120a8,8,0,0,0,3,13l57.63,21.61L88.16,238.43a8,8,0,0,0,13.69,7l112-120A8,8,0,0,0,215.79,118.17ZM109.37,214l10.47-52.38a8,8,0,0,0-5-9.06L62,132.71l84.62-90.66L136.16,94.43a8,8,0,0,0,5,9.06l52.8,19.8Z"/>"#; // lightning
        FOLDER = r#"<path d="M216,72H131.31L104,44.69A15.86,15.86,0,0,0,92.69,40H40A16,16,0,0,0,24,56V200.62A15.4,15.4,0,0,0,39.38,216H216.89A15.13,15.13,0,0,0,232,200.89V88A16,16,0,0,0,216,72ZM40,56H92.69l16,16H40ZM216,200H40V88H216Z"/>"#; // folder
        FILE = r#"<path d="M213.66,82.34l-56-56A8,8,0,0,0,152,24H56A16,16,0,0,0,40,40V216a16,16,0,0,0,16,16H200a16,16,0,0,0,16-16V88A8,8,0,0,0,213.66,82.34ZM160,51.31,188.69,80H160ZM200,216H56V40h88V88a8,8,0,0,0,8,8h48V216Z"/>"#; // file
        // Fill weight: media controls are solid everywhere.
        PLAY = r#"<path d="M240,128a15.74,15.74,0,0,1-7.6,13.51L88.32,229.65a16,16,0,0,1-16.2.3A15.86,15.86,0,0,1,64,216.13V39.87a15.86,15.86,0,0,1,8.12-13.82,16,16,0,0,1,16.2.3L232.4,114.49A15.74,15.74,0,0,1,240,128Z"/>"#; // play-fill
        PAUSE = r#"<path d="M216,48V208a16,16,0,0,1-16,16H160a16,16,0,0,1-16-16V48a16,16,0,0,1,16-16h40A16,16,0,0,1,216,48ZM96,32H56A16,16,0,0,0,40,48V208a16,16,0,0,0,16,16H96a16,16,0,0,0,16-16V48A16,16,0,0,0,96,32Z"/>"#; // pause-fill
        PREVIOUS = r#"<path d="M208,47.88V208.12a16,16,0,0,1-24.43,13.43L64,146.77V216a8,8,0,0,1-16,0V40a8,8,0,0,1,16,0v69.23L183.57,34.45A15.95,15.95,0,0,1,208,47.88Z"/>"#; // skip-back-fill
        NEXT = r#"<path d="M208,40V216a8,8,0,0,1-16,0V146.77L72.43,221.55A15.95,15.95,0,0,1,48,208.12V47.88A15.95,15.95,0,0,1,72.43,34.45L192,109.23V40a8,8,0,0,1,16,0Z"/>"#; // skip-forward-fill
        // The rest are Regular weight.
        KEYBOARD = r#"<path d="M224,48H32A16,16,0,0,0,16,64V192a16,16,0,0,0,16,16H224a16,16,0,0,0,16-16V64A16,16,0,0,0,224,48Zm0,144H32V64H224V192Zm-16-64a8,8,0,0,1-8,8H56a8,8,0,0,1,0-16H200A8,8,0,0,1,208,128Zm0-32a8,8,0,0,1-8,8H56a8,8,0,0,1,0-16H200A8,8,0,0,1,208,96ZM72,160a8,8,0,0,1-8,8H56a8,8,0,0,1,0-16h8A8,8,0,0,1,72,160Zm96,0a8,8,0,0,1-8,8H96a8,8,0,0,1,0-16h64A8,8,0,0,1,168,160Zm40,0a8,8,0,0,1-8,8h-8a8,8,0,0,1,0-16h8A8,8,0,0,1,208,160Z"/>"#; // keyboard
        SETTINGS = r#"<path d="M128,80a48,48,0,1,0,48,48A48.05,48.05,0,0,0,128,80Zm0,80a32,32,0,1,1,32-32A32,32,0,0,1,128,160Zm109.94-52.79a8,8,0,0,0-3.89-5.4l-29.83-17-.12-33.62a8,8,0,0,0-2.83-6.08,111.91,111.91,0,0,0-36.72-20.67,8,8,0,0,0-6.46.59L128,41.85,97.88,25a8,8,0,0,0-6.47-.6A112.1,112.1,0,0,0,54.73,45.15a8,8,0,0,0-2.83,6.07l-.15,33.65-29.83,17a8,8,0,0,0-3.89,5.4,106.47,106.47,0,0,0,0,41.56,8,8,0,0,0,3.89,5.4l29.83,17,.12,33.62a8,8,0,0,0,2.83,6.08,111.91,111.91,0,0,0,36.72,20.67,8,8,0,0,0,6.46-.59L128,214.15,158.12,231a7.91,7.91,0,0,0,3.9,1,8.09,8.09,0,0,0,2.57-.42,112.1,112.1,0,0,0,36.68-20.73,8,8,0,0,0,2.83-6.07l.15-33.65,29.83-17a8,8,0,0,0,3.89-5.4A106.47,106.47,0,0,0,237.94,107.21Zm-15,34.91-28.57,16.25a8,8,0,0,0-3,3c-.58,1-1.19,2.06-1.81,3.06a7.94,7.94,0,0,0-1.22,4.21l-.15,32.25a95.89,95.89,0,0,1-25.37,14.3L134,199.13a8,8,0,0,0-3.91-1h-.19c-1.21,0-2.43,0-3.64,0a8.08,8.08,0,0,0-4.1,1l-28.84,16.1A96,96,0,0,1,67.88,201l-.11-32.2a8,8,0,0,0-1.22-4.22c-.62-1-1.23-2-1.8-3.06a8.09,8.09,0,0,0-3-3.06l-28.6-16.29a90.49,90.49,0,0,1,0-28.26L61.67,97.63a8,8,0,0,0,3-3c.58-1,1.19-2.06,1.81-3.06a7.94,7.94,0,0,0,1.22-4.21l.15-32.25a95.89,95.89,0,0,1,25.37-14.3L122,56.87a8,8,0,0,0,4.1,1c1.21,0,2.43,0,3.64,0a8.08,8.08,0,0,0,4.1-1l28.84-16.1A96,96,0,0,1,188.12,55l.11,32.2a8,8,0,0,0,1.22,4.22c.62,1,1.23,2,1.8,3.06a8.09,8.09,0,0,0,3,3.06l28.6,16.29A90.49,90.49,0,0,1,222.9,142.12Z"/>"#; // gear-six
        // The screenshot tool.
        CROP = r#"<path d="M240,192a8,8,0,0,1-8,8H200v32a8,8,0,0,1-16,0V200H64a8,8,0,0,1-8-8V72H24a8,8,0,0,1,0-16H56V24a8,8,0,0,1,16,0V184H232A8,8,0,0,1,240,192ZM96,72h88v88a8,8,0,0,0,16,0V64a8,8,0,0,0-8-8H96a8,8,0,0,0,0,16Z"/>"#; // crop
        PEN = r#"<path d="M227.31,73.37,182.63,28.68a16,16,0,0,0-22.63,0L36.69,152A15.86,15.86,0,0,0,32,163.31V208a16,16,0,0,0,16,16H92.69A15.86,15.86,0,0,0,104,219.31L227.31,96a16,16,0,0,0,0-22.63ZM92.69,208H48V163.31l88-88L180.69,120ZM192,108.68,147.31,64l24-24L216,84.68Z"/>"#; // pencil-simple
        ARROW = r#"<path d="M200,64V168a8,8,0,0,1-16,0V83.31L69.66,197.66a8,8,0,0,1-11.32-11.32L172.69,72H88a8,8,0,0,1,0-16H192A8,8,0,0,1,200,64Z"/>"#; // arrow-up-right
        BOX = r#"<path d="M216,40H40A16,16,0,0,0,24,56V200a16,16,0,0,0,16,16H216a16,16,0,0,0,16-16V56A16,16,0,0,0,216,40Zm0,160H40V56H216V200Z"/>"#; // rectangle
        MARKER = r#"<path d="M253.66,106.34a8,8,0,0,0-11.32,0L192,156.69,107.31,72l50.35-50.34a8,8,0,1,0-11.32-11.32L96,60.69A16,16,0,0,0,93.18,79.5L72,100.69a16,16,0,0,0,0,22.62L76.69,128,18.34,186.34a8,8,0,0,0,3.13,13.25l72,24A7.88,7.88,0,0,0,96,224a8,8,0,0,0,5.66-2.34L136,187.31l4.69,4.69a16,16,0,0,0,22.62,0l21.19-21.18A16,16,0,0,0,203.31,168l50.35-50.34A8,8,0,0,0,253.66,106.34ZM93.84,206.85l-55-18.35L88,139.31,124.69,176ZM152,180.69,83.31,112,104,91.31,172.69,160Z"/>"#; // highlighter
        TEXT = r#"<path d="M208,56V88a8,8,0,0,1-16,0V64H136V192h24a8,8,0,0,1,0,16H96a8,8,0,0,1,0-16h24V64H64V88a8,8,0,0,1-16,0V56a8,8,0,0,1,8-8H200A8,8,0,0,1,208,56Z"/>"#; // text-t
        PIXELS = r#"<path d="M208,32H48A16,16,0,0,0,32,48V208a16,16,0,0,0,16,16H208a16,16,0,0,0,16-16V48A16,16,0,0,0,208,32Zm-12.69,88L136,60.69V48h12.69L208,107.32V120ZM136,83.31,172.69,120H136Zm72,1.38L171.31,48H208ZM120,48v72H48V48ZM107.31,208,48,148.69V136H60.69L120,195.31V208ZM120,172.69,83.31,136H120Zm-72-1.38L84.69,208H48ZM208,208H136V136h72v72Z"/>"#; // checkerboard
        UNDO = r#"<path d="M232,144a64.07,64.07,0,0,1-64,64H80a8,8,0,0,1,0-16h88a48,48,0,0,0,0-96H51.31l34.35,34.34a8,8,0,0,1-11.32,11.32l-48-48a8,8,0,0,1,0-11.32l48-48A8,8,0,0,1,85.66,45.66L51.31,80H168A64.07,64.07,0,0,1,232,144Z"/>"#; // arrow-u-up-left
        REDO = r#"<path d="M170.34,130.34,204.69,96H88a48,48,0,0,0,0,96h88a8,8,0,0,1,0,16H88A64,64,0,0,1,88,80H204.69L170.34,45.66a8,8,0,0,1,11.32-11.32l48,48a8,8,0,0,1,0,11.32l-48,48a8,8,0,0,1-11.32-11.32Z"/>"#; // arrow-u-up-right
        SAVE = r#"<path d="M224,144v64a8,8,0,0,1-8,8H40a8,8,0,0,1-8-8V144a8,8,0,0,1,16,0v56H208V144a8,8,0,0,1,16,0Zm-101.66,5.66a8,8,0,0,0,11.32,0l40-40a8,8,0,0,0-11.32-11.32L136,124.69V32a8,8,0,0,0-16,0v92.69L93.66,98.34a8,8,0,0,0-11.32,11.32Z"/>"#; // download-simple
        CLOSE = r#"<path d="M205.66,194.34a8,8,0,0,1-11.32,11.32L128,139.31,61.66,205.66a8,8,0,0,1-11.32-11.32L116.69,128,50.34,61.66A8,8,0,0,1,61.66,50.34L128,116.69l66.34-66.35a8,8,0,0,1,11.32,11.32L139.31,128Z"/>"#; // x
        // The tray's menus: into one, and back out.
        MORE = r#"<path d="M181.66,133.66l-80,80a8,8,0,0,1-11.32-11.32L164.69,128,90.34,53.66a8,8,0,0,1,11.32-11.32l80,80A8,8,0,0,1,181.66,133.66Z"/>"#; // caret-right
        BACK = r#"<path d="M165.66,202.34a8,8,0,0,1-11.32,11.32l-80-80a8,8,0,0,1,0-11.32l80-80a8,8,0,0,1,11.32,11.32L91.31,128Z"/>"#; // caret-left
        // Round buttons and the sidebar.
        PLUS = r#"<path d="M224,128a8,8,0,0,1-8,8H136v80a8,8,0,0,1-16,0V136H40a8,8,0,0,1,0-16h80V40a8,8,0,0,1,16,0v80h80A8,8,0,0,1,224,128Z"/>"#; // plus
        MINUS = r#"<path d="M224,128a8,8,0,0,1-8,8H40a8,8,0,0,1,0-16H216A8,8,0,0,1,224,128Z"/>"#; // minus
        HOME = r#"<path d="M219.31,108.68l-80-80a16,16,0,0,0-22.62,0l-80,80A15.87,15.87,0,0,0,32,120v96a8,8,0,0,0,8,8h64a8,8,0,0,0,8-8V160h32v56a8,8,0,0,0,8,8h64a8,8,0,0,0,8-8V120A15.87,15.87,0,0,0,219.31,108.68ZM208,208H160V152a8,8,0,0,0-8-8H104a8,8,0,0,0-8,8v56H48V120l80-80,80,80Z"/>"#; // house
        GRID = r#"<path d="M104,40H56A16,16,0,0,0,40,56v48a16,16,0,0,0,16,16h48a16,16,0,0,0,16-16V56A16,16,0,0,0,104,40Zm0,64H56V56h48v48Zm96-64H152a16,16,0,0,0-16,16v48a16,16,0,0,0,16,16h48a16,16,0,0,0,16-16V56A16,16,0,0,0,200,40Zm0,64H152V56h48v48Zm-96,32H56a16,16,0,0,0-16,16v48a16,16,0,0,0,16,16h48a16,16,0,0,0,16-16V152A16,16,0,0,0,104,136Zm0,64H56V152h48v48Zm96-64H152a16,16,0,0,0-16,16v48a16,16,0,0,0,16,16h48a16,16,0,0,0,16-16V152A16,16,0,0,0,200,136Zm0,64H152V152h48v48Z"/>"#; // squares-four
        SCREEN = r#"<path d="M208,40H48A24,24,0,0,0,24,64V176a24,24,0,0,0,24,24H208a24,24,0,0,0,24-24V64A24,24,0,0,0,208,40Zm8,136a8,8,0,0,1-8,8H48a8,8,0,0,1-8-8V64a8,8,0,0,1,8-8H208a8,8,0,0,1,8,8Zm-48,48a8,8,0,0,1-8,8H96a8,8,0,0,1,0-16h64A8,8,0,0,1,168,224Z"/>"#; // monitor
        INFO = r#"<path d="M128,24A104,104,0,1,0,232,128,104.11,104.11,0,0,0,128,24Zm0,192a88,88,0,1,1,88-88A88.1,88.1,0,0,1,128,216Zm16-40a8,8,0,0,1-8,8,16,16,0,0,1-16-16V128a8,8,0,0,1,0-16,16,16,0,0,1,16,16v40A8,8,0,0,1,144,176ZM112,84a12,12,0,1,1,12,12A12,12,0,0,1,112,84Z"/>"#; // info
        SAVED = r#"<path d="M184,32H72A16,16,0,0,0,56,48V224a8,8,0,0,0,12.24,6.78L128,193.43l59.77,37.35A8,8,0,0,0,200,224V48A16,16,0,0,0,184,32Zm0,177.57-51.77-32.35a8,8,0,0,0-8.48,0L72,209.57V48H184Z"/>"#; // bookmark-simple
        // Reel's controls.
        LIST = r#"<path d="M80,64a8,8,0,0,1,8-8H216a8,8,0,0,1,0,16H88A8,8,0,0,1,80,64Zm136,56H88a8,8,0,0,0,0,16H216a8,8,0,0,0,0-16Zm0,64H88a8,8,0,0,0,0,16H216a8,8,0,0,0,0-16ZM44,52A12,12,0,1,0,56,64,12,12,0,0,0,44,52Zm0,64a12,12,0,1,0,12,12A12,12,0,0,0,44,116Zm0,64a12,12,0,1,0,12,12A12,12,0,0,0,44,180Z"/>"#; // list-bullets
        EXPAND = r#"<path d="M216,48V96a8,8,0,0,1-16,0V67.31l-50.34,50.35a8,8,0,0,1-11.32-11.32L188.69,56H160a8,8,0,0,1,0-16h48A8,8,0,0,1,216,48ZM106.34,138.34,56,188.69V160a8,8,0,0,0-16,0v48a8,8,0,0,0,8,8H96a8,8,0,0,0,0-16H67.31l50.35-50.34a8,8,0,0,0-11.32-11.32Z"/>"#; // arrows-out-simple
        CONTRACT = r#"<path d="M213.66,53.66,163.31,104H192a8,8,0,0,1,0,16H144a8,8,0,0,1-8-8V64a8,8,0,0,1,16,0V92.69l50.34-50.35a8,8,0,0,1,11.32,11.32ZM112,136H64a8,8,0,0,0,0,16H92.69L42.34,202.34a8,8,0,0,0,11.32,11.32L104,163.31V192a8,8,0,0,0,16,0V144A8,8,0,0,0,112,136Z"/>"#; // arrows-in-simple
        CAPTIONS = r#"<path d="M224,48H32A16,16,0,0,0,16,64V192a16,16,0,0,0,16,16H224a16,16,0,0,0,16-16V64A16,16,0,0,0,224,48Zm0,144H32V64H224V192ZM118.92,151.71A8,8,0,0,1,116,162.64a40,40,0,1,1,0-69.28,8,8,0,1,1-8,13.85,24,24,0,1,0,0,41.58A8,8,0,0,1,118.92,151.71Zm80,0A8,8,0,0,1,196,162.64a40,40,0,1,1,0-69.28,8,8,0,1,1-8,13.85,24,24,0,1,0,0,41.58A8,8,0,0,1,198.92,151.71Z"/>"#; // closed-captioning
        DOTS = r#"<path d="M140,128a12,12,0,1,1-12-12A12,12,0,0,1,140,128Zm56-12a12,12,0,1,0,12,12A12,12,0,0,0,196,116ZM60,116a12,12,0,1,0,12,12A12,12,0,0,0,60,116Z"/>"#; // dots-three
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
