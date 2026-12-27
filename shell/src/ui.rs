//! The parts every screen is built from, as `docs/design.md` draws them:
//! surfaces (cards, tiles, rows), controls (switches, sliders, choices,
//! buttons, tabs) and pictures of numbers (big values, dials, meters).
//!
//! Each follows the tone through `theme`, uses the user's accent from
//! [`theme::accent`], answers the pointer (lit under it, pressed), shows
//! the keys' place when told it has it (`.focused(true)` or [`ring`]),
//! and names itself for screen readers. The controls' glass is drawn here,
//! a rim and a soft inner light ([`glass`]); a control turns to the
//! compositor's real glass only while it is touched or moves ([`lenses`]).
//!
//! Controls hand changes back through callbacks shaped like
//! `cx.listener`'s, so a view writes
//! `switch("wifi", on).on_toggle(cx.listener(|view, on: &bool, _, cx| …))`.

use std::{rc::Rc, sync::Arc, time::Duration, time::Instant};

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

// Surfaces

/// Use for: the shell's own imitation of glass on a control or sidebar, a
/// lit rim on top, a fainter one below and a soft light inside, with a
/// shadow under it. Never on something that already sits on glass twice.
pub fn glass<E: Styled>(el: E) -> E {
    el.bg(theme::glass_fill()).shadow(theme::glass_shadows())
}

/// Which glass a [`float`] is made of.
#[derive(Clone, Copy, PartialEq)]
pub enum Material {
    Control,
    Panel,
}

/// Use for: anything that floats (decision 2 of `docs/glass-system.md`): real
/// glass where this window has lenses and the compositor draws floats; the
/// flat shape elsewhere. `radius` `None` is a capsule. `el` must be
/// `.relative()`. It sets the hover style: GPUI panics on a second one.
pub fn float<E: Styled + ParentElement + InteractiveElement + FluentBuilder>(
    el: E,
    radius: Option<f32>,
    material: Material,
    window: &Window,
) -> E {
    let el = match radius {
        Some(r) => el.rounded(px(r)),
        None => el.rounded_full(),
    };
    if covered(window.window_handle().window_id().as_u64()) || !liquid() {
        el.bg(theme::glass_fill()).shadow(Vec::new())
    } else if floats_drawn() && lenses_here(window) {
        let el = el.bg(theme::lens_fill(0.0)).shadow(Vec::new());
        // A pane does not light as a whole under the pointer.
        let el =
            el.when(material == Material::Control, |el| el.hover(|s| s.bg(theme::lens_fill(0.06))));
        el.child(lens_spot(1.0, radius, material))
    } else {
        glass(el)
    }
}

/// Use for: once, at a window's root before it builds its children: while
/// something is drawn over its floats, they are flat and no lens is sent, as
/// a lens lies above all the window draws.
pub fn cover(window: &Window, covered: bool) {
    let id = window.window_handle().window_id().as_u64();
    set_cover(id, covered);
}

fn set_cover(id: u64, covered: bool) {
    COVERED.with_borrow_mut(|set| match covered {
        true => set.insert(id),
        false => set.remove(&id),
    });
}

fn covered(id: u64) -> bool {
    COVERED.with_borrow(|set| set.contains(&id))
}

/// Use for: a capsule of drawn glass `tall` high in a toolbar or on a page,
/// holding what the screen lays in it.
pub fn glass_capsule(id: impl Into<ElementId>, tall: f32) -> Stateful<Div> {
    glass(div().id(id.into())).h(px(tall)).flex().items_center().rounded_full()
}

/// Use for: the Liquid look's pill in a little picture of the desktop.
pub fn sketch_pill(wide: f32, tall: f32, fill: Hsla) -> Div {
    glass(div().w(px(wide)).h(px(tall)).rounded_full()).bg(fill)
}

/// Use for: a bare glyph to press, on a notice or in the music's controls:
/// a drop of jelly lights round it under the pointer and stretches after
/// a press. It takes no more room than the glyph.
pub fn bare_glyph(id: &'static str, picture: &'static [u8], size: f32) -> Stateful<Div> {
    // The jelly reaches a little past the glyph, in room it gives back.
    let el = div().id(id).relative().flex_none().p(px(4.0)).m(px(-4.0)).cursor_pointer();
    jelly(el.role(Role::Button), Look::Bare, None).child(icon(picture, size, ink()))
}

/// Use for: a small capsule for a word to press on a notice; `fill` is
/// solid for the one thing to do.
pub fn word_capsule(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    fill: Hsla,
) -> Stateful<Div> {
    let el = div()
        .id(id.into())
        .relative()
        .flex_none()
        .h(px(theme::SMALL))
        .px(px(S3))
        .flex()
        .items_center()
        .cursor_pointer()
        .role(Role::Button)
        .text_size(px(LABEL))
        .font_weight(FontWeight::SEMIBOLD);
    jelly(el, Look::Fill(fill), None).child(name.into())
}

/// Use for: content, the words and rows of a page. Near solid, no border;
/// group with cards, never with lines around them.
pub fn card() -> Div {
    solid(div()).flex().flex_col().rounded(px(CARD_RADIUS))
}

/// A rest's one flat fill on anything: no rim, no shadow, never glass.
fn solid<E: Styled>(el: E) -> E {
    el.bg(theme::card_fill())
}

/// Use for: a card of [`row`]s, with a hairline between each two.
pub fn list(rows: impl IntoIterator<Item = impl IntoElement>) -> Div {
    let mut card = card();
    for (at, row) in rows.into_iter().enumerate() {
        if at > 0 {
            card = card.child(div().mx(sp(S4)).h(px(1.0)).bg(rule()));
        }
        card = card.child(row);
    }
    card
}

/// Use for: a part of a page: a small heading, then (as its child) one
/// card. `section("Output").child(list([...]))`.
pub fn section(title: impl Into<SharedString>) -> Div {
    div().flex().flex_col().gap(sp(S2)).child(
        div()
            .px(sp(S1))
            .text_size(tx(LABEL))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::soft_ink())
            .child(title.into()),
    )
}

/// Use for: a page's title, at the top left of a Settings-style window.
pub fn page_title(title: impl Into<SharedString>) -> Div {
    div().text_size(tx(TITLE)).font_weight(FontWeight::BOLD).text_color(ink()).child(title.into())
}

/// How wide a [`sidebar`] is.
pub const SIDEBAR_WIDTH: f32 = 236.0;

/// Use for: the left column of a Settings-style window, holding a
/// [`search_field`] and [`sidebar_item`]s: a floating pane of Panel glass,
/// behind what the window draws. What scrolls goes in a child, so the glass
/// stays put.
pub fn sidebar(window: &Window) -> Div {
    let pane = div().relative().flex().flex_col().gap(px(2.0)).p(px(10.0)).w(px(SIDEBAR_WIDTH));
    if floats_drawn() && lenses_here(window) {
        float(pane, Some(SIDEBAR_RADIUS), Material::Panel, window)
    } else {
        let pane = pane.rounded(px(SIDEBAR_RADIUS)).bg(theme::sidebar_fill());
        pane.when(liquid(), |pane| pane.shadow(theme::panel_rim()))
    }
}

/// Use for: the keys' place, laid over anything with `radius` corners:
/// `.relative().when(focused, |e| e.child(ring(20.0)))`.
pub fn ring(radius: f32) -> Div {
    div()
        .absolute()
        .top(px(-3.0))
        .left(px(-3.0))
        .right(px(-3.0))
        .bottom(px(-3.0))
        .rounded(px(radius + 3.0))
        .border_2()
        .border_color(theme::ring_edge(theme::accent()))
}

/// Use for: a page's colour as a picture: a white glyph on a rounded
/// square, 24 in the sidebar, 32 to 44 in hero rows and tiles.
pub fn icon_tile(glyph: &'static [u8], colour: Hsla, size: f32) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(size * 0.3))
        .bg(colour)
        .flex()
        .items_center()
        .justify_center()
        .child(icon(glyph, (size * 0.56).round(), theme::pure_white()))
}

/// Use for: a number that is the point of a card, "84 %" or "62 %":
/// [`DISPLAY`] (38) in tiles, [`theme::HUGE`] (64) in a dial. Tabular, so
/// it does not shake as it counts.
pub fn big_value(text: impl Into<SharedString>, unit: impl Into<SharedString>, size: f32) -> Div {
    let size = theme::text_size(size);
    div()
        .flex()
        .items_baseline()
        .gap(px(size * 0.04))
        .font_features(tabular())
        .text_color(ink())
        .child(
            div()
                .text_size(px(size))
                .font_weight(FontWeight::MEDIUM)
                .line_height(px(size * 1.1))
                .child(text.into()),
        )
        .child(div().text_size(px(size * 0.5)).font_weight(FontWeight::MEDIUM).child(unit.into()))
}

/// Use for: one setting or thing in a [`list`]: title, an optional
/// one-line explanation, and one control at the end. 52 px, 64 with a
/// slider ([`Row::tall`]).
pub fn row(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Row {
    Row {
        id: id.into(),
        title: title.into(),
        explain: None,
        glyph: None,
        end: None,
        opens: false,
        tall: false,
        focused: false,
        click: None,
    }
}

#[derive(IntoElement)]
pub struct Row {
    id: ElementId,
    title: SharedString,
    explain: Option<SharedString>,
    glyph: Option<&'static [u8]>,
    end: Option<AnyElement>,
    opens: bool,
    tall: bool,
    focused: bool,
    click: Option<Handler<ClickEvent>>,
}

impl Row {
    /// The one line under the title.
    pub fn explain(mut self, text: impl Into<SharedString>) -> Self {
        self.explain = Some(text.into());
        self
    }

    /// A plain glyph before the title.
    pub fn icon(mut self, glyph: &'static [u8]) -> Self {
        self.glyph = Some(glyph);
        self
    }

    /// The control at the end: a switch, a value, a button.
    pub fn end(mut self, el: impl IntoElement) -> Self {
        self.end = Some(el.into_any_element());
        self
    }

    /// It opens something: ends in a chevron.
    pub fn opens(mut self) -> Self {
        self.opens = true;
        self
    }

    /// 64 px, for a slider under the title.
    pub fn tall(mut self) -> Self {
        self.tall = true;
        self
    }

    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Row {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(div().text_size(tx(BODY)).text_color(ink()).truncate().child(self.title.clone()))
            .children(self.explain.map(|text| {
                div().text_size(tx(CAPTION)).text_color(quiet()).truncate().child(text)
            }));
        let row = div()
            .id(self.id)
            .relative()
            .flex()
            .items_center()
            .gap(sp(S3))
            .h(px(if self.tall { 64.0 } else { 52.0 }))
            .px(sp(S4))
            .rounded(px(ROW_HIGHLIGHT_RADIUS))
            .role(if self.click.is_some() { Role::Button } else { Role::ListItem })
            .aria_label(self.title);
        // Flush in its card: lit and pressed, never moved.
        let row = match self.click {
            Some(click) => jelly(row, Look::Flush, Some(ROW_HIGHLIGHT_RADIUS))
                .cursor_pointer()
                .on_click(move |event, window, cx| click(event, window, cx)),
            None => row,
        };
        row.children(self.glyph.map(|glyph| icon(glyph, ICON, quiet())))
            .child(words)
            .children(self.end)
            .when(self.opens, |row| row.child(icon(icons::MORE, ICON_SMALL, quiet())))
            .when(self.focused, |row| row.child(ring(ROW_HIGHLIGHT_RADIUS)))
    }
}

/// Use for: the first row of a page about one thing (Wi-Fi, Bluetooth):
/// its 44 px tile, its name, its state in words, and its main control.
pub fn hero_row(
    glyph: &'static [u8],
    colour: Hsla,
    name: impl Into<SharedString>,
    state: impl Into<SharedString>,
    end: impl IntoElement,
) -> Div {
    card().child(
        div()
            .flex()
            .items_center()
            .gap(px(S3 + 2.0))
            .p(sp(S4))
            .child(icon_tile(glyph, colour, 44.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(tx(HERO))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink())
                            .truncate()
                            .child(name.into()),
                    )
                    .child(
                        div()
                            .text_size(tx(LABEL))
                            .text_color(quiet())
                            .truncate()
                            .child(state.into()),
                    ),
            )
            .child(end),
    )
}

/// Use for: a bento tile on an overview: a colour dot (icon tile) at the
/// top left, a small control in the corner, and at the bottom a big
/// value or a name with a caption.
pub fn tile(id: impl Into<ElementId>, glyph: &'static [u8], colour: Hsla) -> Tile {
    Tile {
        id: id.into(),
        glyph,
        colour,
        corner: None,
        value: None,
        title: None,
        caption: None,
        focused: false,
        click: None,
    }
}

#[derive(IntoElement)]
pub struct Tile {
    id: ElementId,
    glyph: &'static [u8],
    colour: Hsla,
    corner: Option<AnyElement>,
    value: Option<(SharedString, SharedString)>,
    title: Option<SharedString>,
    caption: Option<SharedString>,
    focused: bool,
    click: Option<Handler<ClickEvent>>,
}

impl Tile {
    /// A switch, or a word like "Balanced", at the top right.
    pub fn corner(mut self, el: impl IntoElement) -> Self {
        self.corner = Some(el.into_any_element());
        self
    }

    /// A big number and its unit, "84" "%".
    pub fn value(mut self, text: impl Into<SharedString>, unit: impl Into<SharedString>) -> Self {
        self.value = Some((text.into(), unit.into()));
        self
    }

    pub fn title(mut self, text: impl Into<SharedString>) -> Self {
        self.title = Some(text.into());
        self
    }

    pub fn caption(mut self, text: impl Into<SharedString>) -> Self {
        self.caption = Some(text.into());
        self
    }

    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Tile {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let name = self.title.clone().unwrap_or_default();
        let bottom =
            div()
                .flex()
                .flex_col()
                .children(self.value.map(|(text, unit)| big_value(text, unit, DISPLAY)))
                .children(self.title.map(|text| {
                    div()
                        .text_size(px(theme::text_size(HERO) + 1.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink())
                        .truncate()
                        .child(text)
                }))
                .children(self.caption.map(|text| {
                    div().text_size(tx(LABEL)).text_color(quiet()).truncate().child(text)
                }));
        // Pressed, the tile's own fill is the jelly.
        let tile = match self.click {
            Some(click) => jelly(
                div().id(self.id).relative(),
                Look::Fill(theme::card_fill()),
                Some(TILE_RADIUS),
            )
            .cursor_pointer()
            .on_click(move |event, window, cx| click(event, window, cx)),
            None => solid(div().id(self.id)).relative(),
        };
        tile.min_h(px(150.0))
            .p(px(18.0))
            .rounded(px(TILE_RADIUS))
            .role(Role::Group)
            .flex()
            .flex_col()
            .justify_between()
            .aria_label(name)
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .child(icon_tile(self.glyph, self.colour, 36.0))
                    .children(self.corner.map(|corner| {
                        div().text_size(tx(LABEL)).text_color(quiet()).child(corner)
                    })),
            )
            .child(bottom)
            .when(self.focused, |tile| tile.child(ring(TILE_RADIUS)))
    }
}

// Motion

/// A number that springs to `target`, kept from frame to frame under `id`,
/// so a change mid-way turns round from where it is. Asks for frames
/// until it rests.
fn follow(
    id: impl Into<ElementId>,
    target: f32,
    tuning: Tuning,
    window: &mut Window,
    cx: &mut App,
) -> Spring {
    follow_from(id, target, target, tuning, window, cx)
}

/// [`follow`], starting at `from` the first time: for a view's own motion,
/// as the screenshot tool fading in.
pub(crate) fn follow_from(
    id: impl Into<ElementId>,
    from: f32,
    target: f32,
    tuning: Tuning,
    window: &mut Window,
    cx: &mut App,
) -> Spring {
    let state = window.use_keyed_state(id, cx, |_, _| (Spring::new(from), Instant::now()));
    let (mut spring, last) = *state.read(cx);
    let now = Instant::now();
    // A long pause between frames is not motion.
    let dt = now.duration_since(last).as_secs_f32() / slow();
    // Reduced motion: it is there at once.
    if jelly_core::spring::reduced() {
        spring = Spring::new(target);
    }
    if spring.step(target, tuning, dt.min(1.0 / 30.0)) {
        window.request_animation_frame();
    }
    state.update(cx, |state, _| *state = (spring, now));
    spring
}

