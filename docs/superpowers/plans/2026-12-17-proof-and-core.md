# Plan 1: Proof and Core Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Prove bending glass is fast enough on the Intel GPU and that GPUI can draw the island, while building the tiling and motion logic every later plan uses.

**Architecture:** `jelly-core` holds pure, tested logic with no graphics dependency. A headless benchmark draws the real lens at 2560x1440 through Smithay's GLES renderer and times it. The GPUI test runs against Smithay's own Anvil compositor in a window, so no throwaway compositor is written.

**Tech Stack:** Rust 2024 edition, Smithay (pinned git), GLSL ES 3.00, `gpui` 0.3.0.

**Spec:** the design above, saved by Task 1 as `docs/superpowers/specs/2026-12-17-jelly-design.md`.

**Plans that follow**, each written when the one before it has landed: 2 compositor foundation (Gate A), 3 motion and glass (Gate B), 4 shell, 5 daily driver (Gate C), 6 tuning.

## Global Constraints

- Repo at `~/Projects/jelly`, licence `MIT OR Apache-2.0`. Copy no code from niri or cosmic-comp (GPL-3).
- Smithay pinned to git rev `af83268ff7ff058625599378edcea95e9de3fe1f`. `gpui` is `=0.3.0`.
- Code taken from rust-glass keeps its notice in `NOTICE`.
- Every rung of the liquid theme bends the backdrop. Blur alone never passes.
- Budget at 2560x1440: glass ≤ 2 ms including capture, whole frame ≤ 4 ms during a morph, frame period 6.06 ms.
- Max glass stretch 18%, area preserved. `motion.jelly` runs 0 to 1; 0 means no stretch, wobble or overshoot.
- Nothing outside `~/Projects/jelly` and the cargo cache is written. No sudo in this plan.

## Review Focus

1. A long pause (suspend, 3600 s step): springs land on target, finite, no explosion. *Task 1*
2. More windows than fit, or a monitor shrinking under them: no panic, no zero or negative sizes. *Task 2*
3. Closing the focused, first or last window: focus goes somewhere sensible or to nothing. *Task 2*
4. Glass touching the screen edge, where the lens samples outside the picture: no black or smeared rim. *Task 4*
5. The broken NVIDIA card being picked instead of Intel: the panel's GPU is always used. *Tasks 4 and 5*

## File Structure

| File | Responsibility |
|---|---|
| `crates/jelly-core/src/geom.rs` | `IRect` (layout pixels), `Rect` (motion) |
| `crates/jelly-core/src/spring.rs` | Springs and tunings, ported from rust-glass |
| `crates/jelly-core/src/dwindle.rs` | Tiling tree |
| `crates/jelly-core/src/blob.rs` | Jelly motion of one glass shape |
| `crates/jelly-glass/src/{lib.rs,glass.frag,downsample.frag}` | The lens on Smithay's GLES renderer. Used by the compositor later, so not throwaway |
| `crates/jelly-glass/src/gpu.rs` | Finds the panel's GPU |
| `crates/jelly-glass/src/bin/glass-bench.rs` | Timing and PNG output |
| `spikes/island/` | GPUI test. **Throwaway**, own workspace |
| `docs/proof-results.md` | Numbers and the decision |

---

### Task 1: Workspace and springs

**Files:** Create `Cargo.toml`, `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`, `.gitignore`, the spec copy, `crates/jelly-core/{Cargo.toml,src/lib.rs,src/geom.rs,src/spring.rs}`. Tests sit inline in each module.

**Interfaces — Produces:**
```rust
pub struct IRect { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
pub struct Tuning { pub response: f32, pub damping: f32 } // SNAP .22/1.0, SMOOTH .38/.86, PRESS .36/.62, BOUNCY .48/.68
impl Tuning { pub fn with_jelly(self, jelly: f32) -> Tuning } // damping moves towards 1.0 as jelly goes to 0
pub struct Spring { pub value: f32, pub velocity: f32 }
impl Spring { pub fn new(v: f32) -> Self; pub fn step(&mut self, target: f32, t: Tuning, dt: f32) -> bool } // true while moving
pub struct SpringRect; // new(Rect), step(target: Rect, center: Tuning, size: Tuning, dt) -> bool, rect() -> Rect, velocity() -> [f32; 2]
```

