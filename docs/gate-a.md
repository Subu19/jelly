# Gate A: the first real run

Jelly runs from a text terminal, next to your i3 session, which stays open.
It has no animations, glass or bar yet. This run checks that the
foundation holds on the real display.

## Start

1. Save your work in i3, just in case.
2. Build it: `cd ~/Projects/jelly && cargo build --release -p jelly`
3. Press `Ctrl+Alt+F3` and log in with your name and password.
4. Run:

   ```
   ~/Projects/jelly/target/release/jelly session 2> ~/Projects/jelly/target/session.log
   ```

You should see a dark screen with a line of key hints in the middle.

## Ways out

- `Ctrl+Alt+Backspace` ends Jelly and returns to the text terminal.
- `Ctrl+Alt+F1` (or `F2`, wherever i3 is) switches back to i3. Jelly keeps
  running and you can switch back to it.
- If Jelly hangs, it is ended after about 10 seconds by itself.
- A frozen graphics driver is beyond its reach. Then hold the power button.

## Keys

| Keys | What they do |
|---|---|
| Super+Enter, Super+Space | terminal, app launcher |
| Super+Q | close the window |
| Super+H J K L | focus left, down, up, right |
| add Shift, or Ctrl | move the window, resize it |
| Super+1 to 9, add Shift | go to a workspace, send the window there |
| Super+F, Super+T | fullscreen, float or tile |
| Super+Shift+T | switch between floating windows and tiles |
| Super+S | show the deck, then the next card |
| Super+Shift+S | put the window in the deck, or make the card a tile |
| Super+Esc | put the deck or a launcher away, take the keys and mouse back from an app that holds them. With nothing open: the power menu |
| Super+Shift+] and [ | stack the window onto its neighbour, take it out |
| Super+] and [ | next and previous window in a stack |
| Super+P or Print | screenshot into `~/Pictures` |

To change keys, create `~/.config/jelly/config.toml` before you start Jelly.
From then on, changes apply on save:

```toml
gap = 8
terminal = "ghostty"

[keys]
"Super+B" = "spawn firefox"
"Super+2" = "none"
```

## Checklist

- [ ] Three terminals tile, and typing feels immediate.
- [ ] The deck shows, turns and goes away. Closing the card on top works.
- [ ] Super+Esc with nothing open shows the power menu, and again hides it.
- [ ] Windows stack, and the title strips are readable.
- [ ] Workspaces, fullscreen and floating windows work.
- [ ] Copy in one app, paste in another.
- [ ] A browser: scrolling, a video, menus, a file dialog.
- [ ] The touchpad: pointer speed, tapping, two-finger scrolling.
- [ ] An X11 app, if `xwayland-satellite` is installed.
- [ ] `Ctrl+Alt+F1` to i3 and back to Jelly, a few times.
- [ ] Close the lid, wait, open it. Your laptop is set to stay awake then, so
      also try `systemctl suspend` once, and wake it up.
- [ ] With an external monitor connected, go to i3 and back.
- [ ] Plug in a monitor, put a window on it, unplug it, plug it in again.
- [ ] Type `sleep 2; kill -STOP $(pgrep -f 'jelly --tty')`: within about 15
      seconds you are back at the text terminal.

In a terminal inside Jelly, `jelly msg perf` (with the full path as above)
shows the time per frame and the missed frames. Please report what went
wrong in your own words, and keep `target/session.log`.

## Known gaps

Left for later plans, not bugs to report:

- No animations, glass, overview, island, bar, notifications or wallpaper.
- No lock screen: Super+Shift+Esc does nothing. **Anyone at the keyboard can
  use the session**, also after the lid was closed.
- Windows cannot be moved or resized with the mouse.
- No touchscreen, drawing tablet, pinch gestures or input methods (for
  example for Nepali or Chinese text).
- No screen sharing, and file dialogs of sandboxed apps may not open:
  background services still belong to the i3 session.
- An app that already runs in i3 may open its new window there.
- No direct display of fullscreen windows, variable refresh rate or explicit
  sync.
- The scale is always 1.
- `xwayland-satellite` runs from the start, not when the first X11 app opens.
- The NVIDIA card is ignored while it is broken.
