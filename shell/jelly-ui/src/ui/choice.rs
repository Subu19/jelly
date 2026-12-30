//! One of a few: a choice, and tabs.

use super::*;

/// What a [`choice`] or [`tabs`] holds: words, or an icon with a name.
#[derive(Clone)]
pub(super) enum Item {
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
    Choice {
        id: id.into(),
        items,
        chosen,
        focused: false,
        change: None,
        pose: None,
        large: false,
        popped: false,
    }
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
    Choice {
        id: id.into(),
        items,
        chosen,
        focused: false,
        change: None,
        pose: None,
        large: false,
        popped: false,
    }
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
    /// Always a pop-up, however few there are.
    popped: bool,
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
pub(super) fn capsule_face(words: SharedString) -> Div {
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
    pub(super) static CHOSEN: std::cell::RefCell<std::collections::HashMap<ElementId, Instant>> =
        Default::default();
}

/// Where a pop-up button lies, told to the compositor with the window's
/// lenses (material 2 is no lens: it is the closing popover's way home).
pub(super) fn home_spot() -> impl IntoElement {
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
pub(super) const HOME: f32 = 2.0;

impl Choice {
    /// More than fit side by side: a capsule with the chosen one's words,
    /// whose click hangs a popover of them all under it.
    fn pop_up(self, window: &mut Window, cx: &mut App) -> AnyElement {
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
        // Over `jelly_glass_v1` its place is always a region, to pour from.
        let homing = lenses_here(window)
            && (door::is_open()
                || CHOSEN.with_borrow(|all| {
                    all.get(&self.id).is_some_and(|at| at.elapsed().as_secs_f32() < 1.0)
                }));
        let el = match self.change {
            Some(_) => keys::stop(capsule(self.id.clone()), &self.id, 20.0, window, cx),
            None => capsule(self.id.clone()),
        };
        el
            // An app's words can be any length: they are cut before they
            // push what stands beside them out of the window.
            .flex_shrink(1.0)
            .min_w(px(64.0))
            .min_h(px(theme::CONTROL))
            .when(homing, |el| el.child(home_spot()))
            .px(px(16.0))
            .gap(sp(S2))
            .text_size(tx(LABEL))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink())
            .role(Role::ComboBox)
            .aria_label(shown.clone())
            .child(Jelly::new(&self.id, Look::Glass, None))
            .child(place.keep())
            .child(capsule_face(shown.clone()))
            // A press anywhere else in the window closes its popover.
            .on_mouse_down_out(|event, window, cx| dismiss_popovers(event.position, window, cx))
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
        let words = matches!(self.items.first(), Some(Item::Words(_)));
        if words && (self.popped || self.items.len() > 3) {
            return self.pop_up(window, cx);
        }
        // Nothing to choose: the words alone, not a pill in a capsule.
        if let [Item::Words(only)] = &self.items[..] {
            let only = only.clone();
            return div().text_size(tx(LABEL)).text_color(quiet()).child(only).into_any_element();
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
            let key = super::part(&out_id, "segment");
            let key = ElementId::NamedChild(Arc::new(key), at_item.to_string().into());
            let segment = keys::stop(segment, &key, height / 2.0, window, cx);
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

pub(super) const ICON_LARGE_TAB: f32 = 20.0;

/// How wide a choice's words are drawn: medium weight, label size.
pub(super) fn words_width(words: &SharedString, window: &mut Window) -> f32 {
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

/// Use for: one of several, where there is no room for them side by side:
/// a capsule with the chosen one's words, that pours out a menu of them.
#[derive(IntoElement)]
pub struct PopUp(Choice);

impl PopUp {
    pub fn new(
        id: impl Into<ElementId>,
        options: impl IntoIterator<Item = impl Into<SharedString>>,
        chosen: usize,
    ) -> PopUp {
        PopUp(Choice { popped: true, ..choice(id, options, chosen) })
    }

    pub fn focused(self, on: bool) -> Self {
        PopUp(self.0.focused(on))
    }

    /// Told the one chosen.
    pub fn on_change(self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        PopUp(self.0.on_change(f))
    }
}

impl RenderOnce for PopUp {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.0
    }
}