- [ ] **Step 1:** `git init`, workspace manifest, licences, `NOTICE` naming rust-glass, design copied to the spec path.
- [ ] **Step 2: Failing tests** in `spring.rs`:
  - `same_result_at_60_and_240_hz`: 12 steps at 1/60 and 48 at 1/240 differ by less than `1e-3`.
  - `settles_exactly`: every tuning reaches `value == target`, `velocity == 0.0` within 2 s.
  - `survives_suspend`: one step of `dt = 3600.0` from 0 to 100 gives a finite value within 1.0 of 100.
  - `retarget_keeps_velocity`: changing target mid-flight, then stepping `dt = 1e-5`, changes velocity by less than 1%.
  - `jelly_zero_never_overshoots`: `BOUNCY.with_jelly(0.0)` from 0 to 1 peaks at no more than `1.0001`.
- [ ] **Step 3:** `cargo test -p jelly-core`. Expected: compile failure, types missing.
- [ ] **Step 4:** Port the exact-solution springs from rust-glass `animation.rs`; add `with_jelly`.
- [ ] **Step 5:** `cargo test -p jelly-core`. Expected: PASS. Commit `feat: workspace and springs`.

### Task 2: Dwindle tiling

**Files:** Create `crates/jelly-core/src/dwindle.rs`.

**Interfaces — Consumes:** `IRect`. **Produces:**
```rust
pub struct WindowId(pub u64);
pub enum Direction { Left, Right, Up, Down }
pub const MIN_TILE: (i32, i32) = (120, 80);
impl Dwindle {
    pub fn new() -> Self;
    pub fn insert(&mut self, id: WindowId, focused: Option<WindowId>, area: IRect, gap: i32) -> bool; // false: no room or duplicate, caller floats it
    pub fn remove(&mut self, id: WindowId) -> Option<WindowId>; // window to focus next
    pub fn swap(&mut self, a: WindowId, b: WindowId) -> bool;
    pub fn resize(&mut self, id: WindowId, dir: Direction, delta: f32) -> bool; // split ratio kept in 0.1..=0.9
    pub fn layout(&self, area: IRect, gap: i32) -> Vec<(WindowId, IRect)>;
    pub fn neighbor(&self, id: WindowId, dir: Direction, area: IRect, gap: i32) -> Option<WindowId>;
}
```
Decisions: split the focused tile along its longer side, new window right or below, ratio 0.5. With no focus, split the last tile. `gap` goes between tiles only; the caller insets the outer edge. Odd pixels go to the second child.

- [ ] **Step 1: Failing tests:**
  - `dwindle_shape`: area 1000x600, gap 0, insert 1, 2, 3 each focusing the last → `(0,0,500,600)`, `(500,0,500,300)`, `(500,300,500,300)`.
  - `sibling_takes_the_space`: then remove 3 → 2 is `(500,0,500,600)` and the return value is `Some(WindowId(2))`.
  - `remove_edge_cases`: removing the only window returns `None` and leaves an empty layout; removing an unknown id returns `None` and changes nothing.
  - `refuses_tiny_tiles`: inserting stops returning `true` before any tile goes under `MIN_TILE`.
  - `shrunk_monitor`: 8 windows laid out in 100x100 with gap 8 does not panic, and all sizes are ≥ 1.
  - `neighbor_picks_by_overlap`: from window 1 above, `Right` returns the window sharing the most edge; ties go to the upper one.
  - `random_operations_hold`: 10,000 seeded random operations (small in-file LCG, no dependency) at 2560x1440, gap 8. After each, no two tiles overlap, all are inside the area, tile areas plus gaps equal the full area, and the id set matches a `HashSet` model.
- [ ] **Step 2:** `cargo test -p jelly-core dwindle`. Expected: FAIL.
- [ ] **Step 3:** Implement as a binary tree of splits and leaves.
- [ ] **Step 4:** Run again. Expected: PASS. Commit `feat: dwindle tiling`.

