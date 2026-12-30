# The glass system: standard and build guide

One system for every part on every Jelly surface, so Files, Settings, the bar and its panels read as one product with the liquid feel of iOS. This page is the lead's decisions and the order to build them in. A builder gets one step from "The steps" as its brief and reads the rest of this page first. The laws are in [CLAUDE.md](../CLAUDE.md), the looks in [design.md](design.md), how to run things in [engineering.md](engineering.md) and [agents.md](agents.md); nothing here repeats them.

The reference for feel is [rust-glass](https://github.com/MasterKPG/rust-glass) (`cargo run --release -p showcase`). We copy how its parts behave, not its code: it is a framework of its own and cannot live inside GPUI. `NOTICE` already covers what we derive from it.

## The decisions

These are settled. Do not reopen them in a pull request; tell the lead if one cannot be built.

1. **What looks like glass is glass.** In the Liquid look no part imitates glass with a fill and a drawn rim. Solid and Minimal draw the same shapes flat.
2. **Four layers, each with one job.**
   - *Body*: the window. Window glass plus smoke, as now.
   - *Rests*: content. Cards, tiles, lists, the preview pane, the tracks of sliders and switches, fields inside content. One flat fill, no rim, no shadow. Never glass.
   - *Floats*: what you press or navigate with. Round buttons, toolbar capsules (back and forward, view switch, search, tabs), chips, capsule buttons, the sidebar. Real glass at rest.
   - *Pours*: what comes and goes. Menus, popovers, dialogs, notices, panels. Panel glass that pours out of what opened it and goes back into it, joined by a neck. Nothing just appears.
3. **No new material.** Window for bodies, Control for small floats, Panel for the sidebar and everything that pours, Lens for the bar. Numbers stay in `pane::style`.
4. **Knobs stay as they are.** A switch's knob, a slider's bead and a chosen pill are white at rest and turn to a lens while touched or moving.
5. **One meaning per colour.**
   - Where you are (sidebar item, tab, view switch): a neutral white pill.
   - What you selected (files, rows, picks): the accent as a tinted fill. No outlines.
   - Solid accent only for the primary button, a switch that is on, a slider's fill, and progress.
6. **One shape scale.** Controls are capsules: 40 high in a toolbar, 32 inline. A corner inside a corner comes from `theme::nested`. No radius is typed as a number outside `theme.rs`.
7. **One motion.** `Blob` and `Spring` from `jelly-core` with the tunings that exist. A part swells under the pointer, squashes when pressed, pours and flows back. No part has timing numbers of its own.

## What we learned the hard way

Each of these cost a round with the owner. Do not repeat them.

- **A swap between drawn glass and real glass always shows**, however softly it fades. So a float is real glass at rest, and anything that takes its glass over (a menu pouring out of it) takes it over in the same frame, in the same material, and gives it back the same way. See `Popover::stands_for` in `crates/jelly/src/popover.rs`.
- **Two fused shapes in one place swell** by a quarter of their fuse. A shape that starts inside another reaches for it only as far as it has left it (`neck` in `popover.rs`).
- **Opacity does not fade a glass's shadow** in the shader. Scale `shadow` with it.
- **Never hide glass for part of a motion** to cover a seam. The owner sees the missing third as "too fast".
- **A lens lies above everything in its window**, dialogs drawn in that window included. Until dialogs pour (step 6), a window with something drawn over its floats turns its lenses off for that time.
- **A popover that should pour covers its button.** Its popup surface spans the button, `theme::POPOVER_GAP` and the menu, and draws the button's glyph again, because glass lies between a window and its popups. See `Hang::Over` in `shell/src/ui.rs`.
- **Tests do not see looks.** Say "not looked at on a screen" until the owner has looked. Give them the two or three things to look for.

## What exists today

- `ui::lens_button` (`shell/src/ui.rs`): a round button that is a real Control lens at rest. It lays `lens_spot(1.0)` inside its fill, so the lens squashes with it. Only the ⋯ of Files uses it.
- `ui::lenses(send)` at a window's root collects every `lens_spot` of the frame and sends them when they change. Files (`FilesView::lenses` in `shell/src/files/chrome.rs`), Settings and the gallery have one. Panels send `Request::Knobs` instead, kind 6.
- `Request::Lenses { app, lenses, shown }` (`crates/jelly-core/src/ipc.rs`): rectangles from the window's corner. The compositor keeps at most 4 per app id (`crates/jelly/src/ipc.rs`) and draws each as a capsule of Control glass over the window (`add_window` in `crates/jelly/src/scene.rs`).
- `ui::popover` with `Hang::Over` pours a menu out of a `lens_button`; `State::pours` says the compositor does it.
- `ui::glass(el)` is the drawn imitation. Decision 1 ends it in Liquid.

## The contract

Step 2 lands this alone, before any step builds on it. After that, changes to it go through the lead.

**IPC.** `Request::Lenses` gains two lists beside `shown`, both `#[serde(default)]`, each as long as `lenses` or empty:
- `radius: Vec<f32>`: the corner radius in layout pixels. Missing or negative: a capsule, as now.
- `material: Vec<u8>`: 0 Control, 1 Panel. Missing: Control.

The compositor keeps up to 32 lenses per app id. `State` gains `floats: bool` (`#[serde(default)]`): the compositor reads the two lists. The shell floats nothing new without it, so a shell reloaded onto an older compositor keeps today's looks.

**Shell.** One way to make a float, in `shell/src/ui.rs`:

```rust
/// Use for: anything that floats (decision 2). Real glass where this window
/// has lenses and the compositor draws floats; the flat shape elsewhere.
pub fn float(el: Div, radius: Option<f32>, material: Material, window: &Window) -> Div
```

- With glass: a faint fill (white at 8% dark, 16% light, a little more under the pointer), no shadow, and a `lens_spot` child carrying radius and material. `el` must be `.relative()`.
- Without glass, in Liquid (a window with no `ui::lenses`, or an older compositor): what `ui::glass` draws today. This is the only place the imitation survives, and it goes when the last window has lenses.
- In Solid and Minimal: a flat fill from `theme.rs`, no rim.
- `ui::cover(window, covered: bool)`, called by a window's root before it builds its children: while covered, `float` draws the flat shape and sends no lens.

`lens_button` and the `Look::Lens` branch of `Jelly` become users of `float`. `ui::glass` becomes private to `ui.rs`.

## The steps

One pull request each. The owner looks at each on the laptop before the next starts. Every pull request carries `jelly msg perf` before and after with the changed surface open and still, and again while scrolling under it if content scrolls there.

### 1. The standard and the audit
- Goal: `docs/design.md` says what this page decides, the gallery shows every part in both tones, and no screen draws a part of its own.
- Slice: `docs/design.md`, `shell/src/gallery.rs`, `dev/check`, and one screen file at a time for the audit.
- Do: rewrite sections 1, 5, 7 and 11 of `design.md` to the decisions. Audit every file under `shell/src` except `ui.rs` and `theme.rs` for looks typed in place: `rgb(0x…)`, `.opacity(0.…)` on a colour, `BoxShadow::new`, `.rounded(px(<number>))`, and sizes of controls. Most are in `controls.rs` and `files/chrome.rs`; `ui.rs` itself has about 30 loose colour values that belong in `theme.rs`. Each becomes a shared part or token, or is deleted. Remove the tokens the compiler reports as unused. Then make `dev/check` refuse a new `rgb(0x` or `BoxShadow::new` outside `ui.rs` and `theme.rs`, the way it refuses a sleep without `// cost:`.
- Done when: `dev/check` passes with the new rule on; the gallery's picture test covers both tones; the pull request lists every look it moved and where to.
- Looks must not change in this step. It is a move, not a redesign.

### 2. The foundation
- Goal: nothing the user can see yet. The contract above exists and `lens_button` runs on it.
- Slice: `crates/jelly-core/src/ipc.rs`, `crates/jelly/src/ipc.rs`, the lens loop in `crates/jelly/src/scene.rs`, `crates/jelly/src/island.rs` (the `State`), and the float and lens code in `shell/src/ui.rs`, `shell/src/main.rs`.
- Done when: a session test lays a Panel lens with a radius on a window and finds glass there and not outside its corners; `a_live_lens_lies_on_a_panel_while_its_control_moves` and `the_shells_own_menus_have_glass_behind_them` still pass; a unit test in `ui.rs` shows a covered window sends no lens.

### 3. The Files toolbar
- Goal: back and forward, search, the view switch, the tab strip, new tab and ⋯ are all real glass. The first whole row that is one material.
- Slice: `shell/src/files/chrome.rs`; in `ui.rs` only `view_switch`, `tabs`, `search_field_at`.
- States: the chosen pill of the view switch stays a white knob and becomes a lens while it moves, on top of the capsule's glass. Typing in search: the caret and words stay sharp in the middle; say in the pull request what the edges do. With a dialog or the preview overlay open: `ui::cover`.
- For eyes: the search field's words near its ends; the row in light tone; the row over a bright wallpaper.

### 4. Settings
- Goal: its search, round buttons, capsule buttons and the update chip float; its tiles and cards are plain rests with one fill.
- Slice: `shell/src/controls.rs`, `shell/src/pages.rs`.
- States: a page scrolls under nothing that floats today; if a float ends up over scrolling content, measure it.

### 5. Sidebar and selection
- Goal: the sidebar is a floating pane of Panel glass in Files and Settings, and the two selection rules of decision 5 replace the three looks there are now.
- Slice: `sidebar`, `sidebar_item`, `pick_row` in `ui.rs`; the grid, list and column items in `shell/src/files/view.rs`.
- States: selected and focused together; selected in a window that is not focused; light tone, where an accent tint must still carry dark words at 4.5:1.

### 6. Everything pours
- Goal: every menu button pours its menu the way ⋯ does, and a dialog pours out of what raised it instead of sitting on a scrim inside the window.
- Slice: `choice` and the popover code in `ui.rs`, `crates/jelly/src/popover.rs`, the overlays in `shell/src/files/preview.rs`, the dialogs of Settings.
- States: a menu near a screen's edge (a poured popup only shortens); a dialog comes from the island (design.md §9); only Quick Look pours from the window's title; Esc, click beside, keys; reduced motion.
- When this lands, `ui::cover` has no caller left and goes.

### 7. The bar side
- Goal: a switch in a quick panel is the same switch as in Settings. Quick panels, launcher, lock screen and notices use the same parts and tokens.
- Slice: `shell/src/bar.rs`, the panel half of `controls.rs`, the launcher and lock files. Panels place their glass with `jelly_glass_v1` like every window; `Request::Knobs` stays for a shell without it.

### 8. Feel
- Goal: a knob stretches with its speed and settles, and a press lights the glass where it fell, as in rust-glass's `widgets/thumb.rs` and `widgets/press.rs`.
- Slice: the maths in `crates/jelly-core` with unit tests first (area kept while stretched, no wobble after it stops, never past its limit); then two optional numbers per lens for glow and tilt.

## Cost

| What | When it costs | Bound |
|---|---|---|
| A float at rest | never: glass is redrawn only when what is behind it changes | 32 lenses per window |
| Content scrolling under a float | each frame of the scroll, the float's area | measured in steps 3 to 5 |
| A lens message | when a float is laid out, moves or squashes | half-pixel rounding, as now |
| A Jelly window alone on a screen | it no longer goes straight to the display | accepted |

The quality ladder (`Rung`) lowers glass on a slow GPU; floats follow the output's rung.

### The gate

The owner approved this plan on one condition: performance is not compromised. So a step does not land unless its pull request shows, from `jelly msg perf` on the build machine, before and after:

- **At rest**, with the changed surface open and nothing moving: no frames drawn that were not drawn before. A float that causes redraws while still is a bug, not a cost.
- **In motion** (scrolling under a float, a menu pouring, a knob dragged): the frame stays inside the display's frame time, and the glass does not drop a rung or raise the slow flag where it did not before.
- **Hidden, covered, locked or screens off**: nothing runs, as law 1 has it.

If a step cannot meet this, it stops and goes back to the lead with the numbers. The answers, in order: fewer or smaller floats on that surface, a lower rung for small floats, and last, that part stays a rest. Never a look that only holds on a fast GPU.

## Done, for the whole system

- `ui::glass` and `ui::cover` are gone.
- `dev/check` refuses looks typed outside `ui.rs` and `theme.rs`.
- The gallery shows every part in both tones and all three looks.
- The owner has looked at Files, Settings, a quick panel, the launcher and the lock screen, in dark and light, and found no part that looks like it came from somewhere else.