/// Slow motion for pictures of controls moving, frame by frame:
/// `JELLY_TEST_SLOW=10` plays their springs ten times slower.
fn slow() -> f32 {
    static SLOW: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *SLOW.get_or_init(|| {
        let slow = std::env::var("JELLY_TEST_SLOW").ok().and_then(|s| s.parse().ok());
        slow.filter(|s: &f32| s.is_finite() && *s >= 1.0).unwrap_or(1.0)
    })
}

/// A thumb is glass while held or still in the air: not for the whole of
/// its wobble, so it is back to white as soon as it lands.
fn afloat(f: &ThumbFrame, held: bool) -> bool {
    held || f.lift > 0.3
}

/// How far a control has turned to glass, 0 drawn white to 1 glass, eased
/// without bounce: in over about 140 ms, back to white in about 100, so its
/// fill never steps and white is there the moment it lands.
fn glassy(id: &ElementId, active: bool, window: &mut Window, cx: &mut App) -> f32 {
    let tuning = Tuning { response: if active { 0.14 } else { 0.1 }, damping: 1.0 };
    let g = follow(part(id, "glassy"), f32::from(u8::from(active)), tuning, window, cx);
    g.value.clamp(0.0, 1.0)
}

/// A chosen pill is glass at rest too where the window has real lenses, as
/// rust-glass's thumbs are: it never turns white a moment after it lands.
/// Without lenses it is drawn white at rest, and glass only on the move.
fn rests_as_glass(g: f32, window: &Window) -> f32 {
    if lenses_here(window) { 1.0 } else { g }
}

/// `state` kept under `id`, stepped one frame on by `step` (told the time
/// since the last frame), which says whether it still moves: then another
/// frame is asked for, and none once it rests.
fn stepped<T: Copy + 'static, F: Copy>(
    id: ElementId,
    start: impl FnOnce() -> T,
    step: impl FnOnce(&mut T, f32) -> (F, bool),
    window: &mut Window,
    cx: &mut App,
) -> F {
    let state = window.use_keyed_state(id, cx, |_, _| (start(), Instant::now()));
    let (mut kept, last) = *state.read(cx);
    let now = Instant::now();
    // A long pause between frames is not motion.
    let dt = (now.duration_since(last).as_secs_f32() / slow()).min(1.0 / 30.0);
    let (frame, moving) = step(&mut kept, dt);
    if moving {
        window.request_animation_frame();
    }
    state.update(cx, |state, _| *state = (kept, now));
    frame
}

/// A thumb under `id` one frame on towards `target` (pixels along its
/// track): it hops into the air when the target moves while not held.
#[allow(clippy::too_many_arguments)]
fn thumb(
    id: ElementId,
    target: f32,
    follow: Tuning,
    held: bool,
    rest: [f32; 2],
    lifted: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> ThumbFrame {
    let start = || (Thumb::new(target), target);
    let step = |(thumb, was): &mut (Thumb, f32), dt| {
        if (*was - target).abs() > 0.5 && !held {
            thumb.hop();
        }
        *was = target;
        let frame = thumb.step(target, follow, held, rest, lifted, dt);
        (frame, frame.moving)
    };
    stepped(id, start, step, window, cx)
}

/// A control between its drawn white (`g` 0) and its glass (1), both looks
/// mixed so the hand-over has no step: `rest` is its white and `shadows`
/// its shadows at rest, `moving` its fill as drawn glass. While `g` is above
/// 0 in a window with [`lenses`], the compositor's lens lies on it, and its
/// fill fades to a faint one under that lens: the lens comes and goes only
/// over nearly all white, so a frame's lag between the two never shows.
fn turning(
    el: Div,
    g: f32,
    rest: f32,
    moving: f32,
    shadows: Vec<BoxShadow>,
    pull: [f32; 2],
    window: &Window,
) -> Div {
    let live = g > 0.0 && lenses_here(window);
    let moving = match live {
        true => theme::under_lens(),
        false => moving,
    };
    let fade = |shadows: Vec<BoxShadow>, by: f32| {
        shadows.into_iter().map(move |s| BoxShadow { color: s.color.opacity(s.color.a * by), ..s })
    };
    let mut all: Vec<_> = fade(shadows, 1.0 - g).collect();
    // The lens casts its own shadow and has its own rim.
    if !live {
        all.extend(fade(theme::glass_shadows(), g));
    }
    let el = el.bg(theme::pure_white().opacity(rest + (moving - rest) * g)).shadow(all);
    match live {
        true => el.child(pressed_spot(g, None, Material::Control, [0.0; 2], pull)),
        false => el,
    }
}

/// Where a press or drag falls on a control, `0..=1` across (or by angle
/// for a dial), told on every move until the button is let go.
#[derive(Clone, Copy)]
struct Drag {
    bounds: Bounds<Pixels>,
    held: bool,
    /// The pointer, while held.
    at: gpui::Point<Pixels>,
    /// Where it went down.
    from: gpui::Point<Pixels>,
}

/// The pointer over `bounds` as a value: across, or round a dial.
type Measure = fn(Bounds<Pixels>, gpui::Point<Pixels>) -> f32;

/// Makes `el` a drag area: it keeps its bounds, and while held reports
/// every move through `change`. Returns it, and where it was last drawn,
/// whether it is held now and where the pointer is. Under the pointer, it
/// is the control there: a jelly around it (a row) is not lit with it.
fn draggable(
    id: ElementId,
    el: Stateful<Div>,
    measure: Measure,
    change: Option<Handler<f32>>,
    window: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, Drag) {
    let still = Drag {
        bounds: Bounds::default(),
        held: false,
        at: Default::default(),
        from: Default::default(),
    };
    let drag = window.use_keyed_state(id, cx, |_, _| still);
    let now = *drag.read(cx);
    let Some(change) = change else { return (el, Drag { held: false, ..now }) };
    let (down, keep, track) = (drag.clone(), drag.clone(), drag);
    let pressed = change.clone();
    let el = el
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let bounds = down.update(cx, |drag, cx| {
                (drag.held, drag.at, drag.from) = (true, event.position, event.position);
                cx.notify();
                drag.bounds
            });
            pressed(&measure(bounds, event.position), window, cx);
        })
        .child(
            canvas(
                move |bounds, _, cx| keep.update(cx, |drag, _| drag.bounds = bounds),
                move |bounds, _, window, cx| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, _| {
                        claim(phase, bounds.contains(&event.position));
                    });
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
                        claim(phase, bounds.contains(&event.position));
                    });
                    if !track.read(cx).held {
                        return;
                    }
                    let moved = track.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        if event.dragging() {
                            let bounds = moved.update(cx, |drag, cx| {
                                drag.at = event.position;
                                cx.notify();
                                drag.bounds
                            });
                            change(&measure(bounds, event.position), window, cx);
                        } else {
                            // Let go where the window did not see it.
                            moved.update(cx, |drag, cx| {
                                drag.held = false;
                                cx.notify();
                            });
                        }
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                        track.update(cx, |drag, cx| {
                            drag.held = false;
                            cx.notify();
                        });
                    });
                },
            )
            .absolute()
            .size_full(),
        );
    (el, now)
}

/// How far a held thumb is drawn out from where it lies, `away` being the
/// pointer from its middle, in pixels: after the pointer, held back as by a
/// rubber band `reach` long; let go, it is drawn back with a wobble. The
/// compositor draws it as a second drop fused to the thumb's glass. None
/// with reduced motion.
fn drawn_out(
    id: &ElementId,
    away: [f32; 2],
    held: bool,
    reach: f32,
    window: &mut Window,
    cx: &mut App,
) -> [f32; 2] {
    if jelly_core::spring::reduced() {
        return [0.0; 2];
    }
    let tuning = match held {
        true => Tuning { response: 0.1, damping: 0.85 },
        false => Tuning { response: 0.4, damping: 0.4 },
    };
    let to = |d: f32| if held { jelly_core::spring::rubber_band(d / 0.55, reach) } else { 0.0 };
    let x = follow(part(id, "out-x"), to(away[0]), tuning, window, cx).value;
    let y = follow(part(id, "out-y"), to(away[1]), tuning, window, cx).value;
    [x, y]
}

/// Whether a press went down on the glass itself: within `size` round its
/// middle `(x, y)` (and a finger's width more). Only then is it pulled: a
/// press beside it, on its track or its bar, takes hold of nothing.
fn grabbed(drag: &Drag, (x, y): (f32, f32), size: [f32; 2]) -> bool {
    let (dx, dy) = (f32::from(drag.from.x) - x, f32::from(drag.from.y) - y);
    drag.held && dx.abs() <= size[0] / 2.0 + 4.0 && dy.abs() <= size[1] / 2.0 + 4.0
}

/// Latches `on` when `held` begins and keeps it until let go: where the
/// glass was when the press went down decides, not where it goes after.
fn latched(id: ElementId, held: bool, on: bool, window: &mut Window, cx: &mut App) -> bool {
    let state = window.use_keyed_state(id, cx, |_, _| (false, false));
    let (was, kept) = *state.read(cx);
    let now = match (held, was) {
        (true, false) => on,
        (true, true) => kept,
        (false, _) => false,
    };
    if (held, now) != (was, kept) {
        state.update(cx, |state, _| *state = (held, now));
    }
    now
}

/// The pointer from the middle `(x, y)` of a thumb, in the window.
fn from_middle(drag: &Drag, (x, y): (f32, f32)) -> [f32; 2] {
    [f32::from(drag.at.x) - x, f32::from(drag.at.y) - y]
}

// Controls

/// Use for: on or off, at the end of a row or in a tile's corner. The knob
/// is a drop of jelly: it stretches as it slides and settles at the end.
pub fn switch(id: impl Into<ElementId>, on: bool) -> Switch {
    Switch { id: id.into(), on, name: None, focused: false, toggle: None, pose: None }
}

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
    name: Option<SharedString>,
    focused: bool,
    toggle: Option<Handler<bool>>,
    pose: Option<(f32, f32)>,
}

impl Switch {
    /// What it switches, for screen readers.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    /// Told the new state on a click.
    pub fn on_toggle(mut self, f: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.toggle = Some(Rc::new(f));
        self
    }

    /// Drawn still, part way (0 off, 1 on) and stretched so much (0 to 1):
    /// for pictures of it moving.
    pub fn pose(mut self, at: f32, stretch: f32) -> Self {
        self.pose = Some((at, stretch));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The knob's centre runs from 19 to 27 px; pressed, it swells out
        // of the track, and lands back in it with a wobble.
        let (from, to) = (2.0 + KNOB_REST[0] / 2.0, 46.0 - 2.0 - KNOB_REST[0] / 2.0);
        let target = if self.on { to } else { from };
        // Held between press and let-go: measured, never acted on here.
        let hold: Handler<f32> = Rc::new(|_, _, _| {});
        let el = div().id(self.id.clone());
        let (el, drag) = draggable(part(&self.id, "hold"), el, across, Some(hold), window, cx);
        let held = drag.held;
        let mut pull = [0.0; 2];
        let (at, [w, h], g) = match self.pose {
            Some((at, stretch)) => {
                let (w, h) = jelly_core::spring::stretched(34.0, 24.0, stretch, 6.0);
                (from + at * (to - from), [w, h], f32::from(u8::from(stretch > 0.05)))
            }
            None => {
                let id = part(&self.id, "knob");
                let f = thumb(id, target, feel::HOME, held, KNOB_REST, KNOB_LIFTED, window, cx);
                let middle =
                    (f32::from(drag.bounds.left()) + f.at, f32::from(drag.bounds.top()) + 14.0);
                let on = grabbed(&drag, middle, KNOB_REST);
                let grab = latched(part(&self.id, "grab"), held, on, window, cx);
                pull = drawn_out(&self.id, from_middle(&drag, middle), grab, 36.0, window, cx);
                let active = afloat(&f, held) || pull.iter().any(|p| p.abs() > 0.4);
                (f.at, f.size, glassy(&self.id, active, window, cx))
            }
        };
        let left = at - w / 2.0;
        let off = theme::switch_off();
        let knob = div()
            .absolute()
            .left(px(left))
            .top(px((28.0 - h) / 2.0))
            .w(px(w))
            .h(px(h))
            .rounded_full();
        // At rest a white knob; on the move it turns to glass, a real lens
        // where the compositor lays one on it.
        let knob = turning(knob, g, 1.0, theme::knob_moving(), theme::knob_shadows(), pull, window);
        let on = self.on;
        let at = ((at - from) / (to - from)).clamp(0.0, 1.0);
        el.relative()
            .flex_none()
            .w(px(46.0))
            .h(px(28.0))
            .rounded_full()
            .bg(off)
            .role(Role::Switch)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .when_some(self.name, |el, name| el.aria_label(name))
            .child(div().absolute().size_full().rounded_full().bg(theme::accent()).opacity(at))
            .child(knob)
            .when_some(self.toggle, |el, toggle| {
                el.cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .on_click(move |_, window, cx| toggle(&!on, window, cx))
            })
            .when(self.focused, |el| el.child(ring(14.0)))
    }
}

/// A switch's knob at rest, and swollen under a press.
const KNOB_REST: [f32; 2] = [34.0, 24.0];
const KNOB_LIFTED: [f32; 2] = [46.0, 34.0];

/// Use for: an amount, under a row's title or across a card. Its bead is
/// white at rest and swells to glass while dragged. Say what the
/// ends mean beside it, never a bare number.
pub fn slider(id: impl Into<ElementId>, value: f32) -> Slider {
    Slider {
        id: id.into(),
        value,
        colour: None,
        name: None,
        focused: false,
        change: None,
        held: None,
    }
}

#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    value: f32,
    colour: Option<Hsla>,
    name: Option<SharedString>,
    focused: bool,
    change: Option<Handler<f32>>,
    held: Option<bool>,
}

impl Slider {
    /// The fill, if not the accent: honey for brightness, say.
    pub fn colour(mut self, colour: Hsla) -> Self {
        self.colour = Some(colour);
        self
    }

    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    /// Told each new value, 0 to 1, as it is pressed and dragged.
    pub fn on_change(mut self, f: impl Fn(&f32, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(f));
        self
    }

    /// Drawn as if held: for pictures of it being dragged.
    pub fn pose(mut self, held: bool) -> Self {
        self.held = Some(held);
        self
    }
}

/// The bead's half width: the track keeps clear of it at both ends.
const BEAD: f32 = 11.0;
/// The bead at rest, and swollen to glass while held.
const BEAD_REST: [f32; 2] = [22.0, 22.0];
const BEAD_LIFTED: [f32; 2] = [40.0, 28.0];