### Task 3: Jelly blob motion

**Files:** Create `crates/jelly-core/src/blob.rs`.

**Interfaces — Consumes:** `Rect`, `SpringRect`, `Spring`, `Tuning`. **Produces:**
```rust
pub struct GlassShape { pub center: [f32; 2], pub half: [f32; 2], pub radius: f32,
    pub stretch: [f32; 2],  // direction times amount, length ≤ 0.18
    pub wobble: f32 }       // outline ripple in pixels
pub struct ContentTransform { pub center: [f32; 2], pub stretch: [f32; 2] } // never includes wobble
impl Blob {
    pub fn new(rect: Rect, radius: f32, jelly: f32) -> Self;
    pub fn retarget(&mut self, rect: Rect, radius: f32);
    pub fn step(&mut self, dt: f32) -> bool;
    pub fn shape(&self) -> GlassShape;
    pub fn content(&self) -> ContentTransform;
}
```
Stretch scales by `1+s` along the direction of travel and `1/(1+s)` across it, which keeps the area. `s` follows speed through its own spring, so it lags and rebounds. Wobble is kicked by the speed lost on arrival.

- [ ] **Step 1: Failing tests:**
  - `stretch_is_capped`: a 2000 px retarget never exceeds `0.18`.
  - `wobbles_after_arrival`: with jelly 1.0, `wobble` changes sign at least twice before rest.
  - `comes_to_rest`: `step` returns false within 1.5 s; stretch and wobble are then exactly 0.
  - `jelly_zero_is_calm`: stretch and wobble stay 0 throughout, and size never overshoots.
  - `size_stays_positive`: shrinking 640x420 to 1x1 keeps both `half` values above 0 on every frame.
- [ ] **Step 2:** Run. Expected: FAIL. **Step 3:** Implement. **Step 4:** Run. Expected: PASS. Commit `feat: jelly blob motion`.

### Task 4: The bending lens, measured

**Files:** Create `crates/jelly-glass/` as listed above, and `crates/jelly-glass/tests/lens.rs`.

**Interfaces — Consumes:** `GlassShape`. **Produces:**
```rust
pub enum Rung { Full, Reduced, SingleSample }
pub struct GlassStyle { /* fields of rust-glass's Glass struct that the port uses */ }
impl GlassStyle { pub fn liquid() -> Self }
impl GlassPrograms { pub fn new(r: &mut GlesRenderer) -> Result<Self, GlassError> }
impl GlassElement { // implements Element + RenderElement<GlesRenderer>, is_framebuffer_effect() == true
    pub fn new(programs: Rc<GlassPrograms>, id: Id, commit: CommitCounter, shapes: Vec<GlassShape>,
        fuse: f32, style: GlassStyle, rung: Rung) -> Self; // 1 to 8 shapes
    pub fn padded_bounds(&self) -> Rectangle<i32, Physical>; // shapes + shadow + bend reach; returned by geometry()
}
pub fn panel_render_node(sysfs: &Path) -> Option<PathBuf>; // GPU with a connected eDP, else the boot GPU
```
Decisions: own GLSL ES 3.00 programs through `GlesFrame::with_context`, because Smithay's shader hooks are fixed to GLSL 1.00. Tests and benchmark render through Smithay's `OutputDamageTracker`, so they use the exact path the compositor will. Restore GL state after drawing. Capture only the shapes' bounds plus the reach of the bend, into one mipmapped texture filled by the tent filter. Clamp samples to the output. `Full` ports the whole lens; `Reduced` uses fewer colour samples and a half-resolution interior; `SingleSample` is one bent sample with no fringes.

