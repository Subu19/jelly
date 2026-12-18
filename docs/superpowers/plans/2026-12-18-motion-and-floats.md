# Motion and Floats Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

Feel: as smooth as the iPhone's Dynamic Island — near-critical springs, one soft settle, no jitter.

**Goal:** Calmer motion, windows and deck cards that come out of the floating bar like jelly, and floating windows that behave like the user's i3: smaller 16:9 by default, games float, Super+left drag moves, Super+right drag resizes.

**Architecture:** Motion lives in `jelly-core::stage` (pure, unit tested). The compositor tells the stage where the bar is on each monitor; windows and cards enter from there and leave back into it. A second glass element (a "drop") follows a window while it grows out of the bar and dissolves when it lands. Float sizes and float rules live in `jelly-core::desktop` and `config`.

**Spec:** `docs/superpowers/specs/2026-12-17-jelly-design.md`, plus the user's feedback of 2026-12-18:
- "spring is too much"
- "app's in animation can be from the floating bar itself, like a jelly"
- "cant drag the floating window with super+mouse drag"
- "by default make the floating window size smaller ... animate if you have to"
- "the deck animation can be better"
- "almost all the games should be a floating window"; "16:9 default ratio for the floating windows"; "resize will be window+right click drag, same as i3"

## Global Constraints

- Performance first: idle draws nothing; the drop glass exists only while a window or card is in flight and uses the moving-quality rung.
- `jelly = 0` and `look = 'minimal'` still mean no wobble, no overshoot, no drop glass.
- Max overshoot of any window motion at `jelly = 1`: 3 % of the distance travelled.
- No new dependencies. Licences unchanged.

## Review Focus

1. A lone tiled window that is floated: it must shrink and be movable. *Task 2*
2. A game that asks for fullscreen: it still goes fullscreen, the float rule only decides where it lands otherwise. *Task 2*
3. A window that opens while the bar is hidden by a fullscreen window, or on a monitor without a bar. *Task 3*
4. Many windows opening at once (startup): no more than 8 glass drops, no frame budget blow-up. *Task 3*
5. Cycling the deck quickly (Super+S held on repeat): order stays right, nothing flickers. *Task 4*

---

### Task 1: Calmer springs

**Files:** `crates/jelly-core/src/stage.rs`, `crates/jelly-core/src/blob.rs`.

- [ ] Test `window_motion_barely_overshoots`: a window moving 1000 px at `jelly = 1` never passes its target by more than 30 px.
- [ ] Test `glass_wobbles_once`: a blob that stops after a long move swings at most once past rest.
- [ ] Run: FAIL. Retune: CENTER 0.30/0.92, SIZE 0.32/0.90, VIEW 0.34/0.97; blob WOBBLE damping 0.5, MAX_WOBBLE 4, MAX_STRETCH 0.12.
- [ ] Run: PASS. Commit.

### Task 2: Floating windows like i3

**Files:** `crates/jelly-core/src/desktop.rs`, `crates/jelly-core/src/config.rs`, `crates/jelly/src/windows.rs`, `crates/jelly/tests/session.rs`.

Decisions:
- Default float: 16:9, 55 % of the screen width, at most 80 % of its height, centred. A window that floats because it was a tile gets this size, not its tile size (the cause of "can't drag": a lone floated tile filled the screen, and screen edges stopped every move).
- Dialogs and fixed-size windows keep the size they ask for.
- `float = [...]` in the config: app ids, `*` as wildcard, case ignored, added to built-in game rules: `steam_app_*`, `gamescope`, `*.exe`, `java`, `minecraft*`, `modrinth-app`, `lutris`, `heroic`, `float-me`.
- Popups float by nature, not only games: a parent window, a fixed size, or any maximum size (it cannot grow to a tile); known tools (file pickers, polkit and password prompts, zenity/kdialog, pavucontrol, network and bluetooth managers, calculators); titles like Picture-in-Picture, Open File, Save As. User patterns match app id or title.
- Super+left drag moves, Super+right drag resizes from the nearest corner (already there; tests now cover the new size).

- [ ] Core test `floats_are_16_by_9_and_smaller`: floating a lone tile on 2560x1440 gives 1408x792, centred.
- [ ] Core test `games_float`: a window whose app id matches a rule opens floating; `float-me` too; others tile.
- [ ] Config test: `float = ["Foo*"]` parses and matches `foobar`.
- [ ] Session test `a_lone_window_floats_and_moves`: one window, `float`, Super+left drag by (200, 100) moves it by that; Super+right drag from the bottom-right grows it.
- [ ] Run: FAIL. Implement. Run: PASS. Commit.

### Task 3: Out of the bar

**Files:** `crates/jelly-core/src/stage.rs`, `crates/jelly/src/island.rs`, `crates/jelly/src/scene.rs`, `crates/jelly/src/state.rs`.

Decisions:
- `Stage::set_source(output, Option<Rect>)`: the pill's rectangle, or the top centre of the monitor when there is no bar.
- A new window starts as the pill's shape at the pill, then its centre and size spring to its place. Its content fades in over the first half.
- `Stage::flying(output) -> Vec<(WindowId, Rect, f32)>`: windows still on their way, with progress 0..1.
- The compositor draws one more glass element over flying windows (at most 8), fused with the pill so the drop splits off it, its opacity falling with progress. Rung: the moving rung.
- Closing stays a quick fade in place (going back into the bar on every close would slow work down).
- `jelly = 0` or `minimal`: no drop glass, window still grows from the bar.

- [ ] Stage test `new_windows_come_from_the_bar`: first frame lies inside the source rect; the centre only moves down; it lands exactly.
- [ ] Stage test `flying_ends`: `flying` is empty once at rest and never holds more than 8.
- [ ] Session test: right after opening a window, a screenshot shows glass at the bar's place (pixels differ from the bar alone) and nothing at the window's final corners yet.
- [ ] Run: FAIL. Implement. Run: PASS. Commit.

### Task 4: Deck motion

**Files:** `crates/jelly-core/src/stage.rs`.

Decisions:
- Cards come out of the bar like windows (Task 3) and go back into it, each 40 ms after the one in front.
- Super+S with several cards: the front card lifts up and shrinks to 92 %, stays in front until it is half way to its strip, then goes behind; the next one comes forward.

- [ ] Stage test `the_deck_comes_from_the_bar_and_returns`: first frame inside the source; on dismiss the cards end inside the source.
- [ ] Stage test `cycling_keeps_the_old_card_in_front_until_half_way`.
- [ ] Run: FAIL. Implement. Run: PASS. Commit.

### Task 5: Proof

- [ ] Frame strips (manual time, 0 to 500 ms) of opening, floating, deck in and out, deck cycling; looked at by eye.
- [ ] GPU time while a window opens, at 165 Hz paced, liquid and solid.
- [ ] Full test suite, clippy, shell tests, release build. README keys and settings updated.

---

## After review by the user (2026-12-18)

The user disliked windows coming out of the bar, Zen floating, popups flipping from tile to float, and the bar losing its text. Changed:

- Windows zoom in place again. Only the bar's own things (notices, volume, panels) come out of it.
- Float decided once, at the first configure; a largest size no longer floats a window.
- The bar's size spring is critically damped: it never dips below its text. Text shows whenever the glass can hold it. Wobble 2 px, stretch 6 %.
- New: a glass lens behind the active workspace number that slides between numbers (shell reports the number's place with `Request::Selector`).
