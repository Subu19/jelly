//! Windows on top of each other, one visible. The deck and tiles use it.

use std::collections::VecDeque;

use crate::dwindle::WindowId;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stack {
    /// The front is the visible window.
    windows: VecDeque<WindowId>,
}

impl Stack {
    pub fn of(id: WindowId) -> Self {
        Stack { windows: [id].into() }
    }

    /// Puts a window on top.
    pub fn push(&mut self, id: WindowId) {
        self.windows.push_front(id);
    }

    pub fn remove(&mut self, id: WindowId) -> bool {
        let before = self.windows.len();
        self.windows.retain(|w| *w != id);
        self.windows.len() != before
    }

    /// The next window comes up, the top one goes to the back.
    pub fn next(&mut self) {
        if !self.windows.is_empty() {
            self.windows.rotate_left(1);
        }
    }

    /// Undoes [`Stack::next`].
    pub fn prev(&mut self) {
        if !self.windows.is_empty() {
            self.windows.rotate_right(1);
        }
    }

    /// Flips forward until `id` is on top.
    pub fn raise(&mut self, id: WindowId) -> bool {
        let Some(at) = self.windows.iter().position(|w| *w == id) else { return false };
        self.windows.rotate_left(at);
        true
    }

    pub fn top(&self) -> Option<WindowId> {
        self.windows.front().copied()
    }

    pub fn contains(&self, id: WindowId) -> bool {
        self.windows.contains(&id)
    }

    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    /// From top to bottom.
    pub fn iter(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.windows.iter().copied()
    }
}