fn across(bounds: Bounds<Pixels>, at: gpui::Point<Pixels>) -> f32 {
    let (x, w) = (f32::from(bounds.origin.x) + BEAD, f32::from(bounds.size.width) - 2.0 * BEAD);
    ((f32::from(at.x) - x) / w.max(1.0)).clamp(0.0, 1.0)
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let value = self.value.clamp(0.0, 1.0);
        let el = div()
            .id(self.id.clone())
            .relative()
            .h(px(28.0))
            .min_w(px(120.0))
            .flex_1()
            .role(Role::Slider)
            .aria_numeric_value(f64::from(value))
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(1.0)
            .when_some(self.name, |el, name| el.aria_label(name));
        let (el, drag) = draggable(part(&self.id, "drag"), el, across, self.change, window, cx);
        let held = self.held.unwrap_or(drag.held);
        // The track between the bead's two ends, in pixels; before it is
        // first drawn, a share of whatever it turns out to be.
        let long = (f32::from(drag.bounds.size.width) - 2.0 * BEAD).max(0.0);
        let mut pull = [0.0; 2];
        let (at, [w, h], g, dx) = match (self.held, long > 0.0) {
            (Some(_), _) | (None, false) => {
                let k = f32::from(u8::from(held));
                let size = [0, 1].map(|i| BEAD_REST[i] + (BEAD_LIFTED[i] - BEAD_REST[i]) * k);
                (value, size, k, 0.0)
            }
            (None, true) => {
                // Tight under the finger, with a little bounce when let go.
                let follow = if held { feel::DRAGGED } else { feel::HOME };
                let id = part(&self.id, "bead");
                let f = thumb(id, value * long, follow, held, BEAD_REST, BEAD_LIFTED, window, cx);
                let middle = (
                    f32::from(drag.bounds.left()) + BEAD + f.at.clamp(0.0, long),
                    f32::from(drag.bounds.top()) + 14.0,
                );
                let on = grabbed(&drag, middle, BEAD_REST);
                let grab = latched(part(&self.id, "grab"), held, on, window, cx);
                pull = drawn_out(&self.id, from_middle(&drag, middle), grab, 34.0, window, cx);
                let active = afloat(&f, held) || pull.iter().any(|p| p.abs() > 0.4);
                let g = glassy(&self.id, active, window, cx);
                ((f.at / long).clamp(0.0, 1.0), f.size, g, 0.0)
            }
        };
        let track = theme::slider_track();
        let bead = div()
            .absolute()
            .left(relative(at))
            .ml(px(dx - w / 2.0))
            .top(px((28.0 - h) / 2.0))
            .w(px(w))
            .h(px(h))
            .rounded_full();
        let bead = turning(bead, g, 1.0, theme::bead_moving(), theme::bead_shadows(), pull, window);
        el.cursor_pointer()
            .hover(|s| s.opacity(0.9))
            .child(
                div()
                    .absolute()
                    .left(px(BEAD))
                    .right(px(BEAD))
                    .top(px(10.0))
                    .h(px(8.0))
                    .rounded(px(theme::BAR_RADIUS))
                    .bg(track)
                    .child(
                        div()
                            .h_full()
                            .w(relative(at))
                            .rounded(px(theme::BAR_RADIUS))
                            .bg(self.colour.unwrap_or_else(theme::accent)),
                    ),
            )
            .child(div().absolute().left(px(BEAD)).right(px(BEAD)).h_full().child(bead))
            .when(self.focused, |el| el.child(ring(14.0)))
    }
}

/// What a [`choice`] or [`tabs`] holds: words, or an icon with a name.
#[derive(Clone)]
enum Item {
    Words(SharedString),
    Icon(&'static [u8], SharedString),
}

/// Use for: one of a few, side by side: the look, an output, a period.
/// A white pill marks the chosen one and flows across as glass when it
/// changes.
pub fn choice(
    id: impl Into<ElementId>,
    options: impl IntoIterator<Item = impl Into<SharedString>>,
    chosen: usize,
) -> Choice {
    let items = options.into_iter().map(|o| Item::Words(o.into())).collect();
    Choice { id: id.into(), items, chosen, focused: false, change: None, pose: None, large: false }
}

/// Use for: a few places or ways of showing the same thing: round icon tabs
/// in a glass capsule, a button's height (Files' icons, list and columns,
/// beside its buttons); `.large()` for a window's main places, like a
/// phone's tab bar. Each is `(icon, name)`.
pub fn tabs(
    id: impl Into<ElementId>,
    items: impl IntoIterator<Item = (&'static [u8], &'static str)>,
    chosen: usize,
) -> Choice {
    let items = items.into_iter().map(|(glyph, name)| Item::Icon(glyph, name.into())).collect();
    Choice { id: id.into(), items, chosen, focused: false, change: None, pose: None, large: false }
}

#[derive(IntoElement)]
pub struct Choice {
    id: ElementId,
    items: Vec<Item>,
    chosen: usize,
    focused: bool,
    change: Option<Handler<usize>>,
    pose: Option<f32>,
    /// The large height, 44 px, instead of a button's 40.
    large: bool,
}

impl Choice {
    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    /// Told the one clicked.
    pub fn on_change(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(f));
        self
    }

    /// The large height, 44 px, for a window's main tab bar: the default is
    /// 40 px, as a button's, to sit in a toolbar beside them.
    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    /// Drawn still with the pill at this place (1.5 is half way from the
    /// second to the third): for pictures of it moving.
    pub fn pose(mut self, at: f32) -> Self {
        self.pose = Some(at);
        self
    }
}

/// What a pop-up's capsule carries: the chosen one's words and the mark.
fn capsule_face(words: SharedString) -> Div {
    div()
        .relative()
        .flex()
        .items_center()
        .gap(sp(S2))
        .min_w_0()
        .text_size(tx(LABEL))
        .font_weight(FontWeight::MEDIUM)
        .text_color(ink())
        .child(div().min_w_0().truncate().child(words))
        .child(icon(icons::MORE, ICON_SMALL, quiet()))
}

thread_local! {
    /// When each pop-up button was last chosen from: for a moment after, it
    /// says where it lies, so its menu's glass goes back into its new shape.
    static CHOSEN: std::cell::RefCell<std::collections::HashMap<ElementId, Instant>> =
        Default::default();
}

/// Where a pop-up button lies, told to the compositor with the window's
/// lenses (material 2 is no lens: it is the closing popover's way home).
fn home_spot() -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let id = window.window_handle().window_id().as_u64();
            let [x, y, w, h] =
                [bounds.left(), bounds.top(), bounds.size.width, bounds.size.height].map(f32::from);
            let home = [x, y, w, h, 0.0, -1.0, HOME, 0.0, 0.0, 0.0, 0.0];
            LIVE.with_borrow_mut(|live| live.push((id, home)));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// A [`Lens`]'s material that marks a popover's way home, not glass.
const HOME: f32 = 2.0;

impl Choice {
    /// More than fit side by side: a capsule with the chosen one's words,
    /// whose click hangs a popover of them all under it.
    fn pop_up(self, window: &mut Window) -> AnyElement {
        let words: Vec<SharedString> = self
            .items
            .into_iter()
            .map(|item| match item {
                Item::Words(words) | Item::Icon(_, words) => words,
            })
            .collect();
        let chosen = self.chosen.min(words.len().saturating_sub(1));
        let longest = words.iter().map(|w| words_width(w, window)).fold(0.0, f32::max);
        // The words, the gap and the check, inside the lines' padding.
        let width = longest + 2.0 * f32::from(sp(S3)) + f32::from(sp(S2)) + ICON_SMALL + 8.0;
        let place = Place::default();
        let shown = words.get(chosen).cloned().unwrap_or_default();
        // Just chosen from: its menu's glass is told where it lies now.
        let homing = lenses_here(window)
            && CHOSEN.with_borrow(|all| {
                all.get(&self.id).is_some_and(|at| at.elapsed().as_secs_f32() < 1.0)
            });
        capsule(self.id.clone())
            .h(px(theme::CONTROL))
            .when(homing, |el| el.child(home_spot()))
            .px(px(16.0))
            .gap(sp(S2))
            .text_size(tx(LABEL))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink())
            .role(Role::ComboBox)
            .aria_label(shown.clone())
            .child(Jelly { id: part(&self.id, "jelly"), look: Look::Capsule, radius: None })
            .child(place.keep())
            .child(capsule_face(shown.clone()))
            // A press anywhere else in the window closes its popover.
            .on_mouse_down_out(|_, _, cx| dismiss_popovers(cx))
            .when_some(self.change, |el, change| {
                el.on_click(move |_, window, cx| {
                    let picks = words
                        .iter()
                        .enumerate()
                        .map(|(at, w)| Pick { chosen: at == chosen, ..pick(w.clone(), "") })
                        .collect();
                    let change = change.clone();
                    let width = width.max(f32::from(place.under_width()));
                    let held = self.id.clone();
                    let chose = move |at: &usize, w: &mut Window, cx: &mut App| {
                        CHOSEN.with_borrow_mut(|all| all.insert(held.clone(), Instant::now()));
                        change(at, w, cx)
                    };
                    // Out of its own glass where it is one; else under it.
                    let hang = match lenses_here(window) {
                        true => Hang::Over(place.bounds(), Face::Words(shown.clone())),
                        false => place.under(),
                    };
                    popover(hang, width, picks, chose, window, cx);
                })
            })
            .when(self.focused, |el| el.child(ring(20.0)))
            .into_any_element()
    }
}

impl RenderOnce for Choice {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Too many to sit side by side: a pop-up of them.
        if self.items.len() > 3 && matches!(self.items.first(), Some(Item::Words(_))) {
            return self.pop_up(window);
        }
        let n = self.items.len().max(1);
        let chosen = self.chosen.min(n - 1);
        let icons = matches!(self.items.first(), Some(Item::Icon(..)));
        let pill_id = part(&self.id, "pill");
        let hold_id = part(&self.id, "hold");
        let grab_id = part(&self.id, "grab");
        let out_id = self.id.clone();
        // Equal parts, as wide as the longest words need, measured in the
        // font they are drawn in.
        let large = icons && self.large;
        let part = match icons {
            true if large => 36.0,
            true => 32.0,
            false => {
                let longest = self.items.iter().map(|item| match item {
                    Item::Words(words) | Item::Icon(_, words) => words_width(words, window),
                });
                longest.fold(0.0, f32::max) + 32.0
            }
        };
        // Parts share what room there is: as wide as their words need when
        // it is there, narrower (the words cut short) when it is not. The
        // pill is a share of the row, so it lands on its part either way.
        // Icons sit 6 px apart: each part has half of that on each side.
        // Every choice is a button's height; a large tab bar is theme::CONTROL_LARGE.
        let (height, inset) = if large { (36.0, 2.0) } else { (32.0, 0.0) };
        let part = part + 2.0 * inset;
        let share = 1.0 / n as f32;
        // The pill hops out of the capsule, swollen, for the trip to the
        // chosen part, stretching on the way, and lands with a wobble.
        let rest = [part - 2.0 * inset, height];
        let lifted = [rest[0] * 1.07 + 4.0, height * 1.3];
        let (at, [w, h], g) = match self.pose {
            Some(at) => (at, rest, f32::from(u8::from((at - chosen as f32).abs() > 0.02))),
            None => {
                let id = pill_id;
                let target = chosen as f32 * part;
                let f = thumb(id, target, feel::HOME, false, rest, lifted, window, cx);
                (
                    f.at / part,
                    f.size,
                    rests_as_glass(glassy(&self.id, afloat(&f, false), window, cx), window),
                )
            }
        };
        let (dx, dy) = ((w - rest[0]) / 2.0, (h - rest[1]) / 2.0);
        // Held anywhere on the bar, the pill is drawn out after the pointer.
        let hold: Handler<f32> = Rc::new(|_, _, _| {});
        let pad = 4.0;
        let bar = div().id(self.id.clone());
        let (bar, drag) = draggable(hold_id, bar, across, Some(hold), window, cx);
        let middle = (
            f32::from(drag.bounds.left()) + pad - inset + (at + 0.5) * part,
            f32::from(drag.bounds.top()) + pad + height / 2.0,
        );
        let on = grabbed(&drag, middle, rest);
        let grab = latched(grab_id, drag.held, on, window, cx);
        let pull = drawn_out(&out_id, from_middle(&drag, middle), grab, 30.0, window, cx);
        let g = g.max((pull[0].abs() + pull[1].abs()).min(6.0) / 6.0);
        let pill = div()
            .absolute()
            .left(px(inset - dx))
            .right(px(inset - dx))
            .top(px(-dy))
            .bottom(px(-dy))
            .rounded_full();
        let rest = if icons { 0.9 } else { 1.0 };
        let pill =
            turning(pill, g, rest, theme::pill_moving(), theme::pill_shadows(), pull, window);
        let pill = div()
            .absolute()
            .top(px(0.0))
            .left(relative(at.clamp(0.0, (n - 1) as f32) * share))
            .w(relative(share))
            .h(px(height))
            .child(pill);
        let mut parts = div().relative().flex_auto().min_w_0().flex().child(pill);
        for (at_item, item) in self.items.into_iter().enumerate() {
            let here = at_item == chosen;
            // The chosen one's words go from dark on white to ink on glass
            // as the pill turns, never in one step.
            let words = if here { mix(theme::on_white(), ink(), g) } else { theme::unchosen() };
            let (content, name) = match item {
                Item::Words(text) => (
                    div()
                        .min_w_0()
                        .px(px(8.0))
                        .truncate()
                        .text_size(tx(LABEL))
                        .font_weight(FontWeight::MEDIUM)
                        .child(text.clone()),
                    text,
                ),
                Item::Icon(glyph, name) => {
                    let size = if large { ICON_LARGE_TAB } else { ICON_SMALL };
                    (div().child(icon(glyph, size, words)), name)
                }
            };
            let change = self.change.clone();
            let segment = div()
                .id(at_item)
                .relative()
                .flex_1()
                .flex_basis(px(part))
                .min_w_0()
                .h(px(height))
                .px(px(inset))
                .text_color(words)
                .role(if icons { Role::Tab } else { Role::RadioButton })
                .aria_label(name.clone())
                .aria_selected(here);
            let tip_name = name;
            // The others are drops of jelly under the pointer; the chosen one
            // has its pill.
            let segment = match (here, change) {
                (false, Some(change)) => jelly(segment, Look::Bare, None)
                    .cursor_pointer()
                    .on_click(move |_, window, cx| change(&at_item, window, cx)),
                _ => segment,
            };
            let segment = segment.child(
                div().relative().size_full().flex().items_center().justify_center().child(content),
            );
            // A segment of glyphs says what it is on hover.
            parts = parts.child(if icons { tipped(segment, tip_name) } else { segment });
        }
        glass(
            bar.relative()
                .flex()
                // Its own width, so nothing beside it squeezes it; narrower
                // (the words cut short) only where the row has less room.
                .w(px(n as f32 * part + 2.0 * (pad - inset)))
                .min_w_0()
                .max_w_full()
                .py(px(pad))
                .px(px(pad - inset))
                .rounded_full()
                .role(if icons { Role::TabList } else { Role::RadioGroup })
                .child(parts),
        )
        .when(self.focused, |el| el.child(ring((height + 2.0 * pad) / 2.0)))
        .into_any_element()
    }
}

const ICON_LARGE_TAB: f32 = 20.0;

/// How wide a choice's words are drawn: medium weight, label size.
fn words_width(words: &SharedString, window: &mut Window) -> f32 {
    let font = gpui::Font { weight: FontWeight::MEDIUM, ..gpui::font(theme::font()) };
    let run = gpui::TextRun {
        len: words.len(),
        font,
        color: ink(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(words.clone(), tx(LABEL), &[run], None);
    f32::from(line.width)
}

/// Use for: an action beside others: Cancel, Forget, Add. A glass capsule;
/// pressed, it swells after the pointer and springs back.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let (id, label) = (id.into(), label.into());
    capsule(id.clone())
        .px(px(18.0))
        .text_color(ink())
        .aria_label(label.clone())
        .child(Jelly { id: part(&id, "jelly"), look: Look::Capsule, radius: None })
        .child(div().relative().child(label))
}

/// Use for: the one main action in view (Connect, Save): the accent.
/// Never two at once. Pressed, it swells and springs back.
pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let (id, label) = (id.into(), label.into());
    capsule(id.clone())
        .px(px(20.0))
        .text_color(theme::on_accent())
        .aria_label(label.clone())
        .child(Jelly { id: part(&id, "jelly"), look: Look::Accent, radius: None })
        .child(div().relative().child(label))
}

