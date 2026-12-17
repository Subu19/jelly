# Jelly: a liquid-glass tiling session in Rust (working name)

All phases are built, see `README.md` for what there is to use. Not built:
running apps on a second GPU, which waits for a card that works.

## Review record

Phase 1 is built and measured, see `docs/proof-results.md`. Before it, two independent reviews are done; the second, on Fable 5.2, checked Smithay and GPUI source.

| Fable's finding | Outcome |
|---|---|
| Glass needs raw GL; Smithay's shader hooks are GLSL 1.00 and its capture hook is an empty stub | Accepted, verified |
| Moving glass recaptures its backdrop every frame | Accepted, verified. My earlier claim was wrong |
| Overview is a heavier load than the island and was not being measured | Accepted, added to the benchmark |
| Any local program could pose as the shell | Accepted. The compositor passes the shell private connections |
| Socket-described blob rectangles can race with content | Accepted. One surface per island state instead |
| Bending windows is over-engineered; rounded corners unspecified | Accepted. Windows squash and stretch; the glass still bends |
| Predictive frame timing is premature | Accepted, dropped from v1 |
| Missing: pointer lock, data-control, portal environment, polkit agent, more | Accepted |
| xwayland-satellite instead of our own X11 window code | Accepted |
| Drop NVIDIA support | **Declined.** The user asked for it. It stays last, after the card works |
| A day is not credible; expect weeks | **Partly.** Only Gate A keeps a one-day aim; no date is promised for Gate C |

## Context

The user wants the fastest, smoothest workspace they can log into on CachyOS: tiled windows with macOS-grade fluid motion, built in Rust, with its own identity. It is not a copy of their i3 setup. They are new to Rust and compositor work, so the agent builds and they test.

**Decided by the user**
- Own Wayland compositor on Smithay (not a fork), own login session.
- Dwindle tiling, plus a zoom-out overview of all workspaces.
- Floating island shell: one pill that grows into launcher, volume, notifications, media.
- Liquid glass theme, may be primary. It must move "fluid like a jelly", and it must truly **bend** what is behind it like rust-glass does. Blur alone is not acceptable.
- Integrated graphics first. Must work fully on laptops with no discrete GPU. NVIDIA is an optional extra.
- GPUI for shell UI. rust-glass is a reference.
- i3 is not the template for looks, features, config or IPC.
- **Performance first, looks second** (added 2026-12-17). When the two conflict, speed wins.
- **Keyboard first** (added 2026-12-17). Everything works without a mouse: tiling, resizing, the overview (move with H/J/K/L, Enter opens, Shift moves the window), the launcher, notifications and media. Mouse and gestures are extras and never the only way. A key acts at once and never waits for an animation.
- **Not an iOS or macOS look-alike** (added 2026-12-17). Icons, controls, shapes and layouts are Jelly's own; no Apple icons or copies of them. rust-glass is a reference for how light bends, not for how the interface looks.

**Goals:** input never waits for animation; no missed frames in normal use; idle desktop draws nothing; a crash returns to the login screen, not a frozen laptop.

**Non-goals for v1:** system tray, settings GUI, Wi-Fi/Bluetooth panels, night light, i3 config compatibility, HDR, packaging for other distros.

**Failure even if it "works":** glass that only blurs; pretty but laggy on Intel graphics; jelly motion that makes text hard to read or typing feel late.

## Machine facts

- i7-11800H; panel on Intel UHD (i915), 2560x1440 at 165 Hz, VRR capable. Frame budget at 165 Hz: **6.06 ms**.
- RTX 3070 currently fails to initialise (`RmInitAdapter failed`, driver 580.196.07). Separate problem; the NVIDIA path is untestable until fixed.
- rustc 1.99.1 from pacman. All needed native libraries are present (libseat, libinput, gbm, libdisplay-info, xkbcommon). 72 GB free.
- Login screen is Plasma Login Manager; `/usr/share/wayland-sessions` already holds `plasma.desktop`.
- Missing tools, installed with the user's OK: `grim slurp wl-clipboard swaylock xdg-desktop-portal-wlr xwayland-satellite`.

