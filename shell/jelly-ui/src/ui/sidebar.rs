//! The sidebar, and the marker that slides to what is chosen.

use super::*;

/// How wide a [`sidebar`] is.
pub const SIDEBAR_WIDTH: f32 = 236.0;

/// Use for: the left column of a Settings-style window, holding a
/// [`search_field`] and [`sidebar_item`]s: a floating pane of Panel glass,
/// behind what the window draws. What scrolls goes in a child, so the glass
/// stays put.
#[deprecated(note = "use `Sidebar`")]
pub fn sidebar(window: &Window) -> Div {
    let pane = div().relative().flex().flex_col().gap(px(2.0)).p(px(10.0)).w(px(SIDEBAR_WIDTH));
    if floats_drawn() && lenses_here(window) {
        float(pane, Some(SIDEBAR_RADIUS), Material::Panel, window)
    } else {
        let pane = pane.rounded(px(SIDEBAR_RADIUS)).bg(theme::sidebar_fill());
        pane.when(liquid(), |pane| pane.shadow(theme::panel_rim()))
    }
}

/// Use for: a page in a Settings-style sidebar: its colour tile, its
/// name; the chosen one rides on a raised glass pill.
#[deprecated(note = "use `SidebarItem`")]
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
#[deprecated(note = "use `SidebarItem`")]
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

/// Use for: the first child of a sidebar with [`sidebar_pick`]s: a pane of
/// clear glass behind the chosen page, which slides to the page chosen next
/// on a spring, as the pill of an iPhone's tab bar does. Real glass where
/// the window has lenses, so it bends the icon and the words under it;
/// elsewhere a raised pill.
#[deprecated(note = "use `Sidebar`, which has it")]
pub fn sidebar_marker(id: impl Into<ElementId>) -> impl IntoElement {
    SidebarMarker { id: id.into() }
}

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

enum Entry {
    Heading(SharedString),
    Item(SidebarItem),
}

/// Use for: a window's places, down its left side: what stays put on top
/// (a search), then headings and items that scroll. The glass marker slides
/// to the chosen one.
#[derive(IntoElement)]
pub struct Sidebar {
    id: ElementId,
    top: Vec<AnyElement>,
    entries: Vec<Entry>,
}

impl Sidebar {
    pub fn new(id: impl Into<ElementId>) -> Sidebar {
        Sidebar { id: id.into(), top: Vec::new(), entries: Vec::new() }
    }

    /// Above the items, where it does not scroll.
    pub fn top(mut self, el: impl IntoElement) -> Self {
        self.top.push(el.into_any_element());
        self
    }

    pub fn heading(mut self, words: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Heading(words.into()));
        self
    }

    pub fn item(mut self, item: SidebarItem) -> Self {
        self.entries.push(Entry::Item(item));
        self
    }
}

impl RenderOnce for Sidebar {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let marker = sidebar_marker(part(&self.id, "marker"));
        let mut items = div().relative().flex().flex_col().gap(px(2.0)).child(marker);
        for entry in self.entries {
            items = items.child(match entry {
                Entry::Heading(words) => div()
                    .px(px(10.0))
                    .pt(sp(S3))
                    .pb(sp(S1))
                    .text_size(tx(CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(quiet())
                    .child(words)
                    .into_any_element(),
                Entry::Item(item) => item.into_any_element(),
            });
        }
        let scroll = div().id(part(&self.id, "items")).flex_1().min_h_0().overflow_y_scroll();
        sidebar(window)
            .id(self.id)
            .role(Role::TabList)
            .when(!self.top.is_empty(), |side| {
                side.child(div().flex().flex_col().gap(sp(S2)).pb(sp(S2)).children(self.top))
            })
            .child(scroll.child(items))
    }
}

/// One place in a [`Sidebar`].
#[derive(IntoElement)]
pub struct SidebarItem {
    id: ElementId,
    glyph: &'static [u8],
    colour: Hsla,
    name: SharedString,
    chosen: bool,
    focused: bool,
    click: Option<Handler<ClickEvent>>,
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
            click: None,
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

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SidebarItem {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let el = sidebar_pick(self.id, self.glyph, self.colour, self.name, self.chosen)
            .when(self.focused, |el| el.child(ring(ROW_HIGHLIGHT_RADIUS)));
        match self.click {
            Some(click) => el.on_click(move |event, window, cx| click(event, window, cx)),
            None => el,
        }
    }
}