fn capsule(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id.into())
        .relative()
        .flex_none()
        .h(px(theme::CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .text_size(tx(BODY))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .role(Role::Button)
}

/// Use for: an action shown as an icon (+, mute, the mic). `name` is what
/// screen readers say. Pressed, it swells.
pub fn round_button(
    id: impl Into<ElementId>,
    glyph: &'static [u8],
    name: impl Into<SharedString>,
) -> Stateful<Div> {
    round(id.into(), glyph, name.into(), Look::Round)
}

/// Use for: a round button that is real glass at rest, as the blobs on the
/// bar are, where the window has [`lenses`] and nothing is ever drawn over
/// the button; elsewhere it is a [`round_button`]. A menu hung
/// [`Hang::Over`] pours out of one of these.
pub fn lens_button(
    id: impl Into<ElementId>,
    glyph: &'static [u8],
    name: impl Into<SharedString>,
) -> Stateful<Div> {
    round(id.into(), glyph, name.into(), Look::Lens)
}

fn round(id: ElementId, glyph: &'static [u8], name: SharedString, look: Look) -> Stateful<Div> {
    let button = div()
        .id(id.clone())
        .relative()
        .flex_none()
        .size(px(ROUND))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(name.clone())
        .child(Jelly { id: part(&id, "jelly"), look, radius: None })
        .child(icon(glyph, ICON, ink()));
    tipped(button, name)
}

// Tooltips

/// How long the pointer rests on a control before its tooltip shows.
const TIP_AFTER: Duration = Duration::from_millis(500);
/// How long a tooltip takes to fade in: the hover and press time.
const TIP_FADE: Duration = Duration::from_millis(120);
/// Between a control and its tooltip, and the least left to a window's edge.
const TIP_GAP: f32 = 8.0;
const TIP_EDGE: f32 = 6.0;

/// Where a tooltip's top left goes: under the control (`x y w h`) and
/// centred on it, above it when there is no room under, and never past the
/// window's edges. All in the window's pixels.
fn tip_origin(
    [x, y, w, h]: [f32; 4],
    [tip_w, tip_h]: [f32; 2],
    [win_w, win_h]: [f32; 2],
) -> [f32; 2] {
    let left = (x + (w - tip_w) / 2.0).clamp(TIP_EDGE, (win_w - tip_w - TIP_EDGE).max(TIP_EDGE));
    let below = y + h + TIP_GAP;
    let above = y - TIP_GAP - tip_h;
    let top = if below + tip_h + TIP_EDGE <= win_h || above < TIP_EDGE { below } else { above };
    [left, top]
}

/// How much of a tooltip shows `shown` after it came, 0 to 1. Reduced
/// motion or not, it only fades: nothing grows.
fn tip_alpha(shown: Duration) -> f32 {
    (shown.as_secs_f32() / TIP_FADE.as_secs_f32()).clamp(0.0, 1.0)
}

thread_local! {
    /// The key each control was told to show in its tooltip this frame,
    /// taken by the tooltip when it is built.
    static TIP_KEYS: std::cell::RefCell<std::collections::HashMap<ElementId, SharedString>> =
        Default::default();
    /// A button is down: no tooltip shows meanwhile.
    static PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Use for: telling a control the key that does the same, shown in its
/// tooltip: `round_button("full", icons::EXPAND, "Full screen").key("F")`.
pub trait Keyed: Sized {
    fn key(self, key: impl Into<SharedString>) -> Self;
}

impl Keyed for Stateful<Div> {
    fn key(mut self, key: impl Into<SharedString>) -> Self {
        if let Some(id) = self.interactivity().element_id.clone() {
            TIP_KEYS.with_borrow_mut(|keys| keys.insert(id, key.into()));
        }
        self
    }
}

/// Use for: a tooltip on a control that has an id: `words` says what it
/// does, in sentence case. Every icon-only part has one already (from its
/// name); this is for the rest: a labelled button, a slider in a wrapper.
/// It shows after the pointer rests, under the control (above it near the
/// bottom), and goes as the pointer leaves or a button goes down.
pub fn tipped(mut el: Stateful<Div>, words: impl Into<SharedString>) -> Stateful<Div> {
    let words = words.into();
    let Some(id) = el.interactivity().element_id.clone().filter(|_| !words.is_empty()) else {
        return el;
    };
    el.child(Tip { id, words })
}

/// The overlay that carries a control's tooltip: it covers the control,
/// takes no events and has no look.
#[derive(IntoElement)]
struct Tip {
    id: ElementId,
    words: SharedString,
}

impl RenderOnce for Tip {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let key = TIP_KEYS.with_borrow_mut(|keys| keys.remove(&self.id));
        let place = Place::default();
        let (words, at) = (self.words, place.clone());
        div()
            .id(part(&self.id, "tip"))
            .absolute()
            .size_full()
            .child(
                canvas(
                    {
                        let place = place.0.clone();
                        move |bounds, _, _| place.set(bounds)
                    },
                    |_, _, window, _| {
                        window.on_mouse_event(|event: &MouseMoveEvent, phase, _, _| {
                            if phase == gpui::DispatchPhase::Capture {
                                PRESSED.set(event.pressed_button.is_some());
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .tooltip_show_delay(TIP_AFTER)
            .tooltip(move |window, cx| {
                show_tip(words.clone(), key.clone(), at.bounds(), window, cx)
            })
    }
}

/// The tooltip for the control at `at`, made when the pointer has rested.
fn show_tip(
    words: SharedString,
    key: Option<SharedString>,
    at: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    // The words' width, to centre them under the control.
    let key_width = key.as_ref().map(|key| words_width(key, window) * CAPTION / LABEL);
    let pad = f32::from(sp(S3));
    let width = 2.0 * pad
        + words_width(&words, window)
        + key_width.map_or(0.0, |key| f32::from(sp(S2)) * 3.0 + key);
    let [x, y, w, h] = [at.origin.x, at.origin.y, at.size.width, at.size.height].map(f32::from);
    let [left, top] = tip_origin([x, y, w, h], [width, theme::SMALL], {
        let size = window.viewport_size();
        [f32::from(size.width), f32::from(size.height)]
    });
    // gpui puts the tooltip's top left a pixel off the pointer; it holds
    // an empty box there and the pill is laid from it.
    let anchor = window.mouse_position() + point(px(1.0), px(1.0));
    let hidden = PRESSED.get() || cx.has_active_drag();
    cx.new(|_| TipView {
        words,
        key,
        at: point(px(left) - anchor.x, px(top) - anchor.y),
        width,
        born: Instant::now(),
        hidden,
    })
    .into()
}

/// A tooltip: a small pill of words and, if there is one, the key as a
/// chip, fading in.
struct TipView {
    words: SharedString,
    key: Option<SharedString>,
    /// Its top left from the empty box gpui places at the pointer.
    at: gpui::Point<Pixels>,
    width: f32,
    born: Instant,
    /// A button was down when it came: it shows nothing.
    hidden: bool,
}

impl Render for TipView {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let alpha = tip_alpha(self.born.elapsed());
        if alpha < 1.0 {
            window.request_animation_frame();
        }
        let pill = (!self.hidden).then(|| {
            glass(div())
                .bg(theme::float_fill())
                .absolute()
                .left(self.at.x)
                .top(self.at.y)
                .w(px(self.width))
                .h(px(theme::SMALL))
                .flex()
                .items_center()
                .justify_center()
                .gap(sp(S2))
                .rounded_full()
                .whitespace_nowrap()
                .opacity(alpha)
                .font_family(theme::font())
                .text_size(tx(LABEL))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink())
                .child(self.words.clone())
                .children(self.key.clone().map(chip))
        });
        div().w(px(0.0)).h(px(0.0)).children(pill)
    }
}

/// A round button's size at rest.
const ROUND: f32 = theme::CONTROL;

/// Use for: anything pressed that is not one of the parts above (the bar's
/// items, a toolbar's glyphs, a tile, a menu's lines): `el`, `.relative()`
/// with an id and before its content, answers the pointer as one jelly in
/// `look`, a capsule or `radius` corners. Floating, it swells under the
/// pointer and leans after it when pressed and pulled, as the buttons do;
/// every other look ([`Look::Bare`], [`Look::Fill`], [`Look::Flush`]) keeps
/// its shape and only fades lit and pressed. Only the fill moves, never the
/// words or the icon. A jelly inside another (a button in a row) is the only one lit
/// or pressed under the pointer.
pub fn jelly(mut el: Stateful<Div>, look: Look, radius: Option<f32>) -> Stateful<Div> {
    let id = el.interactivity().element_id.clone().unwrap_or_else(|| "jelly".into());
    el.child(Jelly { id: part(&id, "jelly"), look, radius })
}

/// A pressed thing's fill as a drop of jelly. Neither swell nor lean with
/// reduced motion: `feel::Press` says so.
#[derive(IntoElement)]
struct Jelly {
    id: ElementId,
    look: Look,
    radius: Option<f32>,
}

/// What a [`jelly`] is filled with.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// A round button's glass.
    Round,
    /// The same, as a real lens the compositor lays on it at rest.
    Lens,
    /// A capsule's glass, and the accent.
    Capsule,
    Accent,
    /// Nothing at rest; lit under the pointer, more under a press: a bare
    /// glyph, a segment, the bar's items.
    Bare,
    /// Its own fill, lit and pressed over: a tile, a notice's word.
    Fill(Hsla),
    /// Flush in a card or list (a row, a menu's line): never moves, only
    /// fades lit and pressed.
    Flush,
}

/// Where a jelly is and whether it is held, kept between frames.
#[derive(Clone, Copy, Default)]
struct Touch {
    bounds: Bounds<Pixels>,
    held: bool,
    /// Under the pointer, and no jelly inside it is.
    over: bool,
    /// Where the press went down, and how far it is pulled since.
    from: gpui::Point<Pixels>,
    pull: [f32; 2],
}

thread_local! {
    /// The pointer's event has been taken by a jelly (or a switch, a
    /// slider) inside the ones that hear it next: those are not under it.
    /// The innermost hears it first, as events bubble.
    static CLAIMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the jelly told `phase` of an event under it is the innermost:
/// every event starts unclaimed, and the first under it takes it.
fn claim(phase: gpui::DispatchPhase, under: bool) -> bool {
    match phase {
        gpui::DispatchPhase::Capture => {
            CLAIMED.set(false);
            false
        }
        gpui::DispatchPhase::Bubble => under && !CLAIMED.replace(true),
    }
}

impl RenderOnce for Jelly {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let touch = window.use_keyed_state(part(&self.id, "touch"), cx, |_, _| Touch::default());
        let Touch { bounds, held, over, pull, .. } = *touch.read(cx);
        let size = [f32::from(bounds.size.width), f32::from(bounds.size.height)];
        let step = |press: &mut Press, dt| {
            let f = press.step(held, over, pull, size, dt);
            (f, f.moving)
        };
        let f: PressFrame = stepped(part(&self.id, "press"), Press::default, step, window, cx);
        let (shine, amount) = (f.lit, f.amount.clamp(0.0, 1.0));
        // Swells under the pointer; pressed, it swells more and stretches
        // after the pointer, held back as by a rubber band. As insets, so it
        // fits anything of any size.
        let [gx, gy] = match self.look {
            Look::Round | Look::Lens | Look::Capsule | Look::Accent => f.grow,
            Look::Bare | Look::Fill(_) | Look::Flush => [0.0; 2],
        };
        // A glass button's own body is drawn out after the pointer: the side
        // toward it reaches out, the far side stays, and it thins a little
        // across, as one smooth shape.
        let [px_, py_] = match self.look {
            Look::Round | Look::Lens | Look::Capsule | Look::Accent => f.drawn,
            _ => [0.0; 2],
        };
        // The swell alone: the pull is the reach below, not a widening.
        let (gx, gy) = match (px_, py_) == (0.0, 0.0) {
            true => (gx, gy),
            false => {
                (gx - px_.abs() * 0.55 + py_.abs() * 0.22, gy - py_.abs() * 0.55 + px_.abs() * 0.22)
            }
        };
        let (out_x, out_y) = (gx / 2.0 - py_.abs() * 0.07, gy / 2.0 - px_.abs() * 0.07);
        let glass = theme::glass_fill().blend(theme::glass_lit().opacity(shine));
        let (fill, shadows) = match self.look {
            Look::Accent => {
                let accent = theme::accent();
                let [rest, down] =
                    [false, true].map(|held| theme::accent_fill(accent, held, shine));
                (mix(rest, down, amount), theme::accent_shadows(accent))
            }
            Look::Round | Look::Lens | Look::Capsule => {
                (mix(glass, pressed(), amount), theme::glass_shadows())
            }
            Look::Fill(own) => (lit_over(own, shine, amount), Vec::new()),
            Look::Bare | Look::Flush => {
                (lit_over(gpui::transparent_black(), shine, amount), Vec::new())
            }
        };
        // Under a real lens only a faint fill, lit by the pointer: the lens
        // has its own rim and shadow.
        let lens = self.look == Look::Lens && lenses_here(window);
        let (fill, shadows) = match lens {
            true => (theme::lens_fill(0.08 * shine + (0.14 - 0.08 * shine) * amount), Vec::new()),
            false => (fill, shadows),
        };
        let glass = div()
            .absolute()
            .left(px(-out_x + px_.min(0.0)))
            .right(px(-out_x - px_.max(0.0)))
            .top(px(-out_y + py_.min(0.0)))
            .bottom(px(-out_y - py_.max(0.0)))
            .bg(fill)
            .shadow(shadows);
        let glass = match self.radius {
            Some(r) => glass.rounded(px(r)),
            None => glass.rounded_full(),
        };
        // Inside the fill, so the lens swells with it.
        let press = [amount, f.bend];
        let glass = glass.when(lens, |glass| {
            glass.child(pressed_spot(1.0, None, Material::Control, press, [0.0; 2]))
        });
        let (keep, track) = (touch.clone(), touch);
        // Its whole shape, measured to tell hover and press, as GPUI's own
        // `.hover` does: what lies over it in the window covers it.
        // Pinned to the corner: unpinned, it starts inside its parent's padding.
        div().absolute().top_0().left_0().size_full().child(glass).child(
            canvas(
                move |bounds, window, cx| {
                    keep.update(cx, |touch, _| touch.bounds = bounds);
                    window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal)
                },
                move |_, hitbox, window, _| {
                    let (moved, down, gone, hit) =
                        (track.clone(), track.clone(), track.clone(), hitbox.clone());
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        let over = claim(phase, hit.is_hovered(window));
                        if phase == gpui::DispatchPhase::Capture {
                            return;
                        }
                        let now = *moved.read(cx);
                        // The release may have gone to a popover that grabbed
                        // the pointer: no button down now is no press.
                        let held = now.held && event.pressed_button.is_some();
                        let d = event.position - now.from;
                        let pull = if held { [f32::from(d.x), f32::from(d.y)] } else { now.pull };
                        if (over, pull, held) != (now.over, now.pull, now.held) {
                            moved.update(cx, |touch, cx| {
                                (touch.over, touch.pull, touch.held) = (over, pull, held);
                                cx.notify();
                            });
                        }
                    });
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        let under = event.button == MouseButton::Left && hitbox.is_hovered(window);
                        if claim(phase, under) {
                            let at = event.position;
                            down.update(cx, |touch, cx| {
                                (touch.held, touch.over, touch.from) = (true, true, at);
                                touch.pull = [0.0; 2];
                                cx.notify();
                            });
                        }
                    });
                    window.on_mouse_event(move |_: &MouseExitEvent, _, _, cx| {
                        if gone.read(cx).over {
                            gone.update(cx, |touch, cx| {
                                touch.over = false;
                                cx.notify();
                            });
                        }
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                        if track.read(cx).held {
                            track.update(cx, |touch, cx| {
                                touch.held = false;
                                cx.notify();
                            });
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
    }
}

/// Use for: an amount as an arc, the volume on the Sound page: 270° of
/// track, the accent up to `value`, a slider's bead at its end, and a big
/// value inside. Drag round it to change it.
pub fn dial(id: impl Into<ElementId>, value: f32, caption: impl Into<SharedString>) -> Dial {
    Dial { id: id.into(), value, caption: caption.into(), size: 220.0, change: None }
}

#[derive(IntoElement)]
pub struct Dial {
    id: ElementId,
    value: f32,
    caption: SharedString,
    size: f32,
    change: Option<Handler<f32>>,
}

impl Dial {
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn on_change(mut self, f: impl Fn(&f32, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(f));
        self
    }
}

/// The arc starts at the bottom left and turns 270° clockwise.
const ARC_FROM: f32 = 135.0;
const ARC_SPAN: f32 = 270.0;

fn round_dial(bounds: Bounds<Pixels>, at: gpui::Point<Pixels>) -> f32 {
    let c = bounds.center();
    let (dx, dy) = (f32::from(at.x - c.x), f32::from(at.y - c.y));
    let turned = (dy.atan2(dx).to_degrees() - ARC_FROM).rem_euclid(360.0);
    // Past the end, in the gap at the bottom: the nearer end.
    if turned > ARC_SPAN {
        if turned > ARC_SPAN + 45.0 { 0.0 } else { 1.0 }
    } else {
        turned / ARC_SPAN
    }
}

impl RenderOnce for Dial {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let value = self.value.clamp(0.0, 1.0);
        let size = self.size;
        let stroke = (size / 18.0).round();
        let (track, fill) = (well(), theme::accent());
        let percent = format!("{}", (value * 100.0).round() as i32);
        let el = div()
            .id(self.id.clone())
            .relative()
            .flex_none()
            .size(px(size))
            .role(Role::Slider)
            .aria_label(self.caption.clone())
            .aria_numeric_value(f64::from(value));
        let (el, drag) = draggable(part(&self.id, "drag"), el, round_dial, self.change, window, cx);
        let held = drag.held;
        // The bead is the slider's: it swells when held, follows the finger
        // tightly, wobbles into place and turns to glass as it moves. Its
        // place is an angle, so it runs round the arc.
        let (bead_rest, bead_lifted) = (stroke + 10.0, stroke + 22.0);
        let (rest, lifted) = ([bead_rest; 2], [bead_lifted; 2]);
        let follow = if held { feel::DRAGGED } else { feel::HOME };
        let f =
            thumb(part(&self.id, "bead"), value * ARC_SPAN, follow, held, rest, lifted, window, cx);
        // Swells evenly: a stretch along the way would point the wrong way
        // round most of the arc.
        let across = (f.size[0] + f.size[1]) / 2.0;
        let (w, h) = (across, across);
        let (middle, turn) = (size / 2.0, (ARC_FROM + f.at).to_radians());
        let reach = size / 2.0 - stroke;
        let centre = (
            f32::from(drag.bounds.left()) + middle + reach * turn.cos(),
            f32::from(drag.bounds.top()) + middle + reach * turn.sin(),
        );
        let on = grabbed(&drag, centre, rest);
        let grab = latched(part(&self.id, "grab"), held, on, window, cx);
        let pull = drawn_out(&self.id, from_middle(&drag, centre), grab, 36.0, window, cx);
        let active = afloat(&f, held) || pull.iter().any(|p| p.abs() > 0.4);
        let g = glassy(&self.id, active, window, cx);
        let bead = div()
            .absolute()
            .left(px(middle + reach * turn.cos() - w / 2.0))
            .top(px(middle + reach * turn.sin() - h / 2.0))
            .w(px(w))
            .h(px(h))
            .rounded_full();
        let bead = turning(bead, g, 1.0, theme::bead_moving(), theme::bead_shadows(), pull, window);
        el.child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let c = bounds.center();
                    let r = f32::from(bounds.size.width) / 2.0 - stroke;
                    let at = |turn: f32| {
                        let a = (ARC_FROM + ARC_SPAN * turn).to_radians();
                        point(c.x + px(r * a.cos()), c.y + px(r * a.sin()))
                    };
                    let arc = |to: f32| {
                        let mut path = PathBuilder::stroke(px(stroke));
                        path.move_to(at(0.0));
                        let steps = (to * 90.0).ceil().max(1.0) as usize;
                        for step in 1..=steps {
                            path.line_to(at(to * step as f32 / steps as f32));
                        }
                        path.build().ok()
                    };
                    // Round ends, drawn as dots.
                    let dot = |window: &mut Window, turn: f32, d: f32, colour: Hsla| {
                        let p = at(turn);
                        let bounds = Bounds::new(
                            point(p.x - px(d / 2.0), p.y - px(d / 2.0)),
                            gpui::size(px(d), px(d)),
                        );
                        window.paint_quad(gpui::fill(bounds, colour).corner_radii(px(d / 2.0)));
                    };
                    if let Some(path) = arc(1.0) {
                        window.paint_path(path, track);
                    }
                    dot(window, 0.0, stroke, track);
                    dot(window, 1.0, stroke, track);
                    if value > 0.0
                        && let Some(path) = arc(value)
                    {
                        window.paint_path(path, fill);
                    }
                    dot(window, 0.0, stroke, if value > 0.0 { fill } else { track });
                },
            )
            .absolute()
            .size_full(),
        )
        .child(bead)
        .child(
            div()
                .absolute()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(big_value(percent, "%", (size * 0.29).round()))
                .child(div().text_size(tx(LABEL)).text_color(quiet()).child(self.caption)),
        )
    }
}

/// Use for: music playing, beside what plays: bars that dance, one per
/// band, low to high, centred. Never a level the user sets; see [`meter`].
pub fn music_meter(levels: [f32; 8], colour: Hsla, tall: f32) -> Div {
    let mut row = div().flex().items_center().gap(px(tall / 9.0)).h(px(tall));
    for level in levels {
        let height = (tall * (0.18 + 0.82 * level)).max(2.0);
        row = row.child(div().w(px(tall / 6.0)).h(px(height)).rounded(px(tall / 12.0)).bg(colour));
    }
    row
}

/// Use for: a live level, the microphone's: bars that rise and fall,
/// quiet bands as dots. In [`theme::live`] green, never decoration.
pub fn meter(levels: &[f32], colour: Hsla, tall: f32) -> Div {
    let mut bars = div().flex().items_end().gap(px(4.0)).h(px(tall));
    for &level in levels {
        let level = level.clamp(0.0, 1.0);
        bars = bars.child(if level < 0.08 {
            div().size(px(6.0)).mb(px(0.0)).rounded_full().bg(theme::faint())
        } else {
            div().w(px(6.0)).h(px((tall * level).max(8.0))).rounded_full().bg(colour)
        });
    }
    bars
}

/// Use for: what is typed to find something, at the top of a sidebar or
/// list. The view owns the typing; this shows it, or `placeholder`.
pub fn search_field(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    placeholder: impl Into<SharedString>,
    focused: bool,
) -> Stateful<Div> {
    let text = text.into();
    let at = focused.then(|| text.chars().count());
    search_field_at(id, text, placeholder, at, focused)
}

/// A [`search_field`] with its caret at char `at` while it has the keys,
/// and its ring when `ring`: for a field whose caret moves (Files), or that
/// takes the keys before it shows a ring (Settings).
pub fn search_field_at(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    placeholder: impl Into<SharedString>,
    at: Option<usize>,
    ring: bool,
) -> Stateful<Div> {
    let (text, placeholder) = (text.into(), placeholder.into());
    div()
        .id(id.into())
        .relative()
        .flex()
        .items_center()
        .gap(sp(S2))
        .h(px(theme::FIELD_HEIGHT))
        .px(px(S3 + 2.0))
        .rounded_full()
        .bg(theme::field_fill())
        .shadow(theme::search_shadows())
        .role(Role::SearchInput)
        .aria_label(placeholder.clone())
        .cursor_text()
        .child(icon(icons::FIND, ICON_SMALL, quiet()))
        .child(field_words(&text, &placeholder, at, 18.0).flex_1().text_size(tx(BODY)))
        .when(ring, |el| el.child(self::ring(18.0)))
}

/// Use for: a page in a Settings-style sidebar: its colour tile, its
/// name; the chosen one rides on a raised glass pill.
pub fn sidebar_item(
    id: impl Into<ElementId>,
    glyph: &'static [u8],
    colour: Hsla,
    label: impl Into<SharedString>,
    chosen: bool,
) -> Stateful<Div> {
    let label = label.into();
    let el = div()
        .id(id.into())
        .relative()
        .flex()
        .items_center()
        .gap(px(10.0))
        .h(px(38.0))
        .px(px(10.0))
        .rounded(px(ROW_HIGHLIGHT_RADIUS))
        .cursor_pointer()
        .role(Role::Tab)
        .aria_selected(chosen)
        .aria_label(label.clone());
    lifted(el, chosen).child(icon_tile(glyph, colour, 26.0)).child(
        div()
            .text_size(tx(BODY))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink())
            .truncate()
            .child(label),
    )
}

