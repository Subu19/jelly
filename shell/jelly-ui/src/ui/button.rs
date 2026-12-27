//! Buttons.

use super::*;

/// Use for: a capsule of drawn glass `tall` high in a toolbar or on a page,
/// holding what the screen lays in it.
#[deprecated(note = "use `Card`, or a part of its own")]
pub fn glass_capsule(id: impl Into<ElementId>, tall: f32) -> Stateful<Div> {
    glass(div().id(id.into())).h(px(tall)).flex().items_center().rounded_full()
}

/// Use for: a bare glyph to press, on a notice or in the music's controls:
/// a drop of jelly lights round it under the pointer and stretches after
/// a press. It takes no more room than the glyph.
#[deprecated(note = "use `Button::icon(..).on_glass()`")]
pub fn bare_glyph(id: &'static str, picture: &'static [u8], size: f32) -> Stateful<Div> {
    // The jelly reaches a little past the glyph, in room it gives back.
    let el = div().id(id).relative().flex_none().p(px(4.0)).m(px(-4.0)).cursor_pointer();
    jelly(el.role(Role::Button), Look::Bare, None).child(icon(picture, size, ink()))
}

/// Use for: a small capsule for a word to press on a notice; `fill` is
/// solid for the one thing to do.
#[deprecated(note = "use `Button::new(..).size(Size::Small)`")]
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

/// Use for: an action beside others: Cancel, Forget, Add. A glass capsule;
/// pressed, it swells after the pointer and springs back.
#[deprecated(note = "use `Button::new`")]
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let (id, label) = (id.into(), label.into());
    capsule(id.clone())
        .px(px(18.0))
        .text_color(ink())
        .aria_label(label.clone())
        .child(Jelly::new(&id, Look::Capsule, None))
        .child(div().relative().child(label))
}

/// Use for: the one main action in view (Connect, Save): the accent.
/// Never two at once. Pressed, it swells and springs back.
#[deprecated(note = "use `Button::primary`")]
pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let (id, label) = (id.into(), label.into());
    capsule(id.clone())
        .px(px(20.0))
        .text_color(theme::on_accent())
        .aria_label(label.clone())
        .child(Jelly::new(&id, Look::Accent, None))
        .child(div().relative().child(label))
}

pub(super) fn capsule(id: impl Into<ElementId>) -> Stateful<Div> {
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
#[deprecated(note = "use `Button::icon`")]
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
#[deprecated(note = "use `Button::icon(..).floating()`")]
pub fn lens_button(
    id: impl Into<ElementId>,
    glyph: &'static [u8],
    name: impl Into<SharedString>,
) -> Stateful<Div> {
    round(id.into(), glyph, name.into(), Look::Lens)
}

pub(super) fn round(
    id: ElementId,
    glyph: &'static [u8],
    name: SharedString,
    look: Look,
) -> Stateful<Div> {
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
        .child(Jelly::new(&id, look, None))
        .child(icon(glyph, ICON, ink()));
    tipped(button, name)
}

/// A round button's size at rest.
pub(super) const ROUND: f32 = theme::CONTROL;

/// How tall a control is. No other heights.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Size {
    /// 28: in a row, on a notice.
    Small,
    /// 40.
    #[default]
    Regular,
    /// 44: a window's main places, what is typed into now.
    Large,
}

impl Size {
    pub(super) fn tall(self) -> f32 {
        match self {
            Size::Small => theme::SMALL,
            Size::Regular => theme::CONTROL,
            Size::Large => theme::CONTROL_LARGE,
        }
    }

