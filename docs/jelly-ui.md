# jelly-ui: one toolkit for Jelly and for everyone's apps

**Status: approved by the owner on 2026-12-27. [Step 0](#step-0-what-it-showed) is done: both answers are yes. So are steps 1 to 5; next is step 6.** Tick a step in the table below in the pull request that finishes it.

Anyone should be able to write an app that looks, moves and behaves like Jelly's own, without living in this repository and without asking for anything special. Apps built from the standard parts get the glass for free, and get the next look for free too.

One rule decides everything below: **Jelly's own apps use the same doors as everyone's.** If Files needs a private trick, an outside app can never match it.

## Where we are

| | Today | Why it is in the way |
|---|---|---|
| Parts | `shell/jelly-ui/`, a crate since step 1 | an app outside this repository still has no way to it |
| Buttons and the like | functions that return an open `Stateful<Div>` | any screen can change the height, padding or colour, so they drift |
| Glass on controls | `Request::Lenses` over the IPC socket, only for programs that are the `jelly-shell` binary (`is_jelly_app`) | an outside app can only ask for glass behind its whole window (KDE's blur protocol) |
| Glass and frames | lenses go over a socket, the window's picture over Wayland | nothing ties the two to the same frame |
| Tone, accent, look | `State` over the IPC socket, which also lists every window's title | an app should not need that to know it is dark. The desktop portal's `Settings` is answered by the GTK portal, not Jelly, and has no accent |
| Being seen | `State.unseen` with the window list; `xdg_toplevel` `suspended` for windows not drawn | an app needs one answer, and `suspended` follows placement only: a locked or dark screen is not covered |

What helps: `ui.rs` and `theme.rs` depend only on each other, `jelly-core` and GPUI. GPUI 0.3.0 hands out its `wl_surface` and `wl_display`, and already follows `suspended`.

## The three layers

| Layer | What | Who can use it |
|---|---|---|
| **1. The desktop's doors** | a Wayland protocol for glass, the portal for tone and accent, `suspended` for being seen | any toolkit: GTK, Qt, Electron |
| **2. `jelly-ui`** | a Rust crate on GPUI: parts, page patterns, theme, the app's window | people writing apps in Rust |
| **3. The app kit** | a template, the gallery, a guide, a checker | contributors, on their first day |

Layer 1 does not know about layer 2. If GPUI is ever replaced, layer 1 stays.

## Layer 1: the desktop's doors

### Glass: `jelly_glass_v1`

An app says **what** a place is. Jelly decides **how** it looks. There is no blur, tint or refraction in the protocol, so the look can change without any app changing.

- **`jelly_glass_manager_v1`**: `get_glass(surface)`. Event `drawn(yes/no)`: whether the look draws glass at all. With no, the app draws its flat shape (Solid, Minimal).
- **`jelly_glass_v1`**, one per surface: `create_region()`, and `pour_from(region)` on a popup: it grows out of that region of its parent and goes back into it. The popup covers the region, and the event `region_at(x, y)` says where it lies on the popup, whichever way the compositor turned or slid that, so the app can draw the button's face there again. A popup with a glass object and no region has glass that grows out of its anchor.
- **`jelly_glass_region_v1`**, one per piece of glass. Everything on it takes effect with the surface's next `commit`, so glass and picture always change in the same frame.

| Request | Meaning | Replaces in `Request::Lenses` |
|---|---|---|
| `set_place(x, y, w, h)` | where, in the surface's coordinates | `lenses` |
| `set_radius(r)` | corner; unset is a capsule | `radius` |
| `set_material(control, panel)` | what it is for | `material` |
| `set_shown(0..1)` | fading with the control | `shown` |
| `set_press(0..1)`, `set_turn(angle)` | pressed, turned (a dial) | `glow`, `tilt` |
| `set_pull(x, y)` | drawn out by a hand | `pull` |
| the region itself, as it moves | where a closing menu goes back to | `home` |

Rules in the compositor:

- An app reaches its **own surfaces only**: Wayland already guarantees it. So there is no list of trusted programs.
- Glass is cut to the surface. At most 64 regions a surface, today's limit; more are ignored, not an error. A size that is not positive is a protocol error.
- Regions of a window that is not drawn cost nothing. A surface that is destroyed takes its glass with it.
- The version only grows. A request is never removed or changed within `v1`.

**Out of the island.** Every window that floats opens out of the island and closes back into it, whoever made it, with or without the glass protocol. A tiled window opens in its tile. There is no exception for Jelly's own: in step 6 `grows` in `island.rs` becomes `self.desktop.floating(id)` alone, so Files put in a tile opens as any tiled window does. As now, a window that opens fullscreen is there at once, reduced motion fades in place, and Minimal has no motion.

### Tone, accent and look: the portal

Jelly's shell answers `org.freedesktop.impl.portal.Settings`:

- `org.freedesktop.appearance`: `color-scheme`, `accent-color`, `contrast`. Every modern toolkit reads these, so GTK, Qt and browser apps follow Jelly too.
- `org.jelly.appearance`: `look` (`s`: `liquid`, `solid`, `minimal`), `font` (`s`, empty is Jelly's own), `text-size` (`s`: `smaller`, `default`, `larger`), `spacing` (`s`: `compact`, `comfortable`), `motion` (`d`, above 1 quicker), `reduced-motion` (`b`), `card-clear` (`d`, 0 solid to 1 clear). `jelly-ui` reads these.

`jelly-portals.conf` keeps `gtk` behind `jelly` for this one interface, so what GTK apps read from it today still answers. Proved in step 0: where both have a key, the first named wins.

### Being seen: `suspended`

`suspended` is also set while the session is locked or the screens are off. An app then has one answer to law 1, and it is the standard one.

### Not a door

The IPC socket (`jelly msg`) stays for the shell and the user's scripts. It can run commands and list windows. No app is asked to use it, and `jelly-ui` never does.

## Layer 2: `jelly-ui`

One crate, `shell/jelly-ui/`, in the shell's workspace, because GPUI needs a newer Rust than the compositor. It re-exports the GPUI it was built with (`jelly_ui::gpui`), so an app never has to match versions by hand.

```rust
use jelly_ui::prelude::*;

fn main() {
    App::new("org.example.Notes").window("Notes", |cx| cx.new(Notes::new)).run()
}
```

`App` does what `shell/reel/src/app.rs` does by hand today: the window with glass behind it, the font, tone and accent as they change, the glass regions, one copy at a time, opening files in the copy that runs, and quitting with the last window. On another desktop it does the same with flat parts.

### Parts are closed

A part is a type of its own, not a `Div`. It offers what may differ and nothing else: no `.bg()`, `.h()` or `.rounded()`. Every part has, without being asked: both tones, the three looks, hover, press, disabled, the keys' ring, a name for screen readers, and a tooltip where it has no words.

| Part | Variants | Takes over |
|---|---|---|
| `Button` | `new`, `primary`, `danger`, `icon`; `.size(Small, Regular, Large)`; `.on_glass()` | `button`, `primary_button`, `round_button`, `lens_button`, `bare_glyph`, `word_capsule`, and the hand-made ones in the bar, Settings, Files and screenshots |
| `Link` | | "Sound ›" in Settings |
| `Switch`, `Slider`, `Dial`, `Choice`, `Tabs` | as now | the same names |
| `PopUp` | | `choice` with more than three words, the capsules in Files' chooser |
| `Menu` | from a button, from the pointer; ticks, keys, submenus, disabled lines | `popover`, `pick`, the bar's tray menu |
| `Field` | `text`, `search`, `password` | `typing_field`, `search_field`, `search_field_at`, `field_words`, `caret` |
| `Row`, `List`, `Section`, `Card`, `Tile` | `Row::hero`, `Row::pick` | `row`, `hero_row`, `pick_row`, `list`, `section`, `card`, `tile` |
| `Sidebar` | items, headings, the glass marker | `sidebar`, `sidebar_pick`, `sidebar_item`, `sidebar_marker` |
| `Meter`, `Progress`, `BigValue`, `Chip`, `IconTile` | `Progress::ring`, `Progress::bar` | `meter`, `music_meter`, `progress_ring`, `big_value`, `chip`, `icon_tile` |
| `Pressable` | `Flush`, `Bare` | `jelly`, `raised`, `lifted`, `ring`, `tipped` used by hand |

`Pressable` is the one way to make something the table does not have: an emoji, a workspace's dot, a wallpaper. It takes an id, a name and any content, and brings the press, the ring and the role. So a one-off still behaves like the rest.

### Icons

One set, Phosphor, in `jelly_ui::icons`, open to every app. Files' own set (`files/icons.rs`, `glyph`) joins it in step 1, and what is there twice goes. One meaning has one icon in all of Jelly. A missing one is added from Phosphor to the set, never drawn in a screen. A part takes an icon from the set, at the part's own size and colour.

### Patterns

Two apps can use the same buttons and still feel different. These settle how a window is put together:

- `AppWindow`: the title, a toolbar, an optional sidebar, the content.
- `Page`: a title and sections, as in Settings.
- `Dialog`: a head, the content, the actions, in one order. Pours out of what opened it.
- `Empty`, `Loading`, `Trouble`: a picture, one line, one action.

### Tokens

Named for their purpose; the values stay those of `theme.rs` and [design.md](design.md). An app sees `Size::Regular`, `Space::Row`, `Text::Caption`, `Colour::Quiet`, never a number.

Heights: Small 28, Regular 40, Large 44. The odd ones there now go to the nearest: 24 px (Files' progress), 32 px (Settings' details) and 34 px (tab beads) become 28 or 40, looked at one by one.

### What it promises

- `0.x` until every app of Jelly's has run on it for a month. Then `1.0`, and what breaks an app waits for `2.0`.
- A part that goes is marked deprecated for one minor version first, with what to use instead.
- Apps take it from this repository by git tag at first; crates.io when it is `1.0`. That needs `jelly-core` published, or the few things `jelly-ui` takes from it moved.

## Layer 3: the app kit

- **`examples/hello`**: a whole app in one short file, with its `.desktop` entry and icon. Copy it, rename it, run it.
- **The gallery** as a program anyone can start, `jelly-gallery`: every part, every state, with the code beside it.
- **`docs/apps.md`** rewritten for outsiders: a window in five minutes, then files, media, notices, and the rules in one page.
- **A checker**, `jelly-gallery --check <program>`: starts the app out of sight, in a Jelly and on a bus of its own, and says what is missing: a window, drawing while nothing happens, keys, the light tone, work while hidden. Names on controls are not looked at yet.

What it found first: Tab does nothing in `hello`, the gallery or Reel. A part shows the keys' ring when told `.focused(true)`, but each app has to keep where the keys are by itself, as Settings does. The parts should do that before outsiders are asked to.

## How it stays consistent

1. **The type system**: a closed part cannot be bent.
2. **`dev/check`**: outside `jelly-ui`, an added `.cursor_pointer()`, or a number typed into a radius, text size or height, is refused. `// one-off: <why>` lets one through, and `dev/check sweep` lists them all. In the shell and the apps it also refuses GPUI's `img(` and the theme's glass tokens: a screen neither makes glass nor chooses which kind.
3. **One glass**: `dev/check glass` compares the glass the parts draw with the compositor's, a menu's first and last frame with its button, and the real Files and Reel. The rules are in [design.md](design.md), "One glass". `dev/check` runs it by itself for any change to `jelly-ui`, `pane.rs`, `popover.rs` or `jelly-glass`.
4. **Pictures**: `closed_parts_look_as_they_did` draws every closed part (`jelly_ui::parts`) in each tone and look and compares it with the pictures in `crates/jelly/tests/pictures/`, with a small tolerance. `JELLY_PICTURES=save` saves them again. A change to a part shows its picture in the pull request. The pictures belong to the build laptop: another GPU draws slightly differently.

## The steps

Each is a pull request or a few, lands on its own and leaves the desktop whole. The lead does 0 to 2; builders can share 5. Do them in order.

| | Step | Done when |
|---|---|---|
| 0 ✓ | **Prove it.** A throwaway program: a GPUI window that places one region through a small `jelly_glass_v1` | glass and picture move together in filmed frames; the portal answers beside GTK's. Otherwise stop and rethink layer 1 |
| 1 ✓ | **Move.** `ui.rs`, `theme.rs` and the gallery into `shell/jelly-ui/`, split by kind | the pictures are the same before and after |
| 2 ✓ | **Close.** `Button`, `Pressable`, `Menu`, `Row`, `Field`, then the rest. Picture tests. `dev/check` guards new code | every part is in the gallery; the old functions are marked deprecated |
| 3 ✓ | **Open the doors.** The protocol, the portal, `suspended`. `jelly-ui` uses them, and `Request::Lenses` where the compositor is older | an unknown program gets a glass button and a pouring menu |
| 4 ✓ | **Reel leaves the shell.** Its own crate and binary, only `jelly-ui` and the doors | Reel looks and moves the same, with no trust from its program |
| 5 ✓ | **The rest moves**: the bar, Settings, Files, screenshots, one at a time | no hand-made controls left; the deprecated functions are gone |
| 6 | **Close the private way.** `Request::Lenses` and `is_jelly_app` go, one release after step 5 | the compositor treats every app alike |
| 7 | **The app kit** | someone who has never seen Jelly's code makes an app from the guide |

Step 4 is the test of the whole idea. If Reel needs a private door, the public ones are not finished.

## Cost ledger

| | Runs when | Stops when | Budget |
|---|---|---|---|
| A glass region | its window is drawn and the region is shown | hidden, covered, locked, or the look has no glass | the same pass and `Rung` ladder as lenses now; `jelly msg perf` before and after steps 3 to 5 |
| `jelly-ui`'s listener for tone and accent | the portal says something changed | the app ends | no wakeups while nothing changes; no polling |
| The portal's `Settings` in the shell | asked, or a setting changed | idle otherwise | on the D-Bus thread, never the UI thread |
| An app in its own binary | it is open | closed | GPUI is linked into each: size on disk and memory of Reel measured in step 4 |

GPU time was already over the 3 ms budget on the owner's laptop when last read (p95 4.1 to 6.3 ms). More apps with glass make that matter more: its cause is found before step 3 lands.

What was found: the work is not heavier than planned, the GPU is slower while it does it. In [proof-results.md](proof-results.md) the same frame takes two to four times as long at 165 Hz as flat out (a launcher at full glass: p95 4.30 ms against 1.13 ms), because the Intel GPU lowers its clock between frames. The live session reads p50 3.7 to 4.2 ms and p95 6.5 ms, which fits. So the 3 ms budget cannot be met at that pace by the numbers `jelly msg perf` gives; whether to measure against the clock or to change the budget is the owner's to say.

## States

- **Another desktop**: no protocol, so flat parts; the portal still gives tone and accent. The app works.
- **An older Jelly**: the same, or `Request::Lenses` for Jelly's own until step 6.
- **The compositor restarts, or the shell reloads**: an app that lives on asks for its glass again. The portal sends nothing while the shell reloads, so an app that runs keeps the last tone. One that starts in that moment reads GTK's, so the shell sends `SettingChanged` for every key once it is back.
- **An app that floods**: 64 regions a surface, changed at most once a commit.
- **Reduced motion, larger text, a keyboard only, two monitors at different scales**: the parts' job, tested once in the gallery and not per app.

## Risks

- **GPUI moves.** It is pinned to an exact version, and an update can break apps built on it. The re-export, and parts that hide GPUI's types where they can, soften this. They do not remove it.
- **Looks shift by a few pixels** as odd sizes join the three. The owner looks at each screen in step 5.
- **It is a promise.** Once others build on this, we cannot change it on a whim. That is why it stays `0.x` until Jelly's own apps have proved it.

## Not in this

An app store, sandboxing, plugins inside the bar, widgets, bindings for other languages, moving Files and Settings out of the shell's process. Each can come later; none is needed for this.

## Decided by the owner

1. Every floating window opens out of the island and closes into it, outside apps too.
2. The crate is `jelly-ui`. `jelly_glass_v1` is the protocol's name unless step 0 finds a reason against it.
3. It starts now, before the next app.

## Step 0: what it showed

Done on 2026-12-27, on the owner's laptop, in sessions without a display. The code is on the branch `proof/jelly-glass` (b134411), which is not merged: `crates/jelly/src/regions.rs`, `spikes/glass`, `spikes/portal`.

**Question 1: can a GPUI window place glass over Wayland, in step with its picture? Yes.**

A program with no link to `jelly-shell` drew a bar and placed a region under it, both moving up to 23 px a frame. In 80 pictures the two never came apart by a pixel, with GPUI on Vulkan and on OpenGL. The same program with its region one frame late came apart by up to 23 px either way, so the film does catch a miss.

What step 3 takes from it:

- **Set the region while painting** (in a `canvas`). GPUI paints, then presents, and presenting is what commits the surface. No change to GPUI is needed.
- **Keep the `Connection` made from GPUI's display** for as long as the window. Once it is dropped, requests on its objects vanish without an error.
- `Cacheable` state, as in `blur.rs`, is enough on the compositor's side, and the regions join the lenses `add_window` already draws.
- A window with a region cannot go to the display directly, as with lenses now.

Not covered: **NVIDIA**. Its driver presents in its own way, and the laptop's card was not available to programs that day (`nvidia-smi`: no devices). Run `film_of_a_region` on it before step 3 lands. Popups, two monitors and scaled monitors were not tried either.

**Question 2: can Jelly and GTK both answer the `Settings` portal? Yes.**

With `org.freedesktop.impl.portal.Settings=jelly;gtk` and xdg-desktop-portal 1.22.2, on a bus of its own:

- `ReadAll` has Jelly's `color-scheme`, `accent-color` and `org.jelly.appearance`, and all of GTK's `org.gnome.*`. GTK said dark, Jelly's stand-in said light: Jelly's won, in `ReadAll` and in `ReadOne`.
- A `SettingChanged` from Jelly's side reaches apps.
- With Jelly's side gone, reads answer at once with GTK's values. When it returns, or starts after the portal, its values are back without a restart, but nobody is told: the shell has to send `SettingChanged` itself.
- `jelly.portal` has to list `Settings` too, not only `jelly-portals.conf`.