/// Use for: a page in a sidebar that has a [`sidebar_marker`]: as
/// [`sidebar_item`], but the chosen one has no pill of its own; it tells the
/// marker where it lies, and the marker slides there.
pub fn sidebar_pick(
    id: impl Into<ElementId>,
    glyph: &'static [u8],
    colour: Hsla,
    label: impl Into<SharedString>,
    chosen: bool,
) -> Stateful<Div> {
    let label = label.into();
    let el = div()
        .id(id.into())
        .relative()
        .flex()
        .items_center()
        .gap(px(10.0))
        .h(px(38.0))
        .px(px(10.0))
        .rounded(px(ROW_HIGHLIGHT_RADIUS))
        .cursor_pointer()
        .role(Role::Tab)
        .aria_selected(chosen)
        .aria_label(label.clone());
    let el = match chosen {
        true => el.child(mark_here()),
        false => jelly(el, Look::Flush, Some(ROW_HIGHLIGHT_RADIUS)),
    };
    el.child(icon_tile(glyph, colour, 26.0)).child(
        div()
            .text_size(tx(BODY))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink())
            .truncate()
            .child(label),
    )
}

thread_local! {
    /// Where each window's chosen page lies and where its marker's room
    /// begins, `[x, y, w, h, origin x, origin y]`, as the last frame drew
    /// them.
    static MARK: std::cell::RefCell<std::collections::HashMap<u64, [f32; 6]>> =
        Default::default();
}