## Approaches considered

| | Trade-off |
|---|---|
| **Own on Smithay (picked by user)** | Full control, small code. We own suspend, hotplug and screen-share bugs. |
| Fork niri | Mature from the start, but scrolling layout must be replaced. GPL-3. |
| Fork cosmic-comp | Has tiling tree and springs. Large and tied to COSMIC. GPL-3. |

## Architecture

Cargo workspace at `~/Projects/jelly`, licensed MIT OR Apache-2.0, three crates:

| Crate | Job | Depends on |
|---|---|---|
| `jelly-core` | Layout tree, workspaces, springs, config, IPC message types. Pure logic, fully unit tested. | serde, toml |
| `jelly` | Compositor binary, plus the `jelly msg` CLI | Smithay, pinned to git `af83268ff7ff058625599378edcea95e9de3fe1f` |
| `jelly-shell` | Island UI, separate process. If it dies, the compositor restarts it. | `gpui` 0.3.0 with `gpui-platform`, zbus |

**Reuse**
- Smithay's `anvil/src/{udev,input_handler,state,focus}.rs` and `shell/{xdg,grabs}.rs` (MIT) as the starting point for backend and input.
- `xwayland-satellite` (0.8.3 in the repos) runs X11 apps as a separate process, so an X11 crash cannot take the session down.
- rust-glass (MIT/Apache): rewrite `gpu/{common,glass,blur}.wgsl` as our own GLSL ES 3.00 programs and take `animation.rs` springs, which are exact-solution and frame-rate independent. Keep its licence notice.
- niri and cosmic-comp are GPL: read for ideas, copy no code.

### Why glass lives in the compositor

A Wayland app cannot see the windows behind it, so rust-glass inside a bar could only bend its own contents. The compositor can.

Smithay gives the hook but not the work. `is_framebuffer_effect()` makes it redraw everything under the glass and call `capture_framebuffer()`, which is an unimplemented stub, and nothing in the Anvil files checked uses it. We write that part in raw GL through `GlesFrame::with_context`: our own programs, framebuffers and blur levels, restoring GL state afterwards. The element's geometry must include the shadow and the reach of the bend, because Smithay only guarantees pixels inside it.

### Who draws what

1. The compositor starts the shell itself and hands it two private, already-open connections: its Wayland connection (`WAYLAND_SOCKET`, which GPUI supports) and, changed 2026-12-18, the ordinary message socket instead of a private channel. Only that client may be the island, so no other program can pose as it.
2. The shell opens **one layer surface per island state**: idle pill, launcher, notification, media, volume. Each is transparent and exactly the size of its content.
3. A surface appearing, resizing or closing *is* the message. Wayland delivers size and content together, so they cannot fall out of step.
4. The compositor springs the glass from the old surface's shape to the new one, crossfades the content, and moves and stretches that content with the jelly. Content never gets the ripple, so text stays readable. A notification beside the pill fuses with it and splits off like a drop.

**Launcher typing:** GPUI fixes a surface's keyboard mode when it is created, so the launcher surface is created as keyboard-exclusive. On Super+Space the compositor grabs the keyboard at once, starts growing the glass, buffers keys, and replays them when the launcher has focus. After 500 ms without it, the grab is released and the keys are dropped. They never reach the previous app, which could be a terminal.

The message channel carries only events (workspaces, title, fullscreen) and actions. Writes never block; a stalled shell is disconnected and restarted. `jelly msg` uses a separate socket in `$XDG_RUNTIME_DIR`, mode 0600.

### The glass itself

Port rust-glass's full lens, not a blur with a highlight:
- Signed-distance squircle shapes joined by a smooth union, so drops fuse and split.
- A rounded bevel: near the edge, pixels sample the backdrop from further inside along the surface normal. Content compresses there and mirrors right at the rim.
- Red bends more than blue (colour fringes), plus rim light, inner glow, press glow, and a shadow tinted by the light passing through.
- The middle stays fairly clear with light blur, so windows behind stay recognisable. Text gets its contrast from tint and range compression, not heavy blur.
- The bend follows the live jelly shape, so refraction ripples as the blob wobbles.

