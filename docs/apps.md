# Apps for Jelly

An app made with `jelly-ui` looks, moves and behaves like one of Jelly's own,
because it is made the same way: Reel, Jelly's player, uses nothing you cannot.
On another desktop the same app runs with flat parts.

## A window in five minutes

You need Rust 1.100 or later. Copy `shell/jelly-ui/examples/hello/`, or start
from nothing:

```toml
[dependencies]
jelly-ui = { git = "https://github.com/Subu19/jelly" }
```

```rust
use jelly_ui::prelude::*;

struct Notes;

impl Render for Notes {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(sp(S4)).child(
            List::new([Row::new("first", "Buy bread").explain("Today")]),
        )
    }
}

fn main() {
    App::new("org.example.Notes").window("Notes", |_, _| Notes).run();
}
```

`App` brings the window with glass behind it, the user's tone, accent, font and
text size as they change, one copy at a time, and the end with the window.

- **Files**: `.on_open(|notes, paths, window, cx| ...)` gets the files the app
  is started with, and those a second start hands over.
- **Keys**: Tab and Shift+Tab move a ring through the controls, round the
  ends, in the order they are drawn; Enter or Space presses the one that has
  it, and left and right move a slider. The ring shows only once the keys are
  used; a click or Esc takes it off. It is `App`'s own: an app writes
  nothing. A screen that uses Tab for something else handles it below the root
  and calls `cx.stop_propagation()`. A window made without `App` puts
  `ui::tab_keys(div(), &focus, window, cx)` at its root.
- **Parts**: `jelly-gallery` (`cargo run -p jelly-ui --bin jelly-gallery`) shows
  every one. Click a part's name to copy its code.
- **Check it**: `jelly-gallery --check target/debug/notes` starts it out of sight
  and says what it misses.
- **In the launcher**: install a `.desktop` file and an icon named after the
  app's id. `examples/hello/` has both.
- **`jelly-ui` is `0.x`**: a part that goes is marked deprecated for one minor
  version first.

## The rules in one page

1. Colours, sizes and spaces come from `theme`, never a number typed in.
2. Something pressed is a part, or `Pressable` where no part fits.
3. Nothing runs while the window cannot be seen
   (`window.observe_window_visibility`).
4. Files, D-Bus and processes go to a thread, never the one that draws.
5. Every state has a face: empty, loading, error, full.
6. Everything the pointer does, the keys do.

What follows is for apps that ship with Jelly. The section on how an app talks
to the desktop is for everyone.

# Jelly's own apps

Jelly ships apps of its own: Reel (films and music) now, Files next. Each one is a
**real app**. It has its own program, its own name, a desktop entry, and file
types it opens by default. It is built from `jelly-ui` alone, and it reaches
the desktop the way any app does: the compositor does not know it is ours. A crash in
an app costs the user that app only, never the bar or the session.

Every app follows this page, and so does every future one. Reel
(`shell/reel/`) is the worked example.

## Shape

| What | How | Reel |
|---|---|---|
| Code | a crate of the shell's workspace, `shell/<app>/`, listed in `members` and `default-members`; it depends on `jelly-ui`, never on the shell or `jelly-core` | `shell/reel/` |
| Program | `/usr/local/bin/jelly-<app>`, its own. It answers `--version`, so the updater can tell that it starts | `jelly-reel` |
| Entry | `main()`: its own `gpui` application, one window, quits when the window closes | `app::run` |
| Window | `app_id` `jelly-<app>`, the `Blurred` background (Jelly's glass behind), a size of its own | `jelly-reel`, 960×600 |
| Opening | as any app's window: one that floats grows out of the island and goes back into it | |
| One at a time | it takes `org.jelly.<App>` on the session bus with `DoNotQueue`. A second start hands all its files to the first over that name, in their order, and ends | `reel/src/bus.rs`: they join the playlist |
| Icon | the freedesktop icon-theme layout: `dist/icons/hicolor/<size>x<size>/apps/jelly-<app>.png` for 16, 24, 32, 48, 64, 128, 256 and 512, installed into the system `hicolor` theme. The desktop entry says `Icon=jelly-<app>`. A tile with its body filling about 94% of the square and a transparent rest, one family look (a glass tile, one hue per app) | `jelly-reel.png` |
| Launcher, Open with | `dist/jelly-<app>.desktop`, `Exec=jelly-<app> %F`, with its `MimeType=` list | `dist/jelly-reel.desktop` |
| Default for its files | its types in `dist/jelly-mimeapps.list`. That file is read only in a Jelly session (`XDG_CURRENT_DESKTOP=jelly`), and a default the user chose in `~/.config/mimeapps.list` still wins | video types → Reel |
| Install | `install.sh` and `dist/install-files` install the program and the desktop entry, `dist/jelly-update back` brings the one before back, and `install.sh remove` takes them away | |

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
- **Colours, tone, text**: `jelly_ui::appearance::follow(cx)`, once, as the app
  starts. It reads the settings portal and hears its changes; on another
  desktop it brings that one's tone and accent.
- **Glass**: put `ui::lenses(|_| {})` last in the window's root, and use the
  parts. `jelly-ui` lays their glass over `jelly_glass_v1`, and menus hang
  under their buttons on glass of their own. Where the compositor has no such protocol the parts are
  flat. A floating pane is `ui::float(.., Material::Panel, window)`.
- **Being seen** (law 1): `window.observe_window_visibility`. Jelly says
  `suspended` for a window on another workspace, under a fullscreen one, and
  while the session is locked or the screens are off.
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
  one-at-a-time name, so it costs no thread of its own. Reel: `reel/src/mpris.rs`.
- **Files by name**: `jelly_ui::files` has `file://` URIs and sizes in words.
- **Opening other things**: the portal's `org.freedesktop.portal.OpenURI`.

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

## Checklist for a new app of Jelly's

1. `shell/<app>/`, a crate on `jelly-ui` alone, in `members` and
   `default-members` of `shell/Cargo.toml`. Pure rules have unit tests.
2. It answers `--version`.
3. `dist/icons/hicolor/*/apps/jelly-<app>.png` in the eight sizes, a line in
   `shell/src/own.rs`, `dist/jelly-<app>.desktop`, and its types in
   `dist/jelly-mimeapps.list`.
4. The program and the entry in `install.sh` (install and remove) and
   `dist/install-files`, and the program in `jelly-update back`.
5. A build dependency it adds goes in `dev/release.Dockerfile` and in the
   README, what it needs to run in `dist/needs`, and its program in the copy
   list of `dev/release`.
6. `dev/check` knows its folder.