/// Tells the marker where the chosen page lies, and asks for a frame when
/// that is somewhere new, so the marker sets off.
fn mark_here() -> impl IntoElement {
    canvas(
        |bounds, window, _| {
            let id = window.window_handle().window_id().as_u64();
            let now = [bounds.left(), bounds.top(), bounds.size.width, bounds.size.height];
            let now = now.map(f32::from);
            let moved = MARK.with_borrow_mut(|marks| {
                let old = marks.entry(id).or_insert([0.0; 6]);
                let moved = old[..4] != now;
                old[..4].copy_from_slice(&now);
                moved
            });
            if moved {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    // All four edges, not a size: a row's padding is not part of its room.
    .inset_0()
}

/// How far the marker reaches past the page it marks, each side.
const MARK_OUT: f32 = 0.0;

/// Use for: the first child of a sidebar with [`sidebar_pick`]s: a pane of
/// clear glass behind the chosen page, which slides to the page chosen next
/// on a spring, as the pill of an iPhone's tab bar does. Real glass where
/// the window has lenses, so it bends the icon and the words under it;
/// elsewhere a raised pill.
pub fn sidebar_marker(id: impl Into<ElementId>) -> impl IntoElement {
    SidebarMarker { id: id.into() }
}

#[derive(IntoElement)]
struct SidebarMarker {
    id: ElementId,
}

impl RenderOnce for SidebarMarker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let win = window.window_handle().window_id().as_u64();
        let [x, y, w, h, ox, oy] =
            MARK.with_borrow(|marks| marks.get(&win).copied()).unwrap_or_default();
        let known = w > 0.0;
        // The pointer, while it is held down on the sidebar: it draws the
        // marker out toward it.
        let hand = window.use_keyed_state(part(&self.id, "hand"), cx, |_, _| (false, [0.0f32; 2]));
        let (held, at_hand) = *hand.read(cx);
        // Its room's corner: the next frame knows where it is.
        let room = canvas(
            move |bounds, _, _| {
                MARK.with_borrow_mut(|marks| {
                    if let Some(mark) = marks.get_mut(&win) {
                        mark[4] = f32::from(bounds.left());
                        mark[5] = f32::from(bounds.top());
                    }
                });
            },
            move |bounds, _, window, _| {
                let on = |hand: gpui::Entity<(bool, [f32; 2])>,
                          held: Option<bool>,
                          at: gpui::Point<Pixels>,
                          cx: &mut App| {
                    hand.update(cx, |hand, cx| {
                        hand.0 = held.unwrap_or(hand.0);
                        hand.1 = [f32::from(at.x), f32::from(at.y)];
                        cx.notify();
                    });
                };
                let (down, moved, up) = (hand.clone(), hand.clone(), hand.clone());
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    // Only a press on the marker's own glass takes hold of it.
                    let [x, y, w, h, ..] =
                        MARK.with_borrow(|marks| marks.get(&win).copied()).unwrap_or_default();
                    let glass = Bounds::new(point(px(x), px(y)), gpui::size(px(w), px(h)));
                    let _ = bounds;
                    if phase == gpui::DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && glass.contains(&event.position)
                    {
                        on(down.clone(), Some(true), event.position, cx);
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble && moved.read(cx).0 {
                        // A button let go where the window did not see it.
                        let lost = event.pressed_button.is_none();
                        on(moved.clone(), lost.then_some(false), event.position, cx);
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble && up.read(cx).0 {
                        on(up.clone(), Some(false), event.position, cx);
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        let slide = Tuning { response: 0.3, damping: 0.78 };
        let mut at =
            |name: &'static str, to: f32| follow(part(&self.id, name), to, slide, window, cx).value;
        let (mx, my) = (at("x", x - ox), at("y", y - oy));
        let (mw, mh) = (at("w", w), at("h", h));
        let pill = div()
            .absolute()
            .left(px(mx - MARK_OUT))
            .top(px(my))
            .w(px((mw + 2.0 * MARK_OUT).max(0.0)))
            .h(px(mh.max(0.0)))
            .rounded(px(ROW_HIGHLIGHT_RADIUS));
        let middle = (ox + mx + mw / 2.0, oy + my + mh / 2.0);
        let away = [at_hand[0] - middle.0, at_hand[1] - middle.1];
        let pull = drawn_out(&self.id, away, held, 30.0, window, cx);
        let pill = match (known, lenses_here(window)) {
            (false, _) => pill.invisible(),
            (true, true) => pill.bg(theme::lens_fill(0.0)).child(pressed_spot(
                1.0,
                Some(ROW_HIGHLIGHT_RADIUS),
                Material::Control,
                [0.0; 2],
                pull,
            )),
            (true, false) => match light() {
                true => pill.bg(theme::pure_white()).shadow(theme::raised_shadows()),
                false => pill.bg(theme::raised_glass()),
            },
        };
        div().absolute().inset_0().child(room).child(pill)
    }
}

/// Use for: one of a list to choose from (the launcher's results, the apps
/// to open something with, the tray): a 32 px picture, a name and a quiet
/// line under it. The chosen one rides the raised pill, as in the sidebar.
/// Anything at the end goes on with `.child`.
pub fn pick_row(
    id: impl Into<ElementId>,
    picture: impl IntoElement,
    title: impl Into<SharedString>,
    explain: impl Into<SharedString>,
    chosen: bool,
) -> Stateful<Div> {
    let (title, explain) = (title.into(), explain.into());
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(div().truncate().text_size(tx(BODY)).text_color(ink()).child(title.clone()))
        .when(!explain.is_empty(), |words| {
            words.child(div().truncate().text_size(tx(CAPTION)).text_color(quiet()).child(explain))
        });
    let el = div()
        .id(id.into())
        .relative()
        .flex_none()
        .h(px(PICK_ROW))
        .flex()
        .items_center()
        .gap(sp(S3))
        .px(px(10.0))
        .rounded(px(ROW_HIGHLIGHT_RADIUS))
        .cursor_pointer()
        .role(Role::ListBoxOption)
        .aria_selected(chosen)
        .aria_label(title);
    lifted(el, chosen)
        .child(
            div().flex_none().size(px(32.0)).flex().items_center().justify_center().child(picture),
        )
        .child(words)
}

/// How tall a [`pick_row`] is.
pub const PICK_ROW: f32 = 48.0;

/// The chosen thing's raised pill: white in the light, glass in the dark;
/// the others only light up under the pointer. Laid on what has its
/// content already; [`lifted`] is the same laid before it.
pub fn raised(el: Stateful<Div>, chosen: bool) -> Stateful<Div> {
    match chosen {
        true => lifted(el, true),
        false => el.hover(|s| s.bg(lit())).active(|s| s.bg(pressed())),
    }
}

/// Use for: [`raised`] on a line (`.relative()`, rounded as a row's
/// highlight) before its content: the others are flush jellies.
pub fn lifted(el: Stateful<Div>, chosen: bool) -> Stateful<Div> {
    match (chosen, light()) {
        (true, true) => el.bg(theme::pure_white()).shadow(theme::raised_shadows()),
        (true, false) => el.bg(theme::raised_glass()),
        (false, _) => jelly(el, Look::Flush, Some(ROW_HIGHLIGHT_RADIUS)),
    }
}

/// Use for: a small quiet word beside something, a key ("Alt 2") or a
/// count. A fill, never a border.
pub fn chip(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .h(px(22.0))
        .px(sp(S2))
        .flex()
        .items_center()
        .rounded_full()
        .bg(well())
        .text_size(tx(CAPTION))
        .font_features(tabular())
        .text_color(quiet())
        .child(text.into())
}

/// Use for: a line the keys type into right now (the launcher's search, a
/// password): a [`search_field`]'s capsule, taller, with a caret after the
/// words. `glyph` leads it; the view owns the typing.
pub fn typing_field(
    id: impl Into<ElementId>,
    glyph: Option<&'static [u8]>,
    text: impl Into<SharedString>,
    placeholder: impl Into<SharedString>,
) -> Stateful<Div> {
    let (text, placeholder) = (text.into(), placeholder.into());
    let words = field_words(&text, &placeholder, Some(text.chars().count()), 22.0);
    div()
        .id(id.into())
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .gap(sp(S3))
        .h(px(theme::CONTROL_LARGE))
        .px(sp(S4))
        .rounded_full()
        .bg(theme::field_fill())
        .shadow(theme::typing_shadows())
        .text_size(theme::tx(theme::HEADLINE))
        .aria_label(placeholder)
        .cursor_text()
        .when_some(glyph, |el, glyph| el.child(icon(glyph, ICON, quiet())))
        .child(words.flex_1().min_w_0())
}

/// Use for: the top of a dialog: its title (semibold 16) and one or two
/// lines of what it is about, quiet.
pub fn dialog_head(title: impl Into<SharedString>, explain: impl Into<SharedString>) -> Div {
    let explain = explain.into();
    div()
        .flex()
        .flex_col()
        .gap(sp(S1))
        .child(
            div()
                .text_size(tx(HERO))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink())
                .child(title.into()),
        )
        .when(!explain.is_empty(), |head| {
            head.child(div().text_size(tx(LABEL)).text_color(quiet()).child(explain))
        })
}

/// Use for: a dialog's surface, as tall as what it holds: once drawn, the
/// window grows or shrinks to `content`, which must not fill it.
pub fn fit_height(content: impl IntoElement) -> Div {
    div().size_full().child(content).on_children_prepainted(|children, window, cx| {
        let Some(wanted) = children.first().map(|child| child.size.height.ceil()) else {
            return;
        };
        let now = window.viewport_size();
        if (wanted - now.height).abs() >= px(1.0) {
            let to = gpui::Size::new(now.width, wanted);
            window.defer(cx, move |window, _| window.resize(to));
        }
    })
}

// Popovers

/// One line of a [`popover`]: its words, its keys at the right end,
/// whether it can be chosen now, and whether it is the one chosen (a check).
#[derive(Clone)]
pub struct Pick {
    pub words: SharedString,
    pub keys: SharedString,
    pub on: bool,
    pub chosen: bool,
}

/// A line of a popover that can be chosen.
pub fn pick(words: impl Into<SharedString>, keys: impl Into<SharedString>) -> Pick {
    Pick { words: words.into(), keys: keys.into(), on: true, chosen: false }
}

/// Where a popover hangs: under the control that opened it (its bounds in
/// the window), or at the pointer for a right-click.
#[derive(Clone, Debug)]
pub enum Hang {
    Under(Bounds<Pixels>),
    /// Poured out of a [`lens_button`] at a toolbar's right end, showing this
    /// glyph: the popup covers the button too and draws the glyph again on
    /// the glass the compositor lays there, as the bar's blobs carry theirs.
    Over(Bounds<Pixels>, Face),
    At(gpui::Point<Pixels>),
}

/// What the button a menu pours out of carries, drawn again on its glass: a
/// round button's glyph, or a pop-up capsule's words.
#[derive(Clone, Debug)]
pub enum Face {
    Glyph(&'static [u8]),
    Words(SharedString),
}

/// Where a control was laid out, for a popover to hang under. Made fresh
/// each frame: lay [`Place::keep`] in the control (which is `.relative()`)
/// and read [`Place::under`] in its click, both from the same frame.
#[derive(Clone, Default)]
pub struct Place(Rc<std::cell::Cell<Bounds<Pixels>>>);

impl Place {
    pub fn keep(&self) -> impl IntoElement {
        let place = self.0.clone();
        canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).absolute().size_full()
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.get()
    }

    pub fn under(&self) -> Hang {
        Hang::Under(self.0.get())
    }

    pub fn over(&self, glyph: &'static [u8]) -> Hang {
        Hang::Over(self.0.get(), Face::Glyph(glyph))
    }

    fn under_width(&self) -> Pixels {
        self.0.get().size.width
    }
}

/// A popover line's height.
const POP_LINE: f32 = 32.0;

/// Use for: a menu, or a list of choices: its own popup surface hanging from
/// `hang` in `window`, `width` wide, edge to edge the popover, so the
/// compositor's Panel glass lies behind it. Lit under the pointer, pressed
/// under a click; arrows, Return and Esc. Esc, a choice or a click outside
/// closes it. `chose` is told the line chosen, in `window`. When the
/// platform cannot open one, a line in the log says why.
pub fn popover(
    hang: Hang,
    width: f32,
    picks: Vec<Pick>,
    chose: impl Fn(&usize, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &mut App,
) -> Open {
    use gpui::popup::{PopupAnchor, PopupConstraintAdjustment as Fit, PopupGravity, PopupOptions};
    use jelly_core::theme::POPOVER_GAP;
    // A press on the button that opened it closes it (the compositor drops
    // its grab on any press outside) and then clicks: that click must not
    // open it again.
    if dismissed_just_now() {
        let shut = Open::default();
        shut.0.closed.set(true);
        return shut;
    }
    // Where no glass pours out of the button, the menu hangs under it.
    let hang = match hang {
        Hang::Over(bounds, _) if !POPOVER_POURS.load(std::sync::atomic::Ordering::Relaxed) => {
            Hang::Under(bounds)
        }
        hang => hang,
    };
    use PopupGravity::{BottomLeft as Leftward, BottomRight as Rightward};
    let lines = picks.len().max(1) as f32 * POP_LINE + 2.0 * f32::from(sp(S1));
    // Near a screen's edge it flips, then slides, then shortens and scrolls.
    let any = Fit::FLIP_X | Fit::FLIP_Y | Fit::SLIDE_X | Fit::SLIDE_Y | Fit::RESIZE_Y;
    let (anchor_rect, anchor, gravity, gap, fit, tall, mouth) = match hang {
        Hang::Under(bounds) => (bounds, PopupAnchor::BottomLeft, Rightward, 6.0, any, lines, None),
        // Its popup covers the button, so it only ever shortens; it goes
        // up when the window's screen has no room under it.
        Hang::Over(bounds, face) => {
            let tall = lines + f32::from(bounds.size.height) + POPOVER_GAP;
            let high = f32::from(window.viewport_size().height);
            let span = [f32::from(bounds.top()), f32::from(bounds.bottom())];
            let up = room(window).is_some_and(|[above, below]| {
                jelly_core::geom::menu_goes_up(above, below, high, span, tall)
            });
            let mouth = Some((bounds.size, face, up));
            match up {
                true => (
                    bounds,
                    PopupAnchor::BottomRight,
                    PopupGravity::TopLeft,
                    0.0,
                    Fit::RESIZE_Y,
                    tall,
                    mouth,
                ),
                false => (bounds, PopupAnchor::TopRight, Leftward, 0.0, Fit::RESIZE_Y, tall, mouth),
            }
        }
        Hang::At(at) => {
            let point = Bounds::new(at, gpui::size(px(1.0), px(1.0)));
            (point, PopupAnchor::TopLeft, Rightward, 0.0, any, lines, None)
        }
    };
    let parent = window.window_handle();
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            gpui::size(px(width), px(tall)),
        ))),
        titlebar: None,
        kind: gpui::WindowKind::AnchoredPopup(PopupOptions {
            parent,
            anchor_rect,
            anchor,
            gravity,
            constraint_adjustment: fit,
            offset: point(px(0.0), px(gap)),
            grab: true,
        }),
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let chose: Handler<usize> = Rc::new(chose);
    let opened = cx.open_window(options, move |window, cx| {
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            // However it ends, but a key or a choice, a press has done it.
            cx.on_release(|_, _| note_dismissed()).detach();
            Popover { picks, hover: None, keyed: false, chose, parent, focus, mouth }
        })
    });
    let open = Open::default();
    close_popovers(cx);
    SHOWN.with_borrow_mut(|shown| *shown = Some(open.clone()));
    let filled = open.0.clone();
    cx.spawn(async move |cx| match opened.await {
        Ok(pop) if filled.closed.get() => {
            let _ = pop.update(cx, |_, window, _| window.remove_window());
        }
        Ok(pop) => filled.pop.set(Some(pop)),
        Err(error) => log::warn!("could not open a popover: {error}"),
    })
    .detach();
    open
}

thread_local! {
    /// The one popover open: opening another, or a press in a window
    /// beside it, closes it.
    static SHOWN: std::cell::RefCell<Option<Open>> = Default::default();
}

thread_local! {
    /// When the last popover went, if a press did it.
    static DISMISSED: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    /// The popover that is going was closed on purpose, by a key or a choice.
    static ON_PURPOSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How long after a popover goes a click on its button is the same press.
const SAME_PRESS: std::time::Duration = std::time::Duration::from_millis(350);

fn note_dismissed() {
    let on_purpose = ON_PURPOSE.replace(false);
    DISMISSED.set((!on_purpose).then(Instant::now));
}

/// True once per dismissal: the click that ends the press that closed one.
fn dismissed_just_now() -> bool {
    DISMISSED.take().is_some_and(|at| at.elapsed() < SAME_PRESS)
}

/// Closes the popover that is open, if any.
pub fn close_popovers(cx: &mut App) {
    if let Some(open) = SHOWN.with_borrow_mut(Option::take) {
        open.close(cx);
    }
}

/// Closes the popover that is open, if any, because of a press outside it:
/// the click that ends that press must not open it again.
pub fn dismiss_popovers(cx: &mut App) {
    if let Some(open) = SHOWN.with_borrow_mut(Option::take) {
        open.dismiss(cx);
    }
}

/// A [`popover`] on its way, then open, until it closes.
#[derive(Clone, Default)]
pub struct Open(Rc<Opening>);

#[derive(Default)]
pub struct Opening {
    pop: std::cell::Cell<Option<gpui::WindowHandle<Popover>>>,
    /// Closed before the platform had made it: it goes as soon as it comes.
    closed: std::cell::Cell<bool>,
}

impl Open {
    pub fn close(&self, cx: &mut App) {
        self.end(true, cx);
    }

    /// Closed by a press: its button's click, which follows, is the same press.
    pub fn dismiss(&self, cx: &mut App) {
        self.end(false, cx);
    }

    fn end(&self, on_purpose: bool, cx: &mut App) {
        self.0.closed.set(true);
        if let Some(pop) = self.0.pop.take() {
            ON_PURPOSE.set(on_purpose);
            // Already gone: nobody will read the flag, so it must not linger.
            if pop.update(cx, |_, window, _| window.remove_window()).is_err() {
                ON_PURPOSE.set(false);
            }
        }
    }

    /// Still on its way or on screen: not closed by anyone, Esc, a choice
    /// or the compositor.
    pub fn is_open(&self, cx: &mut App) -> bool {
        !self.0.closed.get()
            && self.0.pop.get().is_none_or(|pop| pop.update(cx, |_, _, _| ()).is_ok())
    }

    /// Hands a key to the popover, for a window that kept the keyboard:
    /// true when it is open and took it.
    pub fn key(&self, key: &str, cx: &mut App) -> bool {
        let Some(pop) = self.0.pop.get() else { return false };
        pop.update(cx, |pop, window, cx| pop.key(key, window, cx)).unwrap_or(false)
    }
}

/// An open [`popover`].
pub struct Popover {
    picks: Vec<Pick>,
    hover: Option<usize>,
    /// The keys lit `hover`, not the pointer, whose line lights itself.
    keyed: bool,
    chose: Handler<usize>,
    parent: gpui::AnyWindowHandle,
    focus: gpui::FocusHandle,
    /// The button it pours out of, which its window covers: its size and
    /// glyph, drawn at the top right.
    /// Whether the menu went up, the button then at the bottom.
    mouth: Option<(gpui::Size<Pixels>, Face, bool)>,
}

impl Popover {
    /// A key, its own or handed on by the window it hangs from while that
    /// keeps the keyboard. False when it is not one of the popover's.
    pub fn key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let on: Vec<bool> = self.picks.iter().map(|p| p.on).collect();
        match key {
            "escape" => {
                ON_PURPOSE.set(true);
                window.remove_window()
            }
            "down" | "j" | "tab" => self.hover = step(&on, self.hover, true),
            "up" | "k" => self.hover = step(&on, self.hover, false),
            "enter" | "space" => {
                if let Some(at) = self.hover {
                    self.choose(at, window, cx);
                }
            }
            _ => return false,
        }
        self.keyed = true;
        cx.notify();
        true
    }

    fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.picks.get(at).is_some_and(|p| p.on) {
            return;
        }
        ON_PURPOSE.set(true);
        window.remove_window();
        // Told in the window it hangs from, once this one is gone.
        let (chose, parent) = (self.chose.clone(), self.parent);
        App::defer(cx, move |cx| {
            let _ = parent.update(cx, |_, window, cx| chose(&at, window, cx));
        });
    }
}

/// The next line that can be chosen from `from`, down or up, round the
/// ends; the first (or last) when none is lit yet.
fn step(on: &[bool], from: Option<usize>, down: bool) -> Option<usize> {
    let n = on.len();
    (1..=n)
        .map(|by| match (from, down) {
            (None, true) => by - 1,
            (None, false) => n - by,
            (Some(at), true) => (at + by) % n,
            (Some(at), false) => (at + n * by - by) % n,
        })
        .find(|&at| on[at])
}

