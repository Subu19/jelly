//! Surfaces, and the small things that sit on them.

use super::*;

/// Use for: content, the words and rows of a page. Near solid, no border;
/// group with cards, never with lines around them.
pub(super) fn card() -> Div {
    solid(div()).flex().flex_col().rounded(px(CARD_RADIUS))
}

/// A rest's one flat fill on anything: no rim, no shadow, never glass.
pub(super) fn solid<E: Styled>(el: E) -> E {
    el.bg(theme::card_fill())
}

/// Use for: a part of a page: a small heading, then (as its child) one
/// card. `section("Output").child(list([...]))`.
pub(super) fn section(title: impl Into<SharedString>) -> Div {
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
pub(super) fn ring(radius: f32) -> Div {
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
pub(super) fn icon_tile(glyph: &'static [u8], colour: Hsla, size: f32) -> Div {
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
pub(super) fn chip(text: impl Into<SharedString>) -> Div {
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
        // Emptied as it closes: a surface of no height is a protocol error,
        // which would end the whole shell.
        if wanted < px(1.0) {
            return;
        }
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
    /// A tile's id and name.
    tile: Option<(ElementId, SharedString)>,
    inset: bool,
    fill: bool,
    focused: bool,
    click: Option<Handler<ClickEvent>>,
    content: Vec<AnyElement>,
}

impl Card {
    pub fn new() -> Card {
        Card::default()
    }

    /// A tile of an overview, holding what the screen lays in it, top and
    /// bottom: it fills its room, has a tile's corners and says its name.
    pub fn tile(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Card {
        Card { tile: Some((id.into(), name.into())), ..Card::default() }
    }

    /// Room round what it holds, and between: for words and controls, not
    /// for rows, which bring their own.
    pub fn inset(mut self) -> Self {
        self.inset = true;
        self
    }

    /// As large as the room it is given, not as what it holds.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// The keys' ring round it.
    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    /// A tile pressed as a whole. A card that is not a tile takes no press.
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(f));
        self
    }
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(elements);
    }
}

impl RenderOnce for Card {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let radius = if self.tile.is_some() { TILE_RADIUS } else { CARD_RADIUS };
        let card = card()
            .when(self.inset, |card| card.p(sp(S4)).gap(sp(S3)))
            .when(self.fill, |card| card.flex_1().min_w_0().min_h_0())
            .children(self.content)
            .when(self.focused, |card| card.relative().child(ring(radius)));
        let Some((id, name)) = self.tile else { return card.into_any_element() };
        let keyed = id.clone();
        let tile = card
            .id(id)
            .relative()
            .size_full()
            .min_h(px(150.0))
            .p(px(18.0))
            .gap(sp(S3))
            .justify_between()
            .rounded(px(TILE_RADIUS))
            .role(Role::Group)
            .aria_label(name);
        match self.click {
            Some(click) => keys::stop(tile, &keyed, radius, window, cx)
                .cursor_pointer()
                .on_click(move |event, window, cx| click(event, window, cx))
                .into_any_element(),
            None => tile.into_any_element(),
        }
    }
}

/// Use for: the keys' place round several things at once (a row of tiles to
/// choose from), or round the picture inside something pressed. A part that
/// takes the keys itself says `.focused(true)`.
#[derive(IntoElement)]
pub struct Group {
    corner: Corner,
    focused: bool,
    content: Vec<AnyElement>,
}

impl Group {
    /// `corner`: those of what it holds.
    pub fn new(corner: Corner) -> Group {
        Group { corner, focused: false, content: Vec::new() }
    }

    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }
}

impl ParentElement for Group {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(elements);
    }
}

impl RenderOnce for Group {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let radius = self.corner.radius().unwrap_or(theme::CONTROL / 2.0);
        div()
            .relative()
            .flex_none()
            .children(self.content)
            .when(self.focused, |group| group.child(ring(radius)))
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
