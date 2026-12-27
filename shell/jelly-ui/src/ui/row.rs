//! Rows, and the lists they make.

use super::*;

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