impl Render for Popover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut surface = popover_surface()
            .id("popover")
            .role(Role::Menu)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|pop, event: &gpui::KeyDownEvent, window, cx| {
                if pop.key(&event.keystroke.key, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for (at, pick) in self.picks.iter().enumerate() {
            let keyed = self.keyed && self.hover == Some(at);
            let line = pick_line(at, pick, keyed).when(pick.on, |line| {
                line.on_hover(cx.listener(move |pop, over: &bool, _, cx| {
                    if *over && (pop.hover != Some(at) || pop.keyed) {
                        (pop.hover, pop.keyed) = (Some(at), false);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |pop, _, window, cx| pop.choose(at, window, cx)))
            });
            surface = surface.child(line);
        }
        // The button again, on its glass; a press on it or beside it closes.
        let up = self.mouth.as_ref().is_some_and(|(_, _, up)| *up);
        let top = self.mouth.clone().map(|(size, face, _)| {
            let face = match face {
                Face::Glyph(glyph) => icon(glyph, ICON, ink()).into_any_element(),
                Face::Words(words) => capsule_face(words).into_any_element(),
            };
            div()
                .flex_none()
                .w_full()
                .h(size.height + px(jelly_core::theme::POPOVER_GAP))
                .flex()
                .justify_end()
                .when(up, |el| el.items_end())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
                .child(
                    div()
                        .w(size.width)
                        .h(size.height)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(face),
                )
        });
        match up {
            true => div().size_full().flex().flex_col().child(surface).children(top),
            false => div().size_full().flex().flex_col().children(top).child(surface),
        }
    }
}

/// A popover's surface: the window's smoke over the compositor's Panel
/// glass, and nearly solid where none lies behind it (Solid, Minimal, or a
/// compositor too old to draw it), so it reads either way; the Panel's rim
/// as a sidebar imitates it.
fn popover_surface() -> Div {
    let fill = match POPOVER_GLASS.load(std::sync::atomic::Ordering::Relaxed) {
        true => theme::smoke(),
        false => theme::float_fill(),
    };
    div()
        .flex()
        .flex_col()
        .p(sp(S1))
        .rounded(px(jelly_core::theme::POPOVER_RADIUS))
        .bg(fill)
        .shadow(theme::panel_rim())
        .font_family(theme::font())
        .text_size(tx(LABEL))
        .text_color(ink())
}

/// A popover's line, `lit_now` by the keys; under the pointer it is a flush
/// jelly, lit and pressed.
fn pick_line(at: usize, pick: &Pick, lit_now: bool) -> Stateful<Div> {
    let radius = jelly_core::theme::nested(jelly_core::theme::POPOVER_RADIUS, S1);
    let line = div()
        .id(("pick", at))
        .relative()
        .flex_none()
        .h(px(POP_LINE))
        .flex()
        .items_center()
        .gap(sp(S2))
        .px(sp(S3))
        .rounded(px(radius))
        .role(Role::MenuItem)
        .aria_label(pick.words.clone())
        .aria_selected(pick.chosen)
        .text_color(if pick.on { ink() } else { theme::disabled() })
        .when(lit_now, |l| l.bg(lit()));
    let line = match pick.on {
        true => jelly(line, Look::Flush, Some(radius)).cursor_pointer(),
        false => line,
    };
    line.child(div().flex_1().min_w_0().truncate().child(pick.words.clone()))
        .child(div().text_size(tx(CAPTION)).text_color(quiet()).child(pick.keys.clone()))
        .when(pick.chosen, |line| line.child(icon(icons::CHECK, ICON_SMALL, ink())))
}

// Live lenses

/// The compositor draws live lenses: the look bends light.
static LENSES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// The lenses of the frame being drawn, by window.
    static LIVE: std::cell::RefCell<Vec<(u64, Lens)>> = Default::default();
    static COVERED: std::cell::RefCell<std::collections::HashSet<u64>> = Default::default();
    /// What each window told the compositor last.
    static SENT: std::cell::RefCell<std::collections::HashMap<u64, Vec<Lens>>> =
        Default::default();
}

static POPOVER_GLASS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// The room the compositor says each window of this process has above
    /// and below it on its screen, by app id; none until told, which means
    /// menus open down.
    static ROOMS: std::cell::RefCell<std::collections::HashMap<String, [f32; 2]>> =
        Default::default();
    /// The app id each window was opened with: gpui does not give it back.
    static APPS: std::cell::RefCell<std::collections::HashMap<u64, &'static str>> =
        Default::default();
}

/// Says which app a window is, as it opens: its menus ask for its own room.
pub fn set_app(window: &Window, app: &'static str) {
    let id = window.window_handle().window_id().as_u64();
    APPS.with_borrow_mut(|apps| apps.insert(id, app));
}

/// Told with every state: reads the room of this process's own windows.
pub fn set_room(windows: &[jelly_core::ipc::WindowName]) {
    ROOMS.set(rooms(windows, std::process::id()));
}

// shortcut: two file choosers at once share one room, tell them apart when that shows.
fn rooms(
    windows: &[jelly_core::ipc::WindowName],
    me: u32,
) -> std::collections::HashMap<String, [f32; 2]> {
    let mine = windows.iter().filter(|w| w.pid == Some(me));
    mine.filter_map(|w| Some((w.app_id.clone(), w.room?))).collect()
}

fn room(window: &Window) -> Option<[f32; 2]> {
    let id = window.window_handle().window_id().as_u64();
    let app = APPS.with_borrow(|apps| apps.get(&id).copied())?;
    ROOMS.with_borrow(|rooms| rooms.get(app).copied())
}

static POPOVER_POURS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// One lens: `[x, y, w, h, shown, radius, material, glow, tilt, pull x, pull y]` from the window's
/// corner; a negative radius is a capsule.
pub type Lens = [f32; 11];

