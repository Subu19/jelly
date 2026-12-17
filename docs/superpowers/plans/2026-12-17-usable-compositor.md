# Plan 2: Usable Compositor Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A tiling Wayland session the user can start from a spare TTY and work in by keyboard, with the deck and stacked tiles.

**Architecture:** `jelly-core` gains `Desktop`, a pure state machine: actions go in, window placements and focus come out. The compositor starts as a stripped copy of Smithay's Anvil and only carries out what `Desktop` says. A supervisor process runs it and returns to the login screen if it dies or hangs.

**Tech Stack:** Rust 2024 (system rustc 1.99.1), Smithay (pinned git), serde, toml, serde_json, cosmic-text.

**Spec:** `docs/superpowers/specs/2026-12-17-jelly-design.md`. Measurements: `docs/proof-results.md`.

**Not in this plan:** animation, glass, overview, rounded corners, gestures (Plan 3); pill, launcher, notifications, the hold-Super list (Plan 4); lock, reopening deck apps after a new login, screen sharing (Plan 5). Windows move at once here; springs are attached to the same placements in Plan 3. Until Plan 4, Super+Space starts a launcher named in the config.

## Global Constraints

- Licence `MIT OR Apache-2.0`. Copy no code from niri or cosmic-comp (GPL-3). Anvil is MIT: add its notice to `NOTICE`.
- Smithay pinned to `af83268ff7ff058625599378edcea95e9de3fe1f`.
- Performance first, looks second. Keyboard first: every action has a key.
- Gaps 8 px. `MIN_TILE` 120x80.
- Tests never open a window on the user's desktop or send keys to it. Nested runs go through `scripts/nested.sh`, off screen.
- No sudo. Nothing outside `~/Projects/jelly`, the cargo cache and `$XDG_RUNTIME_DIR` is written. Reading `~/.config/jelly/config.toml` is allowed; creating it is not.

## Review Focus

1. An app that never answers a resize or close: layout, keys and other windows keep working. *Task 4*
2. The last monitor unplugged, or the laptop lid closed and reopened: windows survive and come back. *Tasks 1 and 7*
3. A broken or half-saved config: the old one stays in force, and with none the defaults do. *Tasks 2 and 5*
4. The window under the deck closes while the deck is open: putting the deck away focuses something that exists. *Task 1*
5. A crash or hang on the real display: the user gets back to a usable screen without the power button. *Task 7*

## File Structure

| File | Responsibility |
|---|---|
| `crates/jelly-core/src/stack.rs` | Ordered windows with one on top; used by deck and tiles |
| `crates/jelly-core/src/desktop.rs` | Outputs, workspaces, tiles, floats, deck, focus |
| `crates/jelly-core/src/config.rs` | Config file, default keys, key hints |
| `crates/jelly-core/src/ipc.rs` | Message types for `jelly msg` |
| `crates/jelly/src/main.rs` | Subcommands: `jelly` (nested), `jelly session`, `jelly msg` |
| `crates/jelly/src/{state,input,focus,render,nested,tty}.rs`, `handlers/` | Stripped Anvil, split by job |
| `crates/jelly/src/windows.rs` | Carries out `Desktop` placements on real windows |
| `crates/jelly/src/label.rs` | Text to texture: card titles and key hints |
| `crates/jelly/src/{ipc,supervisor,x11}.rs` | Socket, watchdog, xwayland-satellite |
| `scripts/nested.sh` | Off-screen KWin, private D-Bus and runtime dir, for tests |
| `crates/jelly/tests/session.rs` | End-to-end tests through `jelly msg` |

---

### Task 1: Desktop state

**Files:** Create `stack.rs`, `desktop.rs`. Tests inline.

