//! The treemap of "What takes the room": squarified rectangles with no
//! slivers, what the arrows reach from one, the colours that words read on,
//! and the element that draws it two or three levels deep.

use std::rc::Rc;

use gpui::{AnyElement, App, Div, Hsla, SharedString, Window, div, prelude::*, px};

use super::index::{Bytes, Cat, Node, main_kind, sum};
use crate::{
    files::model::size_text,
    theme::{self, CAPTION, LABEL, NAME_RADIUS, ROW_HIGHLIGHT_RADIUS, Tone, color, ink, tx},
    ui,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Rectangles in `area` as large as their values, as near square as they go
/// (Bruls, Huizing and van Wijk). Values are largest first.
fn squarify(values: &[f64], area: Rect) -> Vec<Rect> {
    let total: f64 = values.iter().sum();
    let scale = f64::from(area.w) * f64::from(area.h) / total.max(f64::MIN_POSITIVE);
    let areas: Vec<f64> = values.iter().map(|v| v * scale).collect();
    // How far from square the worst of a row of this sum is.
    let worst = |row: &[f64], side: f64| {
        let s: f64 = row.iter().sum();
        row.iter()
            .map(|a| (side * side * a / (s * s)).max(s * s / (side * side * a)))
            .fold(0.0, f64::max)
    };
    let mut out = Vec::with_capacity(areas.len());
    let (mut x, mut y, mut w, mut h) =
        (f64::from(area.x), f64::from(area.y), f64::from(area.w), f64::from(area.h));
    let mut at = 0;
    while at < areas.len() {
        let side = w.min(h).max(f64::MIN_POSITIVE);
        let mut end = at + 1;
        while end < areas.len() && worst(&areas[at..=end], side) <= worst(&areas[at..end], side) {
            end += 1;
        }
        let row: f64 = areas[at..end].iter().sum();
        let thick = row / side;
        let across = w >= h;
        let mut along = if across { y } else { x };
        for &a in &areas[at..end] {
            let long = a / thick.max(f64::MIN_POSITIVE);
            let (rx, ry, rw, rh) =
                if across { (x, along, thick, long) } else { (along, y, long, thick) };
            out.push(Rect { x: rx as f32, y: ry as f32, w: rw as f32, h: rh as f32 });
            along += long;
        }
        if across {
            (x, w) = (x + thick, w - thick);
        } else {
            (y, h) = (y + thick, h - thick);
        }
        at = end;
    }
    out
}

/// [`squarify`] with no side under `least`: the values are brought nearer
/// each other, only as far as it takes, when the small ones would be
/// slivers. Values are largest first.
pub fn layout(values: &[u64], area: Rect, least: f32) -> Vec<Rect> {
    let total: f64 = values.iter().map(|&v| v as f64).sum();
    let mean = total / values.len().max(1) as f64;
    let mut out = Vec::new();
    for even in [0.0, 0.02, 0.05, 0.1, 0.2, 0.4, 0.8, 2.0, 8.0, 1e9] {
        let near: Vec<f64> = values.iter().map(|&v| v as f64 + even * mean + 1e-9).collect();
        out = squarify(&near, area);
        if out.iter().all(|r| r.w >= least && r.h >= least) {
            break;
        }
    }
    out
}

/// A block of the map: a folder, a large file, or what is left of a folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Block<'a> {
    /// None for the smaller things.
    pub node: Option<&'a Node>,
    pub kinds: Bytes,
}

impl Block<'_> {
    pub fn bytes(&self) -> u64 {
        sum(&self.kinds)
    }

    pub fn name(&self) -> &str {
        self.node.map_or("Smaller things", |n| n.name.as_str())
    }
}

/// The most blocks one folder is drawn as.
const MOST: usize = 30;

/// A folder's blocks, largest first: what is in it that takes at least a
/// hundredth of it, and the rest as one.
pub fn blocks(folder: &Node) -> Vec<Block<'_>> {
    let total = folder.bytes();
    let mut rest = folder.kinds;
    let mut out = Vec::new();
    for child in &folder.children {
        if out.len() < MOST && child.bytes().saturating_mul(100) >= total && child.bytes() > 0 {
            rest.iter_mut().zip(child.kinds).for_each(|(a, b)| *a = a.saturating_sub(b));
            out.push(Block { node: Some(child), kinds: child.kinds });
        }
    }
    // A sliver of a rest says nothing.
    if sum(&rest).saturating_mul(200) >= total && sum(&rest) > 0 {
        out.push(Block { node: None, kinds: rest });
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.bytes()));
    out
}

#[derive(Clone, Copy)]
pub enum Toward {
    Left,
    Right,
    Up,
    Down,
}