- [ ] **Step 1: Failing tests** (headless on the panel GPU; skip with a printed reason if there is none):
  - `every_rung_bends`: backdrop of 8 px vertical stripes, shape 640x420, style blur and magnification turned off so stripes stay measurable. For each rung, stripe edges within 12 px of the rim move by at least 3 px, and those at the centre by less than 1 px. The same check must **fail** for a blur-only control drawn in the test.
  - `red_bends_more_than_blue`: for `Full`, the red edge is displaced further than the blue at the left rim.
  - `drops_fuse`: two shapes 10 px apart with `fuse = 24` cover the pixel midway between them; with `fuse = 0` they do not.
  - `clean_at_screen_edge`: a shape half off the top-left corner over solid mid-grey has no pure black pixels inside it.
  - `leaves_gl_state_clean`: a solid element drawn after the glass matches the same element drawn without it, pixel for pixel outside the glass bounds.
  - `idle_costs_nothing`: a second frame with nothing changed reports no damage and no capture.
  - `panel_gpu_wins`: a fake sysfs tree with an NVIDIA boot GPU and an Intel GPU with connected eDP returns the Intel node.
- [ ] **Step 2:** `cargo test -p jelly-glass`. Expected: FAIL.
- [ ] **Step 3:** Port the shaders and implement.
- [ ] **Step 4:** Run. Expected: PASS. Commit `feat: bending glass lens`.
- [ ] **Step 5:** Write `glass-bench`. It renders 2560x1440 with a moving backdrop and measures GPU time with `EXT_disjoint_timer_query`, falling back to `glFinish`. Cases: idle pill 360x44, launcher 640x420, launcher plus a 380x90 drop splitting off, all at three rungs; then an overview case with no glass, 4 workspaces of 4 full-size window textures redrawn with rounded corners every frame. Each case: 2,000 frames each, run **flat out** and **paced at 165 Hz**. Paced matters most, because an idle GPU clocks down. It prints p50, p95, p99 with capture and blur included, and `--png DIR` writes frames.
- [ ] **Step 6:** `cargo run --release -p jelly-glass --bin glass-bench -- --png target/glass`. Pass: launcher at some rung has paced p95 ≤ 2.0 ms, and overview paced p95 ≤ 4.0 ms. Record all numbers on mains and, if the user can unplug, on battery.
- [ ] **Step 7:** Build rust-glass's showcase, run its `--capture`, and view its lens images beside ours. Check compression at the edge, mirrored rim, fringes and rim light. Fix visible gaps. Commit `feat: glass benchmark`.

### Task 5: GPUI island on a real layer surface

**Files:** Create `spikes/island/{Cargo.toml,src/main.rs}` with its own `[workspace]`, starting from GPUI's `layer_shell.rs` example.

**Interfaces:** None. Findings go to Task 6.

- [ ] **Step 1:** Fetch Smithay at the pinned rev into `target/ref/smithay` and start Anvil in a window: `cargo run --release -p anvil -- --winit`. Expected: a window opens on the i3 desktop.
- [ ] **Step 2:** Build two transparent layer surfaces in one GPUI process: a 360x44 pill with a clock, and a 640x420 keyboard-exclusive launcher with a text box, opened and closed on a timer. If rustc 1.99.1 is refused, stop and ask the user to switch to `rustup`; that needs sudo.
- [ ] **Step 3:** Run it on Anvil's socket and check each, recording evidence:
  - Pixels outside the text match Anvil's background in a screenshot.
  - The log names the Intel adapter, and startup does not stall on the broken NVIDIA card.
  - Typed keys reach the launcher's text box, and focus returns when it closes.
  - Time from asking for the launcher to its first frame, over 20 opens. Pass: p95 ≤ 100 ms.
  - Resizing the launcher surface while open works without a flash of wrong content.
  - With nothing changing for 10 s, no surface commits appear in `WAYLAND_DEBUG=1` output.
  - Time from process start to first frame, and memory used.
- [ ] **Step 4:** Commit `spike: gpui island (throwaway)`.

### Task 6: Decision

**Files:** Create `docs/proof-results.md`.

- [ ] **Step 1:** Write up measured numbers, images and the GPUI checks, each marked pass or fail against this plan.
- [ ] **Step 2:** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`. Expected: clean.
- [ ] **Step 3:** Commit, then show the user the results. **Stop here** for their decision on the glass rung, overview speed and GPUI. Plan 2 is written from the outcome.