### Rendering and latency

- **Frame timing:** from idle, draw as soon as an app or the user changes something. While moving, draw straight after each vblank. Anvil's fixed 60% delay is removed: it leaves only 2.4 ms at 165 Hz. Predictive timing can save about 2 ms at best and a miss costs 6, so it waits until after Gate C.
- **Damage only:** redraw what changed. An idle island costs nothing. While glass moves, or anything behind it changes, it recaptures and rebuilds its blur **every frame**; the budget includes that.
- **Rounded corners:** clipped by a small custom texture shader, skipped for fullscreen windows.
- **Fullscreen:** island hides, the window goes straight to the display (direct scanout), VRR on.
- **Cursor** on its own hardware plane.
- **Quality ladder**, stepped automatically from measured GPU time: full lens → fewer colour samples and half-resolution interior → single-sample bend without colour fringes. **Every rung of `liquid` keeps the bend.** `solid` is used only if the user picks it or there is no GPU.
- **Budget on this Intel GPU at 1440p:** glass ≤ 2 ms including capture, whole frame ≤ 4 ms during a morph. This is a target, not evidence. rust-glass's published 3 to 6 ms comes from a newer Intel chip at a lower resolution.
- **The heaviest case is the overview**, which redraws the whole screen every frame. Phase 1 measures it too. If it misses 165 Hz, the user chooses: lower-resolution thumbnails while moving, or half rate (82.5 Hz) for full-screen motion only.

### Jelly motion

Every moving thing is a spring: interruptible, and keeps its velocity when retargeted.

- **Glass:** stretches along its velocity and thins across it, keeping its area (max 18% stretch). It overshoots and wobbles on arrival, dents under a press, and splits or merges like drops using the shader's smooth union.
- **Windows:** each edge has its own spring, so windows squash, stretch and settle on open, move, swap and drag, within about 350 ms. This is plain scaling, with no extra drawing pass. Windows do not bend; the glass does.
- **Resize:** the app gets its final size once. The old image stretches and crossfades into the new one, so no flood of resizes. Dragging an edge by hand is different: the app resizes live, one request in flight at a time and always to the newest size, so its text stays sharp.
- **Instant input:** focus, keys and clicks use the final layout at once, even mid-animation.
- One `motion.jelly` setting from 0 to 1 scales it all. 0 is also the reduced-motion mode.

### GPUs

- Drive the display from the GPU the internal panel is attached to, else the boot GPU, with a config override. Intel and AMD need no special code.
- A second GPU that fails to initialise is logged and skipped, never fatal.
- The shell starts with `VK_LOADER_DRIVERS_DISABLE=nvidia*` unless the panel hangs on the NVIDIA card. Measured: the dead card otherwise delays GPUI by 26 s.
- When a working dGPU exists, launcher entries get "Run on dGPU" (NVIDIA PRIME variables, or `DRI_PRIME=1`). Monitors wired to it use Smithay's multi-GPU renderer.
- Software rendering selects the `solid` theme.

## Behaviour

```
              ╭─────────────────╮
              │ ● ● ○  21:04  ▮ │   idle island, top centre, glass
              ╰─────────────────╯
 ╭───────────╮ ╭──────────────╮
 │  focused  │ │              │     8 px gaps, 14 px rounded corners
 │ (lit rim) │ ├──────────────┤     focused window: thin light rim
 │           │ │              │     (no refraction, so nearly free)
 ╰───────────╯ ╰──────────────╯
```

