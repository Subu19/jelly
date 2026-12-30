//! The sidebar, and the marker that slides to what is chosen.

use super::*;

/// How wide a [`Sidebar`] is.
pub const SIDEBAR_WIDTH: f32 = 236.0;

/// How wide it is in a narrow window: its icons alone.
pub const RAIL_WIDTH: f32 = 58.0;

/// A window narrower than this is narrow: a tile of half a laptop's screen.
pub const NARROW: f32 = 760.0;

/// Whether `window` is narrow: a [`Sidebar`] is a rail of icons then, and a
/// screen drops what it can do without.
pub fn narrow(window: &Window) -> bool {
    f32::from(window.viewport_size().width) < NARROW
}

/// How wide a [`Sidebar`] is in `window`.
pub fn sidebar_width(window: &Window) -> f32 {
    if narrow(window) { RAIL_WIDTH } else { SIDEBAR_WIDTH }
}

/// The sidebar's pane: a floating pane of Panel glass, behind what the
/// window draws. What scrolls goes in a child, so the glass stays put.
fn pane(window: &Window) -> Div {
    let pane =
        div().relative().flex().flex_col().gap(px(2.0)).p(px(10.0)).w(px(sidebar_width(window)));
    if floats_drawn() && lenses_here(window) {
        float(pane, Some(SIDEBAR_RADIUS), Material::Panel, window)
    } else {
        let pane = pane.rounded(px(SIDEBAR_RADIUS)).bg(theme::sidebar_fill());
        pane.when(liquid(), |pane| pane.shadow(theme::panel_rim()))
    }
}

thread_local! {
    /// Where each window's chosen page lies and where its marker's room
    /// begins, `[x, y, w, h, origin x, origin y]`, as the last frame drew
    /// them.
    pub(super) static MARK: std::cell::RefCell<std::collections::HashMap<u64, [f32; 6]>> =
        Default::default();
}

/// Tells the marker where the chosen page lies, and asks for a frame when
/// that is somewhere new, so the marker sets off.
pub(super) fn mark_here() -> impl IntoElement {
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
pub(super) const MARK_OUT: f32 = 0.0;

/// A pane of clear glass behind the chosen page, which slides to the page
/// chosen next on a spring, as the pill of an iPhone's tab bar does. Real
/// glass where the window has lenses, so it bends the icon and the words
/// under it; elsewhere a raised pill.
#[derive(IntoElement)]
pub(super) struct SidebarMarker {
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

/// What is done to the element under a part once it is built: a drag, a
/// drop. Their types are the screen's, so they cannot be kept as they are.
type Wire = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div>>;

enum Entry {
    Heading(SharedString, Option<Wire>),
    Item(SidebarItem),
}

/// Lights a place while a `T` is dragged over it, and takes the drop.
fn takes<T: 'static>(on: Handler<T>) -> Wire {
    Box::new(move |el| {
        let tint = theme::drop_tint(theme::accent());
        el.drag_over::<T>(move |s, _, _, _| s.bg(tint))
            .on_drop(move |dropped: &T, window, cx| on(dropped, window, cx))
    })
}

/// Use for: a window's places, down its left side: what stays put on top
/// (a search), then headings and items that scroll. The glass marker slides
/// to the chosen one.
#[derive(IntoElement)]
pub struct Sidebar {
    id: ElementId,
    top: Vec<AnyElement>,
    entries: Vec<Entry>,
    foot: Option<AnyElement>,
}

impl Sidebar {
    pub fn new(id: impl Into<ElementId>) -> Sidebar {
        Sidebar { id: id.into(), top: Vec::new(), entries: Vec::new(), foot: None }
    }

    /// Above the items, where it does not scroll.
    pub fn top(mut self, el: impl IntoElement) -> Self {
        self.top.push(el.into_any_element());
        self
    }

    /// Below the items, where it does not scroll. A rail has no room for it:
    /// a screen offers it as an item there.
    pub fn foot(mut self, el: impl IntoElement) -> Self {
        self.foot = Some(el.into_any_element());
        self
    }

    pub fn heading(mut self, words: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Heading(words.into(), None));
        self
    }

    /// A heading that takes what is dropped on it (folders, on Favourites).
    pub fn drop_heading<T: 'static>(
        mut self,
        words: impl Into<SharedString>,
        on: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.entries.push(Entry::Heading(words.into(), Some(takes(Rc::new(on)))));
        self
    }

    pub fn item(mut self, item: SidebarItem) -> Self {
        self.entries.push(Entry::Item(item));
        self
    }
}

