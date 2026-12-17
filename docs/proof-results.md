# Proof results

Status on 2026-12-17: all three risks measured. Glass, overview and GPUI are
usable on the Intel GPU.

Decisions: full glass at rest, reduced while moving, single sample when frames
run late (switching between them is untested). Three looks for the user:
`liquid`, `solid`, `minimal`.

Machine: i7-11800H, Intel UHD (TGL GT1), on mains power, i3 and normal apps
running beside it. Battery was not measured. Nothing here was shown on the real
display, so missed frames are unknown until Gate B.

![Full, reduced, single sample, and a drop splitting off](proof/glass.png)

Top: full and reduced. Bottom: single sample, and a notification drop.

## Against the plan

Paced at 165 Hz, p95, milliseconds. One frame lasts 6.06.

| check | limit | full | reduced | single |
|---|---|---|---|---|
| launcher, glass only | 2.0 | 2.85 fail | 2.03 fail | **1.59 pass** |
| launcher, whole frame | 4.0 | 4.30 fail | **3.47 pass** | **2.83 pass** |
| splitting drop, glass only | 2.0 | 3.79 fail | 3.42 fail | 2.90 fail |
| splitting drop, whole frame | 4.0 | 5.66 fail | 4.93 fail | 4.71 fail |
| overview, whole frame | 4.0 | 3.36 **pass** | | |

The plan asks for one rung to keep the launcher's glass within 2.0 ms: passed
by the single sample. The overview passed. The drop misses the 4 ms budget on
every rung, though p95 stays inside the 6.06 ms frame. Its p99 does not: 7.27,
6.39 and 6.47.

The same launcher takes 0.77 ms when the GPU runs flat out. Sampled once a
second over the whole run, the GPU was asleep half the time and otherwise mostly
at 350 to 550 MHz out of 1450. So the likely cause of the paced cost is the GPU
slowing down between frames, not the amount of work.

Optics beside rust-glass's own captures: edge compression, mirrored rim, color
fringes and rim light are all there. White text over a white window would be
hard to read on this glass; the theme has to darken behind text.

## Glass against plain panels

Same shapes, same jelly motion, p95 in milliseconds, paced at 165 Hz, two runs
of 900 frames (one for the notification).

| whole frame | full | reduced | single | solid | no panel |
|---|---|---|---|---|---|
| launcher moving | 4.28, 4.35 | 3.63, 3.40 | 3.04, 3.43 | 1.75, 1.71 | 1.10, 1.09 |
| launcher with a drop | 5.68, 5.49 | 5.29, 5.12 | 4.25, 4.29 | 3.05, 2.92 | |
| notification beside the pill | 2.40 | 2.04 | 1.91 | 1.55 | |

| panel only | full | reduced | single | solid |
|---|---|---|---|---|
| launcher moving | 2.84, 2.84 | 2.04, 2.04 | 1.59, 1.59 | 0.60, 0.59 |
| notification beside the pill | 1.26 | 0.99 | 0.80 | 0.46 |

While a launcher moves, plain panels cost about a third of reduced glass, so a
switch is worth having. When nothing moves, neither draws anything. The drop
beside a launcher is a stress case; the design splits notifications off the
small pill, which stays within budget at full glass.

![Reduced glass, plain panel, notification beside the pill](proof/looks.png)

## GPUI 0.3.0

Run on Anvil inside an off-screen KWin, so nothing touched the real desktop.

| check | result |
|---|---|
| builds | Needs Rust 1.100. Built with 1.100.1 in `target/toolchain` |
| transparent | pass: only 0.4% of pixels changed, those of text and a test block |
| picks Intel | pass, but see below |
| typed keys reach the launcher | pass, through a virtual keyboard |
| keys after closing reach nothing of ours | pass. Focus returning to another app was not tested |
| launcher opens, 20 times, p95 | pass: 15.2 ms, limit 100 |
| resize while open | pass in 6 screenshots; a one-frame flash could have been missed |
| idle | pass: no commits for 14 s |
| start to first frame | 194 ms cold, 83 ms warm, after the fix below |
| memory | 127 MB resident, 31 MB of it private |

**The broken NVIDIA card costs 26 s at start.** Vulkan asks every driver, and
the NVIDIA one waits for the dead card: `vulkaninfo` takes 5.3 s with it and
0.01 s without. GPUI asks several times. The compositor must start the shell
with `VK_LOADER_DRIVERS_DISABLE=nvidia*` unless the panel hangs on that card.

![Typed into the launcher](proof/gpui.png)

## All numbers

Mesa Intel(R) UHD Graphics (TGL GT1) (/dev/dri/renderD128), 2560x1440, 2000 frames per case

