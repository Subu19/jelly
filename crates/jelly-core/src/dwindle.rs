//! Dwindle tiling: a binary tree where each new window halves a tile.

use crate::geom::IRect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// No tile gets smaller than this unless the whole area is too small.
pub const MIN_TILE: (i32, i32) = (120, 80);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    /// Children side by side.
    X,
    /// Children on top of each other.
    Y,
}

#[derive(Clone, Debug)]
enum Node {
    Leaf(WindowId),
    Split { axis: Axis, ratio: f32, children: Box<[Node; 2]> },
}

/// The tiling of one workspace.
#[derive(Clone, Debug, Default)]
pub struct Dwindle {
    root: Option<Node>,
}

impl Dwindle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Splits the focused tile (or the last one) along its longer side and
    /// puts `id` on the right or below. Returns `false` if `id` is already
    /// tiled or the halves would be too small; the caller then floats it.
    pub fn insert(
        &mut self,
        id: WindowId,
        focused: Option<WindowId>,
        area: IRect,
        gap: i32,
    ) -> bool {
        let tiles = self.layout(area, gap);
        let Some(last) = tiles.last() else {
            self.root = Some(Node::Leaf(id));
            return true;
        };
        if tiles.iter().any(|(w, _)| *w == id) {
            return false;
        }
        let (target, tile) = *tiles.iter().find(|(w, _)| Some(*w) == focused).unwrap_or(last);
        let axis = if tile.w >= tile.h { Axis::X } else { Axis::Y };
        let room = match axis {
            Axis::X => tile.w >= MIN_TILE.0 * 2 + gap && tile.h >= MIN_TILE.1,
            Axis::Y => tile.h >= MIN_TILE.1 * 2 + gap && tile.w >= MIN_TILE.0,
        };
        if !room {
            return false;
        }
        let leaf = self.root.as_mut().and_then(|root| root.leaf_mut(target));
        let leaf = leaf.expect("the layout only lists windows in the tree");
        let children = Box::new([Node::Leaf(target), Node::Leaf(id)]);
        *leaf = Node::Split { axis, ratio: 0.5, children };
        true
    }

    /// Removes a window and returns the one to focus next. Its sibling takes
    /// over the space.
    pub fn remove(&mut self, id: WindowId) -> Option<WindowId> {
        match self.root.as_mut()? {
            Node::Leaf(only) => {
                if *only == id {
                    self.root = None;
                }
                None
            }
            root => root.remove(id),
        }
    }

    pub fn swap(&mut self, a: WindowId, b: WindowId) -> bool {
        let Some(root) = self.root.as_mut() else { return false };
        if root.leaf_mut(a).is_none() || root.leaf_mut(b).is_none() {
            return false;
        }
        root.rename(&|id| {
            if id == a {
                b
            } else if id == b {
                a
            } else {
                id
            }
        });
        true
    }

    /// Moves the edge of `id` that faces `dir` outwards by `delta`, a share
    /// of the split it belongs to. Returns `false` if that edge is the edge
    /// of the area.
    pub fn resize(&mut self, id: WindowId, dir: Direction, delta: f32) -> bool {
        delta.is_finite()
            && self.root.as_mut().is_some_and(|r| r.resize(id, dir, delta) == Some(true))
    }

    /// Moves the edge of `id` that faces `dir` to a pixel of the area. Returns
    /// `false` if that edge is the edge of the area.
    pub fn pull(&mut self, id: WindowId, dir: Direction, to: i32, area: IRect, gap: i32) -> bool {
        self.root.as_mut().is_some_and(|root| root.pull(id, dir, to, area, gap) == Some(true))
    }

    /// Turns the split that holds `id`: side by side becomes one above the
    /// other, and back.
    pub fn turn(&mut self, id: WindowId) -> bool {
        self.root.as_mut().is_some_and(|root| root.turn(id))
    }

    /// Places every window. `gap` goes between tiles only.
    pub fn layout(&self, area: IRect, gap: i32) -> Vec<(WindowId, IRect)> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            root.place(area, gap, &mut out);
        }
        out
    }

    /// The window next to `id` in a direction: the one sharing the longest
    /// edge, the upper or left one if equal.
    pub fn neighbor(
        &self,
        id: WindowId,
        dir: Direction,
        area: IRect,
        gap: i32,
    ) -> Option<WindowId> {
        let tiles = self.layout(area, gap);
        let from = tiles.iter().find(|(w, _)| *w == id)?.1;
        let distance = |to: &IRect| match dir {
            Direction::Left => from.x - to.right(),
            Direction::Right => to.x - from.right(),
            Direction::Up => from.y - to.bottom(),
            Direction::Down => to.y - from.bottom(),
        };
        let shared = |to: &IRect| match dir {
            Direction::Left | Direction::Right => from.bottom().min(to.bottom()) - from.y.max(to.y),
            Direction::Up | Direction::Down => from.right().min(to.right()) - from.x.max(to.x),
        };
        tiles
            .iter()
            .filter(|(w, to)| *w != id && distance(to) >= 0 && shared(to) > 0)
            .min_by_key(|(_, to)| (distance(to), -shared(to), to.y, to.x))
            .map(|(w, _)| *w)
    }
}

