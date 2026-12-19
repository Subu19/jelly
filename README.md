# Jelly

A tiling session for Linux laptops. Windows tile by themselves, glass bends
what is behind it, and everything moves like jelly. The keyboard comes first.

It is its own Wayland compositor, written in Rust on
[Smithay](https://github.com/Smithay/smithay), with a bar, launcher, notices
and lock screen of its own.

![The Jelly desktop](docs/media/jelly-os-desktop.png)

![A drop splitting off the island](docs/media/goo-split.gif)

> Jelly is young: version 0.1, built and used on one Arch Linux laptop with
> Intel graphics so far. Expect rough edges elsewhere, and please report them.

## Start

**On Arch**, and what is built on it (CachyOS, EndeavourOS), one line does everything: the packages, Rust, the build and the install.

```sh
sudo pacman -S --needed git && git clone https://github.com/Subu19/jelly && ./jelly/install.sh
```

Keep the folder: `jelly-update` and Settings › About update from it.

**Elsewhere, to build it** you need Rust 1.100.1 or later ([rustup](https://rustup.rs)
picks it up from `rust-toolchain.toml`) and the development files of a few
libraries:

- Arch: `sudo pacman -S --needed base-devel seatd libinput libdrm mesa libdisplay-info libxkbcommon wayland pam fontconfig freetype2`
- Debian, Ubuntu: `sudo apt install build-essential pkg-config libseat-dev libinput-dev libudev-dev libgbm-dev libdrm-dev libdisplay-info-dev libegl-dev libwayland-dev libxkbcommon-dev libpam0g-dev libfontconfig-dev libfreetype-dev`

**To try it** next to the session you use now:

1. `./install.sh build`
2. Press `Ctrl+Alt+F3` and log in with your name and password.
3. In the folder of Jelly: `exec ./target/release/jelly session 2> ~/jelly.log`

   With `exec`, the login ends when Jelly does. Without it, a crash behind
   the lock screen would leave a logged-in terminal open.

**To keep it**, run `./install.sh`. Jelly is then on the login screen.
`./install.sh remove` takes it out again.

Some packages make it complete:

| Package | For |
|---|---|
| `xwayland-satellite` | apps that only know X11 |
| `xdg-desktop-portal`, `pipewire` | sharing the screen (Jelly is the portal's backend for it) |
| `xdg-desktop-portal-gtk` | the portal's settings and other parts without a window (every dialog is Jelly's own) |
| `polkit-kde-agent` | asking for your password when a program needs more rights |
| `brightnessctl`, `wireplumber` | the brightness and volume keys |
| `networkmanager`, `bluez` | the Wi-Fi and Bluetooth panels (`bluez-utils` only if the bar is not running) |
| `pipewire-pulse`, `libpulse` | a volume for each app, the microphone dot, the music meter |
| `power-profiles-daemon` | the power profiles |
| `gnome-keyring` | apps staying signed in (Discord, browsers, Modrinth); unlocked at login by the login screen's PAM |
| `playerctl` | the music controls |
| `glib2`, `xdg-utils` | the trash and opening files from the files sheet |

The names are those of Arch. What is missing is left out of the panels;
nothing else depends on it.

## Ways out

- `Super+Esc` with nothing open shows the power menu, with "log out" in it.
- `Ctrl+Alt+Backspace` ends Jelly at once. Not while the screen is locked.
- `Ctrl+Alt+F1` to `F12` switch to another session. Jelly keeps running.
- If Jelly hangs, it is ended after about 10 seconds by itself. A frozen
  graphics driver is beyond its reach. Then hold the power button.
- **Locked out?** Press `Ctrl+Alt+F4`, log in there, and run
  `loginctl unlock-sessions`.

## Keys

**Super+/** shows all keys on screen; any key closes the list.

| Keys | What they do |
|---|---|
| Super+D or Super+Space | the launcher: apps, sums like `6*7`, `>` runs a command |
| Super+Enter, Super+B | terminal, browser |
| Super+Y, Super+Shift+Y | the Files window, files in yazi |
| Super+Ctrl+W, Super+Ctrl+B | Wi-Fi, Bluetooth |
| Super+, | settings |
| Super+W or Super+Shift+Q | close the window |
| Super+H J K L or arrows | focus. Add Shift to move the window |
| Super+Ctrl+H J K L, or Super+R | resize |
| Super+E | turn the split: side by side, or one above the other |
| Super+O | all workspaces at once. Arrows or the mouse choose one |
| Super+1 to 0, add Shift | go to a workspace, send the window there |
| Super+Tab, Alt+Tab | next workspace, next window |
| Super+F, Super+T | fullscreen, float or tile (a card in the open deck becomes a tile) |
| Super+Shift+T | between floating windows and tiles |
| Super+S | show the deck, then the next card |
| Super+Shift+- | put the window in the deck, or make the card a tile |
| Super+Shift+] and [ | stack the window onto its neighbour, take it out |
| Super+] and [ | next and previous window in a stack |
| Super+V, Super+. | what you copied before, emoji |
| Super+N | notices you missed |
| Super+Shift+S | a picture of a part, or of the window with Enter |
| Print, Alt+Print | a picture of the screen, of the window |
| Super+Shift+O | lock |
| Super+Esc | put away what is open. With nothing open: the power menu |

Focus follows the mouse: moving onto a window focuses it.

With the mouse: Super and the left button move a window, the right button
resizes it from the nearest corner, as in i3.

Floating windows open in the middle, 16:9 and a little over half the screen
wide. Some windows float by themselves: those that belong to another window or
have a fixed size, file pickers, password prompts, small
settings tools, picture-in-picture players and games (Steam, Proton and Wine,
Minecraft, Lutris, Heroic). Add your own with `float` below. On the touchpad, three fingers sideways change the workspace, and
three fingers up show all of them. A pinch with three fingers opens
them too, and pushing the pointer into the top left corner does the same
(`hot_corner = false` turns that off).

With the mouse: scroll on the workspace numbers to switch, scroll on the
sound icon for the volume and on the battery for the brightness, click the
sound icon for outputs and the microphone (right click mutes), and click the
clock for search.

Pictures go to `~/Pictures` and the clipboard.

## Clipboard

Super+V lists what you copied, text and pictures, newest first, with a
preview beside the list. Enter puts it back on the clipboard; Delete forgets
one, Shift+Delete all. What an app copied stays after the app is closed.
Passwords from a password manager are never kept, and nothing is written to
disk.

## Updating

`jelly-update` fetches new commits on `main` from the repository Jelly was
installed from, builds them, asks for your password in a window and
installs them. You never have to log out for it:

- A new shell takes over at once: the new bar draws first, then the old one
  goes, so nothing blinks. Apps keep running, and an open Files or Settings
  window opens again where it was (at its first page or folder).
  `jelly msg reload-shell` does the same by hand.
- A new compositor waits. The island says "Restart Jelly to finish
  updating", once; "Restart now" there (or on the About page) saves which
  apps are open, on which monitor and workspace and where they float, asks
  each to close as logging out would, so an editor can ask to save, and
  restarts Jelly once they have. Then the apps start again and their windows
  go back in place. This is best effort: unsaved work is the app's to keep,
  an app started in some special way may not come back (Jelly lists those),
  and if a window does not close within 20 seconds Jelly does not restart
  and opens what it had closed again. Otherwise it starts at the next log
  in.

`jelly-update check` only says whether there is something new. The About
page of the settings has an "Update Jelly" row that runs it.

## Screenshots with drawing

Super+Shift+S freezes the screen. Drag to choose a part (a click takes
the whole screen), then move it or pull its corners. A glass toolbar swells
up at the bottom with a pen, arrow, box, marker, text and pixelate, five
inks and undo. Keys: `v p a r m t x` pick the tools, `1`–`5` the ink,
Ctrl+Z and Ctrl+Shift+Z undo and redo. Enter (or Ctrl+C, Ctrl+S, the save
button) saves it to `~/Pictures` and copies it; Esc or Super+Shift+S again
leaves. Print still takes the whole screen at once.

Jelly also answers the desktop portal's screenshot requests, so other tools
such as Flameshot work too; `dist/flameshot.ini` dresses it in Jelly's
colours.

## Sharing the screen

Video calls, browsers and recorders (Discord, Firefox, Chromium, OBS) share
the screen through the desktop portal, and Jelly answers it. A chooser opens
in the middle with a live picture of every monitor and every window: arrows
choose, Tab switches between screens and windows, Enter (or a double click)
shares, Esc cancels. A window is shared whole wherever it is, behind others
or on another workspace. While anything is shared, a red "Sharing" dot sits
in the pill; a click on it stops every share. When an app asks to remember
the choice ("allow restore"), it reconnects later without asking, as long as
that monitor or an app's window is still there.

## The island

The pill at the top is alive, like the island of a phone. A new
notification grows the pill itself into it for six seconds (click for the
app's action, right click to dismiss), then it shrinks back to a bell with a
count. Volume, brightness, the charger, a network joined, a Bluetooth device,
a screenshot, Do not disturb and a new power profile flash inside it. Hover
it while music plays for the title and the buttons. With a notice and music
at once, the music buds off into a round drop beside it. An orange dot means
something records from the microphone. Everything that opens pours out of
it, and the glass stretches toward what is born from it and wobbles when
they part.

## The files sheet

Super+Y opens your home as glass columns in the middle of the screen. Click
opens a folder, double click opens a file, right click has Open, Terminal
here, Copy path and Move to trash. With keys: arrows, Enter, and type to
find; Ctrl+H shows hidden files.

## Night light

On in Settings → Display, or `night_light = true` in `config.toml`: from
20:00 to 7:00 the screens get warmer. `night_light_from`, `night_light_to`
and `night_light_kelvin` (3400 by default, 6500 is plain) change that; the
same time for both means never.

## The master in the middle

On an empty workspace the pill's glass comes down to the middle of the
screen, so there is still one master: the launcher and settings grow out of
it there, and a notification calls it back up. It carries the time and
date, and small drops orbit it, touching it now and then. Typing anything searches; a click on it does too. It stops moving
twelve seconds after the last thing you do, so an idle desktop draws
nothing. Turn it off with `centre = false`.

## Goo lab

The island is becoming the master blob that every menu and control splits
out of. To feel the drops now: `jelly msg goo 4` splits four out of the
island, `jelly msg goo 0` takes them back. Tune them in `config.toml`; each
save applies at once:

```toml
[goo]
response = 0.38   # seconds a drop takes to get there, about
damping = 0.72    # 1 never overshoots, lower wobbles more
neck = 36.0       # how far the neck reaches, in pixels
snap = 0.9        # the neck snaps when the gap is this many necks wide
stagger = 0.035   # seconds between drops that leave together
shake = 3.0       # how much a snap shakes
```

## Apps

Jelly writes Alacritty and yazi colors from your accent next to its config
(`alacritty.toml`, `yazi/theme.toml`) and rewrites them when the accent
changes. Super+Enter starts Alacritty with them; your own Alacritty file is
read first, so your font and keys stay. Apps with a see-through background
that ask for blur, as Alacritty does here, get frosted glass behind them in
the liquid look.

Wi-Fi and Bluetooth open from the bar: arrows or J and K choose, Enter
joins, leaves, connects or switches, and Right (or the › button) opens the
details: the address, router and DNS, battery, forget and rename. A new
network asks for its password right there, and again if it was wrong; a
hidden one is under "Other network…". The Bluetooth panel looks for devices
while it is open, and pairs, trusts and connects one with a click; a code to
confirm or type shows in the panel too. VPNs, the cable, airplane mode and a
network's sign-in page are there as well. They talk to NetworkManager and
BlueZ over D-Bus and change as the system does. Company (802.1X) Wi-Fi is not
supported yet.

Settings (Super+,) changes the look, accent, keyboard, touchpad and idle
times in `config.toml`, keeping your comments, and Jelly applies them at once.

Files (Super+Y) is a window on the same glass: it floats, tiles and closes
like any other, and Super+Y again brings it forward. Arrows or H J K L move,
Enter or L opens, Backspace or H goes up, `~` or Home goes home. Typing jumps
to the first name that starts with it (capitals too, since plain H J K L
move); `/` filters, Escape clears. Ctrl+H shows hidden files, Ctrl+S sorts by
name, size or date, Ctrl+C copies the path, Ctrl+T opens a terminal there,
Delete moves to the trash. Click the path bar to go back up.

yazi is not installed by Jelly (`sudo pacman -S yazi`); the Files window needs nothing.

### Open and Save dialogs

Files is also every app's Open and Save dialog: Jelly answers the desktop
portal's file chooser (`dist/jelly.portal`, routed by
`dist/jelly-portals.conf`, both put in place by `./install.sh`). The dialog
is the same window, floating, with its sidebar, Recent, pins, search and
Quick Look, and a bar below: the app's filters, its questions, the name to
save under (the part before the ending is typed over first), Cancel and the
app's button. Enter or a double click takes it, Esc cancels, Ctrl+L types a
path; saving over a file asks first, and each app starts where it was last.
Settings › Appearance › "Choose a picture…" opens the same chooser.

What each app needs, from apps Jelly starts:

| App | How it asks the portal |
|---|---|
| GTK 3 apps, Firefox | `GTK_USE_PORTAL=1`, which Jelly sets (Firefox's `widget.use-xdg-desktop-portal.file-picker` is `2`, its default, or `1`) |
| GTK 4 apps | `GDK_DEBUG=portals`, which Jelly sets |
| Chromium, Chrome, Electron apps (Discord, VS Code) | by themselves when the portal is there; an old one may need `--xdg-portal-required-version=4` |
| Qt apps | `QT_QPA_PLATFORMTHEME=xdgdesktopportal`, not set by Jelly (it changes their look) |

Jelly leaves `GTK_USE_PORTAL` and `GDK_DEBUG` alone if they are set
already. Apps started some other way (a systemd unit, a terminal opened
elsewhere) need them in their own environment.

The portal's other dialogs are Jelly's too, on the same glass: "Open with"
(which app opens a file, the last one chosen already picked), an app asking for the
camera, the location or the like (Allow or Deny, in the portal's words), and
an app asking for your name and picture (from your account, and `~/.face`).

## Settings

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

Graphics time per frame on an Intel UHD laptop at 2560x1440 and 165 Hz, where
6.06 ms is the limit. Half of the frames take less than the first number, and
95 in 100 less than the second:

| | `liquid` | `solid` |
|---|---|---|
| opening and closing the launcher | 1.5, 4.3 ms | 0.7, 4.3 ms |
| moving windows and workspaces | 1.8, 3.3 ms | 0.8, 3.2 ms |
| the overview | 2.4, 5.4 ms | 2.3, 4.9 ms |

`minimal` takes about as long per frame, but draws almost none: things jump to
their place. When nothing happens, no look draws anything.
Jelly lowers the quality of the glass by itself when the GPU is late.

## When something is wrong

- `jelly msg perf` shows the time per frame and how many came late
  (`missed`). `missed_moving` of them came while Jelly itself moved
  something; the rest while only apps drew. `stalls` counts how often Jelly
  got no time from the machine, as during a big build.
- The log is where you sent it above, or where the login screen puts it.
- If the bar crashes, it comes back. Windows and keys do not depend on it.

## What is missing

- A tray. Company (802.1X) Wi-Fi.
- Dragging files in the files sheet.
- Sharing a single window. Only whole monitors can be shared.
- Other lock screens. Jelly has its own.
- Touchscreens, drawing tablets and pinch gestures.
- The NVIDIA card is ignored while its driver does not work.

## For developers

- `crates/jelly-core`: layout, motion and settings, without any graphics.
- `crates/jelly-glass`: the lens.
- `crates/jelly`: the compositor. `crates/jelly/tests` runs whole sessions
  in memory, with `cargo test`.
- `shell`: the bar, launcher and notices, a program of its own on GPUI. It
  needs Rust 1.100.1.
- `docs`: the design, the plans and the measurements.

[CONTRIBUTING.md](CONTRIBUTING.md) says how to build, test and send changes;
[SECURITY.md](SECURITY.md) how to report a hole.

Licence: MIT or Apache-2.0, as you like. See `NOTICE` for what is borrowed.
