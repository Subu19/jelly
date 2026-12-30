# Jelly design rules

Every surface in Jelly follows these. Mockups live in `docs/design/mockups/` (open the `.html` in a browser, or look at the `.png`). Tokens live in `shell/jelly-ui/src/theme.rs` and `crates/jelly-core/src/theme.rs`; this page says how to use them.

## The idea

One island, and everything grows out of it. Glass is only for what floats; content sits on calm, solid surfaces. Show the thing itself, not a sentence about it.

## 1. Layers and materials

The order it is being built in, and the contract behind it, are in [glass-system.md](glass-system.md). This section is the standard; where the shell does not do it yet, that page says which step brings it.

Four layers, each with one job:

| Layer | What it is | Drawn as |
|---|---|---|
| **Body** | the window | Window glass plus smoke |
| **Rests** | content: cards, tiles, lists, the preview pane, the tracks of sliders and switches, fields inside content | one flat fill, no rim, no shadow. Never glass |
| **Floats** | what you press or navigate with: round buttons, toolbar capsules (back and forward, view switch, search, tabs), chips, capsule buttons, the sidebar | real glass at rest |
| **Pours** | what comes and goes: menus, popovers, dialogs, notices, panels | Panel glass that pours out of what opened it and goes back into it, joined by a neck. Nothing just appears |

What looks like glass is glass. Solid and Minimal draw the same shapes flat.

**One glass.** These rules are for every screen and every app, and each has a check: `dev/check` refuses the code, `dev/check glass` looks at the pictures.

1. **A button has one glass.** A screen names the action (`Button`, `Choice`, `PopUp`), never the glass: there is no real and fake to choose from. The part takes a Control lens wherever the compositor lays lenses. Where it cannot (a dialog on its own surface, the island) the part draws the same glass by hand, and `drawn_glass_looks_like_the_real_one` compares the two in both tones. Change one, and measure the other again.
2. **A menu is its button.** Its first frame and its last are the button at rest, glyph, glass and shadow. No disc is left, nothing snaps (`a_menu_starts_and_ends_as_its_button`). It is so in every app, and under every kind of button.
3. **Clear, not grey.** Glass shows what is behind it. Legibility comes from frost and the solid cards on it, not from a darker tint. A change to a material's numbers in `pane::style` needs the owner to have seen it on a real screen first.
4. **A picture keeps to its box.** `ui::picture`, never GPUI's `img`: that one grows to a tall picture's height and covers what is under it (`files_tall_pictures_keep_to_their_squares…`).
5. **What is drawn over controls says so.** Lenses lie over what the window draws, so a tooltip or a dragged picture puts out the ones under it with `ui::over_lenses`.
6. **White on white has an edge.** A knob or bead takes `knob_shadows` or `bead_shadows`, and is looked at in the light tone too.
7. **Fix the part, not the screen.** A mismatch seen on one screen is looked for on all of them, and fixed in `jelly-ui` or the compositor.

Glass comes in named materials, picked by what the thing is for (`pane::style` in `crates/jelly/src/pane.rs`, numbers in `GlassStyle::lens/panel/window` in `crates/jelly-glass/src/lib.rs`). There is no new material: Window for bodies, Control for small floats, Panel for the sidebar and everything that pours, Lens for the bar.

