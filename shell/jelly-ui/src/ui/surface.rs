//! Surfaces, and the small things that sit on them.

use super::*;

/// Use for: content, the words and rows of a page. Near solid, no border;
/// group with cards, never with lines around them.
#[deprecated(note = "use `Card`")]
pub fn card() -> Div {
    solid(div()).flex().flex_col().rounded(px(CARD_RADIUS))
}

/// A rest's one flat fill on anything: no rim, no shadow, never glass.
pub(super) fn solid<E: Styled>(el: E) -> E {
    el.bg(theme::card_fill())
}

/// Use for: a part of a page: a small heading, then (as its child) one
/// card. `section("Output").child(list([...]))`.
#[deprecated(note = "use `Section`")]
pub fn section(title: impl Into<SharedString>) -> Div {
    div().flex().flex_col().gap(sp(S2)).child(
        div()
            .px(sp(S1))
            .text_size(tx(LABEL))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::soft_ink())
            .child(title.into()),
    )
}

/// Use for: a page's title, at the top left of a Settings-style window.
pub fn page_title(title: impl Into<SharedString>) -> Div {
    div().text_size(tx(TITLE)).font_weight(FontWeight::BOLD).text_color(ink()).child(title.into())
}

/// Use for: the keys' place, laid over anything with `radius` corners:
/// `.relative().when(focused, |e| e.child(ring(20.0)))`.
#[deprecated(note = "use `focused` of any part")]
pub fn ring(radius: f32) -> Div {
    div()
        .absolute()
        .top(px(-3.0))
        .left(px(-3.0))
        .right(px(-3.0))
        .bottom(px(-3.0))
        .rounded(px(radius + 3.0))
        .border_2()
        .border_color(theme::ring_edge(theme::accent()))
}

/// Use for: a page's colour as a picture: a white glyph on a rounded
/// square, 24 in the sidebar, 32 to 44 in hero rows and tiles.
#[deprecated(note = "use `IconTile`")]
pub fn icon_tile(glyph: &'static [u8], colour: Hsla, size: f32) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(size * 0.3))
        .bg(colour)
        .flex()
        .items_center()
        .justify_center()
        .child(icon(glyph, (size * 0.56).round(), theme::pure_white()))
}

/// Use for: a small quiet word beside something, a key ("Alt 2") or a
/// count. A fill, never a border.
#[deprecated(note = "use `Chip`")]
pub fn chip(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .h(px(22.0))
        .px(sp(S2))
        .flex()
        .items_center()
        .rounded_full()
        .bg(well())
        .text_size(tx(CAPTION))
        .font_features(tabular())
        .text_color(quiet())
        .child(text.into())
}

/// Use for: the top of a dialog: its title (semibold 16) and one or two
/// lines of what it is about, quiet.
pub fn dialog_head(title: impl Into<SharedString>, explain: impl Into<SharedString>) -> Div {
    let explain = explain.into();
    div()
        .flex()
        .flex_col()
        .gap(sp(S1))
        .child(
            div()
                .text_size(tx(HERO))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink())
                .child(title.into()),
        )
        .when(!explain.is_empty(), |head| {
            head.child(div().text_size(tx(LABEL)).text_color(quiet()).child(explain))
        })
}

/// Use for: a dialog's surface, as tall as what it holds: once drawn, the
/// window grows or shrinks to `content`, which must not fill it.
pub fn fit_height(content: impl IntoElement) -> Div {
    div().size_full().child(content).on_children_prepainted(|children, window, cx| {
        let Some(wanted) = children.first().map(|child| child.size.height.ceil()) else {
            return;
        };
        let now = window.viewport_size();
        if (wanted - now.height).abs() >= px(1.0) {
            let to = gpui::Size::new(now.width, wanted);
            window.defer(cx, move |window, _| window.resize(to));
        }
    })
}

/// Use for: content, the words and rows of a page, one under another. Group
/// with cards, never with lines round them.
#[derive(IntoElement, Default)]
pub struct Card {
    inset: bool,
    content: Vec<AnyElement>,
}

impl Card {
    pub fn new() -> Card {
        Card::default()
    }

    /// Room round what it holds, and between: for words and controls, not
    /// for rows, which bring their own.
    pub fn inset(mut self) -> Self {
        self.inset = true;
        self
    }
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(elements);
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        card().when(self.inset, |card| card.p(sp(S4)).gap(sp(S3))).children(self.content)
    }
}

/// Use for: a part of a page: a small heading over one card or list.
#[derive(IntoElement)]
pub struct Section {
    title: SharedString,
    content: Vec<AnyElement>,
}

impl Section {
    pub fn new(title: impl Into<SharedString>) -> Section {
        Section { title: title.into(), content: Vec::new() }
    }
}

impl ParentElement for Section {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(elements);
    }
}

impl RenderOnce for Section {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        section(self.title).children(self.content)
    }
}

/// Use for: a page's colour as a picture: a white glyph on a rounded square.
#[derive(IntoElement)]
pub struct IconTile {
    glyph: &'static [u8],
    colour: Hsla,
    size: Size,
}

impl IconTile {
    pub fn new(glyph: &'static [u8], colour: Hsla) -> IconTile {
        IconTile { glyph, colour, size: Size::Regular }
    }

    /// 26 in a sidebar, 32 in a row, 44 in a hero row.
    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for IconTile {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let size = match self.size {
            Size::Small => 26.0,
            Size::Regular => 32.0,
            Size::Large => 44.0,
        };
        icon_tile(self.glyph, self.colour, size)
    }
}

/// Use for: a small quiet word beside something: a key ("Alt 2"), a count.
#[derive(IntoElement)]
pub struct Chip(SharedString);

impl Chip {
    pub fn new(text: impl Into<SharedString>) -> Chip {
        Chip(text.into())
    }
}

impl RenderOnce for Chip {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        chip(self.0)
    }
}
