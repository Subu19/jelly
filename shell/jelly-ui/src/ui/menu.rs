//! Menus that pour out of what opened them.

use super::*;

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
pub struct Place(pub(super) Rc<std::cell::Cell<Bounds<Pixels>>>);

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

    pub(super) fn under_width(&self) -> Pixels {
        self.0.get().size.width
    }
}

/// A popover line's height.
pub(super) const POP_LINE: f32 = 32.0;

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
    // Its button is a switch, as on the web: a click while it is open
    // closes it. A press there is not outside it (`dismiss_popovers`).
    let button = match &hang {
        Hang::Under(bounds) | Hang::Over(bounds, _) => {
            Some((window.window_handle().window_id(), *bounds))
        }
        Hang::At(_) => None,
    };
    let open = Open(Rc::new(Opening { button, ..Opening::default() }));
    if let Some(shown) = SHOWN.with_borrow_mut(Option::take) {
        let again = same_button(shown.0.button, button) && shown.is_open(cx);
        shown.close(cx);
        if again {
            open.0.closed.set(true);
            return open;
        }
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
            Popover { picks, hover: None, keyed: false, chose, parent, focus, mouth }
        })
    });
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
    pub(super) static SHOWN: std::cell::RefCell<Option<Open>> = Default::default();
}

/// A press at `at` in `window`: closes the popover that is open, if any,
/// unless it is on the popover's own button, whose click then closes it.
pub fn dismiss_popovers(at: gpui::Point<Pixels>, window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let own = SHOWN.with_borrow(|shown| {
        let button = shown.as_ref().and_then(|open| open.0.button);
        button.is_some_and(|(of, bounds)| of == id && bounds.contains(&at))
    });
    if !own && let Some(open) = SHOWN.with_borrow_mut(Option::take) {
        open.close(cx);
    }
}

/// Whether two presses were on one button: it may have shifted or grown a
/// little between them.
// shortcut: told by place, so one scrolled away opens its menu again where it is now; tell by id if that shows.
pub(super) fn same_button(a: Option<Button>, b: Option<Button>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a.0 == b.0 && a.1.intersects(&b.1))
}

/// A popover's button: its window and where in it.
pub(super) type Button = (gpui::WindowId, Bounds<Pixels>);

/// A [`popover`] on its way, then open, until it closes.
#[derive(Clone, Default)]
pub struct Open(Rc<Opening>);

#[derive(Default)]
pub struct Opening {
    pop: std::cell::Cell<Option<gpui::WindowHandle<Popover>>>,
    /// Closed before the platform had made it: it goes as soon as it comes.
    closed: std::cell::Cell<bool>,
    /// The button it was opened from; none at the pointer.
    button: Option<Button>,
}

impl Open {
    pub fn close(&self, cx: &mut App) {
        self.0.closed.set(true);
        if let Some(pop) = self.0.pop.take() {
            let _ = pop.update(cx, |_, window, _| window.remove_window());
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
            "escape" => window.remove_window(),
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
pub(super) fn step(on: &[bool], from: Option<usize>, down: bool) -> Option<usize> {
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
        // The button again, on its glass; a click on it or beside it closes.
        // Not the press: the window under it would be handed the release.
        let up = self.mouth.as_ref().is_some_and(|(_, _, up)| *up);
        let top = self.mouth.clone().map(|(size, face, _)| {
            let face = match face {
                Face::Glyph(glyph) => icon(glyph, ICON, ink()).into_any_element(),
                Face::Words(words) => capsule_face(words).into_any_element(),
            };
            div()
                .id("mouth")
                .flex_none()
                .w_full()
                .h(size.height + px(jelly_core::theme::POPOVER_GAP))
                .flex()
                .justify_end()
                .when(up, |el| el.items_end())
                .on_click(|_, window, _| window.remove_window())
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
pub(super) fn popover_surface() -> Div {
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
pub(super) fn pick_line(at: usize, pick: &Pick, lit_now: bool) -> Stateful<Div> {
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
