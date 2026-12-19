# Jelly design rules

Every surface in Jelly follows these. Mockups live in `docs/design/mockups/` (open the `.html` in a browser, or look at the `.png`). Tokens live in `shell/src/theme.rs` and `crates/jelly-core/src/theme.rs`; this page says how to use them.

## The idea

One island, and everything grows out of it. Glass is only for what floats; content sits on calm, solid surfaces. Show the thing itself, not a sentence about it.

## 1. Layers and materials

From the bottom up: wallpaper, window bodies, content cards, controls, the island.

Glass comes in named materials, picked by what the thing is for (`pane::style` in `crates/jelly/src/pane.rs`, numbers in `GlassStyle::lens/panel/window` in `crates/jelly-glass/src/lib.rs`):

| Material | Used for | Face | Rim |
|---|---|---|---|
| **Lens** | the island pill, the centre blob, workspace and status chips | lightly frosted (blur 6), dark tint 22%, range 0.03–0.55, so the clock stays ≥7:1 | clearer rim (35% of the face's blur), strongest bend (48 px over a 36 px bevel), prism rim (iris 0.85) |
| **Panel** | launcher, quick menus, notices, key list and hints, lock screen, knobs | frosted (blur 18), dark tint 40%, range 0.02–0.58, so white text stays ≥4.5:1 | clear (3% of the face's blur) and stays clear over the bend: 50 px over a 34 px bevel, dispersion 0.25, prism rim |
| **Window** | behind Settings, Files, dialogs and apps that ask for blur | frosted (blur 14), tint 24%; the shell darkens the body further (about 72%) so its colour still comes through | gentle bend (14 px over 18 px), hairline rim, no shadow (the frame draws it) |
| **Solid content** | cards, rows of words | near-solid `#202329` at about 92%; long text never sits on clear glass | none |

The island is one piece of glass: it is a Lens and frosts into a Panel as a panel or notice pours out of it, and back.
The bevel fits each piece: a small drop gets a smaller curve than the launcher it is fused with.
Inside a shell window, sidebars and toolbars imitate the Panel rim (lit on top, faint on the sides) in the shell's own drawing.

Rules:
- No glass on glass. What sits on glass uses a fill (`rgba(255,255,255,.07)`), not more glass.
- Group with layout and cards, not borders. A card has a fill and no border; rows inside it are split by a 1 px rule at 6% white.
- Only the Liquid look bends the light. Solid and Minimal draw the same shapes, flat.

## 2. Everything comes from the island

- Panels, Settings, Files, dialogs, alerts and the launcher all grow out of the pill and shrink back into it. Nothing just appears in the middle of the screen.
- One at a time: opening another one morphs the open one into it; it doesn't stack a second one on top. The only exception is an alert raised by something already open.
- An app's own windows are not ours: they tile as usual. This applies to everything the shell draws.
- With the island in centre mode, things grow out of the centre blob, and one of its drops can carry a notice up (as notices do now).

## 3. Motion

| What | How |
|---|---|
| Open, grow out of the island | spring, 0.45 s, bounce 0.25 |
| Close, shrink back | spring, 0.3 s, bounce 0 |
| Content fading in | 0.2 s, after the shape is mostly there (about 45%) |
| Hover, press | 0.12 s |
| Wobble | only the glass outline wobbles, never text or icons |

- Every motion can be interrupted and reversed from where it is.
- Reduce motion: shapes snap into place, content still fades.
- No bounce on content, no elastic easing on anything but the glass.

## 4. Layout

- **Settings-style windows:** glass sidebar on the left (236 px), content on the right with a page title, then sections. Each section is a small heading and one card.
- **Rows:** 52 px tall (64 with a slider). Title at the left, with an optional one-line explanation under it. One control at the right end: a switch, a value, a button or a chevron. A row that opens something ends in a chevron.
- **Hero row:** a page about one thing (Wi-Fi, Bluetooth) starts with a big row, a 44 px icon tile, its name, its state in words ("Connected to Home") and the main switch.
- **Show, don't describe.** Choices you can picture are pictures: looks as small previews, wallpapers as thumbnails, outputs as tiles, signal as bars, levels as meters. Sliders say what their ends mean ("Calm, Wobbly"), not a raw number.
- **Empty states** say what to do: "No speakers found. Plug in headphones or turn on Bluetooth", never a bare "No output found".
- No keyboard hint footer: keyboard use is still fully supported, just not written along the bottom.

## 5. Shapes

- Corners nest: the inner radius is the outer radius minus the gap (`theme::nested`). Window 26, sidebar 18, card 14, row highlight 10.
- Buttons, switches, search fields and chips are capsules.
- Icon tiles are rounded squares, 24 px in the sidebar and 32 to 44 px in hero rows.

## 6. Type

Inter (the system sans) throughout.

| Use | Size | Weight | Colour |
|---|---|---|---|
| Page title | 24 | semibold | ink |
| Hero row | 16 | semibold | ink |
| Section heading | 13 | semibold | `#c4cdce` |
| Row title, body | 14 | regular | ink `#ecf0ee` |
| Explanation, caption | 12 | regular | quiet `#9aa6a8` |

- Numbers that change (time, percent, timers) are tabular.
- An explanation is one line; if it needs two, the row is doing too much.
- Sentence case everywhere. No ALL CAPS labels.

## 7. Colour

- **Accent** (the user's choice, orange by default) marks the one main thing: the chosen item, switches that are on, the primary button. Never more than one accent button in view.
- **Meanings, never decoration:** red `#ff453a` for recording and danger, orange `#ff9f0a` for the microphone, blue `#0a84ff` for remote control, green for live levels.
- **Sidebar icon tiles** carry each page's colour, and that's the only place colour is used for identity.
- Never: gradients on UI, glow, neon, coloured text on coloured fills, emoji as icons, a border plus a fill on the same chip.

## 8. Icons

- One stroke set (`theme::icons`), 2 px stroke, rounded caps. Plain glyphs in rows and on the island; white on a colour tile in the sidebar and hero rows.
- An icon-only button always has a name for screen readers.

## 9. Dialogs and alerts

- A dialog grows out of the island and sits just below it, not in the middle of the screen.
- Title (semibold 16), one or two lines of explanation, at most three buttons. The main one is on the right and uses the accent; Cancel sits next to it. A destructive action is red text, never a red fill.
- Esc cancels and Return does the main action.
- Alerts are rare: if it's just information, it's a notification, not an alert.

## 10. Checklist for a new surface

- Is it glass because it floats, or solid because it holds content?
- Does it grow out of the island?
- Could a picture, tile or meter replace a sentence?
- One control per row, one accent action in view?
- Do the corners nest? Are numbers tabular? Is the empty state helpful?