/// The block an arrow goes to from `from`: the nearest on that side.
pub fn neighbour(rects: &[Rect], from: usize, toward: Toward) -> Option<usize> {
    let a = rects.get(from)?;
    let middle = |r: &Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (ax, ay) = middle(a);
    rects
        .iter()
        .enumerate()
        .filter_map(|(at, b)| {
            let (bx, by) = middle(b);
            let (gap, off) = match toward {
                Toward::Left => (a.x - (b.x + b.w), by - ay),
                Toward::Right => (b.x - (a.x + a.w), by - ay),
                Toward::Up => (a.y - (b.y + b.h), bx - ax),
                Toward::Down => (b.y - (a.y + a.h), bx - ax),
            };
            (at != from && gap > -0.5).then_some((at, gap * 4.0 + off.abs()))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(at, _)| at)
}

/// A kind's colour mixed into the card's, more with each level down, soft
/// enough that the tone's words read on it.
pub fn soft(kind: [u8; 3], depth: usize, light: bool) -> [u8; 3] {
    let base: [u8; 3] = if light { [255, 255, 255] } else { [32, 35, 41] };
    let part = if light { [0.30, 0.45, 0.60] } else { [0.24, 0.33, 0.42] }[depth.min(2)];
    std::array::from_fn(|i| {
        (f32::from(base[i]) + (f32::from(kind[i]) - f32::from(base[i])) * part).round() as u8
    })
}

fn fill(cat: Cat, depth: usize) -> Hsla {
    color(soft(cat.colour(), depth, theme::tone() == Tone::Light))
}

/// A block's words, where they fit: its name, and its size under it.
fn words(name: &str, bytes: u64, r: Rect) -> Option<Div> {
    (r.w >= 56.0 && r.h >= 22.0).then(|| {
        let line = div().truncate().text_color(ink());
        div()
            .absolute()
            .left(px(8.0))
            .top(px(if r.h >= 40.0 { 5.0 } else { 2.0 }))
            .w(px(r.w - 16.0))
            .flex()
            .flex_col()
            .child(
                line.text_size(tx(if r.w >= 100.0 { LABEL } else { CAPTION }))
                    .child(SharedString::from(name.to_string())),
            )
            .when(r.h >= 40.0, |d| {
                d.child(div().truncate().text_size(tx(CAPTION)).child(size_text(bytes)))
            })
    })
}

/// What is inside a block, drawn but not pressed: the whole block goes in.
fn inside(folder: &Node, r: Rect, depth: usize) -> Vec<AnyElement> {
    if depth > 2 || r.w < 130.0 || r.h < 100.0 || folder.children.is_empty() {
        return Vec::new();
    }
    let area = Rect { x: 4.0, y: 42.0, w: r.w - 8.0, h: r.h - 46.0 };
    let blocks = blocks(folder);
    // One block of everything says nothing its folder has not.
    if blocks.len() < 2 {
        return Vec::new();
    }
    let sizes: Vec<u64> = blocks.iter().map(Block::bytes).collect();
    blocks
        .iter()
        .zip(layout(&sizes, area, 6.0))
        .map(|(block, at)| {
            let r = Rect { w: at.w - 2.0, h: at.h - 2.0, ..at };
            div()
                .absolute()
                .left(px(at.x + 1.0))
                .top(px(at.y + 1.0))
                .w(px(r.w))
                .h(px(r.h))
                .rounded(px(NAME_RADIUS))
                .overflow_hidden()
                .bg(fill(main_kind(&block.kinds), depth))
                .children(words(block.name(), block.bytes(), r))
                .children(block.node.map_or_else(Vec::new, |n| inside(n, r, depth + 1)))
                .into_any_element()
        })
        .collect()
}

pub type Pick = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

/// Where each block of `folder` goes in a map `w` by `h`.
pub fn rects(folder: &Node, w: f32, h: f32) -> Vec<Rect> {
    let sizes: Vec<u64> = blocks(folder).iter().map(Block::bytes).collect();
    layout(&sizes, Rect { x: 0.0, y: 0.0, w, h }, 8.0)
}

/// The map of `folder`: a press on a block goes in (`open`), the right
/// button shows it in Files (`show`); both are told which block.
pub fn element(folder: &Node, w: f32, h: f32, at: Option<usize>, open: Pick, show: Pick) -> Div {
    let blocks = blocks(folder);
    let rects = rects(folder, w, h);
    let mut map = div().relative().flex_none().w(px(w)).h(px(h));
    for (n, (block, r)) in blocks.iter().zip(rects).enumerate() {
        let inner = Rect { w: r.w - 3.0, h: r.h - 3.0, ..r };
        let name = SharedString::from(format!("{}, {}", block.name(), size_text(block.bytes())));
        let content = div()
            .relative()
            .w(px(inner.w))
            .h(px(inner.h))
            .rounded(px(ROW_HIGHLIGHT_RADIUS))
            .overflow_hidden()
            .children(words(block.name(), block.bytes(), inner))
            .children(block.node.map_or_else(Vec::new, |node| inside(node, inner, 1)));
        let (open, show) = (open.clone(), show.clone());
        map = map.child(
            div()
                .absolute()
                .left(px(r.x + 1.5))
                .top(px(r.y + 1.5))
                .w(px(inner.w))
                .h(px(inner.h))
                .rounded(px(ROW_HIGHLIGHT_RADIUS))
                .bg(fill(main_kind(&block.kinds), 0))
                .child(
                    ui::Pressable::flush(("storage-block", n), name)
                        .corner(ui::Corner::Row)
                        .focused(at == Some(n))
                        .on_click(move |_, window, cx| open(&n, window, cx))
                        .on_right_click(move |_, window, cx| show(&n, window, cx))
                        .child(content),
                ),
        );
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 0.0, y: 0.0, w: 640.0, h: 320.0 };

    fn check(values: &[u64], area: Rect, least: f32) {
        let rects = layout(values, area, least);
        assert_eq!(rects.len(), values.len());
        let sum: f32 = rects.iter().map(|r| r.w * r.h).sum();
        assert!((sum - area.w * area.h).abs() < area.w * area.h * 0.001, "{sum}");
        for (i, a) in rects.iter().enumerate() {
            assert!(a.w >= least && a.h >= least, "a sliver: {a:?} of {values:?}");
            assert!(a.x >= -0.01 && a.y >= -0.01);
            assert!(a.x + a.w <= area.w + 0.01 && a.y + a.h <= area.h + 0.01, "{a:?}");
            for b in &rects[i + 1..] {
                let across = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                let down = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
                assert!(across < 0.01 || down < 0.01, "{a:?} over {b:?}");
            }
        }
    }

    #[test]
    fn the_map_fills_its_room_with_no_overlap_and_no_sliver() {
        check(&[6, 6, 4, 3, 2, 2, 1], AREA, 8.0);
        check(&[1], AREA, 8.0);
        check(&[1_000_000_000, 1, 1, 1], AREA, 8.0);
        check(&[500, 499, 3, 2, 1], Rect { w: 300.0, h: 60.0, ..AREA }, 8.0);
        check(&[100; 30], AREA, 8.0);
        let halving: Vec<u64> = (0..24).rev().map(|n| 1 << n).collect();
        check(&halving, AREA, 8.0);
        check(&halving, Rect { w: 200.0, h: 500.0, ..AREA }, 8.0);
        // Where nothing is a sliver, the areas are as the values.
        let rects = layout(&[3, 1], AREA, 8.0);
        assert!((rects[0].w * rects[0].h / (rects[1].w * rects[1].h) - 3.0).abs() < 0.01);
        assert!(layout(&[], AREA, 8.0).is_empty());
    }

    #[test]
    fn small_things_are_one_block_and_the_blocks_add_up() {
        let node = |name: &str, bytes: u64| {
            let mut kinds = Bytes::default();
            kinds[0] = bytes;
            Node { name: name.into(), kinds, ..Node::default() }
        };
        let mut folder = node("", 1000);
        folder.children = vec![node("big", 600), node("small", 5), node("tiny", 1)];
        let blocks = blocks(&folder);
        let names: Vec<_> = blocks.iter().map(Block::name).collect();
        assert_eq!(names, ["big", "Smaller things"]);
        assert_eq!(blocks.iter().map(Block::bytes).sum::<u64>(), 1000);
    }

    #[test]
    fn arrows_go_to_the_block_on_that_side() {
        let r = |x, y, w, h| Rect { x, y, w, h };
        let rects = [r(0., 0., 50., 100.), r(50., 0., 50., 60.), r(50., 60., 50., 40.)];
        assert_eq!(neighbour(&rects, 0, Toward::Right), Some(1));
        assert_eq!(neighbour(&rects, 1, Toward::Down), Some(2));
        assert_eq!(neighbour(&rects, 2, Toward::Left), Some(0));
        assert_eq!(neighbour(&rects, 0, Toward::Left), None);
        assert_eq!(neighbour(&rects, 2, Toward::Down), None);
    }

    #[test]
    fn words_read_on_every_block_in_both_tones() {
        let luminance = |rgb: [u8; 3]| {
            let part = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(rgb[0]) + 0.7152 * part(rgb[1]) + 0.0722 * part(rgb[2])
        };
        for (light, words) in [(false, [0xec, 0xf0, 0xee]), (true, [0x1b, 0x1e, 0x24])] {
            for cat in Cat::ALL {
                for depth in 0..3 {
                    let under = soft(cat.colour(), depth, light);
                    let (a, b) = (luminance(words), luminance(under));
                    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(ratio >= 4.5, "{cat:?} {depth} light={light}: {ratio:.2}");
                }
            }
        }
    }
}