    fn glyph(self) -> f32 {
        match self {
            Size::Small => ICON_SMALL,
            Size::Regular => ICON,
            Size::Large => theme::ICON_LARGE,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    Primary,
    Danger,
}

type MenuOf = Rc<dyn Fn(&mut Window, &mut App) -> Menu>;

/// Use for: anything to press that does something: words ([`Button::new`]),
/// the one main action in view ([`Button::primary`]), what cannot be undone
/// ([`Button::danger`]), or a glyph ([`Button::icon`]).
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    /// Instead of the words, which are then its name and its tooltip.
    glyph: Option<&'static [u8]>,
    words: SharedString,
    kind: Kind,
    size: Size,
    on_glass: bool,
    floating: bool,
    chosen: bool,
    disabled: bool,
    focused: bool,
    tip: Option<SharedString>,
    key: Option<SharedString>,
    place: Option<Place>,
    click: Option<Handler<ClickEvent>>,
    right: Option<Handler<MouseDownEvent>>,
    menu: Option<MenuOf>,
}

impl Button {
    /// An action beside others: Cancel, Add.
    pub fn new(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Button {
        Button {
            id: id.into(),
            glyph: None,
            words: words.into(),
            kind: Kind::Plain,
            size: Size::Regular,
            on_glass: false,
            floating: false,
            chosen: false,
            disabled: false,
            focused: false,
            tip: None,
            key: None,
            place: None,
            click: None,
            right: None,
            menu: None,
        }
    }

    /// The one main action in view: Connect, Save. Never two at once.
    pub fn primary(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Button {
        Button { kind: Kind::Primary, ..Button::new(id, words) }
    }

    /// What cannot be undone: Forget, Delete. Red words, never a red fill.
    pub fn danger(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Button {
        Button { kind: Kind::Danger, ..Button::new(id, words) }
    }

    /// An action shown as a glyph; `name` is what screen readers and its
    /// tooltip say.
    pub fn icon(
        id: impl Into<ElementId>,
        glyph: &'static [u8],
        name: impl Into<SharedString>,
    ) -> Button {
        Button { glyph: Some(glyph), ..Button::new(id, name) }
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    /// It lies on glass already (a notice, the island), so it brings none.
    pub fn on_glass(mut self) -> Self {
        self.on_glass = true;
        self
    }

    /// It floats over the window's content, and nothing is ever drawn over
    /// it: real glass where the look has any. Only for a glyph.
    pub fn floating(mut self) -> Self {
        self.floating = true;
        self
    }

    /// What it turns on is on: a tint.
    pub fn chosen(mut self, on: bool) -> Self {
        self.chosen = on;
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

    /// Words for a tooltip, where its own do not say enough.
    pub fn tip(mut self, words: impl Into<SharedString>) -> Self {
        self.tip = Some(words.into());
        self
    }

    /// The key that does the same, shown in its tooltip.
    pub fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Keeps where it lies in `place`, for something that pours out of it.
    pub fn place(mut self, place: &Place) -> Self {
        self.place = Some(place.clone());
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

    /// A click pours this menu out of it; another puts it back.
    pub fn menu(mut self, menu: impl Fn(&mut Window, &mut App) -> Menu + 'static) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    pub(super) fn look(&self) -> Look {
        match (self.kind, self.glyph, self.size) {
            (Kind::Primary, ..) if self.on_glass || self.size == Size::Small => {
                Look::Fill(theme::accent())
            }
            (Kind::Primary, ..) => Look::Accent,
            (_, Some(_), _) if self.on_glass => Look::Bare,
            (_, Some(_), _) if self.floating => Look::Lens,
            (_, Some(_), _) => Look::Round,
            (_, None, Size::Small) => Look::Fill(well()),
            (_, None, _) if self.on_glass => Look::Fill(well()),
            (_, None, _) => Look::Capsule,
        }
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let colour = match self.kind {
            Kind::Plain => ink(),
            Kind::Primary => theme::on_accent(),
            Kind::Danger => theme::alarm(),
        };
        let (tall, look) = (self.size.tall(), self.look());
        let el = div()
            .id(self.id.clone())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(colour)
            .role(Role::Button)
            .aria_label(self.words.clone());
        let el = match (self.glyph, self.size) {
            // The jelly reaches a little past the glyph, in room it gives back.
            (Some(_), _) if look == Look::Bare => el.p(px(S1)).m(px(-S1)),
            (Some(_), _) => el.size(px(tall)),
            (None, Size::Small) => el.h(px(tall)).px(px(S3)).text_size(tx(LABEL)),
            (None, _) if self.kind == Kind::Primary => {
                el.h(px(tall)).px(px(20.0)).text_size(tx(BODY))
            }
            (None, _) => el.h(px(tall)).px(px(18.0)).text_size(tx(BODY)),
        };
        let el = el.child(Jelly { still: self.disabled, ..Jelly::new(&self.id, look, None) }).when(
            self.chosen,
            |el| {
                let tint = theme::chosen(theme::accent());
                el.child(div().absolute().top_0().left_0().size_full().rounded_full().bg(tint))
            },
        );
        let el = match self.glyph {
            Some(glyph) => el.child(icon(glyph, self.size.glyph(), colour)),
            None => el.child(div().relative().child(self.words.clone())),
        };
        let own = self.menu.is_some().then(Place::default);
        let el = el
            .children(self.place.as_ref().map(Place::keep))
            .children(own.as_ref().map(Place::keep))
            .when(self.focused, |el| el.child(ring(tall / 2.0)));
        if self.disabled {
            // Its tooltip still says what it would do.
            let el = el.opacity(0.4);
            return match self.glyph {
                Some(_) => tipped(el, self.words),
                None => el,
            };
        }
        let glyph = self.glyph;
        let (click, menu) = (self.click, self.menu);
        let el = el.cursor_pointer().on_click(move |event, window, cx| {
            if let Some(click) = &click {
                click(event, window, cx);
            }
            if let (Some(menu), Some(place)) = (&menu, &own) {
                let hang = match glyph {
                    Some(glyph) => place.over(glyph),
                    None => place.under(),
                };
                menu(window, cx).open(hang, window, cx);
            }
        });
        let el = match self.right {
            Some(right) => el.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                right(event, window, cx)
            }),
            None => el,
        };
        let el = match self.key {
            Some(key) => el.key(key),
            None => el,
        };
        match (self.tip, glyph) {
            (Some(tip), _) => tipped(el, tip),
            (None, Some(_)) => tipped(el, self.words),
            (None, None) => el,
        }
    }
}

/// Use for: words that lead elsewhere, as "Sound ›" does.
#[derive(IntoElement)]
pub struct Link {
    id: ElementId,
    words: SharedString,
    focused: bool,
    click: Option<Handler<ClickEvent>>,
}

impl Link {
    pub fn new(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Link {
        Link { id: id.into(), words: words.into(), focused: false, click: None }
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

impl RenderOnce for Link {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let el = div()
            .id(self.id.clone())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .h(px(theme::SMALL))
            .px(sp(S2))
            .text_size(tx(LABEL))
            .text_color(theme::accent_text(theme::accent()))
            .cursor_pointer()
            .role(Role::Link)
            .aria_label(self.words.clone())
            .child(Jelly::new(&self.id, Look::Bare, None))
            .child(div().relative().child(self.words))
            .child(icon(icons::MORE, ICON_SMALL, theme::accent_text(theme::accent())))
            .when(self.focused, |el| el.child(ring(theme::SMALL / 2.0)));
        match self.click {
            Some(click) => el.on_click(move |event, window, cx| click(event, window, cx)),
            None => el,
        }
    }
}
