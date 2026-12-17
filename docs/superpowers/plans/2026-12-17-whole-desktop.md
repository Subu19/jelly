# Whole Desktop Implementation Plan (phases 3 to 5)

> **For agentic workers:** executed inline with superpowers:executing-plans. The
> user asked for everything in one go and reviews at the end ("go all and i will
> review at last. start to end do it all").

**Goal:** Everything the spec describes beyond the foundation: motion, glass,
overview, island, launcher, notifications, lock, and what daily use needs.

**Architecture:** `jelly-core` gets `stage`, the pure motion of every window.
The compositor draws the stage with rounded, stretched windows and glass from
`jelly-glass`. `shell/` is a separate GPUI program with its own workspace,
because GPUI needs Rust 1.100 and the system has 1.99. It is a Wayland client
that the compositor starts; its surfaces get their glass from the compositor.

**Spec:** `docs/superpowers/specs/2026-12-17-jelly-design.md`

## Global Constraints

- Performance first, then animation and looks. An idle session draws nothing
  and sleeps, also with wallpaper and island on screen.
- Input acts at once on the final layout, also in the middle of an animation.
  `jelly msg windows` reports the final layout.
- `look`: `liquid` (glass and motion), `solid` (motion), `minimal` (neither).
- Not a copy of macOS or iOS. Own icons and shapes.
- Everything works from the keyboard, and its keys are visible on screen.
- `tty.rs` cannot run here: each display-only feature gets its own commit and
  a setting to turn it off.
- `target/release/jelly` is the user's running copy: rebuilt only when a part
  is tested. Other release builds go to `target/try`.
- No sudo, no push, no merge into `main`. Nothing sent to the user's desktop.
- Never `cargo clean`: the private toolchain lives in `target/`.
- Night light, tray, Wi-Fi panels stay out (non-goals of the spec).

## Review Focus

1. A window closes, or its app dies, in the middle of any animation.
2. A monitor is unplugged during a slide or in the overview.
3. The shell hangs, dies, or never starts: tiling, keys and lock still work.
4. Anything visible or typed that gets past the lock screen: after a
   suspend, a new monitor, a screenshot, a message, a crash of a helper.
5. Keys pressed between asking for the launcher and it being ready.

## Tasks

1. **Stage** (`jelly-core/src/stage.rs`). Workspace placements for hidden
   workspaces; springs for windows, views (slide, overview) and fades. Unit
   tests: rests exactly on the layout, survives a long pause, nothing jumps
   when retargeted, a window that changes workspace keeps its place on screen.
2. **Drawing** (`jelly/src/{cut,wall}.rs`, `render.rs`). Rounded and stretched
   windows with a texture shader, closing windows fade out, wallpaper
   (generated, or an image), focus rim, shadows. Old tests run with
   `look = "minimal"`.
3. **Glass in the compositor.** Key list, hints, deck keys; quality ladder.
4. **Overview and pointer.** Super+O, keys, click, drag between workspaces;
   three-finger swipes with an injected test message; Super+drag moves and
   resizes windows.
5. **Display extras.** Direct scanout, VRR, explicit sync, scale. Separate
   commits.
6. **Shell link.** Compositor starts and restarts the shell on a private
   connection, sends events, morphs the island's glass between its surfaces,
   holds keys until the launcher is ready.
7. **Shell** (`shell/`). Pill, launcher (apps, calculator, commands, windows,
   clipboard, emoji, power), volume and brightness, media, notifications.
8. **Lock and idle.** Drawn by the compositor itself, password checked by a
   helper process through PAM. Locks before sleep and after idling; display
   off; idle inhibit.
9. **Daily use.** Screen capture protocol and portal config, region
   screenshots, input methods, foreign toplevels, session environment for
   D-Bus and systemd, deck remembered over logins, install script and login
   entry.
10. **Finish.** Docs, one Opus review, one fix pass, milestone build.
