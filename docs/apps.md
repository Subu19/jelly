# Jelly's apps

Jelly ships apps of its own: Reel (films and music) now, Files next. Each one is a
**real app**. It has its own process, its own name, a desktop entry, and file
types it opens by default. It is built from Jelly's UI and depends on Jelly
because of that, but it reaches the desktop the way any app does. A crash in
an app costs the user that app only, never the bar or the session.

Every app follows this page, and so does every future one. Reel
(`shell/src/reel/`) is the worked example.

## Shape

| What | How | Reel |
|---|---|---|
| Code | a module of the shell crate, `shell/src/<app>/`, so it shares the shell's code with no copy; parts and tokens come from `jelly-ui` | `shell/src/reel/` |
| Program | `/usr/local/bin/jelly-<app>`, a link to `jelly-shell`. `main()` picks the app by the name it was started as, before anything of the shell's starts | `jelly-reel` → `reel::app::run` |
| Entry | `<app>::app::run(args) -> i32`: its own `gpui` application, one window, quits when the window closes | |
| Window | `app_id` `jelly-<app>`, the `Blurred` background (Jelly's glass behind), a size of its own | `jelly-reel`, 960×600 |
| Opening | as any app's window. Growing out of the island is for Jelly's own windows: the compositor knows them by their program (the shell's binary), not by a name an app could take | |
| One at a time | it takes `org.jelly.<App>` on the session bus with `DoNotQueue`. A second start hands all its files to the first over that name, in their order, and ends | `reel/bus.rs`: they join the playlist |
| Icon | the freedesktop icon-theme layout: `dist/icons/hicolor/<size>x<size>/apps/jelly-<app>.png` for 16, 24, 32, 48, 64, 128, 256 and 512, installed into the system `hicolor` theme. The desktop entry says `Icon=jelly-<app>`. A tile with its body filling about 94% of the square and a transparent rest, one family look (a glass tile, one hue per app) | `jelly-reel.png` |
| Launcher, Open with | `dist/jelly-<app>.desktop`, `Exec=jelly-<app> %F`, with its `MimeType=` list | `dist/jelly-reel.desktop` |
| Default for its files | its types in `dist/jelly-mimeapps.list`. That file is read only in a Jelly session (`XDG_CURRENT_DESKTOP=jelly`), and a default the user chose in `~/.config/mimeapps.list` still wins | video types → Reel |
| Install | `install.sh` and `dist/jelly-update` install the desktop entry and the link, and `install.sh remove` takes them away | |

## Its picture

An app's icon is used by everything that names the app: the launcher and
"Open with" (through the desktop entry), the file chooser, other toolkits,
and notices. For the shell's own surfaces the 128 px picture is also
embedded (`shell/src/own.rs`, one line per app), so a notice from the app,
or the launcher's own row for it, shows the picture on any build. A notice
whose app sends only its name is matched to an installed app by that name,
then to one of Jelly's own, and only then gets the plain bell.
A window of the app (the launcher's window rows, the screen-share chooser) is
matched by its exact `app_id` (`own::of_window`), never by its title. Files and
Settings are shell windows with no listed desktop entry; there is no command
that opens Settings, so it has no `.desktop` file yet.

Cut a new icon from a square master of at least 1024 px: transparent outside
the tile, the tile cropped with a small margin, then the eight sizes above.

## How an app talks to the desktop

An app uses the same doors as any third-party app. It never uses the shell's
private ones.

- **Choosing files**: the portal's `org.freedesktop.portal.FileChooser`.
  Jelly's Files answers it, and the user sees the same chooser every app gets.
  Call it on a thread of the app's own, since the user may take minutes.
- **Keeping the screens on**: `org.freedesktop.ScreenSaver` `Inhibit` and
  `UnInhibit`, held only while the user is watching. The shell lets go of the
  hold if the app dies.
- **Colours, tone, look**: subscribe to the compositor (`link::connect`, then
  `"Subscribe"`) and apply `State` the way the shell does: `theme::set_tone`,
  `theme::set_ui`, `ui::set_lenses`, `ui::set_floats`, `ui::set_popover_glass`,
  `ui::set_popover_pours` and the rest.
- **Glass**: an app gets glass because it runs the `jelly-shell` binary (the
  desktop entry's `jelly-<app>` is a link to it). The compositor knows Jelly's
  own programs by their executable (`/proc/<pid>/exe` equals the shell's), not
  by an `app_id` an app could claim, and trusts them to place lenses, to have
  popovers poured out of their buttons, and to grow from the island. So the
  app must set the `State` flags above and put `ui::lenses(...)` last in its
  window's root, sending `ui::lens_request(APP_ID, &lenses)` over its own
  connection to the compositor (see `reel/app.rs`). A floating pane is
  `ui::float(.., Material::Panel, window)`.
- **Being seen** (law 1): the same `State` lists every window with its `pid`
  and `shown`. The app's window is seen when `!state.unseen` and its own
  window (its `app_id` and `std::process::id()`) is `seen()`. A window not yet
  listed counts as seen. Add GPUI's window visibility on top.
- **Sound**: name the stream after the app (Reel sets `PIPEWIRE_ALSA`'s
  `application.name`), so the Sound panel shows "Reel". The panel hides only
  `jelly` and `jelly-shell` streams.
- **Media: MPRIS**: an app that plays serves `org.mpris.MediaPlayer2.<app>`
  (`org.mpris.MediaPlayer2` and its `Player`: PlayPause, Play, Pause, Next,
  Previous, Seek, SetPosition, and Metadata with title, length and a
  `file://` art URL, PlaybackStatus, Position, Rate). The island's media
  controls and the media keys find it there, as they find any player. Send
  `PropertiesChanged` only when something changes, never for the position:
  it is read when asked. Serve it on the connection that holds the app's
  one-at-a-time name, so it costs no thread of its own. Reel: `reel/mpris.rs`.
- **Opening other things**: `fileops::open` (GIO), like Files' Open with.

An app does **not** use the shell's `News`/`Teller`, `Model`, the clipboard
keeper, or any IPC the compositor keeps for the shell. If an app needs one of
those, that is a new door. Design it for any app, and list it under "New
things".

## Looks

- Parts only from `jelly_ui::ui`, tokens only from `jelly_ui::theme`: buttons,
  round buttons, sliders, fields, cards, sidebars with their glass marker.
  Follow [design.md](design.md).
- Both tones and the accent, from `State`.
- Every state has a face: empty (what to do first, with the action), loading,
  error (why, and the way out), and full.
- An app that shows a picture (Reel) lets it fill the window and floats its
  controls over the bottom as a pane: they go once the pointer and keys have
  rested for 2 s while it plays, in a window as in full screen, and come back
  on any move or key, when paused, or while a menu or the pointer holds them.
  Every control says what it is in a tooltip, with its key. What does not fit
  a narrow window collapses into a "More" menu, least important first.
- Keyboard for everything the pointer does, and the usual keys: Ctrl+O opens,
  Escape leaves full screen, Ctrl+W or the window's close button ends it.

## Work

[engineering.md](engineering.md) applies in full. In short:

- One `wanted()` decides whether the app's workers run. Nothing decodes,
  polls or redraws while the window is hidden, covered, minimised or locked.
- Disk, D-Bus, decoders and processes go off the UI thread. Dropping
  something that may wait, such as a player joining its threads, also
  happens off the UI thread.
- The pull request carries the cost ledger, with `jelly msg perf` before and
  after.

## Checklist for a new app

1. `shell/src/<app>/` with `app.rs` (`run`), `bus.rs` (one at a time), and
   pure rules with unit tests.
2. `main.rs`: one line that sends `jelly-<app>` to `<app>::app::run`.
3. `dist/icons/hicolor/*/apps/jelly-<app>.png` in the eight sizes, a line in `shell/src/own.rs`, `dist/jelly-<app>.desktop`, its types in `dist/jelly-mimeapps.list`, and
   the link and entry in `install.sh` (install and remove) and
   `dist/jelly-update`.
4. A build dependency it adds is checked at the top of `jelly-update`, with
   the command that installs it, and listed in the README.
5. A test that its own window decides whether it is seen.