static FLOATS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Told by the compositor whether it draws floats.
pub fn set_floats(on: bool) -> bool {
    FLOATS.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

fn floats_drawn() -> bool {
    FLOATS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The message that lays `lenses` on the window of app `app`.
pub fn lens_request(app: &str, lenses: &[Lens]) -> jelly_core::ipc::Request {
    let home = lenses.iter().find(|l| l[6] == HOME).map(|&[x, y, w, h, ..]| [x, y, w, h]);
    let lenses: Vec<_> = lenses.iter().filter(|l| l[6] != HOME).collect();
    jelly_core::ipc::Request::Lenses {
        app: app.into(),
        home,
        lenses: lenses.iter().map(|&&[x, y, w, h, ..]| [x, y, w, h]).collect(),
        shown: lenses.iter().map(|l| l[4]).collect(),
        radius: lenses.iter().map(|l| l[5]).collect(),
        material: lenses.iter().map(|l| l[6] as u8).collect(),
        glow: lenses.iter().map(|l| l[7]).collect(),
        tilt: lenses.iter().map(|l| l[8]).collect(),
        pull: lenses.iter().map(|l| [l[9], l[10]]).collect(),
    }
}

/// Told by the compositor whether it pours a menu out of its button.
pub fn set_popover_pours(on: bool) -> bool {
    POPOVER_POURS.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

/// Popups have glass behind them: menus and dialogs pour.
pub fn popover_glass() -> bool {
    POPOVER_GLASS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Use for: a dialog's card. Where it pours, the compositor's glass is its
/// body; elsewhere it is a solid card.
pub fn dialog_card() -> Div {
    let el = card();
    match popover_glass() {
        // The compositor's glass behind a popup has a popover's corners.
        true => el.rounded(px(jelly_core::theme::POPOVER_RADIUS)).bg(gpui::transparent_black()),
        false => {
            el.rounded(px(jelly_core::theme::PANEL_RADIUS)).bg(theme::float_fill()).shadow_lg()
        }
    }
}

/// A dialog poured out into a popup of its own, until [`Poured::close`].
pub struct Poured {
    pub width: f32,
    open: Rc<(std::cell::Cell<Option<gpui::AnyWindowHandle>>, std::cell::Cell<bool>)>,
}

impl Poured {
    /// As wide as `width` now; as tall as its card, as always.
    pub fn resize(&mut self, width: f32, cx: &mut App) {
        self.width = width;
        let Some(popup) = self.open.0.get() else { return };
        let _ = popup.update(cx, |_, window, _| {
            let tall = window.viewport_size().height;
            window.resize(gpui::size(px(width), tall));
        });
    }

    pub fn close(&self, cx: &mut App) {
        self.open.1.set(true);
        if let Some(window) = self.open.0.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
}

/// Use for: a dialog of `owner`'s window, `width` wide, that pours out of
/// `from` and comes to lie with its corner at `to` (both in the window).
/// `card` draws it, with `owner`'s listeners. The popup takes no keys: they
/// stay with the window.
pub fn pour<V: 'static>(
    owner: gpui::Entity<V>,
    from: Bounds<Pixels>,
    to: gpui::Point<Pixels>,
    width: f32,
    card: fn(&mut V, &mut Window, &mut Context<V>) -> Option<gpui::AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> Poured {
    use gpui::popup::{PopupAnchor, PopupConstraintAdjustment as Fit, PopupGravity, PopupOptions};
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            gpui::size(px(width), px(160.0)),
        ))),
        titlebar: None,
        focus: false,
        kind: gpui::WindowKind::AnchoredPopup(PopupOptions {
            parent: window.window_handle(),
            anchor_rect: from,
            anchor: PopupAnchor::TopLeft,
            gravity: PopupGravity::BottomRight,
            constraint_adjustment: Fit::SLIDE_X | Fit::SLIDE_Y | Fit::RESIZE_Y,
            offset: to - from.origin,
            grab: false,
        }),
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let poured = Poured { width, open: Default::default() };
    let open = poured.open.clone();
    // Not while the owner's window is drawing.
    window.defer(cx, move |_, cx| {
        if open.1.get() {
            return;
        }
        let opened = cx.open_window(options, move |_, cx| {
            cx.new(|cx| {
                cx.observe(&owner, |_, _, cx| cx.notify()).detach();
                let card: CardOf = Box::new(move |window, cx| {
                    owner.update(cx, |owner, cx| card(owner, window, cx))
                });
                Dialog { card }
            })
        });
        cx.spawn(async move |cx| match opened.await {
            Ok(pop) if open.1.get() => {
                let _ = pop.update(cx, |_, window, _| window.remove_window());
            }
            Ok(pop) => open.0.set(Some(pop.into())),
            Err(error) => log::warn!("could not open a dialog: {error}"),
        })
        .detach();
    });
    poured
}

type CardOf = Box<dyn Fn(&mut Window, &mut App) -> Option<gpui::AnyElement>>;

struct Dialog {
    card: CardOf,
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The popup is as tall as the card turns out to be.
        let measure = canvas(
            |bounds, window, cx| {
                let size = bounds.size;
                if (size.height - window.viewport_size().height).abs() > px(1.0) {
                    window.defer(cx, move |window, _| window.resize(size));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_start()
            .font_family(theme::font())
            .text_size(tx(BODY))
            .text_color(ink())
            .child(div().relative().flex_none().children((self.card)(window, cx)).child(measure))
    }
}

/// Told by the compositor whether it lays glass behind popovers.
pub fn set_popover_glass(on: bool) -> bool {
    POPOVER_GLASS.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

/// Told by the compositor whether it draws live lenses.
pub fn set_lenses(on: bool) -> bool {
    LENSES.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

fn lenses_drawn() -> bool {
    LENSES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The look is Liquid: glass lies behind the shell's windows. The
/// compositor says so with the lenses it draws, which only Liquid has.
pub fn liquid() -> bool {
    lenses_drawn()
}

/// Lenses are drawn in `window`: it has a [`lenses`] at its root, which
/// has run. Elsewhere a moving control keeps its drawn glass.
fn lenses_here(window: &Window) -> bool {
    let id = window.window_handle().window_id().as_u64();
    lenses_drawn() && !covered(id) && SENT.with_borrow(|sent| sent.contains_key(&id))
}

/// Where a control in motion lies, for its real lens, which shows so much
/// (0 to 1): its place goes to the compositor through [`lenses`].
fn lens_spot(shown: f32, radius: Option<f32>, material: Material) -> impl IntoElement {
    pressed_spot(shown, radius, material, [0.0; 2], [0.0; 2])
}

/// A [`lens_spot`] lit by a press, `[glow, tilt]`.
fn pressed_spot(
    shown: f32,
    radius: Option<f32>,
    material: Material,
    [glow, tilt]: [f32; 2],
    pull: [f32; 2],
) -> impl IntoElement {
    let (radius, material) = (radius.unwrap_or(-1.0), f32::from(material as u8));
    canvas(
        move |bounds, window, _| {
            let (x, y, w, h) = (bounds.left(), bounds.top(), bounds.size.width, bounds.size.height);
            let mask = window.content_mask().bounds;
            let mask = [mask.left(), mask.top(), mask.size.width, mask.size.height];
            if let Some(lens) = clip([x, y, w, h].map(f32::from), mask.map(f32::from)) {
                let id = window.window_handle().window_id().as_u64();
                let [x, y, w, h] = lens;
                let lens = [x, y, w, h, shown, radius, material, glow, tilt, pull[0], pull[1]];
                LIVE.with_borrow_mut(|live| live.push((id, lens)));
            }
        },
        |_, _, _, _| {},
    )
    // Pinned to the corner: unpinned, it starts inside its parent's padding.
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A lens only where it can be seen: gone once its middle is scrolled out
/// of sight, and cut to the edge before that.
fn clip([x, y, w, h]: [f32; 4], [sx, sy, sw, sh]: [f32; 4]) -> Option<[f32; 4]> {
    let (mx, my) = (x + w / 2.0, y + h / 2.0);
    if mx < sx || mx > sx + sw || my < sy || my > sy + sh {
        return None;
    }
    let (left, top) = (x.max(sx), y.max(sy));
    let (right, bottom) = ((x + w).min(sx + sw), (y + h).min(sy + sh));
    Some([left, top, right - left, bottom - top])
}

/// The lenses of window `id` this frame, if they differ from what it sent
/// last; its first frame always sends, to clear what an earlier one left.
/// Also says whether this is the window's first frame.
fn lenses_to_send(id: u64) -> (Option<Vec<Lens>>, bool) {
    let now: Vec<_> = LIVE.with_borrow_mut(|live| {
        let mine = live.iter().filter(|(of, _)| *of == id);
        // Half pixels, and how much it shows in 64ths: a spring's last
        // creep is not worth a message.
        let round = |[x, y, w, h, shown, radius, material, glow, tilt, px, py]: Lens| {
            let [x, y, w, h, px, py] = [x, y, w, h, px, py].map(|v| (v * 2.0).round() / 2.0);
            let [shown, glow, tilt] = [shown, glow, tilt].map(|v| (v * 64.0).round() / 64.0);
            [x, y, w, h, shown, radius, material, glow, tilt, px, py]
        };
        let mine = mine.filter(|_| !covered(id)).map(|(_, lens)| round(*lens)).collect();
        live.clear();
        mine
    });
    let last = SENT.with_borrow_mut(|sent| {
        forget_closed(sent);
        sent.insert(id, now.clone())
    });
    let first = last.is_none();
    ((last.as_ref() != Some(&now)).then_some(now), first)
}

/// Use for: once, last in a window's root, where the window's controls can
/// turn to real glass: hands `send` their lenses whenever they change,
/// each a [`Lens`], and an empty list once none show.
pub fn lenses(send: impl Fn(Vec<Lens>) + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            // Painted after every part has said where it is.
            let id = window.window_handle().window_id().as_u64();
            let (now, first) = lenses_to_send(id);
            if let Some(now) = now.filter(|_| lenses_drawn()) {
                send(now);
            }
            // Its controls drew without lenses, not knowing of this yet.
            if first {
                window.request_animation_frame();
            }
        },
    )
    .absolute()
    .size_0()
}

/// The maps below keep one entry per window, and closed windows never say
/// so: past a few dozen they start over, which costs a resend or a blink.
fn forget_closed<V>(map: &mut std::collections::HashMap<u64, V>) {
    if map.len() > 32 {
        map.clear();
    }
}

// Carets

/// How long a caret shows, then hides, as it blinks.
const BLINK: std::time::Duration = std::time::Duration::from_millis(530);

thread_local! {
    /// What each window's field held when last drawn, and since when: a
    /// caret stays lit while typed into and blinks once left alone.
    static TYPED: std::cell::RefCell<std::collections::HashMap<u64, (u64, Instant)>> =
        Default::default();
    /// When each window is next drawn for its caret's blink.
    static BLINKS: std::cell::RefCell<std::collections::HashMap<u64, Instant>> =
        Default::default();
}

/// A caret left alone this long shows: lit for the first [`BLINK`], dark
/// for the next, and so on. Also how long until it next turns.
fn caret_on(since: std::time::Duration) -> (bool, std::time::Duration) {
    let (blink, since) = (BLINK.as_millis(), since.as_millis());
    let left = blink - since % blink;
    ((since / blink).is_multiple_of(2), std::time::Duration::from_millis(left as u64))
}

/// Use for: where typing goes, in a field that has the keys: a 2 px bar
/// `tall` high in `colour` (the accent; a screenshot's words in their own),
/// taking no room, that blinks and stays lit while `typed` changes. One per
/// window: only one field has the keys.
// cost: one wake per window each 530 ms while its field has the keys and
// it is seen; none once the window loses the keys or the screens are off.
pub fn caret(typed: &str, tall: f32, colour: Hsla) -> impl IntoElement {
    let stamp = {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        typed.hash(&mut hash);
        hash.finish()
    };
    let bar = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let id = window.window_handle().window_id().as_u64();
            let now = Instant::now();
            let since = TYPED.with_borrow_mut(|typed| {
                forget_closed(typed);
                let (was, at) = typed.entry(id).or_insert((stamp, now));
                if *was != stamp {
                    (*was, *at) = (stamp, now);
                }
                now.duration_since(*at)
            });
            // Its window without the keys (another app, another workspace,
            // a fullscreen game), or nothing seen: no caret, and no wake-ups.
            // Drawn again when the window gets the keys back, or is seen.
            if !window.is_window_active() || theme::unseen() {
                return;
            }
            let (on, turns) = caret_on(since);
            // Tests take pictures at any moment: there it never blinks.
            let still = std::env::var_os("JELLY_TEST").is_some();
            if on || still {
                window.paint_quad(gpui::fill(bounds, colour).corner_radii(px(1.0)));
            }
            if still {
                return;
            }
            // One wake-up per window for the next turn, not one per frame.
            let due = now + turns;
            let wake = BLINKS.with_borrow_mut(|blinks| {
                forget_closed(blinks);
                let old = blinks.get(&id).is_some_and(|at| *at > now && *at <= due);
                (!old).then(|| blinks.insert(id, due))
            });
            if wake.is_some() {
                window
                    .spawn(cx, async move |cx| {
                        // cost: see `progress_ring`: 8 a second while a ring turns and is seen.
                        cx.background_executor().timer(turns).await;
                        cx.update(|window, _| window.refresh()).ok();
                    })
                    .detach();
            }
        },
    );
    div().flex_none().w(px(2.0)).h(px(tall)).mx(px(-1.0)).child(bar.size_full())
}

/// Use for: the words in a field: `text`, or `placeholder` quiet when it
/// is empty, with the [`caret`] at char `at` while the field has the keys
/// (at the placeholder's start when empty). `tall` is the caret's height.
pub fn field_words(text: &str, placeholder: &str, at: Option<usize>, tall: f32) -> Div {
    let line = div().flex().items_center().min_w_0().overflow_hidden().whitespace_nowrap();
    let split = |at: usize| {
        let split = text.char_indices().nth(at).map_or(text.len(), |(at, _)| at);
        (text[..split].to_string(), caret(text, tall, theme::accent()), text[split..].to_string())
    };
    match at {
        _ if text.is_empty() => line
            .children(at.map(split).map(|(_, caret, _)| caret))
            .child(div().min_w_0().truncate().text_color(quiet()).child(placeholder.to_string())),
        None => line.text_color(ink()).child(div().min_w_0().truncate().child(text.to_string())),
        Some(at) => {
            let (before, caret, after) = split(at);
            line.text_color(ink()).child(before).child(caret).child(after)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_click_on_the_button_that_a_press_just_closed_does_not_open_it_again() {
        // A press closed it: the click after it is the same press.
        note_dismissed();
        assert!(dismissed_just_now());
        assert!(!dismissed_just_now(), "once only");
        // A key or a choice closed it: the next click is a new one.
        ON_PURPOSE.set(true);
        note_dismissed();
        assert!(!dismissed_just_now());
        // Dismissed by a press, with no purpose flag left behind: the click
        // on its button is the same press, and the press after it is new.
        ON_PURPOSE.set(false);
        note_dismissed();
        assert!(dismissed_just_now());
        assert!(!ON_PURPOSE.get(), "no flag lingers");
        // A press long ago.
        DISMISSED.set(Some(Instant::now() - SAME_PRESS * 2));
        assert!(!dismissed_just_now());
    }

    use super::*;

    #[test]
    fn lenses_go_out_while_controls_move_and_clear_once_they_settle() {
        let push = |id, lens| LIVE.with_borrow_mut(|live| live.push((id, lens)));
        // A new window clears whatever an earlier one left.
        assert_eq!(lenses_to_send(7), (Some(vec![]), true));
        assert_eq!(lenses_to_send(7).0, None, "nothing moves: nothing to say");
        push(7, [10.0, 20.0, 40.0, 26.0, 1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        push(8, [1.0; 11]);
        assert_eq!(
            lenses_to_send(7).0,
            Some(vec![[10.0, 20.0, 40.0, 26.0, 1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0]]),
            "only its own"
        );
        push(7, [10.2, 20.0, 40.0, 26.0, 0.999, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(lenses_to_send(7).0, None, "a creep under half a pixel");
        assert_eq!(lenses_to_send(7).0, Some(vec![]), "settled: cleared");
    }

    #[test]
    fn a_covered_window_sends_no_lens() {
        let push = || LIVE.with_borrow_mut(|live| live.push((9, [1.0; 11])));
        lenses_to_send(9);
        push();
        assert_eq!(lenses_to_send(9).0, Some(vec![[1.0; 11]]));
        set_cover(9, true);
        push();
        assert_eq!(lenses_to_send(9).0, Some(vec![]), "cleared");
        set_cover(9, false);
        push();
        assert_eq!(lenses_to_send(9).0, Some(vec![[1.0; 11]]), "back");
    }

    #[test]
    fn a_thumb_is_glass_only_while_held_or_in_the_air_and_white_again_at_once() {
        const REST: [f32; 2] = [22.0, 22.0];
        const LIFTED: [f32; 2] = [40.0, 28.0];
        let dt = 1.0 / 120.0;
        let mut thumb = Thumb::new(0.0);
        let run = |thumb: &mut Thumb, held: bool, target: f32, frames: usize| -> Vec<bool> {
            (0..frames)
                .map(|_| afloat(&thumb.step(target, feel::HOME, held, REST, LIFTED, dt), held))
                .collect()
        };
        let held = run(&mut thumb, true, 0.0, 60);
        assert!(held.iter().skip(20).all(|&a| a), "glass all the while it is held");
        // Let go: white within a quarter of a second, once, never strobing.
        let gone = run(&mut thumb, false, 0.0, 240);
        let flips = gone.windows(2).filter(|w| w[0] != w[1]).count();
        let white = gone.iter().position(|&a| !a).unwrap();
        assert!(white < 30, "white again within 250 ms of letting go: frame {white}");
        assert_eq!(flips, 1, "glass to white once, through all its wobble");
        // A tap that moves it: in the air for the trip, and landed white.
        thumb.hop();
        let trip = run(&mut thumb, false, 200.0, 360);
        assert!(trip[..10].iter().all(|&a| a) && !trip.last().unwrap(), "up, then down");
        assert_eq!(trip.windows(2).filter(|w| w[0] != w[1]).count(), 1, "one landing");
    }

    #[test]
    fn a_tooltip_lies_under_its_control_and_above_it_near_the_bottom() {
        let (tip, window) = ([80.0, 28.0], [960.0, 600.0]);
        // Under, centred.
        let at = tip_origin([100.0, 100.0, 40.0, 40.0], tip, window);
        assert_eq!(at, [80.0, 100.0 + 40.0 + TIP_GAP]);
        // Near the bottom edge: above, never over the control.
        let at = tip_origin([100.0, 540.0, 40.0, 40.0], tip, window);
        assert_eq!(at[1], 540.0 - TIP_GAP - 28.0);
        assert!(at[1] + 28.0 <= 540.0, "clear of the control");
        // Never past the sides.
        assert_eq!(tip_origin([0.0, 100.0, 40.0, 40.0], tip, window)[0], TIP_EDGE);
        assert_eq!(tip_origin([930.0, 100.0, 40.0, 40.0], tip, window)[0], 960.0 - 80.0 - TIP_EDGE);
        // No room either way: under it, cut by the window, not over it.
        let at = tip_origin([10.0, 10.0, 40.0, 60.0], tip, [200.0, 90.0]);
        assert_eq!(at[1], 10.0 + 60.0 + TIP_GAP);
    }

    #[test]
    fn a_tooltip_waits_half_a_second_and_then_fades_in_without_growing() {
        assert_eq!(TIP_AFTER, Duration::from_millis(500));
        assert_eq!(tip_alpha(Duration::ZERO), 0.0);
        assert!((tip_alpha(TIP_FADE / 2) - 0.5).abs() < 1e-6);
        assert_eq!(tip_alpha(TIP_FADE * 3), 1.0);
    }

    #[test]
    fn a_caret_blinks_every_half_second_and_says_when_it_next_turns() {
        let ms = std::time::Duration::from_millis;
        assert_eq!(caret_on(ms(0)), (true, ms(530)), "lit as soon as typed");
        assert_eq!(caret_on(ms(529)), (true, ms(1)));
        assert_eq!(caret_on(ms(530)), (false, ms(530)));
        assert_eq!(caret_on(ms(1100)), (true, ms(490)));
    }

    #[test]
    fn keys_in_a_popover_step_over_lines_that_cannot_be_chosen_and_go_round() {
        let on = [true, false, true, true];
        assert_eq!(step(&on, None, true), Some(0), "down from nothing: the first");
        assert_eq!(step(&on, None, false), Some(3), "up from nothing: the last");
        assert_eq!(step(&on, Some(0), true), Some(2), "over the one off");
        assert_eq!(step(&on, Some(2), false), Some(0));
        assert_eq!(step(&on, Some(3), true), Some(0), "round the end");
        assert_eq!(step(&on, Some(0), false), Some(3), "round the start");
        assert_eq!(step(&[false, false], None, true), None, "nothing to light");
        assert_eq!(step(&[], None, true), None);
    }

    #[test]
    fn a_lens_scrolled_out_of_sight_goes() {
        let seen = [0.0, 100.0, 300.0, 200.0];
        assert_eq!(clip([10.0, 120.0, 40.0, 26.0], seen), Some([10.0, 120.0, 40.0, 26.0]));
        assert_eq!(clip([10.0, 90.0, 40.0, 26.0], seen), Some([10.0, 100.0, 40.0, 16.0]));
        assert_eq!(clip([10.0, 60.0, 40.0, 26.0], seen), None);
    }

    fn bounds() -> Bounds<Pixels> {
        Bounds::new(point(px(100.0), px(0.0)), gpui::size(px(222.0), px(222.0)))
    }

    #[test]
    fn each_window_of_ours_has_its_own_room() {
        let window = |app: &str, pid, room| jelly_core::ipc::WindowName {
            id: 0,
            app_id: app.into(),
            title: String::new(),
            pid: Some(pid),
            shown: None,
            room,
        };
        let all = [
            window("jelly-settings", 7, Some([0.0, 500.0])),
            window("jelly-files", 7, Some([400.0, 10.0])),
            window("jelly-reel", 8, Some([1.0, 1.0])),
            window("other", 7, None),
        ];
        let rooms = rooms(&all, 7);
        assert_eq!(rooms.len(), 2);
        assert_eq!(rooms["jelly-settings"], [0.0, 500.0]);
        assert_eq!(rooms["jelly-files"], [400.0, 10.0]);
    }

    #[test]
    fn a_slider_reads_the_pointer_inside_its_bead_room() {
        let b = bounds();
        assert_eq!(across(b, point(px(100.0), px(5.0))), 0.0);
        assert_eq!(across(b, point(px(111.0), px(5.0))), 0.0);
        assert_eq!(across(b, point(px(211.0), px(5.0))), 0.5);
        assert_eq!(across(b, point(px(400.0), px(5.0))), 1.0);
    }

    #[test]
    fn a_clear_jelly_is_only_its_tint_and_a_filled_one_stays_solid() {
        let clear = gpui::transparent_black();
        assert_eq!(lit_over(clear, 0.0, 0.0).a, 0.0, "nothing at rest");
        assert!((lit_over(clear, 1.0, 0.0).a - lit().a).abs() < 1e-4, "lit as a row is");
        let solid = gpui::white();
        assert!((lit_over(solid, 1.0, 1.0).a - 1.0).abs() < 1e-4);
    }

    #[test]
    fn only_the_innermost_under_the_pointer_takes_it() {
        use gpui::DispatchPhase::{Bubble, Capture};
        // A button in a row: both see the event begin, the button first.
        claim(Capture, true);
        claim(Capture, true);
        assert!(claim(Bubble, true), "the button");
        assert!(!claim(Bubble, true), "not the row too");
        // The next event starts over; the pointer beside the button.
        claim(Capture, false);
        assert!(!claim(Bubble, false));
        assert!(claim(Bubble, true), "the row");
    }

    #[test]
    fn a_dial_reads_the_angle_and_its_gap_goes_to_the_nearer_end() {
        let b = bounds();
        let c = b.center();
        let at = |dx: f32, dy: f32| round_dial(b, point(c.x + px(dx), c.y + px(dy)));
        // Straight up is half way round the 270°.
        assert!((at(0.0, -50.0) - 0.5).abs() < 1e-3);
        // Left is a third of the way, right two thirds.
        assert!((at(-50.0, 0.0) - 1.0 / 6.0).abs() < 1e-3);
        assert!((at(50.0, 0.0) - 5.0 / 6.0).abs() < 1e-3);
        // In the gap: just right of the bottom is the end, just left the start.
        assert_eq!(at(5.0, 50.0), 1.0);
        assert_eq!(at(-5.0, 50.0), 0.0);
    }
}

thread_local! {
    /// When each window's turning ring next moves, so one wake-up is due.
    static TURNS: std::cell::RefCell<std::collections::HashMap<u64, Instant>> =
        std::cell::RefCell::default();
}

/// How often a ring whose end is not known moves on: a slow tick, not
/// every frame, for a few seconds of looking or waiting for a password.
const TURN: std::time::Duration = std::time::Duration::from_millis(125);

/// Use for: work under way, as an icon: a ring `size` across that fills
/// clockwise from the top to `done` (0 to 1) in `colour`, or, while how far
/// is not known, a short arc that turns. Only a turning ring wakes its
/// window, eight times a second and only while it is drawn.
pub fn progress_ring(done: Option<f32>, size: f32, colour: Hsla) -> impl IntoElement {
    let stroke = (size / 8.0).max(2.0);
    let ring = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let c = bounds.center();
            let r = f32::from(bounds.size.width) / 2.0 - stroke / 2.0;
            let at = |turn: f32| {
                let a = (turn * 360.0 - 90.0).to_radians();
                point(c.x + px(r * a.cos()), c.y + px(r * a.sin()))
            };
            let arc = |from: f32, to: f32| {
                let mut path = PathBuilder::stroke(px(stroke));
                path.move_to(at(from));
                let steps = ((to - from) * 48.0).ceil().max(1.0) as usize;
                for step in 1..=steps {
                    path.line_to(at(from + (to - from) * step as f32 / steps as f32));
                }
                path.build().ok()
            };
            let dot = |window: &mut Window, turn: f32| {
                let p = at(turn);
                let d = px(stroke);
                let bounds = Bounds::new(point(p.x - d / 2.0, p.y - d / 2.0), gpui::size(d, d));
                window.paint_quad(gpui::fill(bounds, colour).corner_radii(d / 2.0));
            };
            if let Some(path) = arc(0.0, 1.0) {
                window.paint_path(path, well());
            }
            let still = std::env::var_os("JELLY_TEST").is_some();
            let (from, to) = match done {
                Some(done) => (0.0, done.clamp(0.0, 1.0)),
                None => {
                    let now = Instant::now();
                    let ticks = now.duration_since(*EPOCH).as_millis() / TURN.as_millis();
                    let from = if still { 0.0 } else { (ticks % 16) as f32 / 16.0 };
                    // Locked or dark: drawn again when seen, not turned meanwhile.
                    if !still && !theme::unseen() {
                        turn_again(window, cx, now + TURN);
                    }
                    (from, from + 0.3)
                }
            };
            if to > from {
                if let Some(path) = arc(from, to) {
                    window.paint_path(path, colour);
                }
                dot(window, from);
                dot(window, to);
            }
        },
    );
    div().flex_none().size(px(size)).child(ring.size_full())
}

static EPOCH: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

/// One wake-up per window for the ring's next tick, not one per paint.
fn turn_again(window: &mut Window, cx: &mut App, due: Instant) {
    let id = window.window_handle().window_id().as_u64();
    let now = Instant::now();
    let new = TURNS.with_borrow_mut(|turns| {
        forget_closed(turns);
        let pending = turns.get(&id).is_some_and(|at| *at > now && *at <= due);
        (!pending).then(|| turns.insert(id, due))
    });
    if new.is_some() {
        window
            .spawn(cx, async move |cx| {
                // Only while a ring of unknown progress is drawn: seconds.
                // cost: 8 wake-ups a second, for looking or the password.
                cx.background_executor().timer(due - now).await;
                cx.update(|window, _| window.refresh()).ok();
            })
            .detach();
    }
}
