# Settings file

Most of this is in Settings (`Super+,`). Everything can also be set here.

`~/.config/jelly/config.toml`. Changes apply when you save. A mistake made
while Jelly runs keeps the old settings, and the log says what is wrong. A
mistake that is there when Jelly starts means the defaults below:

```toml
look = "liquid"        # glass. "solid": no glass. "minimal": no glass, nothing moves
tone = "dark"          # "light": light glass with dark words
gap = 8
jelly = 1.0            # how much things wobble, 0 is calm
corners = 14.0
# wallpaper = "/home/you/Pictures/sea.jpg"
accent = "#f2a65a"
terminal = "alacritty"
shell = true           # our bar, launcher and notices. Else `launcher` is used
launcher = "rofi -show drun"
startup = []           # commands that run when the session starts
float = []             # more apps that float, by app id or title, * for any text: ["float-me", "*.exe"]
# gpu = "/dev/dri/card1"
night_light = false
night_light_from = "20:00"
night_light_to = "07:00"
night_light_kelvin = 3400
lid = "suspend"        # the lid closed, alone: "lock", "off" or "nothing" instead.
                       # Beside another monitor the panel turns off, unless "nothing"

[idle]                 # minutes, 0 is never
screen_off_after = 10
lock_after = 15
lock_before_sleep = true

[keyboard]
layout = ""            # like "us,np"
variant = ""
options = ""           # like "grp:alt_shift_toggle"
repeat_rate = 30
repeat_delay = 300
caps = "caps"           # or "ctrl-esc": Ctrl held, Esc tapped; "ctrl"; "esc"

[touchpad]
scroll_speed = 1.0    # two fingers: under 1 is slower
tap = true
natural_scroll = true

[glass]                # Liquid only; every material together. 1 is as designed
clarity = 1.0          # 0.5 frosted to 2 clear
bend = 1.0             # 0.25 flat to 1.5 strong
shine = 1.0            # 0 to 1.5: the bright rim
tint = "neutral"       # or "accent", "warm"

[ui]                   # the shell's type, room and motion
text = "default"       # or "smaller", "larger"
density = "comfortable" # or "compact"
font = ""              # a family; empty is Inter
motion = 1.0           # 0.5 calm to 2 snappy
reduce_motion = false  # fades instead of grows, nothing wobbles

[scale]                # by the name of the monitor, see `jelly msg outputs`
# "eDP-1" = 1.5

# One monitor, by "make model serial", "make model" or its name, the most
# exact first. See `jelly msg outputs` for what each one says it is.
# [output."eDP-1"]
# mode = "2560x1440@165"   # or "2560x1440" for the fastest, or "preferred"
# scale = 1.5
# position = [0, 0]        # left out: to the right of the others
# transform = "normal"     # 90, 180, 270, flipped, flipped-90, ...
# vrr = true
# primary = true           # where the bar goes when only one has it

[display]              # turn one off if the graphics driver acts up
direct = true
vrr = true
explicit_sync = true

[keys]
# "Super+G" = "spawn firefox"
# "Super+2" = "none"
```

## File dialogs

Files is every app's Open and Save dialog. What each app needs, from apps Jelly starts:

| App | How it asks the portal |
|---|---|
| GTK 3 apps, Firefox | `GTK_USE_PORTAL=1`, which Jelly sets (Firefox's `widget.use-xdg-desktop-portal.file-picker` is `2`, its default, or `1`) |
| GTK 4 apps | `GDK_DEBUG=portals`, which Jelly sets |
| Chromium, Chrome, Electron apps (Discord, VS Code) | by themselves when the portal is there; an old one may need `--xdg-portal-required-version=4` |
| Qt apps | `QT_QPA_PLATFORMTHEME=xdgdesktopportal`, not set by Jelly (it changes their look) |

Jelly leaves `GTK_USE_PORTAL` and `GDK_DEBUG` alone if they are set
already. Apps started some other way (a systemd unit, a terminal opened
elsewhere) need them in their own environment.
