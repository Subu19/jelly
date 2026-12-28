//! A bento tile.

use super::*;

/// Use for: a bento tile on an overview: a colour dot (icon tile) at the
/// top left, a small control in the corner, and at the bottom a big
/// value or a name with a caption.
pub fn tile(id: impl Into<ElementId>, glyph: &'static [u8], colour: Hsla) -> Tile {
    Tile {
        id: id.into(),
        glyph,
        colour,
        corner: None,
        value: None,
        title: None,
        caption: None,
        focused: false,
        click: None,
    }
}

#[derive(IntoElement)]
pub struct Tile {
    id: ElementId,
    glyph: &'static [u8],
    colour: Hsla,
    corner: Option<AnyElement>,
    value: Option<(SharedString, SharedString)>,
    title: Option<SharedString>,
    caption: Option<SharedString>,
    focused: bool,
    click: Option<Handler<ClickEvent>>,
}

impl Tile {
    /// A switch, or a word like "Balanced", at the top right.
    pub fn corner(mut self, el: impl IntoElement) -> Self {
        self.corner = Some(el.into_any_element());
        self
    }

    /// A big number and its unit, "84" "%".
    pub fn value(mut self, text: impl Into<SharedString>, unit: impl Into<SharedString>) -> Self {
        self.value = Some((text.into(), unit.into()));
        self
    }

    pub fn title(mut self, text: impl Into<SharedString>) -> Self {
        self.title = Some(text.into());
        self
    }

    pub fn caption(mut self, text: impl Into<SharedString>) -> Self {
        self.caption = Some(text.into());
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

impl RenderOnce for Tile {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let name = self.title.clone().unwrap_or_default();
        let bottom =
            div()
                .flex()
                .flex_col()
                .children(self.value.map(|(text, unit)| big_value(text, unit, DISPLAY)))
                .children(self.title.map(|text| {
                    div()
                        .text_size(px(theme::text_size(HERO) + 1.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink())
                        .truncate()
                        .child(text)
                }))
                .children(self.caption.map(|text| {
                    div().text_size(tx(LABEL)).text_color(quiet()).truncate().child(text)
                }));
        // Pressed, the tile's own fill is the jelly.
        let id = self.id.clone();
        let tile = match self.click {
            Some(click) => keys::stop(
                jelly(
                    div().id(self.id).relative(),
                    Look::Fill(theme::card_fill()),
                    Some(TILE_RADIUS),
                ),
                &id,
                TILE_RADIUS,
                window,
                cx,
            )
            .cursor_pointer()
            .on_click(move |event, window, cx| click(event, window, cx)),
            None => solid(div().id(self.id)).relative(),
        };
        tile.min_h(px(150.0))
            .p(px(18.0))
            .rounded(px(TILE_RADIUS))
            .role(Role::Group)
            .flex()
            .flex_col()
            .justify_between()
            .aria_label(name)
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .child(icon_tile(self.glyph, self.colour, 36.0))
                    .children(self.corner.map(|corner| {
                        div().text_size(tx(LABEL)).text_color(quiet()).child(corner)
                    })),
            )
            .child(bottom)
            .when(self.focused, |tile| tile.child(ring(TILE_RADIUS)))
    }
}