**Interfaces — Consumes:** `IRect`, `Dwindle`, `WindowId`, `Direction`, `MIN_TILE`. **Produces:**
```rust
pub struct OutputId(pub u64);
pub enum Action { Focus(Direction), Move(Direction), Resize(Direction), Close, Workspace(u8), SendToWorkspace(u8),
    Fullscreen, Float, Deck, DeckMove, StackNext, StackPrev, StackInto, StackOut, Dismiss,
    Launcher, Screenshot, Lock, Spawn(String), Quit }
pub enum Role { Tile, StackEdge { depth: u8 }, Float, DeckCard, DeckEdge { depth: u8 }, Fullscreen }
pub struct Placement { pub window: WindowId, pub output: OutputId, pub rect: IRect, pub role: Role } // bottom to top
pub struct NewWindow { pub id: WindowId, pub parent: Option<WindowId>, pub size_hint: Option<(i32, i32)>, pub dialog: bool }
impl Desktop {
    pub fn new(gap: i32) -> Self;
    pub fn output_added(&mut self, id: OutputId, name: &str, area: IRect);
    pub fn output_changed(&mut self, id: OutputId, area: IRect);
    pub fn output_removed(&mut self, id: OutputId);
    pub fn open(&mut self, window: NewWindow);
    pub fn close(&mut self, id: WindowId);
    pub fn focus_window(&mut self, id: WindowId); // click
    pub fn apply(&mut self, action: &Action) -> bool; // false: not a layout action, or nothing to do
    pub fn focused(&self) -> Option<WindowId>;
    pub fn placements(&self) -> Vec<Placement>; // windows absent here are hidden
    pub fn deck(&self) -> &Stack; pub fn deck_open(&self) -> bool;
}
impl Stack { pub fn push(&mut self, WindowId); pub fn remove(&mut self, WindowId) -> bool; pub fn next(&mut self); pub fn prev(&mut self); pub fn top(&self) -> Option<WindowId>; pub fn iter(&self) -> impl Iterator<Item = WindowId>; }
```
Decisions:
- Deck: card 60% by 70% of the output, centered; each card keeps its own size once changed. Up to two edges of 28 px peek out above, each 5% narrower. The deck sits above fullscreen windows.
- `Focus(dir)` with the deck open puts it away and moves from the tile it came from; with no neighbour it only puts it away.
- A new window while the deck is open becomes a tile, takes focus, and the deck goes away. A dialog whose parent is a card stays with the card.
- Stacked tiles: one title edge of 28 px per hidden window, at most two. `StackInto` moves the focused window onto the neighbour it was split from; `StackOut` makes it a tile of its own.
- With no output left, workspaces wait and return to the output of the same name.

- [ ] **Step 1: Failing tests:**
  - `deck_cycles_without_end`: cards 1, 2, 3. Deck → 1 on top; again → 2, then 3, then 1.
  - `deck_reopens_on_last_card`: cycle to 2, dismiss, open → 2.
  - `single_card_toggles`: Deck, Deck → closed, and focus is the earlier tile.
  - `dismiss_returns_focus`; `dismiss_with_nothing_open` returns false and changes nothing.
  - `tile_under_deck_closes`: focus after dismiss is another existing window, or `None`.
  - `deck_move_round_trip`: tile → deck → tile keeps the window, and it is in `placements()` exactly once.
  - `hidden_deck_has_no_placements`; `deck_follows_workspace_and_output`.
  - `closing_top_card_shows_next`; closing the last one closes the deck.
  - `stack_into_and_out`; `stack_flip_changes_focus`.
  - `workspaces_survive_unplug`: remove the only output, add it back by name → identical placements.
  - `full_layout_floats`: a window that finds no room in the tiling floats.
  - `random_actions_hold`: 20,000 seeded random actions, opens, closes and output changes. After each: every placed window exists, none appears twice, `focused()` is placed or `None`, and no size is below 1.
- [ ] **Step 2:** `cargo test -p jelly-core desktop stack`. Expected: compile failure, types missing.
- [ ] **Step 3:** Implement. **Step 4:** Run. Expected: PASS. Commit `feat: desktop state with deck and stacked tiles`.

### Task 2: Config, keys and messages

**Files:** Create `config.rs`, `ipc.rs`. Tests inline.

