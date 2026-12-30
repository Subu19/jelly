//! The one press: lit, squashed and stretched like jelly.

use super::*;

/// Use for: anything pressed that is not one of the parts above (the bar's
/// items, a toolbar's glyphs, a tile, a menu's lines): `el`, `.relative()`
/// with an id and before its content, answers the pointer as one jelly in
/// `look`, a capsule or `radius` corners. Floating, it swells under the
/// pointer and leans after it when pressed and pulled, as the buttons do;
/// every other look ([`Look::Bare`], [`Look::Fill`], [`Look::Flush`]) keeps
/// its shape and only fades lit and pressed. Only the fill moves, never the
/// words or the icon. A jelly inside another (a button in a row) is the only one lit
/// or pressed under the pointer.
pub(super) fn jelly(mut el: Stateful<Div>, look: Look, radius: Option<f32>) -> Stateful<Div> {
    let id = el.interactivity().element_id.clone().unwrap_or_else(|| "jelly".into());
    el.child(Jelly::new(&id, look, radius))
}

/// A pressed thing's fill as a drop of jelly. Neither swell nor lean with
/// reduced motion: `feel::Press` says so.
#[derive(IntoElement)]
pub(super) struct Jelly {
    pub(super) id: ElementId,
    pub(super) look: Look,
    pub(super) radius: Option<f32>,
    /// It cannot be used now: neither lit nor pressed.
    pub(super) still: bool,
}

impl Jelly {
    /// The fill of the control `id`.
    pub(super) fn new(id: &ElementId, look: Look, radius: Option<f32>) -> Jelly {
        Jelly { id: part(id, "jelly"), look, radius, still: false }
    }
}

/// What a pressed thing's fill is made of.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// A button's glass, round or a capsule: the compositor's real lens in
    /// every window that has [`lenses`], drawn to look the same elsewhere.
    /// No part and no screen chooses between the two.
    Glass,
    /// The one main action's fill.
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

/// How much shows of what cannot be used now.
pub(super) const DISABLED: f32 = 0.4;

