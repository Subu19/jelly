//! Tooltips.

use super::*;

/// How long the pointer rests on a control before its tooltip shows.
pub(super) const TIP_AFTER: Duration = Duration::from_millis(500);

/// How long a tooltip takes to fade in: the hover and press time.
pub(super) const TIP_FADE: Duration = Duration::from_millis(120);

/// Between a control and its tooltip, and the least left to a window's edge.
pub(super) const TIP_GAP: f32 = 8.0;

pub(super) const TIP_EDGE: f32 = 6.0;

/// Where a tooltip's top left goes: under the control (`x y w h`) and
/// centred on it, above it when there is no room under, and never past the
/// window's edges. All in the window's pixels.
pub(super) fn tip_origin(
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
pub(super) fn tip_alpha(shown: Duration) -> f32 {
    (shown.as_secs_f32() / TIP_FADE.as_secs_f32()).clamp(0.0, 1.0)
}

thread_local! {
    /// The key each control was told to show in its tooltip this frame,
    /// taken by the tooltip when it is built.
    pub(super) static TIP_KEYS: std::cell::RefCell<std::collections::HashMap<ElementId, SharedString>> =
        Default::default();
    /// A button is down: no tooltip shows meanwhile.
    pub(super) static PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Use for: telling a control the key that does the same, shown in its
/// tooltip: an element given to the key before [`Button::key`].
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
pub(super) fn tipped(mut el: Stateful<Div>, words: impl Into<SharedString>) -> Stateful<Div> {
    let words = words.into();
    let Some(id) = el.interactivity().element_id.clone().filter(|_| !words.is_empty()) else {
        return el;
    };
    el.child(Tip { id, words })
}

/// Use for: a tooltip, and the key that does the same, on a control that
/// takes none itself: a slider, a choice. Every part that is pressed has
/// its own.
#[derive(IntoElement)]
pub struct Tipped {
    id: ElementId,
    words: SharedString,
    key: Option<SharedString>,
    content: Vec<AnyElement>,
}

impl Tipped {
    pub fn new(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Tipped {
        Tipped { id: id.into(), words: words.into(), key: None, content: Vec::new() }
    }

    pub fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
    }
}

impl ParentElement for Tipped {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(elements);
    }
}

impl RenderOnce for Tipped {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let el = tipped(div().id(self.id).children(self.content), self.words);
        match self.key {
            Some(key) => el.key(key),
            None => el,
        }
    }
}

/// The overlay that carries a control's tooltip: it covers the control,
/// takes no events and has no look.
#[derive(IntoElement)]
pub(super) struct Tip {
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
pub(super) fn show_tip(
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
    // Nor under an open menu: the pointer still rests on the button that
    // opened it, and the pill would lie in the menu's glass.
    let menu = SHOWN.with_borrow(Clone::clone).is_some_and(|open| open.is_open(cx));
    let hidden = menu || PRESSED.get() || cx.has_active_drag();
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
pub(super) struct TipView {
    words: SharedString,
    key: Option<SharedString>,
    /// Its top left from the empty box gpui places at the pointer.
    at: gpui::Point<Pixels>,
    width: f32,
    born: Instant,
    /// A button was down or a menu open when it came: it shows nothing.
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
                .child(over_lenses())
                .child(self.words.clone())
                .children(self.key.clone().map(chip))
        });
        div().w(px(0.0)).h(px(0.0)).children(pill)
    }
}
