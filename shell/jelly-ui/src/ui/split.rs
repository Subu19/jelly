//! One whole in named parts: a wide bar and its legend.

use super::*;

/// A part of a [`Split`].
#[derive(Clone)]
pub struct SplitPart {
    pub name: SharedString,
    /// Its size in words.
    pub size: SharedString,
    pub colour: Hsla,
    pub value: u64,
}

/// Use for: what a whole is made of, such as a disk by what fills it: a
/// wide bar with its parts in their colours, and a legend that names and
/// sizes each. What the parts leave of the whole is the bare track. The
/// part under the pointer, on either, is lit on both.
#[derive(IntoElement)]
pub struct Split {
    id: ElementId,
    whole: u64,
    parts: Vec<SplitPart>,
}

impl Split {
    pub fn new(id: impl Into<ElementId>, whole: u64, parts: Vec<SplitPart>) -> Split {
        Split { id: id.into(), whole, parts }
    }
}

impl RenderOnce for Split {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let over = window.use_keyed_state(part(&self.id, "over"), cx, |_, _| None::<usize>);
        let lit_part = *over.read(cx);
        let hovered = |at: usize| {
            let over = over.clone();
            move |inside: &bool, _: &mut Window, cx: &mut App| {
                over.update(cx, |over, cx| {
                    let to = match (*inside, *over) {
                        (true, _) => Some(at),
                        (false, Some(was)) if was == at => None,
                        (false, was) => was,
                    };
                    if *over != to {
                        *over = to;
                        cx.notify();
                    }
                });
            }
        };
        let whole = self.whole.max(1) as f64;
        let bar =
            div().flex().w_full().h(px(S4)).rounded_full().overflow_hidden().bg(well()).children(
                self.parts.iter().enumerate().map(|(at, p)| {
                    div()
                        .id(("split", at))
                        .h_full()
                        .flex_none()
                        // What is there at all shows, however little.
                        .when(p.value > 0, |d| d.min_w(px(3.0)))
                        .w(relative((p.value as f64 / whole).min(1.0) as f32))
                        .bg(p.colour)
                        .border_r_1()
                        .border_color(theme::card_fill())
                        .when(lit_part.is_some_and(|l| l != at), |d| d.opacity(0.35))
                        .on_hover(hovered(at))
                }),
            );
        let legend = div().flex().flex_wrap().gap_x(sp(S1)).gap_y(sp(S1)).children(
            self.parts.iter().enumerate().map(|(at, p)| {
                div()
                    .id(("legend", at))
                    .flex()
                    .items_center()
                    .gap(sp(S2))
                    .px(sp(S2))
                    .py(px(2.0))
                    .rounded(px(ROW_HIGHLIGHT_RADIUS))
                    .when(lit_part == Some(at), |d| d.bg(lit()))
                    .on_hover(hovered(at))
                    .role(Role::ListItem)
                    .aria_label(SharedString::from(format!("{}, {}", p.name, p.size)))
                    .text_size(tx(CAPTION))
                    .child(div().size(px(S2)).rounded_full().bg(p.colour))
                    .child(div().text_color(ink()).child(p.name.clone()))
                    .child(div().text_color(quiet()).font_features(tabular()).child(p.size.clone()))
            }),
        );
        div().id(self.id).flex().flex_col().gap(sp(S3)).w_full().child(bar).child(legend)
    }
}
