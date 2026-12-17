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
**Hold Super** at any time to see all keys. `Super+/` keeps the list open.

## Ways out

- `Ctrl+Alt+Backspace` ends Jelly and returns to the text terminal.
- `Ctrl+Alt+F1` (or `F2`, wherever i3 is) switches back to i3. Jelly keeps
  running and you can switch back to it.
- If Jelly hangs, it is ended after about 10 seconds by itself.
- A frozen graphics driver is beyond its reach. Then hold the power button.

## Keys

The same as in your i3, where Jelly has the feature.

| Keys | What they do |
|---|---|
| Super+Enter, Super+D or Super+Space | terminal, app launcher |
| Super+W or Super+Shift+Q | close the window |
| Super+H J K L or arrows | focus left, down, up, right. Add Shift to move the window |
| Alt+Tab | next window |
| Super+R | resize with the arrows or J K L ; until Enter (or Super+Ctrl+H J K L at once) |
| Super+E | turn the split: side by side, or one above the other |
| Super+1 to 0, add Shift | go to a workspace, send the window there |
| Super+Tab | next workspace |
| Super+F, Super+T | fullscreen, float or tile |
| Super+Shift+T | switch between floating windows and tiles |
| Super+S or Super+- | show the deck, then the next card |
| Super+Shift+- or Ctrl+Alt+S | put the window in the deck, or make the card a tile |
| Super+Esc | put the deck or a launcher away, take the keys and mouse back from an app that holds them. With nothing open: the power menu |
| Super+Shift+P or Super+Shift+E | power menu |
| Super+Shift+] and [ | stack the window onto its neighbour, take it out |
| Super+] and [ | next and previous window in a stack |
| Print or Super+Shift+S | screenshot into `~/Pictures` |
| Super+B | browser |

To change keys, create `~/.config/jelly/config.toml` before you start Jelly.
From then on, changes apply on save:

```toml
gap = 8
terminal = "ghostty"

[keys]
"Super+G" = "spawn firefox"
"Super+2" = "none"
```

## Checklist

- [ ] Three terminals tile, and typing feels immediate.
- [ ] The deck shows, turns and goes away. Closing the card on top works.
- [ ] Holding Super shows the keys, and letting go hides them.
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
- No lock screen: Super+Shift+O does nothing. **Anyone at the keyboard can
  use the session**, also after the lid was closed.
- Screenshots always show the whole screen.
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