impl RenderOnce for Sidebar {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        // With nothing chosen there is nothing to mark: a marker would stay
        // where it last was.
        let chosen = self.entries.iter().any(|e| matches!(e, Entry::Item(item) if item.chosen));
        let marker = chosen.then(|| SidebarMarker { id: part(&self.id, "marker") });
        let mut items = div().relative().flex().flex_col().gap(px(2.0)).children(marker);
        let rail = narrow(window);
        // What is on top needs the width: a screen offers it elsewhere.
        let top = if rail { Vec::new() } else { self.top };
        let bare = top.is_empty();
        for (at, entry) in self.entries.into_iter().enumerate() {
            items = items.child(match entry {
                // In a rail a heading is only room between two groups; it
                // still takes what is dropped on it.
                Entry::Heading(_, wire) if rail => {
                    let gap = div().id(("heading", at)).h(sp(S3)).flex_none();
                    match wire {
                        Some(wire) => wire(gap).into_any_element(),
                        None => gap.into_any_element(),
                    }
                }
                Entry::Heading(words, wire) => {
                    let heading = div()
                        .id(("heading", at))
                        .px(px(10.0))
                        // Nothing over it to stand off from.
                        .pt(sp(if at == 0 && bare { S1 } else { S3 }))
                        .pb(sp(S1))
                        .text_size(tx(CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(quiet())
                        .child(words);
                    match wire {
                        Some(wire) => wire(heading).into_any_element(),
                        None => heading.into_any_element(),
                    }
                }
                Entry::Item(mut item) => {
                    item.rail = rail;
                    item.into_any_element()
                }
            });
        }
        // The keys' ring lies 3 px outside an item, and a scroll box clips
        // what leaves it: it is given that room, and gives it back.
        let scroll = div()
            .id(part(&self.id, "items"))
            .flex_1()
            .min_h_0()
            .m(px(-RING_OUT))
            .p(px(RING_OUT))
            .overflow_y_scroll();
        pane(window)
            .id(self.id)
            .flex_none()
            .role(Role::TabList)
            .when(!top.is_empty(), |side| {
                side.child(div().flex().flex_col().gap(sp(S2)).pb(sp(S2)).children(top))
            })
            .child(scroll.child(items))
            .when_some(self.foot.filter(|_| !rail), |side, el| {
                side.child(div().flex_none().pt(sp(S2)).child(el))
            })
    }
}

/// How far the keys' ring reaches past what it rings.
const RING_OUT: f32 = 3.0;

/// One place in a [`Sidebar`]: its colour tile and its name, and what may be
/// done with it or stand after the name.
#[derive(IntoElement)]
pub struct SidebarItem {
    id: ElementId,
    glyph: &'static [u8],
    colour: Hsla,
    name: SharedString,
    chosen: bool,
    focused: bool,
    faded: bool,
    end: Vec<AnyElement>,
    click: Option<Handler<ClickEvent>>,
    right: Option<Handler<MouseDownEvent>>,
    wires: Vec<Wire>,
    /// Its icon alone, its name in a tooltip.
    rail: bool,
}

impl SidebarItem {
    pub fn new(
        id: impl Into<ElementId>,
        glyph: &'static [u8],
        colour: Hsla,
        name: impl Into<SharedString>,
    ) -> SidebarItem {
        SidebarItem {
            id: id.into(),
            glyph,
            colour,
            name: name.into(),
            chosen: false,
            focused: false,
            faded: false,
            end: Vec::new(),
            click: None,
            right: None,
            wires: Vec::new(),
            rail: false,
        }
    }

    pub fn chosen(mut self, on: bool) -> Self {
        self.chosen = on;
        self
    }

    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    /// Not there yet: a drive that is not mounted.
    pub fn faded(mut self, on: bool) -> Self {
        self.faded = on;
        self
    }

    /// After the name, at the far end: free space, a length, a small button.
    pub fn end(mut self, el: impl IntoElement) -> Self {
        self.end.push(el.into_any_element());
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

    /// It can be dragged, carrying `value`, shown as `picture` draws it.
    pub fn on_drag<T: 'static, W: Render + 'static>(
        mut self,
        value: T,
        picture: impl Fn(&T, gpui::Point<Pixels>, &mut Window, &mut App) -> gpui::Entity<W> + 'static,
    ) -> Self {
        self.wires.push(Box::new(move |el| el.on_drag(value, picture)));
        self
    }

    /// A `T` can be dropped on it: it lights while one is over it.
    pub fn on_drop<T: 'static>(mut self, f: impl Fn(&T, &mut Window, &mut App) + 'static) -> Self {
        self.wires.push(takes(Rc::new(f)));
        self
    }

    /// Told while a `T` is dragged over it, to say what letting go would do.
    pub fn on_over<T: 'static>(mut self, f: impl Fn(&T, &Window) + 'static) -> Self {
        self.wires.push(Box::new(move |el| {
            el.drag_over::<T>(move |style, dragged, window, _| {
                f(dragged, window);
                style
            })
        }));
        self
    }
}

impl RenderOnce for SidebarItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id.clone();
        let el = div()
            .id(self.id)
            .relative()
            .flex()
            .items_center()
            .gap(px(10.0))
            .h(px(38.0))
            .px(px(if self.rail { 6.0 } else { 10.0 }))
            .rounded(px(ROW_HIGHLIGHT_RADIUS))
            .cursor_pointer()
            .role(Role::Tab)
            .aria_selected(self.chosen)
            .aria_label(self.name.clone());
        // The chosen one has no pill of its own: it tells the marker where
        // it lies, and the marker slides there.
        let el = match self.chosen {
            true => el.child(mark_here()),
            false => jelly(el, Look::Flush, Some(ROW_HIGHLIGHT_RADIUS)),
        };
        let tile = icon_tile(self.glyph, self.colour, 26.0);
        let el = match self.rail {
            true => tipped(el, self.name).child(tile),
            false => el.child(tile).child(
                div()
                    .text_size(tx(BODY))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ink())
                    .truncate()
                    .child(self.name),
            ),
        };
        let el = match self.end.is_empty() || self.rail {
            true => el,
            false => el.child(div().flex_1()).children(self.end).pr(px(5.0)),
        };
        let el = el
            .when(self.faded, |el| el.opacity(0.7))
            .when(self.focused, |el| el.child(ring(ROW_HIGHLIGHT_RADIUS)));
        let el = match self.click {
            Some(click) => keys::stop(el, &id, ROW_HIGHLIGHT_RADIUS, window, cx)
                .on_click(move |event, window, cx| click(event, window, cx)),
            None => el,
        };
        let el = match self.right {
            Some(right) => el.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                right(event, window, cx)
            }),
            None => el,
        };
        self.wires.into_iter().fold(el, |el, wire| wire(el))
    }
}