- **Island states:** idle (workspace dots, clock, battery), launcher (apps, calculator, `>` runs a command, power actions), volume/brightness, media (MPRIS), notification (a drop splits off, then merges back). Priority: launcher, notification, volume, media. Tiles reserve space for the idle pill.
- **Monitors:** every monitor shows the idle pill, so tiles never jump when focus moves. Launcher, notifications and other expanded states open on the focused one.
- **Wallpaper:** drawn by the compositor from an image path in the config, with a colourful bundled default. It is what the idle pill bends. The launcher, notifications and floating panels bend the windows beneath them.
- **Dwindle:** a new window splits the focused one along its longer side. Closing gives space back to its sibling. Move, swap, resize, float and fullscreen are supported. Dialogs float.
- **Deck** (added 2026-12-17): a stack of floating windows over the tiles, the user's take on a scratchpad. One deck, shared by all workspaces and monitors.
  - Super+S shows it with the last used card on top. Pressed again, the next card comes up and the top one goes to the back, without end. With a single card it hides it.
  - Super+Shift+S puts the focused window into the deck, or takes the top card out as a tile.
  - Super+Escape puts it away. So does focusing a tile or switching workspace. Focus returns to the tile it came from. Closing the top card brings up the next.
  - Put away, it is a small drop beside the pill with the number of cards.
  - Only the top card is drawn in full. Those behind are title strips; a hidden deck costs no drawing and its windows get no frame callbacks.
  - Order, size and position are kept. After a new login Jelly remembers the apps and starts each when its card is first reached. Their contents are not restored.
- **Stacked tiles** (added 2026-12-17): a tile can hold several windows with the same peeking edges, flipped with Super+[ and Super+]. Shares the deck's stack code.
- **Keys on screen** (added 2026-12-17): whatever opens over the tiles shows its keys in a quiet line for as long as it is open, always including Super+Escape. Holding Super alone for half a second grows the pill into a list of the keys that work right now. Both read the real config. Shortcuts are never delayed by this.
- **Super+Escape** puts away what is open, one thing at a time (launcher, keys or pointer held by an app, deck, overview). With nothing open it shows the power menu, where nothing happens until something is picked (changed 2026-12-17 by the user, whose fingers know it as the power menu key).
- **Workspaces:** created on demand, per monitor. Unplugging a monitor moves its workspaces; replugging returns them.
- **Overview:** three-finger swipe up tracks the fingers and shrinks every workspace into a live grid. Click to enter, drag windows between workspaces. Three-finger sideways swipe switches workspace, also finger-tracked.
- **Themes:** `liquid` (default), `solid` (same jelly motion, plain panels, about a third of the GPU cost while moving) and `minimal` (`solid` with no animation). One setting, `look`, switches at once. The automatic quality ladder lowers glass detail but never changes the look the user picked. Palette from the config file.
- **Config:** one `~/.config/jelly/config.toml`, reloaded on save. A bad edit keeps the old config and logs the error.
- **Default keys** (changed 2026-12-17 by the user): those of the user's i3 config wherever Jelly has the feature, listed in `README.md`. Super+Tab is the next workspace, so the overview is Super+O. Super+R resizes with plain keys until Enter. Super+/ keeps the list of keys open.

## Safety

- i3, the login manager, NVIDIA config and dotfiles are not touched. Only new files are added: the binaries, `jelly.desktop` and a session script. Their install needs sudo, so the user runs that one command.
- Ctrl+Alt+F1..F12 VT switching and Ctrl+Alt+Backspace quit are handled before anything else.
- The session starts through a small supervisor, `jelly session`, which runs the compositor as a child and expects a heartbeat from its main loop. On a panic, segfault or abort, or after 10 seconds without a heartbeat, it kills the compositor and ends the session, returning to login. It uses a clock that stops during suspend. It must exist before Gate A. A full kernel or GPU-driver hang is beyond its reach.
- The heartbeat also requires page flips to complete while a frame is pending, so a live loop with a dead screen counts as a hang. A lost GL context ends the session cleanly.
- Any internal keyboard grab has a timeout.
- Layer-shell, session-lock and screen-capture are hidden from sandboxed apps.
- Logs go to the journal.
- If the shell crashes 3 times in a minute, restarts stop; tiling and keys still work.
- The compositor draws the lock screen itself (changed 2026-12-18). A helper process checks the password through PAM. If the helper dies, the screen stays locked. Other lockers are not supported.