**Interfaces — Consumes:** `Action`. **Produces:**
```rust
pub enum Look { Liquid, Solid, Minimal }
pub struct Config { pub look: Look, pub gap: i32, pub jelly: f32, pub terminal: String, pub launcher: String, pub screenshot: String, pub gpu: Option<PathBuf>,
    pub keyboard: Keyboard, pub keys: BTreeMap<Chord, Action> }
impl Config { pub fn parse(toml: &str) -> Result<Config, ConfigError>; pub fn hints(&self, actions: &[Action]) -> Vec<(String, &'static str)> }
pub struct Chord { pub ctrl: bool, pub alt: bool, pub shift: bool, pub logo: bool, pub key: String } // key: xkb keysym name
pub enum Request { Action(Action), Windows, Outputs, Perf, Version, TypeForTest(String) }
pub enum Reply { Ok, Error(String), Windows(Vec<WindowInfo>), Outputs(Vec<OutputInfo>), Perf(PerfInfo), Version(String) }
```
Default keys: those in the spec, plus Super+Ctrl+H/J/K/L resize by 40 px, Super+Shift+1..9 send to workspace, Super+Shift+] stack into the neighbour, Super+Shift+[ take out. User keys are merged over the defaults; `"none"` removes one. `gap` is clamped to 0..=64, `jelly` to 0..=1.

- [ ] **Step 1: Failing tests:** `empty_config_is_default`; `user_key_overrides`; `none_removes_a_key`; `unknown_key_or_action_names_the_line`; `values_are_clamped`; `hints_follow_rebinding` (rebind Dismiss to Super+D → hint says `Super+D`); `every_layout_action_has_a_default_key`; `no_default_key_is_used_twice`; `messages_round_trip` as one JSON line each.
- [ ] **Step 2:** Run. Expected: FAIL. **Step 3:** Implement. **Step 4:** PASS. Commit `feat: config, keys and messages`.

### Task 3: Anvil, stripped, as `jelly`

**Files:** Create `crates/jelly/` and `scripts/nested.sh`; modify `NOTICE`, `Cargo.toml`.

**Interfaces — Produces:** `jelly` runs nested; `struct Jelly<B: Backend>`; `scripts/nested.sh CMD...` runs CMD inside an off-screen KWin with `WAYLAND_DISPLAY` set and cleans up after itself.

- [ ] **Step 1:** Copy Anvil's `state, focus, input_handler, render, drawing, cursor, winit, udev, shell/{mod,xdg,element,grabs}` from the pinned tree. Remove the x11 backend, libei, built-in XWayland, server-side decorations, the debug, profiling and renderdoc features, and the window preview. Ask apps for client-side decorations off (xdg-decoration: server side, drawn as nothing).
- [ ] **Step 2:** Pick the GPU with `jelly_glass::panel_render_node`, else `config.gpu`.
- [ ] **Step 3:** `cargo build -p jelly`, then `scripts/nested.sh jelly` with Alacritty inside for 5 s. Expected: log shows the Intel node, the window maps, exit is clean.
- [ ] **Step 4:** Commit `feat: compositor skeleton from Anvil`.

### Task 4: Windows follow the desktop

**Files:** Create `windows.rs`, `label.rs`, `tests/session.rs`; modify `state.rs`, `render.rs`, `handlers/xdg.rs`.

**Interfaces — Consumes:** `Desktop`, `Placement`, `Config::hints`. **Produces:**
```rust
impl<B: Backend> Jelly<B> { pub fn sync_desktop(&mut self) } // after every change: configure, focus, schedule redraw
pub fn label(renderer: &mut GlesRenderer, cache: &mut LabelCache, text: &str, px: f32, color: [f32; 4]) -> Option<TextureBuffer<GlesTexture>>;
```
Decisions: a window is drawn at its placement, cut to it, whatever size its buffer has. Focus and hit testing use placements, never buffer sizes. Deck and stack edges are a solid strip with the window title, and a hint line from `Config::hints` sits under the top card while the deck is open. Labels are cached by text and size, at most 64. Windows without a placement get no frame callbacks. Close sends the request only; nothing waits for it.

- [ ] **Step 1: Failing end-to-end tests**, driven by `jelly msg` (types from Task 2) in `scripts/nested.sh`; skipped with a printed reason without KWin:
  - `tiles_fill_the_output`: three Alacritty windows → placements as in Task 1, and each surface has that size.
  - `deck_shows_and_goes`: Deck and Dismiss change the window list and a screenshot.
  - `stuck_app_blocks_nothing`: `SIGSTOP` one app, then move focus, open and close others within 200 ms each. Stop and continue only the process the test started.
  - `hidden_windows_are_quiet`: a window in the closed deck gets no frame callback for 1 s.
- [ ] **Step 2:** Run. Expected: FAIL. **Step 3:** Implement. **Step 4:** PASS. View the screenshots for overlaps and cut-off text. Commit `feat: tiling, deck and stacks on screen`.

### Task 5: Keyboard and config reload

**Files:** Modify `input.rs`, `state.rs`.

Decisions: Ctrl+Alt+F1..F12 and Ctrl+Alt+Backspace come before everything. Chords match the unshifted keysym of the active layout, so Super+Shift+1 works. Key releases of used chords are not sent to apps. Resize repeats while held; other actions do not. The config is watched with inotify on its folder (editors replace the file). The shortcuts-inhibit protocol is honoured for everything except the two emergency chords and Dismiss.

- [ ] **Step 1: Failing tests** in `tests/session.rs`, with keys from a virtual keyboard: `every_default_key_acts`; `app_never_sees_a_used_chord`; `plain_typing_reaches_the_app`; `bad_config_keeps_the_old_one` (save a broken file, old keys still work, log names the line); `rebinding_applies_on_save`.
- [ ] **Step 2:** Expected: FAIL. **Step 3:** Implement. **Step 4:** PASS. Commit `feat: keys and live config`.

### Task 6: Clipboard, X11 apps and the protocols apps expect

**Files:** Create `ipc.rs`, `x11.rs`; modify `handlers/`.

Decisions: keep from Anvil the clipboard, primary selection, data-control, pointer lock, relative pointer, activation, fractional scale and presentation time. An activation request from an app without recent input marks the window urgent and does not take focus. `xwayland-satellite` is started on demand with `DISPLAY` set beforehand and restarted at most 3 times a minute; without it, X11 apps fail and one log line says why. The socket is `$XDG_RUNTIME_DIR/jelly-$WAYLAND_DISPLAY.sock`, mode 0600; slow readers are dropped. Data-control and the screen protocols are hidden from sandboxed clients.

- [ ] **Step 1: Failing tests:** `msg_socket_is_private` (mode 0600); `slow_reader_does_not_block`; `clipboard_survives_between_apps`; `x11_app_opens` (skipped if satellite is missing); `no_focus_stealing`.
- [ ] **Step 2:** Expected: FAIL. **Step 3:** Implement. **Step 4:** PASS. Commit `feat: clipboard, X11 and messages`.

`xwayland-satellite` is not installed. Before this task, ask the user to run `! sudo pacman -S xwayland-satellite` (if that fails for a missing file, it needs a system update first).

### Task 7: The real display and the supervisor

**Files:** Create `supervisor.rs`; modify `tty.rs`, `main.rs`.

**Interfaces — Produces:** `jelly session`: runs `jelly --tty` as a child and reads a heartbeat byte from a pipe once a second. Pure part: `impl Watchdog { pub fn new(limit: Duration) -> Self; pub fn beat(&mut self, now: Duration); pub fn expired(&self, now: Duration) -> bool }` on `CLOCK_MONOTONIC`, which stops in suspend.

Decisions: 10 s without a heartbeat → SIGTERM, 2 s later SIGKILL. The main loop beats only if no frame has been waiting for its page flip for more than 5 s. Ctrl+Alt+Backspace ends the session cleanly. Anvil's 60% repaint delay is removed: draw at once from idle, and right after vblank while moving. An unplugged output goes to `Desktop::output_removed`; its windows stay. Other GPUs that fail are logged and skipped. Vulkan apps start with `VK_LOADER_DRIVERS_DISABLE=nvidia*` while no NVIDIA card has a DRM node.

- [ ] **Step 1: Failing tests:** `watchdog_expires_only_after_the_limit`; `supervisor_ends_a_crashed_child` (hidden flag `--crash-for-test`); `supervisor_kills_a_hung_child` (`--hang-for-test`), both with a short limit and no display.
- [ ] **Step 2:** Expected: FAIL. **Step 3:** Implement. **Step 4:** PASS. Commit `feat: real display and supervisor`.

### Task 8: Gate A

**Files:** Create `docs/gate-a.md`.

- [ ] **Step 1:** Idle check, nested: `jelly msg perf` before and after 10 s shows 0 new frames.
- [ ] **Step 2:** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`. Expected: clean.
- [ ] **Step 3:** Write `docs/gate-a.md`: how to start from TTY3 (`Ctrl+Alt+F3`, log in, `~/Projects/jelly/target/release/jelly session 2> ~/Projects/jelly/target/session.log`), the key list, three ways out (Ctrl+Alt+Backspace, the hang watchdog, Ctrl+Alt+F-keys back to the login's VT), and a checklist: tiles, deck, stacks, workspaces, clipboard, an X11 app, VT switching, lid, external monitor, unplug.
- [ ] **Step 4:** Commit. **Stop:** the user runs Gate A and reports. Plan 3 is written from the result.