impl Node {
    fn leaf_mut(&mut self, id: WindowId) -> Option<&mut Node> {
        match self {
            Node::Leaf(w) if *w == id => Some(self),
            Node::Leaf(_) => None,
            Node::Split { children, .. } => children.iter_mut().find_map(|c| c.leaf_mut(id)),
        }
    }

    fn rename(&mut self, f: &impl Fn(WindowId) -> WindowId) {
        match self {
            Node::Leaf(w) => *w = f(*w),
            Node::Split { children, .. } => children.iter_mut().for_each(|c| c.rename(f)),
        }
    }

    /// The leaf at the start (`side` 0) or the end (`side` 1).
    fn end(&self, side: usize) -> WindowId {
        match self {
            Node::Leaf(w) => *w,
            Node::Split { children, .. } => children[side].end(side),
        }
    }

    fn remove(&mut self, id: WindowId) -> Option<WindowId> {
        let Node::Split { children, .. } = self else { return None };
        for side in 0..2 {
            if matches!(&children[side], Node::Leaf(w) if *w == id) {
                let sibling = std::mem::replace(&mut children[1 - side], Node::Leaf(id));
                let next = sibling.end(side);
                *self = sibling;
                return Some(next);
            }
        }
        children.iter_mut().find_map(|c| c.remove(id))
    }

    fn turn(&mut self, id: WindowId) -> bool {
        let Node::Split { axis, children, .. } = self else { return false };
        if children.iter().any(|c| matches!(c, Node::Leaf(w) if *w == id)) {
            *axis = if *axis == Axis::X { Axis::Y } else { Axis::X };
            return true;
        }
        children.iter_mut().any(|c| c.turn(id))
    }

    /// `None`: not in this subtree. `Some(false)`: found, but the split that
    /// owns the edge is further up.
    fn resize(&mut self, id: WindowId, dir: Direction, delta: f32) -> Option<bool> {
        let Node::Split { axis, ratio, children } = self else {
            return matches!(self, Node::Leaf(w) if *w == id).then_some(false);
        };
        // Which side of a split owns the edge, and which way the edge moves.
        let (wanted, owner, shift) = match dir {
            Direction::Right => (Axis::X, 0, delta),
            Direction::Left => (Axis::X, 1, -delta),
            Direction::Down => (Axis::Y, 0, delta),
            Direction::Up => (Axis::Y, 1, -delta),
        };
        for (side, child) in children.iter_mut().enumerate() {
            match child.resize(id, dir, delta) {
                Some(false) if *axis == wanted && side == owner => {
                    *ratio = (*ratio + shift).clamp(0.1, 0.9);
                    return Some(true);
                }
                None => {}
                found => return found,
            }
        }
        None
    }

    /// The same with a place for the edge instead of a share.
    fn pull(
        &mut self,
        id: WindowId,
        dir: Direction,
        to: i32,
        area: IRect,
        gap: i32,
    ) -> Option<bool> {
        let areas = match self {
            Node::Leaf(w) => return (*w == id).then_some(false),
            Node::Split { .. } => self.halves(area, gap),
        };
        let Node::Split { axis, ratio, children } = self else { return None };
        let (wanted, owner) = match dir {
            Direction::Right => (Axis::X, 0),
            Direction::Left => (Axis::X, 1),
            Direction::Down => (Axis::Y, 0),
            Direction::Up => (Axis::Y, 1),
        };
        let (start, total) = if wanted == Axis::X { (area.x, area.w) } else { (area.y, area.h) };
        for (side, child) in children.iter_mut().enumerate() {
            match child.pull(id, dir, to, areas[side], gap) {
                Some(false) if *axis == wanted && side == owner => {
                    let first = to - start - if side == 1 { gap } else { 0 };
                    *ratio = ((first as f32 + 0.5) / (total - gap).max(2) as f32).clamp(0.1, 0.9);
                    return Some(true);
                }
                None => {}
                found => return found,
            }
        }
        None
    }