| Material | Used for | Face | Rim |
|---|---|---|---|
| **Lens** | the island pill, the centre blob, workspace and status chips | lightly frosted (blur 6), dark tint 22%, range 0.03–0.55, so the clock stays ≥7:1 | clearer rim (35% of the face's blur), strongest bend (48 px over a 36 px bevel), prism rim (iris 0.85) |
| **Panel** | launcher, quick menus, popovers, notices, dialogs, sidebars, key list and hints, lock screen, knobs | frosted (blur 18), dark tint 40%, range 0.02–0.58, so white text stays ≥4.5:1 | clear (3% of the face's blur) and stays clear over the bend: 50 px over a 34 px bevel, dispersion 0.25, prism rim |
| **Window** | behind Settings, Files, dialogs and apps that ask for blur | frosted (blur 14), tint 24%; the shell darkens the body further (about 72%) so its colour still comes through | gentle bend (14 px over 18 px), hairline rim, no shadow (the frame draws it) |
| **Control** | small floats; a switch's knob, a slider's bead and a chosen pill while touched or moving | clear: blur 0.3, white tint 5–10%, full range, so the track under it shows, bent | bend fitted to a thumb (14 px over 9 px), prism rim, small shadow. A piece more than twice as wide as tall lies over words or a row's icon and bends its rim alone (4 px over 2.5 px from three times on), so nothing shows twice at its ends |
| **Solid content** | cards, rows of words | near-solid `#202329` at about 92%; long text never sits on clear glass. The user may slide cards from solid to clear (`ui.card_clear`, 0 to 1; an old `cards = "frosted"` reads as 0.6): the fill mixes toward white at 7% dark, white at 45% light, over the window's frost | none |

The island is one piece of glass: it is a Lens and frosts into a Panel as a panel or notice pours out of it, and back.
The bevel fits each piece: a small drop gets a smaller curve than the launcher it is fused with.

A switch's knob, a slider's bead and a chosen pill are white at rest and turn to a lens while touched or moving.

**Glass over a moving picture.** Panel glass lies behind what a window draws, so its words stay sharp; a picture the window drew itself would hide it. So a film is not drawn by the window: it is a surface of its own under it (`ui::film`), and the glass goes between the two. Everything that floats over a film (Reel's controls, its title, a notice) is then the same Panel as a menu, and on Solid and Minimal the flat fill. What sits on that pane is bare glyphs, never glass on glass.

A film fills its window to the edges. No padding, no corner of its own, no second rim: the window's edge is the only one, and what the film leaves over is black.

The user can tune the glass in Settings › Appearance › Glass (Liquid only; `[glass]` in the config). The knobs never change one material alone: each is a multiple applied to every material in `pane::style`, so a Lens stays clearer than a Panel and a Panel than a Window, whatever the setting. At their defaults (1.0, milk 0.5, neutral) every material is exactly as in the table.

| Knob | Range | What it scales |
|---|---|---|
| `clarity` (shown as **Frost**, Sharp to Soft: the slider runs the other way, the file keeps clarity) | 0.5 (frosted) – 2.0 (clear) | blur: ÷ clarity on the frosted side; on the clear side down to 60% of a material's frost in dark, 75% in light, at the end of the slider, so words keep their contrast. Tint strength a little with it |
| `bend` | 0.25 (flat, still glass) – 1.5 (strong) | refraction and bevel width |
| `shine` | 0 – 1.5 | rim light, dispersion and the prism rim |
| `milk` (shown as **Tint**, Clear to Milky) | 0 – 1, default 0.5 | the strength (alpha) of every material's tint: × 2·milk, so 0.5 changes nothing |
| `tint` (shown as **Colour**) | neutral, accent, warm | moves the tint's colour 25% toward the accent or a warm white; its strength stays |

Rules:
- No glass on glass. What sits on glass uses a fill (`theme::lit`, `theme::well`), not more glass.
- Group with layout and cards, not borders. A card has a fill and no border; rows inside it are split by a 1 px rule (`theme::rule`).
- Only the Liquid look bends the light. Solid and Minimal draw the same shapes, flat.

## 2. Everything comes from the island

- Panels, Settings, Files, dialogs, alerts and the launcher all grow out of the pill and shrink back into it. Nothing just appears in the middle of the screen.
- The shell's own windows (Settings, Files, the gallery) and every window that floats (dialogs, pickers, anything floated by a rule or by hand) grow down out of the island as glass merged with it, their content fading in once the shape is mostly there, and on close shrink back up into it as the same round, rippling glass the launcher is, with no edge or shadow of their own on the way. They end at their normal place and size; only the way there changes. With reduced motion they fade where they are.
- The blobs beside the pill are origins too: the quick panels (Wi-Fi, Bluetooth, Sound, Power, Notices) pour out of the status icons and go back into them; the tray's drop pours out of the tray. A panel belongs to the blob whose right edge it hangs under.
- One at a time: opening another one morphs the open one into it; it doesn't stack a second one on top. The only exception is an alert raised by something already open.
- An app's tiled and full screen windows open and close as usual. Menus get glass only in the shell's own windows.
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
- The user's motion (Settings › Appearance › Customise, `[ui] motion` 0.5 calm – 2 snappy) divides every spring's response, in the compositor and the shell alike (`spring::set_motion`). `reduce_motion = true` makes every `SpringRect` jump while fades still play, takes the wobble away, and opens and closes windows in place instead of out of the island.
- No bounce on content, no elastic easing on anything but the glass.
- Every pressable part moves the same way (`Button`, `Pressable`): floating glass swells under the pointer and under a press, leaning a few pixels after the pointer; what sits flush in a card or list (rows, lines, sidebar items) keeps its shape and only fades lit and pressed. Nothing stretches after a drag.
- A tap plays a whole press: it never lets go before it shows.

## 4. Layout

- **Settings-style windows:** glass sidebar on the left (236 px), content on the right with a page title, then sections. Each section is a small heading and one card.
- **Rows:** 52 px tall (64 with a slider). Title at the left, with an optional one-line explanation under it. One control at the right end: a switch, a value, a button or a chevron. A row that opens something ends in a chevron.
- **Hero row:** a page about one thing (Wi-Fi, Bluetooth) starts with a big row, a 44 px icon tile, its name, its state in words ("Connected to Home") and the main switch.
- **Show, don't describe.** Choices you can picture are pictures: looks as small previews, wallpapers as thumbnails, outputs as tiles, signal as bars, levels as meters. Sliders say what their ends mean ("Calm, Wobbly"), not a raw number.
- **Empty states** say what to do: "No speakers found. Plug in headphones or turn on Bluetooth", never a bare "No output found".
- No keyboard hint footer: keyboard use is still fully supported, just not written along the bottom.

## 5. Shapes

One shape scale. No radius and no control's height is typed as a number outside `theme.rs`.

- Corners nest: the inner radius is the outer radius minus the gap (`theme::nested`). Window 26, sidebar 18 (`SIDEBAR_RADIUS`), card 14 (`CARD_RADIUS`), bento tile 22 (`TILE_RADIUS`), row highlight 10 (`ROW_HIGHLIGHT_RADIUS`). App windows still get the compositor's `corners` (14 by default).
- Controls are capsules: buttons, switches, search fields and chips. 40 high in a toolbar (`CONTROL`), 32 inline (`INLINE`); a field is 36 (`FIELD_HEIGHT`).
- Icon tiles are rounded squares, 24 px in the sidebar and 32 to 44 px in hero rows.

One motion: `Blob` and `Spring` from `jelly-core` with the tunings that exist. A part swells under the pointer, squashes when pressed, pours and flows back. No part has timing numbers of its own.

## 6. Type

Inter (the system sans) throughout.

| Use | Size | Weight | Colour |
|---|---|---|---|
| Big value | 38 or 64 (`DISPLAY`, `HUGE`) | medium, tabular | ink |
| Page title | 26 (`TITLE`) | bold | ink |
| Hero row | 16 (`HERO`) | semibold | ink |
| Section heading | 13 | semibold | `#c4cdce` |
| Row title, body | 14 | regular | ink `#ecf0ee` |
| Explanation, caption | 12 | regular | quiet `#9aa6a8` |

- Numbers that change (time, percent, timers) are tabular.
- Sizes go through `theme::tx(BODY)`, never `px(BODY)`: the user's text size (`[ui] text`: smaller 0.92, default 1, larger 1.1) scales the whole scale together, rounded to whole pixels. The font is Inter, or the user's `[ui] font` when it is installed.
- An explanation is one line; if it needs two, the row is doing too much.
- Sentence case everywhere. No ALL CAPS labels.

## 7. Colour

One meaning per colour:

- **Where you are** (sidebar item, tab, view switch): a neutral white pill.
- **What you selected** (files, rows, picks): the accent as a tinted fill (`theme::chosen`). No outlines. In the icon grid the picture stands on a quiet plate and the accent is behind the name alone: a large amber tint over dark glass is mud. The keys' ring shows only once the keys are used.
- **Solid accent** only for the primary button, a switch that is on, a slider's fill and progress. Never more than one accent button in view. The accent is the user's choice, amber `#f2a65a` by default.
- **Meanings, never decoration:** red `#ff453a` for recording and danger, orange `#ff9f0a` for the microphone, blue `#0a84ff` for remote control, green `#34c759` for live levels (`theme::recording/microphone/remote/live`).
- **Jelly's palette** (`theme::PALETTE`): amber `#f2a65a`, rose `#ef6f8a`, lilac `#a98bf0`, sky `#5aa9f2`, mint `#52c7b0`, leaf `#7cc46a`, honey `#e3bd4e`, slate `#8b96a3`. The accents to choose from, and the pages' colours.
- **Sidebar icon tiles** carry each page's colour, and that's the only place colour is used for identity.
- Never: gradients on UI, glow, neon, coloured text on coloured fills, emoji as icons, a border plus a fill on the same chip.

Every colour and shadow is made in jelly-ui's `theme.rs` or `ui/`; `dev/check` refuses `rgb(0x` and `BoxShadow::new` in any other file of the shell.

## 8. Icons

- One set, [Phosphor Icons](https://phosphoricons.com) (MIT, licence in `shell/jelly-ui/PHOSPHOR-LICENSE`), in `theme::icons`: each a filled path on a 256 square, so `icon()` tints it. Regular weight in rows, the bar, the island and toolbars; Fill for media controls and for the glyph of a chosen item where the part can show one. Plain glyphs in rows and on the island; white on a colour tile in the sidebar and hero rows.
- **One part, one look.** What marks the chosen one of several side by side is always the glass pill of `turning`, never a fill of an app's own; a job under way is always a ring. What shows only for a while (tabs, a running job, an error) gets a picture test of its own, as nobody meets it by chance: `pictures_of_files_at_work`.
- **Files and folders** are pictures, not glyphs: `ui::file_art` and `ui::folder_art`, drawn as SVG in `shell/jelly-ui/src/art.rs` on a 128 square. No app draws its own.
  - Each kind has a shape of its own (a song is a record in its sleeve, a package a box, code a dark window, an archive a zip), so it is told apart before its name is read. The colour repeats what the shape says. Letters (`PDF`) are written only where the shape cannot say it.
  - A folder is two leaves of glass with a bright rim, and up to three of the things it holds stand between them: pictures as themselves, texts by the shape of their lines, the rest as sheets in their kind's colour. Above the front leaf they are sharp; through it the same things are seen out of focus, over a little of the folder's colour. An empty folder is empty.
  - Every folder is sky until the user gives it a colour: a colour that means nothing is noise. The places everyone has (Downloads, Music…) wear their sidebar colour and their glyph.
  - Under 36 px the same picture is drawn bold: one glyph, no fine lines.
- An icon-only button always has a name for screen readers, and the name is its tooltip (see Tooltips).

## 9. Dialogs and alerts

- A dialog grows out of the island and sits just below it, not in the middle of the screen.
- Title (semibold 16), one or two lines of explanation, at most three buttons. The main one is on the right and uses the accent; Cancel sits next to it. A destructive action is red text, never a red fill.
- Esc cancels and Return does the main action.
- Alerts are rare: if it's just information, it's a notification, not an alert.

## 10. Tone

`tone = "dark" | "light"` in the config (default dark; Settings › Appearance › Tone). The compositor reads it and tells the shell in its state, so glass and words always flip together; an older compositor that does not say means dark.

- **Dark:** as above. Ink `#ecf0ee`, quiet `#bac7c8`, cards `#202329` at 92%, window frost `#0f1113` at 50%.
- **Light:** light glass (no darkening, a pale tint, the face kept bright enough that dark words read at 4.5 : 1 or more), ink `#1b1e24`, quiet `#4f5560`, cards white at 82%, window frost `#f6f7fa` at 72%, fills and rules dark-on-light. Solid and Minimal draw a light fill.
- The lock screen stays dark in both: its clock sits on the darkened wallpaper.
- In the shell, colours are functions in `theme.rs` (`ink()`, `quiet()`, `well()`, `card_fill()`…) that read the tone when called. Call them while drawing; never keep what they return.
- Words on the accent or on a white knob or pill are always dark (`theme::on_accent()`).

**The tokens are user-scalable, never per screen.** Settings › Appearance is grouped Theme, Glass, Cards, Motion, Windows, Desktop, then text size, density and font, and one "Reset appearance" row. Each scales a token family (type, `S1`–`S6` through `theme::sp`, springs, materials) so every screen changes the same way. Defaults are Jelly as designed; `[glass]` and `[ui]` are written only once changed, and Reset takes them away whole. The island's pill and bar keep their size: the compositor shares their geometry.

## 11. Components

**Pull.** Glass held and pulled is drawn out toward the pointer and springs back with a wobble on let go. What stretches is the thing itself, never its hover light, and only when the press went down on it: a press beside a bead, on a tab bar away from its pill, or on another page of the sidebar takes hold of nothing (`ui::grabbed`). A lens (a slider's bead, a switch's knob, the dial's bead, a tab bar's pill, the Settings sidebar's marker) grows a second, smaller drop joined on by a neck (`ui::drawn_out`, drawn by the compositor, `blob::pulled`). A glass button's own body reaches out on the side toward the pointer as one smooth shape, its far side staying put (`Jelly`, from `PressFrame.drawn`); nothing is drawn over it. Cards, rows and tab segments do not stretch. Reduced motion: none.

**Pop-up.** A pop-up button changes its words and width at once when chosen from, and tells the compositor where it lies now (`home` in `Lenses`), so the closing menu's glass goes back into its new shape.

**Sidebar.** `sidebar_pick` items under one `sidebar_marker`: the chosen page's glass slides between them. It takes its row's four edges.

**Heights.** Every part that is pressed or typed into has one of three: small 28 px (`theme::SMALL`: a notice's words), default 40 px (`theme::CONTROL`: buttons, choices, tabs, search fields, capsules) and large 44 px (`theme::CONTROL_LARGE`: a field the keys type into now, a window's tab bar). A variant is a size from this list, never a number of its own.

The parts every screen is built from live in `shell/jelly-ui/src/ui/`; `JELLY_TEST_GALLERY` shows them all in either tone (pictures: `pictures_of_the_parts` in the session tests). A screen draws no part of its own: it uses one of these, or adds one here. Each follows the tone, takes the accent from `theme::accent()`, is lit under the pointer and pressed under a click, shows the keys' place when told (`.focused(true)`, or `ui::Group` round several), and names itself for screen readers. Controls report back through `cx.listener`-shaped callbacks.

**New code uses the closed parts.** Each is a type that offers what may differ and nothing else; `JELLY_TEST_GALLERY=parts` shows them all, and `dev/check` refuses hand-made ones.

| Closed part | Use for |
|---|---|
| `Button::new`, `::primary`, `::danger`, `::icon` `.size .on_glass .chosen .disabled .focused .tip .key .menu .on_click .on_right_click` | an action: plain, the one main one, one that cannot be undone (red words, never a red fill), a glyph |
| `Link::new` | words that lead elsewhere: "Sound ›" |
| `Menu::new([MenuItem::new, ::more])` `.key .ticked .disabled .parted` | what is behind a button (`Button::menu`) or a right-click (`Menu::open`); a level below opens in the same place, with a way back. More than about seven lines are in groups, `.parted()` the first of each: a thin line over it. What is rarely used goes a level below |
| `PopUp::new` | one of several, where they do not fit side by side |
| `Field::text`, `::search`, `::password` `.value .caret .icon .size` | words the user types |
| `Row::new`, `::hero`, `::pick`, `List`, `Section`, `Card` | a page's content |
| `Sidebar` `.top .heading .item`, `SidebarItem` | a window's places; the marker comes with it |
| `Meter::level`, `::music`, `Progress::ring`, `::bar`, `BigValue`, `Chip`, `IconTile` | what is shown, not pressed |
| `page_tabs(id, names, chosen)` `.on_change .on_close .each` | what a window has open (Files' folders), across its width: the capsule and glass pill of `tabs`, the cross on the one in use and on the one under the pointer |
| `Working::new(done, title)` `.detail .paused .narrow .button` | a job under way, in any app: a ring, two short lines and its buttons, always as wide so it holds still. Shown only once the work has taken 0.4 s; what is not known yet turns, it is never given a made-up part |
| `Pressable::flush`, `::bare` `.corner .chosen .tip` | anything to press that has no part: an emoji, a workspace's dot |
| `switch`, `slider`, `dial`, `choice`, `tabs`, `tile` | as below |

The functions below are what the screens still use until step 5 of [jelly-ui.md](jelly-ui.md); the compiler names what replaces each.

| Part | Use for |
|---|---|
| `card()` | content: words and rows. Near solid, no border |
| `list(rows)` | a card of rows with hairlines between them |
| `section(title)` | a part of a page: small heading, then one card as its child |
| `page_title(text)` | the page's title |
| `row(id, title)` `.explain .icon .end .opens .tall .on_click .focused` | one setting: title, one line of explanation, one control at the end; 52 px, 64 with a slider |
| `hero_row(icon, colour, name, state, control)` | the first row of a page about one thing |
| `tile(id, icon, colour)` `.corner .value .title .caption .on_click` | a bento tile on an overview |
| `icon_tile(icon, colour, size)` | a page's colour: white glyph on a rounded square |
| `sidebar()`, `sidebar_item(id, icon, colour, label, chosen)` | a Settings-style sidebar and its pages; the chosen one rides a raised pill |
| `search_field(id, text, placeholder, focused)` | showing what is typed to find (the view owns the typing) |
| `switch(id, on)` `.on_toggle .name .focused` | on or off; the knob stretches as it slides |
| `slider(id, value)` `.on_change .colour .name .focused` | an amount; the bead turns to squashed glass while dragged |
| `choice(id, options, chosen)` `.on_change .focused` | one of a few side by side; the pill flows across. More than three words: a pop-up capsule that opens a popover |
| `popover(hang, width, picks, chose)` | a menu or a list of choices: its own popup surface hanging from its control, or from the pointer for a right-click; `POPOVER_RADIUS` corners. On Liquid the compositor lays Panel glass behind it and grows it out of the control, and the popover draws no card, fill or rim of its own (a second edge never fits glass that is still growing); its words come once the glass is under them; hung `Over` a button it pours out of that button as a panel does out of a blob on the bar: the button stays, glass comes on it, and the menu flows out under it joined by a neck, with the same springs. A popover goes up when its screen has no room below: hung `Under` or at a point the compositor flips it, and a poured menu pours up out of its button (the button at the foot of the popup), decided by `menu_goes_up` from the room the compositor tells the shell its window has |
| `tabs(id, [(icon, name)], chosen)` `.large` | a few places or ways of showing the same thing (Files' icons, list, columns), 40 px like the buttons beside it; `.large()` is 44 px, a window's main tab bar |
| `button(id, label)` | a plain action (Cancel); swells under the pointer and under a press, and springs back |
| `primary_button(id, label)` | the one main action in view; moves as `button` does |
| `round_button(id, icon, name)` | an action shown as an icon; moves as `button` does |
| `big_value(text, unit, size)` | the number a card is about, tabular |
| `dial(id, value, caption)` `.on_change .size` | an amount as a 270° arc (volume) |
| `meter(levels, colour, height)` | a live level, as bars |
| `pick_row(id, picture, title, explain, chosen)` | one of a list to choose from |
| `chip(text)` | a small quiet word beside something |
| `typing_field(id, icon, text, placeholder)` | a line the keys type into now |
| `dialog_head(title, explain)` | the top of a dialog |
| `music_meter(levels, colour, height)` | music playing, beside what plays |
| `progress_ring(done, size, colour)` | work under way |
| `word_capsule(id, word, fill)` | a small word to press on a notice |
| `bare_glyph(id, icon, size)` | a glyph that answers by fading |
| `glass_capsule(id, height)` | a drawn capsule in a toolbar or on a page; a float from step 3 on |
| `sketch_pill(width, height, fill)` | the Liquid pill in a little picture of the desktop |
| `tipped(el, words)`, `.key("F")` | a tooltip on a control, and the key it shows (see Tooltips) |
| `jelly(el, look, radius)` | makes anything pressable move as `button` does; `Look::Flush` for what sits in a card |
| `lifted(el, chosen)` | `raised`, laid under the content so it can fade on the springs |
| `picture(source)` | any picture: `img` that keeps to the box it is given |
| `over_lenses()` | the last child of what is drawn over controls: puts out the lenses under it |

Window roots set `.font_family(theme::font())`: Inter where installed, else a sans with real weights.

### The pointer

A drop of glass (`crates/jelly/src/cursor.rs`, `pointer.frag`). Its tip is the hotspot, on every frame, and all of it lies below and right: it never covers what is aimed at. Only the belly moves on springs: it swings behind the tip, squashes under a press and fills with the accent over a link. The kinds that work around the hotspot (text, resize, grab) are bare glyphs with no glass. Pictures: `picture_of_the_pointer` in the session tests.

### Tooltips

Every icon-only control has one: a tiny glass-faced pill of words under it.

- **Words** say what pressing does, in sentence case, in the form the control is in now: "Pause" while it plays, "Leave full screen" in full screen, "No captions found" when it is dimmed because it has nothing to show. No full stop, no "Click to".
- **Key**, when a key does the same, as a chip at the right end: "Full screen" and `F`. Typed as the key is written in the keys help (`Space`, `← →`, `[ ]`).
- **When**: after the pointer has rested on the control for 0.5 s; it goes the moment the pointer leaves, and never shows while a button is down or something is being dragged. Reduced motion or not it only fades in (0.12 s); nothing grows.
- **Where**: under the control, centred on it; above it when there is no room under (a bar at the bottom of a window); never past the window's edge, and never over the control it names.
- **Make**: `Button::icon` and the icons of `tabs` get theirs from their name, so there is nothing to add. `.key("F")` (`ui::Keyed`) adds the key; `ui::tipped(el, words)` gives one to any other control that has an id (a labelled button, a slider in a wrapper).
- A control with words of its own that say all (Cancel, Connect) has none. The tooltip is for what the pointer cannot read.

## 12. Checklist for a new surface

- Is it glass because it floats, or solid because it holds content?
- Does it follow "One glass" (section 1)? `dev/check glass` passes?
- Does it grow out of the island?
- Could a picture, tile or meter replace a sentence?
- One control per row, one accent action in view?
- Do the corners nest? Are numbers tabular? Is the empty state helpful?
- Does it cost nothing while unseen? Capture, processing, drawing and
  polling run only while the result is on screen or needed: not when
  hidden, covered by a fullscreen window, locked, asleep or switched off.
  Helper processes stop entirely; events beat polling; nothing redraws
  when nothing changed. Every saving counts.