/// Where a jelly is and whether it is held, kept between frames.
#[derive(Clone, Copy, Default)]
pub(super) struct Touch {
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
    pub(super) static CLAIMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the jelly told `phase` of an event under it is the innermost:
/// every event starts unclaimed, and the first under it takes it.
pub(super) fn claim(phase: gpui::DispatchPhase, under: bool) -> bool {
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
        let now = *touch.read(cx);
        let Touch { bounds, held, over, pull, .. } = match self.still {
            true => Touch { bounds: now.bounds, ..Touch::default() },
            false => now,
        };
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
            Look::Glass | Look::Accent => f.grow,
            Look::Bare | Look::Fill(_) | Look::Flush => [0.0; 2],
        };
        // A glass button's own body is drawn out after the pointer: the side
        // toward it reaches out, the far side stays, and it thins a little
        // across, as one smooth shape.
        let [px_, py_] = match self.look {
            Look::Glass | Look::Accent => f.drawn,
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
        // Lit under the pointer, more under a press: as much on either glass.
        let more = 0.08 * shine + (0.14 - 0.08 * shine) * amount;
        let (fill, shadows) = match self.look {
            Look::Accent => {
                let accent = theme::accent();
                let [rest, down] =
                    [false, true].map(|held| theme::accent_fill(accent, held, shine));
                (mix(rest, down, amount), theme::accent_shadows(accent))
            }
            Look::Glass => (theme::glass_fill_lit(more), theme::glass_shadows()),
            Look::Fill(own) => (lit_over(own, shine, amount), Vec::new()),
            Look::Bare | Look::Flush => {
                (lit_over(gpui::transparent_black(), shine, amount), Vec::new())
            }
        };
        // Under a real lens only a faint fill, lit by the pointer: the lens
        // has its own rim and shadow.
        let lens = self.look == Look::Glass && lenses_here(window);
        let (fill, shadows) = match lens {
            true => (theme::lens_fill(more), Vec::new()),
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
            // GPUI fades what cannot be used; the lens is not GPUI's.
            let shown = if self.still { DISABLED } else { 1.0 };
            glass.child(pressed_spot(shown, None, Material::Control, press, [0.0; 2]))
        });
        let (keep, track) = (touch.clone(), touch);
        // Its whole shape, measured to tell hover and press, as GPUI's own
        // `.hover` does: what lies over it in the window covers it.
        // Pinned to the corner: unpinned, it starts inside its parent's padding.
        let body = div().absolute().top_0().left_0().size_full().child(glass);
        if self.still {
            return body;
        }
        body.child(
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

/// The chosen thing's raised pill on a line (`.relative()`, rounded as a
/// row's highlight) before its content: white in the light, glass in the
/// dark. The others are flush jellies.
pub(super) fn lifted(el: Stateful<Div>, chosen: bool) -> Stateful<Div> {
    match (chosen, light()) {
        (true, true) => el.bg(theme::pure_white()).shadow(theme::raised_shadows()),
        (true, false) => el.bg(theme::raised_glass()),
        (false, _) => jelly(el, Look::Flush, Some(ROW_HIGHLIGHT_RADIUS)),
    }
}

/// The corners something pressed can have.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Corner {
    /// Round at both ends; a dot when it is as wide as it is tall.
    #[default]
    Capsule,
    /// A row's highlight.
    Row,
    /// A card's.
    Card,
    /// A tile's.
    Tile,
}

impl Corner {
    pub(super) fn radius(self) -> Option<f32> {
        match self {
            Corner::Capsule => None,
            Corner::Row => Some(ROW_HIGHLIGHT_RADIUS),
            Corner::Card => Some(CARD_RADIUS),
            Corner::Tile => Some(TILE_RADIUS),
        }
    }
}

/// Use for: something to press that no part is made for: an emoji, a
/// workspace's dot, a wallpaper. It is as large as its content and brings
/// the press, the keys' ring, its name and its role.
#[derive(IntoElement)]
pub struct Pressable {
    id: ElementId,
    name: SharedString,
    look: Look,
    corner: Corner,
    role: Role,
    chosen: bool,
    unraised: bool,
    disabled: bool,
    focused: bool,
    tip: bool,
    press: Option<Handler<MouseDownEvent>>,
    click: Option<Handler<ClickEvent>>,
    right: Option<Handler<MouseDownEvent>>,
    content: Vec<AnyElement>,
}

impl Pressable {
    /// In a list or a card: a row's corners.
    pub fn flush(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Pressable {
        Pressable { corner: Corner::Row, ..Pressable::of(id.into(), name.into(), Look::Flush) }
    }

    /// Alone, with nothing round it at rest.
    pub fn bare(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Pressable {
        Pressable::of(id.into(), name.into(), Look::Bare)
    }

    fn of(id: ElementId, name: SharedString, look: Look) -> Pressable {
        Pressable {
            id,
            name,
            look,
            corner: Corner::Capsule,
            role: Role::Button,
            chosen: false,
            unraised: false,
            disabled: false,
            focused: false,
            tip: false,
            press: None,
            click: None,
            right: None,
            content: Vec::new(),
        }
    }

    pub fn corner(mut self, corner: Corner) -> Self {
        self.corner = corner;
        self
    }

    /// The chosen one of several: raised.
    pub fn chosen(mut self, on: bool) -> Self {
        self.chosen = on;
        self
    }

    /// Its content shows that it is chosen: no raised fill behind it.
    pub fn unraised(mut self) -> Self {
        self.unraised = true;
        self
    }

    /// One of several of which exactly one is chosen.
    pub fn radio(mut self) -> Self {
        self.role = Role::RadioButton;
        self
    }

    /// A line or card of a list to choose from.
    pub fn option(mut self) -> Self {
        self.role = Role::ListBoxOption;
        self
    }

    /// Told as the button goes down, not as it comes up: what starts a drag.
    pub fn on_press(
        mut self,
        f: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.press = Some(Rc::new(f));
        self
    }

    pub fn disabled(mut self, on: bool) -> Self {
        self.disabled = on;
        self
    }

    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    /// Its name as a tooltip: for one whose content has no words.
    pub fn tip(mut self) -> Self {
        self.tip = true;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(f));
        self
    }

    pub fn on_right_click(
        mut self,
        f: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.right = Some(Rc::new(f));
        self
    }
}

impl ParentElement for Pressable {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(elements);
    }
}

impl RenderOnce for Pressable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let radius = self.corner.radius();
        let el = div()
            .id(self.id.clone())
            .relative()
            .role(self.role)
            .aria_label(self.name.clone())
            .aria_selected(self.chosen);
        let el = match radius {
            Some(radius) => el.rounded(px(radius)),
            None => el.rounded_full(),
        };
        let el = match (self.chosen && !self.unraised, light()) {
            (true, true) => el.bg(theme::pure_white()).shadow(theme::raised_shadows()),
            (true, false) => el.bg(theme::raised_glass()),
            (false, _) => {
                el.child(Jelly { still: self.disabled, ..Jelly::new(&self.id, self.look, radius) })
            }
        };
        // Over the jelly, which is laid out of the flow.
        let el = el
            .child(div().relative().size_full().children(self.content))
            .when(self.focused, |el| el.child(ring(radius.unwrap_or(theme::CONTROL / 2.0))));
        if self.disabled {
            return el.opacity(DISABLED);
        }
        let el = match self.click {
            Some(click) => {
                keys::stop(el, &self.id, radius.unwrap_or(theme::CONTROL / 2.0), window, cx)
                    .cursor_pointer()
                    .on_click(move |event, window, cx| click(event, window, cx))
            }
            None => el,
        };
        let el = match self.press {
            Some(press) => {
                el.cursor_pointer().on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    press(event, window, cx)
                })
            }
            None => el,
        };
        let el = match self.right {
            Some(right) => el.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                right(event, window, cx)
            }),
            None => el,
        };
        if self.tip { tipped(el, self.name) } else { el }
    }
}
