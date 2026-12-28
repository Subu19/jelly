# The island: one living drop

**Status: approved by the owner on 2026-12-27. [All steps](#the-steps) are built.** Refined on 2026-12-28 after the owner used it: one card at a time, and a shelf of cards ([step 8](#the-steps)). Tick a step in the table in the pull request that finishes it.

The island should feel like one drop of jelly that always fits what it holds. Nothing in it appears, vanishes or jumps: every piece moves from where it was to where it belongs. And it should earn its place: what is going on, and what you are holding, live there.

## Why it does not feel that way now

| What you see | Why, in the code |
|---|---|
| Far too wide with only the microphone's dot | `rest()` in `shell/src/pill.rs` gives **both** ends a fixed slot as soon as either holds anything: 40 px, or 50 with the dot. So a 6 px dot brings 100 px of slots and 16 px of gaps |
| Text changes at once | the clock is one string, replaced. There is no old one to leave and no new one to arrive |
| Everything blinks when one thing changes | the content fades in under a key such as `rest-Art-Meter`. A new key fades the **whole** row in from nothing, the clock too, and the old row is already gone |
| Words and glass are out of step | the shell jumps its surface to the new size and draws the final layout at once; the compositor's glass springs there after it. Two clocks for one thing |
| Each new thing needs its own code | `Going`, `ends()`, `flash`, `grown`, `opened`, the bubble and `DropView` each decide size and place by themselves. A notice is written twice: once for the pill, once for over a fullscreen window |

## Four rules

1. **It hugs.** The island is as wide as what it holds plus its padding. No slots, no reserved space, no size typed for a case.
2. **Everything has a name.** The clock's last digit, the cover, the mic's dot: each is a *part*, and a part that is there before and after a change **moves**. It never fades out and in again.
3. **One clock.** The compositor moves the glass and every part, on the same springs, in the same frame.
4. **One list.** Whatever wants to be in the island is an *activity* in one list. One rule decides what shows.

## How it moves

The shell draws the island **once per change**, already in its final layout, and says where each part is: a name and a rectangle. The compositor knows where that part was a moment ago, draws it there, and springs it to its new place. The shell sends nothing while things move.

- **Stays**: springs from its old place to its new one, from wherever it is, at the speed it has.
- **Comes**: grows from the nearest edge of the glass as the glass makes room, never before.
- **Goes**: its last picture stays behind, shrinks toward the middle and fades. The compositor already keeps pictures this way for closing panels (`Still`).
- **Changes in place** (a digit, a word, an icon): the old one lifts and fades as the new one rises under it. Only what differs: from 4:46 to 4:47, one digit moves.

Why this way and not animating in the shell: the glass and its words cannot drift apart, a slow moment in the shell never shows as a stutter, and at rest every part is exactly where the shell drew it, so clicks and sharpness are untouched. It keeps the rule from the start: the compositor owns all motion.

**Tunings.** Parts take the glass's own spring without its bounce: words never wobble. Growing 0.34 s, going back 0.22 s, as in `blob.rs`. Nothing new to tune. Parts are cut to the glass, so nothing ever pokes out of it.

**In step.** The names and the picture have to arrive together, or a change flashes. That is what the protocol in [jelly-ui.md](jelly-ui.md) step 0 is there to prove, so this waits for its answer. If it fails: the compositor holds the old picture until both are there.

## How it fits

```
 at rest              4:46
 microphone          4:46 •              the pill keeps its smallest width
 music            ▣  4:46  ıılı
 sharing          ●  4:46  12:03
 music + mic      ▣  4:46 •  ıılı
```

- **The clock is home.** It is centred when it is alone, or when both sides are about as wide as each other (within 12 px: they are then made equal). Otherwise the whole content is centred and the clock slides a little to make room.
- **The mic's dot belongs to the clock**, not to an end. It buds out beside it.
- **It knows its room**: at most the space between the workspaces and the status icons on that monitor. With too little, the least important activity gets smaller, then leaves: full, then icon, then a dot.
- **Text is measured**, never counted in letters. `notice_height` and `short(…, 40)` go.
- **Sizes come from the theme**, so larger text or tighter spacing makes a larger or tighter island by itself.

## One family

The island gets **no look of its own**. Everything in it comes from what Jelly has; what is missing is added to the shared set, never drawn in `pill.rs`.

**Icons** come from the one library, Phosphor in `theme::icons`, through `icon()`: Regular weight, Fill for media controls, `ICON_SMALL` beside the clock, `ICON` in the opened island. One meaning has one icon everywhere: the microphone here is the one in Sound.

| For | Icon | |
|---|---|---|
| Microphone, mute | `MIC`, `MIC_OFF` | there |
| Volume, brightness, charger, network, Bluetooth, keys | `SPEAKER` and `MUTED`, `SUN`, `CHARGE`, `WIFI`, `BLUETOOTH`, `KEYBOARD` | there |
| Music | `PREVIOUS`, `PLAY`, `PAUSE`, `NEXT` | there |
| Sharing, screenshot | `SCREEN`, `CROP`, `PEN` for Edit | there |
| Copying files, done, cancel | `COPY`, `CHECK`, `CLOSE` | there |
| Notices, update | `BELL`, `RESTART` | there |
| A held file, folder, picture, text, window | `FILE`, `FOLDER`, `PICTURE`, `TEXT`, `WINDOW`; its own small picture where it has one | there |
| Take off the shelf, Clear | `CLOSE`. Never `TRASH`: no file is deleted | there |
| The shelf, camera, headphones, timer | Phosphor's `tray`, `video-camera`, `headphones`, `timer` | to add |

Files keeps a second set (`files/icons.rs`, `glyph`), which repeats some of these. Step 1 of [jelly-ui.md](jelly-ui.md) joins the two into one, so an icon is there once, under one name.

**Parts** are the toolkit's: `Button` for Stop, Mute, Hold and the rest, `Slider` for scrubbing and volume, `Progress::ring`, `Meter`, `Row` in the opened island, `Pressable` for a held file. Until jelly-ui has them, the same ones in `ui.rs` (`word_capsule`, `bare_glyph`, `slider`, `progress_ring`, `music_meter`). The hand-drawn volume line in `flash` and the notice's progress line go; so does the battery drawn in `pill.rs`, for one shared part that the status icons use too.

**Colours have the meaning they have elsewhere**: `recording()` red for being seen, `microphone()` orange for being heard, `remote()` for remote keys, `alarm()` for trouble, the accent for progress and what plays. Colour is never the only sign: the opened island says it in words.

**Type, space and corners** are tokens: `LABEL` and `CAPTION`, `S1` to `S6` through `sp`, corners inside the glass from `nested`. A number typed into the island's code is refused by `dev/check`, as jelly-ui's step 2 has it.

**Words** follow the same rules as buttons elsewhere: sentence case, what it does, one word where one will do.

## Activities

```rust
pub struct Activity { id, rank, lead, trail, open, end }
```

`lead` and `trail` are what it shows beside the clock, `open` its card, `end` how it is stopped. The rule that picks is pure and lives in `jelly-core`, with a unit test for each case.

- The most pressing one has the island. The next one buds off as the round drop that music has today, and that works for any activity. The rest wait in the opened island, [a card each](#one-card-at-a-time).
- **A glance** (volume, a network joined) takes the island for a moment and gives it back. Changing the volume twice moves the same bar. It never starts over.
- **Hover opens it, moving away closes it**, as now. The cover in the pill *is* the cover in the card: it grows from 20 to 52 px on its way. So do the title and the meter.
- Over a fullscreen window the same island comes down. `DropView` and its second copy of a notice go.

### One card at a time

The opened island shows **one** thing, never a list of rows. Two things in one card were hard to read and changed its height as they came and went.

```
 ╭──────────────────────────────────╮      ╭──────────────────────────────────╮
 │  ▣  Midnight City         ıılı   │      │  Shelf  3 of 20           Clear  │
 │     M83                        ● │  ⇅   │  ╭─────╮ ╭─────╮ ╭─────╮ ╭──   ○ │
 │  0:42 ───────●────────── 4:03  ○ │      │  │  ▣ ×│ │  ▣ ×│ │  ▣ ×│ │     ● │
 │          ◂◂   ( ❚❚ )   ▸▸        │      │  ╰─────╯ ╰─────╯ ╰─────╯ ╰──     │
 ╰──────────────────────────────────╯      ╰──────────────────────────────────╯
```

- **Two fingers up or down, a notch of the wheel, or a dot** turns to the next card. One swipe is one card, however long it is (`swipe.rs` in `jelly-core`). The card slides the way it was turned, and the white dot travels down its column (`parts.rs`).
- It opens on the most pressing one. The shelf is always last.
- A card is as tall as what it holds, so the island is only as big as the card that shows: the shelf is the tall one. Each has the same shape: a picture, what it is, a number, and round buttons with the most used one the largest.
- A dot is **red, orange or blue** while someone sees, hears or controls you, whichever card shows.

### What it holds

| Activity | Beside the clock | Opened | |
|---|---|---|---|
| Music | cover, meter | title, a bar to scrub, buttons | today, plus the bar |
| Microphone, camera | a dot, red for the camera | **which app** listens or looks, and Mute | built. The kernel tells when a camera is opened; an app that gets its picture through PipeWire shows as PipeWire |
| Screen sharing, remote keys | red dot, time | Stop | today |
| Copying files | a ring that fills | what, how fast, Pause, Cancel | Files has all of it in its own window |
| Screenshot, recording | the picture shrinks into the island | Copy, Edit, Show, or drag it out | today a glance |
| Timer | a ring and the time left | Pause, +1 minute | new; typed in the launcher: `timer 10` |
| Charger, low battery | the island gulps, a level | when low: time left, power saver | built |
| Headphones join | their icon, their charge | | a glance; Disconnect is in the Bluetooth panel |
| Notices | the island grows into it | its buttons | today |
| An update of Jelly | a ring | Restart now | today a notice |

## Holding things: the shelf

Pick something up, and the island reaches for it.

```
 1  a drag starts         ╭───────────────────╮
                          │   Hold it here    │    the island swells and leans to the pointer
                          ╰───────────────────╯
 2  over the island       ╭───────────────────────────────╮
                          │  ▣ beach.jpg                  │
                          │ [ Hold ] [ Wallpaper ] [ Copy ] │   what fits what you hold
                          ╰───────────────────────────────╯
 3  let go                   ▣▣  4:46                      it drops in, with a ripple
 4  go anywhere: another workspace, another monitor
 5  hover, drag it out    its card, below
```

- **What it offers** depends on what is held:

| Held | Offers |
|---|---|
| Files | Hold, Open with… |
| One picture | Hold, Wallpaper, Copy |
| Text or a link | Hold, Copy. Search and Open are not built |
| A window (Super and drag) | the workspaces, and Float |

- **It is a row of cards**, not a list: a picture shows itself, anything else its icon and name, each with its cross. Empty places are drawn as empty cards, so it is plain that things go there, and there is always one after the last. The newest is at the end, and the end is what shows first; two fingers sideways, or the wheel over the cards, goes through them.
- **Nothing is moved or copied by holding it.** The shelf remembers where a file is. The file stays there until you drop it somewhere, and *that* decides between copy and move, as any drag does.
- **What you drag out stays on the shelf too**, so one file can go to several places. Each has a cross that takes it off; *Clear* takes off all. Both only take it off the shelf: **no file is ever deleted from here**.
- Things last until the computer restarts, over logging out and an update of Jelly as well. The list is kept with the boot's id (`/proc/sys/kernel/random/boot_id`) and dropped when that differs.
- It holds 20 things; one more pushes out the oldest. A file moved or deleted meanwhile is shown greyed, with only its cross.
- **Workspaces open under a drag**: rest on a number for half a second and it switches, still holding.
- A screenshot can go straight onto it.
- **By keyboard**: Files' menu gets *Hold in the island*; a key opens the shelf; arrows choose; Enter pastes into the window you came from.

**Private by design.** When a drag starts, the compositor tells the shell only its *kind* (files, a picture, text). What it is, is read when it comes over the island, and a password manager's hidden text is never offered a place. The shelf does not show on the lock screen or in a shared screen's opened island.

**Two steps.** GPUI takes and gives **files** only. So first: files, which is Files, most apps and screenshots. Then pictures and text from web pages: the compositor writes those to a file of the shelf's own, off the main loop, with a size limit.

## Small things that make it alive

- It leans toward what comes near: a drag, a window about to go in.
- Scroll on it for the volume while there is nothing to open (else that turns its cards), press the meter to pause. The bar shows in the same place each time.
- A finished copy or timer: one ripple, a tick drawn in place of the ring, then calm.
- The charger makes it gulp once. Music breathes in the meter only, never the whole glass.
- Never: a bounce on words, a loop that runs for nothing, a colour without a meaning.

## The steps

Each lands alone and leaves the desktop whole.

| | Step | Where | Done when |
|---|---|---|---|
| 1 ✓ | **It hugs, and stops blinking.** No slots; the mic's dot by the clock; only what changed fades | `pill.rs` | the dot alone does not widen the pill; the clock never fades when music starts |
| 2 ✓ | **The rule.** Activities, what shows, the room there is, in `jelly-core`, with tests | `jelly-core`, `pill.rs` | `ends()`, `Going` and the special cases are gone; looks the same |
| 3 ✓ | **Parts move.** Names and places with the picture; the compositor springs them; digits roll | `pane.rs`, `island.rs`, `scene.rs`, `pill.rs` | the smoothness tests below pass. Needs jelly-ui's step 0 |
| 4 ✓ | **It opens as one.** Cover, title and meter grow into the card; notices and fullscreen use the same island; only shared parts and icons | `pill.rs`, `ui.rs` | `DropView`, `notice_height` and every part drawn by hand in `pill.rs` are gone |
| 5 ✓ | **More to show**: who listens, with Mute; file copies; screenshots; the scrub bar; the timer | the shell | one small pull request each |
| 6 ✓ | **The shelf, for files** | `handlers.rs`, `ipc.rs`, `pill.rs` | a file goes from one workspace to another without a window in between |
| 7 ✓ | **The shelf, for everything**: pictures and text, windows, workspaces under a drag | the same | an image goes from a web page to Files |
| 8 ✓ | **One card at a time**, turned by a swipe; the shelf as cards; camera, low battery, Wallpaper and Copy for what apps drag, a tick and a wobble as things end | `cards.rs`, `swipe.rs`, `parts.rs`, `pill.rs` | pictures and the film show each card, and the slide |

Step 1 is small, needs nothing else, and fixes what annoys most: do it first. `pill.rs`, `island.rs` and `main.rs` have one owner at a time, so not while another agent holds them.

## How we know it is smooth

"Smooth" is tested, not felt, before the owner looks:

- **Every change against every other** in `jelly-core`, at 60 and 165 frames a second, also turned round half way: no part jumps, none comes in at once, none leaves the glass. As `every_motion_of_the_deck_is_smooth` does for windows.
- **Filmed**: a headless session, a picture every frame, for the clock's minute, the mic's dot, music starting, a notice, hover, a drag. Someone looks at the pictures.
- **`frames` stands still** when nothing changes.
- **Then the owner's eyes**, on the real screen: the only judge of the feel.

## Cost ledger

| What runs | Starts when | Stops when | Cost unseen |
|---|---|---|---|
| Parts on springs, about a dozen small pieces of one picture | something in the island changes | the springs rest, under half a second | none |
| The clock | once a minute, as now | locked, covered, screens off | none |
| A ring's progress | a copy or a timer runs **and** the island shows | covered, locked, screens off; the timer's end is one deadline | none |
| The half second on a workspace's number | a drag rests on it | it moves on, or is let go | none |
| Who has a camera open | a camera is opened or closed (inotify, no polling): one look through `/proc` | at once | the same: it says who watches |
| Where the track is, asked each second | the music's card shows | another card, or closed | none |
| The shelf's small pictures | it is opened | kept, 20 at most | none |

The GPU was over its 3 ms budget on the owner's laptop when last read. The parts add small textures and no glass; `jelly msg perf` before and after step 3 says whether that holds.

## States

- **Reduced motion**: parts jump, fades stay. **Minimal**: no motion, as everywhere.
- **Nothing going on**: the clock. **Too much**: the rule, never overflow.
- **The master in the middle** of an empty workspace: the same parts travel with the glass. A drag calls the island up to the bar.
- **Two monitors**: each has its island; glances and the shelf's drop place show where the pointer is; what is held is the same on both.
- **A game in full screen**: a drag does not call the island. **Locked**: the clock only.
- **The shell or the session restarts**: what is held is still there, until the computer restarts. An older compositor gets today's fade.

## Not in this

A calendar, weather, lyrics, a widget store, phone notifications. Other apps putting activities in the island comes after jelly-ui's step 3, through a public door like the glass, not a private one. They can already reach it with a notice that has progress.

## Decided by the owner

1. A held thing stays on the shelf after it is dragged out, until it is crossed off or the computer restarts.
2. The clock slides a little when only one side has something, so the pill stays as narrow as it can.