## Build phases

Each ends in something runnable. Daily development runs nested in a window inside the current session; only the gates need the user to leave it.

0. **Setup.** Repo, git, licences, this document saved as `docs/superpowers/specs/2026-12-17-jelly-design.md`, task-level plan through superpowers:writing-plans.
1. **Prove the risky parts.** (a) Glass blob over moving content on the Intel GPU at 1440p, with GPU time measured. (b) A GPUI layer surface with a transparent background, in a minimal nested compositor. *(a) is compared side by side with rust-glass's own showcase for bend, fringes and rim. If (a) misses budget, default to a lower rung; if the lowest bending rung misses too, show the user numbers and let them choose. If (b) fails on rustc 1.99.1, update Rust; if GPUI itself is unfit, bring the choice back to the user.*
2. **Usable compositor.** `jelly-core` layout and springs, XDG windows, input, X11 apps through xwayland-satellite, clipboard and data-control, pointer lock and relative motion, xdg-activation, config, IPC, the `jelly session` supervisor, real display backend. **Gate A:** user runs it from a spare TTY.
3. **Motion.** Jelly glass and windows, overview, gestures, rounded corners, VRR, direct scanout. **Gate B:** user runs it from a TTY again. Nested mode cannot test VRR, scanout, hardware cursor, real frame timing or touchpad gestures, so the 165 Hz targets are checked here.
4. **Shell.** Island states, launcher, notifications, media, volume. Can be built alongside phase 3 once the socket messages are fixed.
5. **Daily driver.** Lock, idle and idle-inhibit, session environment for D-Bus and systemd, a polkit agent (one is already installed), screenshots, screen sharing through the portal, suspend/resume, hotplug, fractional scaling, input methods, session entry. **Gate C:** user logs in from the login screen and works in it.
6. **Tuning.** Fix what Gate C finds, quality ladder thresholds, dGPU path once the card works.

**Time:** Gate A within a day is the aim. Gate C has no date: it depends on how many rounds of suspend, monitor and screen-share testing the hardware needs, and only the user can run those.

## Risks

| Risk | Response |
|---|---|
| Glass too slow on Intel | Measured in phase 1; quality ladder |
| GPUI 0.3.0 is new as a standalone crate | Tested in phase 1; isolated in its own process |
| Overview too heavy for 165 Hz | Measured in phase 1; two fallbacks listed under Rendering |
| GPUI needs Rust 1.100; the system has 1.99.1 | A private 1.100.1 in `target/toolchain` builds the shell until the system is updated |
| Suspend, hotplug, driver quirks | Start from Anvil's backend; tested by hand at the gates |
| Screen sharing: xdg-desktop-portal-wlr has source for Smithay's capture protocol, but it is untested here | Check early in phase 5; otherwise implement wlr-screencopy |

## Verification

- `cargo test --workspace` and `cargo clippy`. Layout tests over random open/close/move/resize sequences: tiles never overlap, fill the area, and every window stays reachable. Spring tests: same result at 60 and 240 Hz, always settles. Config and IPC round trips.
- Nested end to end: start `jelly` in a window, open Alacritty, a GTK app and an X11 app, drive it with `jelly msg`, and check state plus screenshots.
- `jelly msg perf`: CPU and GPU time per frame, missed frames, current quality rung. Targets, measured on the real display at Gates B and C: no missed frames over a scripted minute of opening, switching and overview at 1440p 165 Hz; zero frames drawn over 10 idle seconds.
- By hand at the gates: VT switch, suspend and resume, lid, external monitor, lock, kill the shell, screen share in a browser, a fullscreen game, 30 minutes on battery.

## Left to the builder

Shader constants and spring tunings within the limits above, module layout inside crates, exact JSON message fields, launcher ranking, icon set.