    /// The smallest size at which every tile still has [`MIN_TILE`].
    fn min_size(&self, gap: i32) -> (i32, i32) {
        let Node::Split { axis, children, .. } = self else { return MIN_TILE };
        let [a, b] = [&children[0], &children[1]].map(|c| c.min_size(gap));
        match axis {
            Axis::X => (a.0 + gap + b.0, a.1.max(b.1)),
            Axis::Y => (a.0.max(b.0), a.1 + gap + b.1),
        }
    }

    fn place(&self, area: IRect, gap: i32, out: &mut Vec<(WindowId, IRect)>) {
        match self {
            Node::Leaf(w) => out.push((*w, IRect { w: area.w.max(1), h: area.h.max(1), ..area })),
            Node::Split { children, .. } => {
                for (child, area) in children.iter().zip(self.halves(area, gap)) {
                    child.place(area, gap, out);
                }
            }
        }
    }

    /// The areas of the children of a split.
    fn halves(&self, area: IRect, gap: i32) -> [IRect; 2] {
        let Node::Split { axis, ratio, children } = self else { return [area; 2] };
        let mins = [children[0].min_size(gap), children[1].min_size(gap)];
        let (total, a, b) = match axis {
            Axis::X => (area.w, mins[0].0, mins[1].0),
            Axis::Y => (area.h, mins[0].1, mins[1].1),
        };
        let space = (total - gap).max(2);
        let first = if a + b <= space {
            ((space as f32 * ratio) as i32).clamp(a, space - b)
        } else {
            // Too small for everyone: share out what there is.
            ((space as i64 * a as i64 / (a + b) as i64) as i32).clamp(1, space - 1)
        };
        let (mut one, mut two) = (area, area);
        match axis {
            Axis::X => {
                one.w = first;
                two.x += first + gap;
                two.w = space - first;
            }
            Axis::Y => {
                one.h = first;
                two.y += first + gap;
                two.h = space - first;
            }
        }
        [one, two]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const AREA: IRect = IRect { x: 0, y: 0, w: 1000, h: 600 };
    const SCREEN: IRect = IRect { x: 0, y: 0, w: 2560, h: 1440 };

    fn r(x: i32, y: i32, w: i32, h: i32) -> IRect {
        IRect { x, y, w, h }
    }

    /// Windows 1 to `n`, each opened with the previous one focused.
    fn tree(n: u64, area: IRect, gap: i32) -> Dwindle {
        let mut d = Dwindle::new();
        for i in 1..=n {
            assert!(d.insert(WindowId(i), (i > 1).then(|| WindowId(i - 1)), area, gap));
        }
        d
    }

    fn rect_of(d: &Dwindle, id: u64, area: IRect, gap: i32) -> IRect {
        d.layout(area, gap).into_iter().find(|(w, _)| *w == WindowId(id)).unwrap().1
    }

    #[test]
    fn dwindle_shape() {
        assert_eq!(
            tree(3, AREA, 0).layout(AREA, 0),
            [
                (WindowId(1), r(0, 0, 500, 600)),
                (WindowId(2), r(500, 0, 500, 300)),
                (WindowId(3), r(500, 300, 500, 300)),
            ]
        );
    }

    #[test]
    fn turning_changes_only_the_own_split() {
        let mut d = tree(3, AREA, 0);
        assert!(d.turn(WindowId(3)));
        assert_eq!(rect_of(&d, 1, AREA, 0), r(0, 0, 500, 600));
        assert_eq!(rect_of(&d, 3, AREA, 0), r(750, 0, 250, 600));
        assert!(!d.turn(WindowId(9)));
        assert!(!tree(1, AREA, 0).turn(WindowId(1)));
    }

    #[test]
    fn edges_go_where_they_are_pulled() {
        let mut d = tree(3, AREA, 8);
        for (id, dir, to) in [(1, Direction::Right, 333), (3, Direction::Left, 700)] {
            assert!(d.pull(WindowId(id), dir, to, AREA, 8));
            let rect = rect_of(&d, id, AREA, 8);
            assert_eq!(if id == 1 { rect.right() } else { rect.x }, to);
        }
        assert!(d.pull(WindowId(2), Direction::Down, 200, AREA, 8));
        assert_eq!(rect_of(&d, 2, AREA, 8).bottom(), 200);
        assert!(!d.pull(WindowId(1), Direction::Left, 50, AREA, 8), "the edge of the screen");
        assert!(!d.pull(WindowId(9), Direction::Right, 50, AREA, 8));
        // Never past the neighbour.
        assert!(d.pull(WindowId(1), Direction::Right, 5000, AREA, 8));
        assert!(rect_of(&d, 2, AREA, 8).w >= MIN_TILE.0);
    }

    #[test]
    fn gap_and_odd_pixels() {
        let area = r(10, 20, 1001, 600);
        assert_eq!(
            tree(2, area, 8).layout(area, 8),
            [(WindowId(1), r(10, 20, 496, 600)), (WindowId(2), r(514, 20, 497, 600))]
        );
    }

    #[test]
    fn sibling_takes_the_space() {
        let mut d = tree(3, AREA, 0);
        assert_eq!(d.remove(WindowId(3)), Some(WindowId(2)));
        assert_eq!(rect_of(&d, 2, AREA, 0), r(500, 0, 500, 600));
    }

    #[test]
    fn closing_the_first_window_focuses_its_neighbor() {
        let mut d = tree(3, AREA, 0);
        assert_eq!(d.remove(WindowId(1)), Some(WindowId(2)));
        assert_eq!(rect_of(&d, 2, AREA, 0), r(0, 0, 1000, 300));
    }

    #[test]
    fn remove_edge_cases() {
        let mut d = tree(1, AREA, 0);
        assert_eq!(d.remove(WindowId(9)), None);
        assert_eq!(d.layout(AREA, 0).len(), 1);
        assert_eq!(d.remove(WindowId(1)), None);
        assert!(d.layout(AREA, 0).is_empty());
    }

    #[test]
    fn rejects_duplicates() {
        let mut d = tree(2, AREA, 0);
        assert!(!d.insert(WindowId(1), Some(WindowId(2)), AREA, 0));
        assert_eq!(d.layout(AREA, 0).len(), 2);
    }

    #[test]
    fn splits_the_last_tile_without_focus() {
        for focused in [None, Some(WindowId(99))] {
            let mut d = tree(2, AREA, 0);
            assert!(d.insert(WindowId(3), focused, AREA, 0));
            assert_eq!(rect_of(&d, 3, AREA, 0), r(500, 300, 500, 300));
        }
    }

    #[test]
    fn refuses_tiny_tiles() {
        let mut d = Dwindle::new();
        let mut last = None;
        let mut count = 0;
        while d.insert(WindowId(count), last, AREA, 8) {
            last = Some(WindowId(count));
            count += 1;
            assert!(count < 100);
        }
        assert!(count > 3);
        assert_eq!(d.layout(AREA, 8).len(), count as usize);
        for (_, t) in d.layout(AREA, 8) {
            assert!(t.w >= MIN_TILE.0 && t.h >= MIN_TILE.1, "{t:?}");
        }
    }

    #[test]
    fn shrunk_monitor() {
        let d = tree(8, SCREEN, 8);
        for (w, h) in [(100, 100), (10, 10), (1, 1), (0, 0)] {
            let tiles = d.layout(r(0, 0, w, h), 8);
            assert_eq!(tiles.len(), 8);
            assert!(tiles.iter().all(|(_, t)| t.w >= 1 && t.h >= 1), "{tiles:?}");
        }
    }

    #[test]
    fn neighbor_picks_by_overlap() {
        let mut d = tree(3, AREA, 0);
        let at = |d: &Dwindle, id, dir| d.neighbor(WindowId(id), dir, AREA, 0);
        assert_eq!(at(&d, 1, Direction::Right), Some(WindowId(2)));
        assert_eq!(at(&d, 3, Direction::Up), Some(WindowId(2)));
        assert_eq!(at(&d, 3, Direction::Left), Some(WindowId(1)));
        assert_eq!(at(&d, 1, Direction::Left), None);
        assert_eq!(at(&d, 9, Direction::Left), None);
        // Give window 3 the longer edge.
        assert!(d.resize(WindowId(3), Direction::Up, 0.2));
        assert_eq!(at(&d, 1, Direction::Right), Some(WindowId(3)));
    }

    #[test]
    fn resize_moves_the_named_edge() {
        let mut d = tree(3, AREA, 0);
        assert!(d.resize(WindowId(1), Direction::Right, 0.1));
        assert_eq!(rect_of(&d, 1, AREA, 0), r(0, 0, 600, 600));
        assert!(d.resize(WindowId(3), Direction::Left, 0.2));
        assert_eq!(rect_of(&d, 1, AREA, 0), r(0, 0, 400, 600));
        // No split on that side, or not a number: nothing moves.
        assert!(!d.resize(WindowId(1), Direction::Left, 0.1));
        assert!(!d.resize(WindowId(1), Direction::Right, f32::NAN));
        assert!(d.resize(WindowId(1), Direction::Right, 5.0));
        assert_eq!(rect_of(&d, 1, AREA, 0).w, 880, "keeps room for the other side");
    }

    #[test]
    fn swap_exchanges_places() {
        let mut d = tree(3, AREA, 0);
        assert!(d.swap(WindowId(1), WindowId(3)));
        assert_eq!(rect_of(&d, 3, AREA, 0), r(0, 0, 500, 600));
        assert_eq!(rect_of(&d, 1, AREA, 0), r(500, 300, 500, 300));
        assert!(!d.swap(WindowId(1), WindowId(9)));
        assert_eq!(d.layout(AREA, 0).len(), 3);
    }

    #[test]
    fn random_operations_hold() {
        let mut seed = 0x1234_5678_u64;
        let mut random = move |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        const GAP: i32 = 8;
        let dirs = [Direction::Left, Direction::Right, Direction::Up, Direction::Down];
        let mut d = Dwindle::new();
        let mut model: HashSet<WindowId> = HashSet::new();
        let mut most = 0;
        for op in 0..10_000 {
            let (a, b) = (WindowId(random(40)), WindowId(random(40)));
            match random(6) {
                0..=2 => {
                    if d.insert(a, Some(b), SCREEN, GAP) {
                        assert!(model.insert(a));
                    }
                }
                3 => {
                    let next = d.remove(a);
                    let had = model.remove(&a);
                    assert_eq!(next.is_some(), had && !model.is_empty());
                    assert!(next.is_none_or(|n| model.contains(&n)));
                }
                4 => {
                    assert_eq!(d.swap(a, b), model.contains(&a) && model.contains(&b));
                }
                _ => {
                    d.resize(a, dirs[random(4) as usize], random(100) as f32 / 50.0 - 1.0);
                }
            }
            let tiles = d.layout(SCREEN, GAP);
            most = most.max(tiles.len());
            assert_eq!(tiles.len(), model.len(), "op {op}");
            assert_eq!(tiles.iter().map(|t| t.0).collect::<HashSet<_>>(), model);
            for (i, (_, t)) in tiles.iter().enumerate() {
                assert!(t.w >= MIN_TILE.0 && t.h >= MIN_TILE.1, "op {op}: {t:?}");
                assert!(t.x >= 0 && t.y >= 0 && t.right() <= 2560 && t.bottom() <= 1440);
                for (_, u) in &tiles[i + 1..] {
                    let apart = t.right() + GAP <= u.x
                        || u.right() + GAP <= t.x
                        || t.bottom() + GAP <= u.y
                        || u.bottom() + GAP <= t.y;
                    assert!(apart, "op {op}: {t:?} and {u:?}");
                }
            }
            // Each split costs one gap strip, so grow every tile by the gap on
            // its right and bottom: they must then cover the area exactly.
            if !tiles.is_empty() {
                let covered: i64 =
                    tiles.iter().map(|(_, t)| (t.w + GAP) as i64 * (t.h + GAP) as i64).sum();
                assert_eq!(covered, (2560 + GAP) as i64 * (1440 + GAP) as i64, "op {op}");
            }
        }
        assert!(most > 10, "only ever had {most} windows");
    }
}
