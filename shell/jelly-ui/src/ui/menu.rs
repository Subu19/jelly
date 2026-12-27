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
pub(super) fn pick(words: impl Into<SharedString>, keys: impl Into<SharedString>) -> Pick {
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
        // At the corner: laid after other parts it would else lie under them, and
        // a press on the control count as one beside it.
        canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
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
pub(super) fn popover(
    hang: Hang,
    width: f32,
    picks: Vec<Pick>,
    chose: impl Fn(&usize, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &mut App,
) -> Open {
    let chose = Rc::new(chose);
    let items = picks.into_iter().enumerate().map(|(at, pick)| {
        let chose = chose.clone();
        let act: Act = Rc::new(move |window, cx| chose(&at, window, cx));
        MenuItem { pick, act: Some(act), more: None }
    });
    hung(hang, width, items.collect(), window, cx)
}

/// What a line does once chosen, in the window its menu hangs from.
type Act = Rc<dyn Fn(&mut Window, &mut App)>;

/// How tall `n` lines are with the surface's edge round them.
fn lines_tall(n: usize) -> f32 {
    n.max(1) as f32 * POP_LINE + 2.0 * f32::from(sp(S1))
}

/// Opens a menu of `items` at `hang`, as [`popover`] says.
fn hung(hang: Hang, width: f32, items: Vec<MenuItem>, window: &Window, cx: &mut App) -> Open {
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
    // Out of glass laid over `jelly_glass_v1`: the compositor turns or slides
    // the menu as its screen asks, and says where that glass is on it.
    let source = match &hang {
        Hang::Over(bounds, _) => door::home(window, *bounds),
        _ => None,
    };
    if source.is_some() {
        // It counts with the window's next picture.
        let of = window.window_handle();
        cx.defer(move |cx| {
            let _ = of.update(cx, |_, window, _| window.refresh());
        });
    }
    use PopupGravity::{BottomLeft as Leftward, BottomRight as Rightward};
    let lines = lines_tall(items.len());
    // Near a screen's edge it flips, then slides, then shortens and scrolls.
    let any = Fit::FLIP_X | Fit::FLIP_Y | Fit::SLIDE_X | Fit::SLIDE_Y | Fit::RESIZE_Y;
    let (anchor_rect, anchor, gravity, gap, fit, tall, mouth) = match hang {
        Hang::Under(bounds) => (bounds, PopupAnchor::BottomLeft, Rightward, 6.0, any, lines, None),
        Hang::Over(bounds, face) if source.is_some() => {
            let fit = Fit::FLIP_Y | Fit::SLIDE_X | Fit::RESIZE_Y;
            let tall = lines + f32::from(bounds.size.height) + POPOVER_GAP;
            let mouth = Some((bounds.size, face, false));
            (bounds, PopupAnchor::TopRight, Leftward, 0.0, fit, tall, mouth)
        }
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
    let opened = cx.open_window(options, move |window, cx| {
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Popover {
                items,
                back: Vec::new(),
                hover: None,
                keyed: false,
                parent,
                focus,
                mouth,
                source,
                at: None,
                listen: LISTEN,
            }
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
pub(super) fn same_button(a: Option<Opener>, b: Option<Opener>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a.0 == b.0 && a.1.intersects(&b.1))
}

/// A popover's button: its window and where in it.
pub(super) type Opener = (gpui::WindowId, Bounds<Pixels>);

/// A [`popover`] on its way, then open, until it closes.
#[derive(Clone, Default)]
pub struct Open(Rc<Opening>);

#[derive(Default)]
pub struct Opening {
    pop: std::cell::Cell<Option<gpui::WindowHandle<Popover>>>,
    /// Closed before the platform had made it: it goes as soon as it comes.
    closed: std::cell::Cell<bool>,
    /// The button it was opened from; none at the pointer.
    button: Option<Opener>,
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
    items: Vec<MenuItem>,
    /// The levels above this one, and the line that led here from each.
    back: Vec<(Vec<MenuItem>, usize)>,
    hover: Option<usize>,
    /// The keys lit `hover`, not the pointer, whose line lights itself.
    keyed: bool,
    parent: gpui::AnyWindowHandle,
    focus: gpui::FocusHandle,
    /// The button it pours out of, which its window covers: its size and
    /// glyph, drawn at the top right.
    /// Whether the menu went up, the button then at the bottom.
    mouth: Option<(gpui::Size<Pixels>, Face, bool)>,
    /// The glass it pours out of, and where on the popup that lies.
    source: Option<door::Region>,
    at: Option<[f32; 2]>,
    /// Frames still drawn for the compositor to say so: as the menu opens,
    /// or changes its size. It pours meanwhile.
    listen: u8,
}

impl Popover {
    /// A key, its own or handed on by the window it hangs from while that
    /// keeps the keyboard. False when it is not one of the popover's.
    pub fn key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let on: Vec<bool> = self.items.iter().map(|item| item.pick.on).collect();
        match key {
            "escape" | "left" if !self.back.is_empty() => self.leave(window),
            "escape" => window.remove_window(),
            "right" => match self.hover {
                Some(at) if self.items.get(at).is_some_and(|item| item.more.is_some()) => {
                    self.choose(at, window, cx);
                }
                _ => return false,
            },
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
        let Some(item) = self.items.get(at).filter(|item| item.pick.on).cloned() else { return };
        if let Some(more) = item.more {
            let mut items = vec![MenuItem::back(item.pick.words)];
            items.extend(more.items);
            self.back.push((std::mem::replace(&mut self.items, items), at));
            self.hover = (self.items.len() > 1).then_some(1);
            return self.fit(window);
        }
        let Some(act) = item.act else { return self.leave(window) };
        window.remove_window();
        // Told in the window it hangs from, once this one is gone.
        let parent = self.parent;
        App::defer(cx, move |cx| {
            let _ = parent.update(cx, |_, window, cx| act(window, cx));
        });
    }

    /// Back to the level above, on the line that led here.
    fn leave(&mut self, window: &mut Window) {
        if let Some((items, at)) = self.back.pop() {
            (self.items, self.hover) = (items, Some(at));
            self.fit(window);
        }
    }

    /// As tall as this level's lines: the compositor places it again.
    fn fit(&mut self, window: &mut Window) {
        self.listen = LISTEN;
        let button = self
            .mouth
            .as_ref()
            .map_or(0.0, |(size, ..)| f32::from(size.height) + jelly_core::theme::POPOVER_GAP);
        let wide = window.viewport_size().width;
        window.resize(gpui::size(wide, px(lines_tall(self.items.len()) + button)));
    }
}

/// How many frames a menu waits to hear where its button is on it.
const LISTEN: u8 = 12;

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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.source.is_some() {
            self.at = door::mouth(window).or(self.at);
            if let (Some([_, y]), Some((_, _, up))) = (self.at, &mut self.mouth) {
                *up = y > 1.0;
            }
            if self.listen > 0 {
                self.listen -= 1;
                window.request_animation_frame();
            }
        }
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
        for (at, item) in self.items.iter().enumerate() {
            let pick = &item.pick;
            let keyed = self.keyed && self.hover == Some(at);
            let line = item.line(at, keyed).when(pick.on, |line| {
                line.on_hover(cx.listener(move |pop, over: &bool, _, cx| {
                    if *over && (pop.hover != Some(at) || pop.keyed) {
                        (pop.hover, pop.keyed) = (Some(at), false);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |pop, _, window, cx| {
                    pop.choose(at, window, cx);
                    cx.notify();
                }))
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
                .map(|el| match self.at {
                    Some([x, _]) => el.pl(px(x)),
                    None => el.justify_end(),
                })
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
        let whole = div().size_full().flex().flex_col().child(poured_from(self.source.clone()));
        match up {
            true => whole.child(surface).children(top),
            false => whole.children(top).child(surface),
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
pub(super) fn pick_line(
    at: usize,
    pick: &Pick,
    lit_now: bool,
    lead: Option<impl IntoElement>,
) -> Stateful<Div> {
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
    line.children(lead)
        .child(div().flex_1().min_w_0().truncate().child(pick.words.clone()))
        .child(div().text_size(tx(CAPTION)).text_color(quiet()).child(pick.keys.clone()))
        .when(pick.chosen, |line| line.child(icon(icons::CHECK, ICON_SMALL, ink())))
}

/// Use for: what can be done, or chosen from, behind one control or a
/// right-click. As wide as its longest line. `Button::menu` hangs one from
/// its button; [`Menu::open`] from anywhere.
#[derive(Clone, Default)]
pub struct Menu {
    items: Vec<MenuItem>,
}

impl Menu {
    pub fn new(items: impl IntoIterator<Item = MenuItem>) -> Menu {
        Menu { items: items.into_iter().collect() }
    }

    /// Opens it at `hang`; opening it again from the same control closes it.
    pub fn open(&self, hang: Hang, window: &mut Window, cx: &mut App) -> Open {
        let wide = self.wide(window).clamp(MENU_LEAST, MENU_MOST);
        hung(hang, wide, self.items.clone(), window, cx)
    }

    /// The widest line on any level: its words, its keys, a mark, the room
    /// between them and the line's own edges.
    fn wide(&self, window: &mut Window) -> f32 {
        let gap = f32::from(sp(S2));
        let edges = 2.0 * f32::from(sp(S3) + sp(S1));
        let line = |item: &MenuItem, window: &mut Window| {
            let words = words_width(&item.pick.words, window) + edges;
            let keys = words_width(&item.pick.keys, window) + 2.0 * gap;
            let more = item.more.as_ref().map_or(0.0, |more| more.wide(window));
            more.max(words + keys + ICON_SMALL + gap)
        };
        self.items.iter().map(|item| line(item, window)).fold(0.0, f32::max)
    }
}

/// The narrowest and widest a [`Menu`] gets; longer words are cut short.
const MENU_LEAST: f32 = 160.0;
const MENU_MOST: f32 = 360.0;

/// A line of a [`Menu`].
#[derive(Clone)]
pub struct MenuItem {
    pick: Pick,
    /// None on the line that leads back.
    act: Option<Act>,
    more: Option<Menu>,
}

impl MenuItem {
    /// `act` runs in the window the menu hangs from.
    pub fn new(
        words: impl Into<SharedString>,
        act: impl Fn(&mut Window, &mut App) + 'static,
    ) -> MenuItem {
        MenuItem { pick: line(words.into()), act: Some(Rc::new(act)), more: None }
    }

    /// Leads to more lines, in the same place, with a way back.
    pub fn more(words: impl Into<SharedString>, menu: Menu) -> MenuItem {
        MenuItem { pick: line(words.into()), act: None, more: Some(menu) }
    }

    fn back(words: SharedString) -> MenuItem {
        MenuItem { pick: line(words), act: None, more: None }
    }

    /// The keys that do the same.
    pub fn key(mut self, keys: impl Into<SharedString>) -> Self {
        self.pick.keys = keys.into();
        self
    }

    /// The one in use: a tick.
    pub fn ticked(mut self, on: bool) -> Self {
        self.pick.chosen = on;
        self
    }

    /// It cannot be chosen now.
    pub fn disabled(mut self, on: bool) -> Self {
        self.pick.on = !on;
        self
    }

    fn line(&self, at: usize, lit_now: bool) -> Stateful<Div> {
        let mark = |glyph| icon(glyph, ICON_SMALL, quiet());
        let back = self.act.is_none() && self.more.is_none();
        let line = pick_line(at, &self.pick, lit_now, back.then(|| mark(icons::BACK)));
        line.when(self.more.is_some(), |line| line.child(mark(icons::MORE)))
    }
}

fn line(words: SharedString) -> Pick {
    Pick { words, keys: "".into(), on: true, chosen: false }
}
