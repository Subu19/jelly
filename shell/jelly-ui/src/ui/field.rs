//! Fields to type in, and their caret.

use super::*;

/// Use for: what is typed to find something, at the top of a sidebar or
/// list. The view owns the typing; this shows it, or `placeholder`.
#[deprecated(note = "use `Field::search`")]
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
#[deprecated(note = "use `Field::search`")]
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

/// Use for: a line the keys type into right now (the launcher's search, a
/// password): a [`search_field`]'s capsule, taller, with a caret after the
/// words. `glyph` leads it; the view owns the typing.
#[deprecated(note = "use `Field::text`, large")]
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

/// How long a caret shows, then hides, as it blinks.
pub(super) const BLINK: std::time::Duration = std::time::Duration::from_millis(530);

thread_local! {
    /// What each window's field held when last drawn, and since when: a
    /// caret stays lit while typed into and blinks once left alone.
    pub(super) static TYPED: std::cell::RefCell<std::collections::HashMap<u64, (u64, Instant)>> =
        Default::default();
    /// When each window is next drawn for its caret's blink.
    pub(super) static BLINKS: std::cell::RefCell<std::collections::HashMap<u64, Instant>> =
        Default::default();
}

/// A caret left alone this long shows: lit for the first [`BLINK`], dark
/// for the next, and so on. Also how long until it next turns.
pub(super) fn caret_on(since: std::time::Duration) -> (bool, std::time::Duration) {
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

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Search,
    Password,
}

/// Use for: words the user types. The view owns the typing and says what
/// has been typed and where the caret is; this shows it.
#[derive(IntoElement)]
pub struct Field {
    id: ElementId,
    kind: Kind,
    ask: SharedString,
    value: SharedString,
    glyph: Option<&'static [u8]>,
    caret: Option<usize>,
    focused: bool,
    size: Size,
    click: Option<Handler<ClickEvent>>,
}

impl Field {
    /// `ask` shows while it is empty, and names it.
    pub fn text(id: impl Into<ElementId>, ask: impl Into<SharedString>) -> Field {
        Field {
            id: id.into(),
            kind: Kind::Text,
            ask: ask.into(),
            value: "".into(),
            glyph: None,
            caret: None,
            focused: false,
            size: Size::Regular,
            click: None,
        }
    }

    pub fn search(id: impl Into<ElementId>, ask: impl Into<SharedString>) -> Field {
        Field { kind: Kind::Search, glyph: Some(icons::FIND), ..Field::text(id, ask) }
    }

    /// Shows a dot for each letter, and tells a screen reader no more.
    pub fn password(id: impl Into<ElementId>, ask: impl Into<SharedString>) -> Field {
        Field { kind: Kind::Password, ..Field::text(id, ask) }
    }

    pub fn value(mut self, typed: impl Into<SharedString>) -> Self {
        self.value = typed.into();
        self
    }

    /// Before the words.
    pub fn icon(mut self, glyph: &'static [u8]) -> Self {
        self.glyph = Some(glyph);
        self
    }

    /// It has the keys, and typing goes in at this letter.
    pub fn caret(mut self, at: Option<usize>) -> Self {
        self.caret = at;
        self
    }

    /// The keys' ring round it.
    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    /// Large for the one thing a window is there to be typed into.
    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(f));
        self
    }
}

/// What a password shows: how long it is, never what it is.
pub(super) fn dots(typed: &str) -> String {
    "•".repeat(typed.chars().count())
}

impl RenderOnce for Field {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let shown = match self.kind {
            Kind::Password => dots(&self.value),
            _ => self.value.to_string(),
        };
        let large = self.size == Size::Large;
        let (caret, text, glyph) = match large {
            true => (22.0, theme::HEADLINE, ICON),
            false => (18.0, BODY, ICON_SMALL),
        };
        let words = field_words(&shown, &self.ask, self.caret, caret);
        let role = match self.kind {
            Kind::Text => Role::TextInput,
            Kind::Search => Role::SearchInput,
            Kind::Password => Role::PasswordInput,
        };
        let el = div()
            .id(self.id)
            .relative()
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(if large { S3 } else { S2 }))
            .h(px(self.size.tall()))
            .px(if large { sp(S4) } else { px(S3 + 2.0) })
            .rounded_full()
            .bg(theme::field_fill())
            .shadow(if large { theme::typing_shadows() } else { theme::search_shadows() })
            .text_size(tx(text))
            .role(role)
            .aria_label(self.ask)
            .cursor_text()
            .children(self.glyph.map(|image| icon(image, glyph, quiet())))
            .child(words.flex_1().min_w_0())
            .when(self.focused, |el| el.child(ring(self.size.tall() / 2.0)));
        match self.click {
            Some(click) => el.on_click(move |event, window, cx| click(event, window, cx)),
            None => el,
        }
    }
}