Milliseconds, p50 / p95 / p99. Glass is capture, blur and lens.

| case | pace | glass GPU | frame GPU | frame CPU |
|---|---|---|---|---|
| pill full | flat out | 0.13 / 0.15 / 0.17 | 0.40 / 0.47 / 0.67 | 0.09 / 0.17 / 0.30 |
| pill full | 165 Hz | 0.25 / 0.50 / 0.52 | 0.91 / 1.54 / 1.69 | 0.14 / 0.24 / 0.35 |
| pill reduced | flat out | 0.10 / 0.13 / 0.29 | 0.37 / 0.47 / 1.08 | 0.09 / 0.15 / 0.25 |
| pill reduced | 165 Hz | 0.27 / 0.40 / 0.44 | 1.00 / 1.45 / 1.75 | 0.15 / 0.31 / 0.53 |
| pill single | flat out | 0.08 / 0.18 / 0.22 | 0.36 / 0.86 / 1.09 | 0.08 / 0.15 / 0.29 |
| pill single | 165 Hz | 0.19 / 0.28 / 0.31 | 0.91 / 1.34 / 1.58 | 0.15 / 0.34 / 0.73 |
| launcher full | flat out | 0.71 / 0.77 / 0.90 | 1.00 / 1.13 / 1.30 | 0.11 / 0.21 / 0.37 |
| launcher full | 165 Hz | 1.97 / 2.85 / 3.22 | 2.78 / 4.30 / 5.86 | 0.14 / 0.23 / 0.36 |
| launcher reduced | flat out | 0.51 / 0.63 / 1.04 | 0.81 / 0.99 / 1.64 | 0.10 / 0.21 / 0.32 |
| launcher reduced | 165 Hz | 1.40 / 2.03 / 2.24 | 2.20 / 3.47 / 5.22 | 0.15 / 0.22 / 0.33 |
| launcher single | flat out | 0.40 / 0.45 / 0.49 | 0.69 / 0.81 / 0.88 | 0.08 / 0.16 / 0.24 |
| launcher single | 165 Hz | 1.11 / 1.59 / 1.79 | 1.91 / 2.83 / 4.15 | 0.13 / 0.21 / 0.29 |
| drop full | flat out | 1.05 / 1.22 / 1.37 | 1.37 / 1.61 / 1.95 | 0.12 / 0.23 / 0.41 |
| drop full | 165 Hz | 2.52 / 3.79 / 4.30 | 3.36 / 5.66 / 7.27 | 0.15 / 0.24 / 0.33 |
| drop reduced | flat out | 0.81 / 0.94 / 1.02 | 1.13 / 1.31 / 1.58 | 0.11 / 0.21 / 0.33 |
| drop reduced | 165 Hz | 2.12 / 3.42 / 3.71 | 3.02 / 4.93 / 6.39 | 0.15 / 0.22 / 0.31 |
| drop single | flat out | 0.68 / 0.80 / 0.90 | 1.01 / 1.17 / 1.40 | 0.09 / 0.19 / 0.31 |
| drop single | 165 Hz | 1.72 / 2.90 / 3.08 | 2.63 / 4.71 / 6.47 | 0.14 / 0.21 / 0.30 |
| overview | flat out | - | 1.34 / 1.78 / 2.53 | 0.24 / 0.40 / 0.63 |
| overview | 165 Hz | - | 2.17 / 3.36 / 4.66 | 0.22 / 0.31 / 0.45 |

Raw rows for solid, notification and no panel are in the tables above only.

## Choices made along the way

- Layout keeps every tile at 120x80 when there is room, so a resize can stop before the 10% to 90% limit.
- Lens tests use a brightness ramp, not stripes, and check the bend over the first 8 pixels: at 12 this lens bends only 1.4 px by design.
- Reduced glass uses plain blur lookups and 4 samples, without a half-resolution middle. It looks the same as full.
- The benchmark needs GPU timer queries and has no fallback.
- `cargo clean` deletes the private Rust and the reference sources, all under `target/`.

## Known gaps from the review

- Extreme gap or position values overflow in debug builds. The config clamps them in Plan 2.
- Tiles can overlap on monitors of about 20 pixels or less.
- GPU tests count as passed on a machine without a GPU.
- `clean_at_screen_edge` sees black but not smears, and redrawing from the cache has no test. The reviewer checked both by hand.
- The benchmark draws into one buffer. A real screen alternates buffers and redraws a little more, so whole-frame times in motion are somewhat low. It does not check for GPU clock interruptions.
- No clear error on a GPU limited to GLES 2, none if programs are shared between renderers, and zero shapes are only caught in debug builds.
- With two built-in panels connected, the first card wins.
