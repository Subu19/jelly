# jelly-ui: one toolkit for Jelly and for everyone's apps

**Status: approved by the owner on 2026-12-27. Nothing here is built yet; work starts at [step 0](#start-here-step-0).** Tick a step in the table below in the pull request that finishes it.

Anyone should be able to write an app that looks, moves and behaves like Jelly's own, without living in this repository and without asking for anything special. Apps built from the standard parts get the glass for free, and get the next look for free too.

One rule decides everything below: **Jelly's own apps use the same doors as everyone's.** If Files needs a private trick, an outside app can never match it.

## Where we are

| | Today | Why it is in the way |
|---|---|---|
| Parts | `shell/src/ui.rs`, one file inside the shell's program | an app must live in this repository and ship in `jelly-shell` |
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
- **`jelly_glass_v1`**, one per surface: `create_region()`, and `pour_from(region)` on a popup: it grows out of that region of its parent and goes back into it.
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
- `org.jelly.appearance`: look, font, text size, spacing, motion, reduced motion. `jelly-ui` reads these.

`jelly-portals.conf` keeps `gtk` behind `jelly` for this one interface, so what GTK apps read from it today still answers. To prove in step 0.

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

`App` does what `reel/app.rs` does by hand today: the window with glass behind it, the font, tone and accent as they change, the glass regions, one copy at a time, opening files in the copy that runs, and quitting with the last window. On another desktop it does the same with flat parts.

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
- **A checker**, `jelly-gallery --check <program>`: starts the app and says what is missing: names on controls, keys, both tones, still drawing while hidden.

## How it stays consistent

1. **The type system**: a closed part cannot be bent.
2. **`dev/check`**: outside `jelly-ui`, an added `.cursor_pointer()`, or a number typed into a radius, text size or height, is refused. `// one-off: <why>` lets one through, and `dev/check sweep` lists them all.
3. **Pictures**: `pictures_of_the_parts` covers every part, state, tone and look, and is compared with the saved ones, with a small tolerance. A change to a part shows its picture in the pull request. The pictures belong to the build laptop: another GPU draws slightly differently.

## The steps

Each is a pull request or a few, lands on its own and leaves the desktop whole. The lead does 0 to 2; builders can share 5. Do them in order.

| | Step | Done when |
|---|---|---|
| 0 | **Prove it.** A throwaway program: a GPUI window that places one region through a small `jelly_glass_v1` | glass and picture move together in filmed frames; the portal answers beside GTK's. Otherwise stop and rethink layer 1 |
| 1 | **Move.** `ui.rs`, `theme.rs` and the gallery into `shell/jelly-ui/`, split by kind | the pictures are the same before and after |
| 2 | **Close.** `Button`, `Pressable`, `Menu`, `Row`, `Field`, then the rest. Picture tests. `dev/check` guards new code | every part is in the gallery; the old functions are marked deprecated |
| 3 | **Open the doors.** The protocol, the portal, `suspended`. `jelly-ui` uses them, and `Request::Lenses` where the compositor is older | an unknown program gets a glass button and a pouring menu |
| 4 | **Reel leaves the shell.** Its own crate and binary, only `jelly-ui` and the doors | Reel looks and moves the same, with no trust from its program |
| 5 | **The rest moves**: the bar, Settings, Files, screenshots, one at a time | no hand-made controls left; the deprecated functions are gone |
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

## States

- **Another desktop**: no protocol, so flat parts; the portal still gives tone and accent. The app works.
- **An older Jelly**: the same, or `Request::Lenses` for Jelly's own until step 6.
- **The compositor restarts, or the shell reloads**: an app that lives on asks for its glass again. The portal goes quiet while the shell reloads and the app keeps the last tone.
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

## Start here: step 0

A throwaway proof, on a branch that is **not merged**. It answers two questions, and the answers go into this page in a small pull request of their own.

**Question 1: can a GPUI window place glass over Wayland, in step with its picture?**

- Compositor: a global with one request path, `get_glass(surface)`, `create_region`, `set_place`. `crates/jelly/src/blur.rs` is the pattern to copy: a small protocol whose state is `Cacheable`, so it lands with the surface's commit. Draw the region where `add_window` in `crates/jelly/src/scene.rs` draws a window's lenses.
- Client: a program of its own, not a link to `jelly-shell`, so nothing trusts it. One GPUI window with one square that moves. GPUI's `Window` gives raw window and display handles (`HasWindowHandle`, `HasDisplayHandle`); its Linux backend uses the system's libwayland (`client_system`), so `wayland-client` can join the same connection with `Backend::from_foreign_display`. Keep an event queue of its own.
- GPUI commits the surface itself. The region has to be set before that commit, in the frame that draws the square. This is the part most likely to fail: check it first.
- Proof: a headless session with `--manual-time`, a picture every 20 ms, the drawn square and the glass in the same place in each. `pictures_of_growing` in `crates/jelly/tests/session.rs` shows how to step and take pictures. Look at the pictures.

**Question 2: can Jelly and GTK both answer the `Settings` portal?**

- Set `org.freedesktop.impl.portal.Settings=jelly;gtk` in a test copy of `jelly-portals.conf`, with a small stand-in for Jelly's side.
- Proof: `ReadAll` on `org.freedesktop.portal.Settings` returns Jelly's `color-scheme` and `accent-color`, and still GTK's `org.gnome.desktop.interface`.

**If either fails**, stop, write down what happened here, and ask the owner before step 1. Step 1 does not depend on the answers, but steps 3 and 4 do.
