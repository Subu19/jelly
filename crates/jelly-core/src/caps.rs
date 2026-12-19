//! The Caps Lock key as something else, the way keyd does it, so keyd is
//! not needed: with `ctrl-esc` it is Left Ctrl while held, and Esc when it
//! comes up with no other key pressed in between, however long it was held
//! (keyd's `overload(control, esc)` with no `overload_tap_timeout`). Unlike
//! keyd, a click or scroll while it is held also makes it Ctrl, not Esc.
//!
//! Keys go in and out by their evdev code, so apps see a real Ctrl and a
//! real Esc, and the keymap stays as it is.

use crate::config::Caps;

const ESC: u32 = 1;
const LEFT_CTRL: u32 = 29;
const CAPS: u32 = 58;

#[derive(Default)]
pub struct CapsKey {
    /// What the Caps Lock held down was sent as, so it comes up as that
    /// even if the setting changed in between.
    sent_as: Option<u32>,
    /// Held with nothing else pressed yet: it taps Esc when it comes up.
    alone: bool,
    /// The real Left Ctrl is down. Both are one key to apps, so it stays
    /// down until both are up.
    left_ctrl: bool,
}

impl CapsKey {
    /// A key from any keyboard: the keys to send in its place.
    pub fn key(&mut self, caps: Caps, code: u32, pressed: bool) -> Vec<(u32, bool)> {
        if code != CAPS {
            if pressed {
                self.alone = false;
            }
            if code == LEFT_CTRL {
                self.left_ctrl = pressed;
                if self.sent_as == Some(LEFT_CTRL) {
                    return Vec::new();
                }
            }
            return vec![(code, pressed)];
        }
        let twin = |to: u32, left_ctrl: bool| to == LEFT_CTRL && left_ctrl;
        if pressed {
            let to = match caps {
                Caps::Caps => CAPS,
                Caps::Esc => ESC,
                Caps::Ctrl | Caps::CtrlEsc => LEFT_CTRL,
            };
            self.sent_as = Some(to);
            self.alone = caps == Caps::CtrlEsc;
            return if twin(to, self.left_ctrl) { Vec::new() } else { vec![(to, true)] };
        }
        // Its press never came here: the release goes on as it is.
        let Some(to) = self.sent_as.take() else { return vec![(CAPS, false)] };
        let mut out = if twin(to, self.left_ctrl) { Vec::new() } else { vec![(to, false)] };
        if std::mem::take(&mut self.alone) {
            out.extend([(ESC, true), (ESC, false)]);
        }
        out
    }

    /// A click or a scroll: a Caps Lock held now was Ctrl.
    pub fn click(&mut self) {
        self.alone = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: u32 = 46;

    fn feed(k: &mut CapsKey, caps: Caps, keys: &[(u32, bool)]) -> Vec<(u32, bool)> {
        keys.iter().flat_map(|&(code, pressed)| k.key(caps, code, pressed)).collect()
    }

    #[test]
    fn a_tap_is_esc() {
        let mut k = CapsKey::default();
        let out = feed(&mut k, Caps::CtrlEsc, &[(CAPS, true), (CAPS, false)]);
        assert_eq!(out, [(LEFT_CTRL, true), (LEFT_CTRL, false), (ESC, true), (ESC, false)]);
    }

    #[test]
    fn held_with_a_key_is_ctrl_and_no_esc() {
        let mut k = CapsKey::default();
        let keys = [(CAPS, true), (C, true), (C, false), (CAPS, false)];
        let out = feed(&mut k, Caps::CtrlEsc, &keys);
        assert_eq!(out, [(LEFT_CTRL, true), (C, true), (C, false), (LEFT_CTRL, false)]);
    }

    #[test]
    fn held_with_a_click_is_ctrl_and_no_esc() {
        let mut k = CapsKey::default();
        let mut out = k.key(Caps::CtrlEsc, CAPS, true);
        k.click();
        out.extend(k.key(Caps::CtrlEsc, CAPS, false));
        assert_eq!(out, [(LEFT_CTRL, true), (LEFT_CTRL, false)]);
    }

    #[test]
    fn held_long_alone_is_still_esc_like_keyd() {
        // Time plays no part: keyd's overload has no timeout unless set.
        let mut k = CapsKey::default();
        let out = feed(&mut k, Caps::CtrlEsc, &[(CAPS, true), (CAPS, false)]);
        assert!(out.ends_with(&[(ESC, true), (ESC, false)]));
    }

    #[test]
    fn the_real_ctrl_and_caps_are_one_key() {
        let mut k = CapsKey::default();
        let keys = [(LEFT_CTRL, true), (CAPS, true), (LEFT_CTRL, false), (C, true), (CAPS, false)];
        let out = feed(&mut k, Caps::CtrlEsc, &keys);
        assert_eq!(out, [(LEFT_CTRL, true), (C, true), (LEFT_CTRL, false)]);
    }

    #[test]
    fn the_other_choices() {
        let tap = [(CAPS, true), (CAPS, false)];
        assert_eq!(feed(&mut CapsKey::default(), Caps::Caps, &tap), tap);
        assert_eq!(feed(&mut CapsKey::default(), Caps::Esc, &tap), [(ESC, true), (ESC, false)]);
        let ctrl = [(LEFT_CTRL, true), (LEFT_CTRL, false)];
        assert_eq!(feed(&mut CapsKey::default(), Caps::Ctrl, &tap), ctrl);
    }

    #[test]
    fn it_comes_up_as_it_went_down() {
        let mut k = CapsKey::default();
        let mut out = k.key(Caps::CtrlEsc, CAPS, true);
        out.extend(k.key(Caps::Caps, CAPS, false));
        assert_eq!(out[..2], [(LEFT_CTRL, true), (LEFT_CTRL, false)]);
        // A release whose press went elsewhere goes on as it is.
        assert_eq!(k.key(Caps::CtrlEsc, CAPS, false), [(CAPS, false)]);
    }
}
