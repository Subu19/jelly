# Product

<!-- impeccable:product-schema 1 -->

What the Impeccable design skill needs to know about Jelly. The look is in [docs/design.md](design.md), the laws in [CLAUDE.md](../CLAUDE.md); where either disagrees with the skill, they win.

## Platform

adaptive

Really a native Linux (Wayland) desktop, drawn in Rust with GPUI. The skill has no mode for that; `adaptive` is its only native value that is not one phone system, and keeps it off its web path. So:

- Take its native path. Skip `detect`, `live`, `generate`, the hooks and every browser step. `detect` reads web markup only: silence on a `.rs` file proves nothing.
- Ignore its iOS and Android references, even when it says to load them, and do not score against them.
- Review from the source and from pictures: the ignored `pictures_of_*` tests in `crates/jelly/tests/session.rs`. `docs/design/mockups/` shows the intent, not what is built.
- Good for: `critique`, `polish`, `clarify`, `harden`, `layout`, `typeset`. Not for replacing the look: no new visual worlds, palettes or fonts.
- Glass, blur and Inter are chosen here. They are not findings.

## Users

People who use a Linux laptop as their daily desktop, with keyboard, mouse or touchpad.

## Product Purpose

A desktop where windows tile themselves and everything grows out of one island. It must never drop a frame, lose a session or spend power on what nobody sees.

## Capabilities and Constraints

- The compositor, and a shell with a bar, launcher, panels, Settings, Files and lock screen. Drop shares files, Reel plays media.
- Three looks (Liquid, Solid, Minimal), two tones, the user's own accent, text size and motion. A change has to work in all of them.
- Parts come from `shell/jelly-ui/src/ui/`, tokens from its `theme.rs`.
- Nothing runs or redraws while unseen ([docs/engineering.md](engineering.md)).
- Touchscreens and drawing tablets are not supported yet.

## Accessibility & Inclusion

Everything works from the keyboard, controls have names for screen readers, reduced motion is honoured, and text keeps at least 4.5:1 contrast on glass.
