# Jelly

A desktop for Linux laptops. Windows tile themselves, glass bends what is
behind it, and everything moves like jelly.

Jelly is its own Wayland compositor, written in Rust on
[Smithay](https://github.com/Smithay/smithay), with its own bar, launcher,
settings, file manager and lock screen.

![The launcher and the Wi-Fi panel pour out of the island](docs/media/island.gif)

> Jelly is young. It is built and used on one Arch Linux laptop with Intel
> graphics. Expect rough edges elsewhere, and please report them.

## What you get

**The island.** The pill at the top is where everything comes from: the
launcher, panels, notices, volume, music. Drag a file to it and it holds the
file until you drop it somewhere else.

**Files.** A file manager that is also every app's Open and Save dialog.

![Files opening, its menu, and closing back into the island](docs/media/files.gif)

**Tiling.** Windows share the screen by themselves. Float them when you like,
and see every workspace at once with `Super+O`.

![Two windows tiled, then all workspaces at once](docs/media/tiles.gif)

**Also:**

- **Drop:** send files to and from your phone or another computer. The other
  side uses the free [LocalSend](https://localsend.org) app.
- **Reel:** plays films and music.
- **AppImages install like apps:** open one and it goes into the launcher.
  Right click it there to take it out.
- Screenshots you can draw on, and screen sharing in calls.
- Clipboard history, emoji, night light.
- Three looks: **Liquid** (glass), **Solid** (no see-through) and **Minimal**
  (nothing moves). Dark or light, with your accent colour and wallpaper,
  videos too.

## Install

### From a release

For x86_64 with systemd and Debian 13, Ubuntu 26.04, Fedora 43, Arch or newer.

```sh
base=https://github.com/Subu19/jelly/releases/latest/download
curl -fLO $base/jelly-x86_64.tar.gz -fLO $base/jelly-x86_64.tar.gz.sig
curl -fLO https://raw.githubusercontent.com/Subu19/jelly/main/dist/release.pub
ssh-keygen -Y verify -f release.pub -I jelly -n jelly-release \
    -s jelly-x86_64.tar.gz.sig < jelly-x86_64.tar.gz &&
    tar -xzf jelly-x86_64.tar.gz && ./jelly/install.sh
```

The last lines install only if the download is signed with Jelly's key.

### From the code

You need [rustup](https://rustup.rs), which picks the right Rust by itself,
and a few libraries:

```sh
# Arch
sudo pacman -S --needed base-devel seatd libinput libdrm mesa libdisplay-info \
    libxkbcommon wayland pam fontconfig freetype2 nasm alsa-lib pipewire clang

# Debian, Ubuntu
sudo apt install build-essential pkg-config clang libseat-dev libinput-dev libudev-dev \
    libgbm-dev libdrm-dev libdisplay-info-dev libegl-dev libwayland-dev \
    libxkbcommon-dev libpam0g-dev libfontconfig-dev libfreetype-dev nasm libasound2-dev \
    libpipewire-0.3-dev libglib2.0-dev
```

Then:

```sh
./install.sh
```

Log out and pick **Jelly** on the login screen. On Arch, Debian, Ubuntu and
Fedora the installer also fetches the programs Jelly uses (Wi-Fi, Bluetooth,
sound and so on). On other systems it lists them for you. `./install.sh remove`
takes Jelly out again.

<details>
<summary>Try it first, without installing</summary>

1. `./install.sh build`
2. Press `Ctrl+Alt+F3` and log in.
3. In Jelly's folder: `exec ./target/release/jelly session 2> ~/jelly.log`

</details>

## Keys

Press **Super+/** to see every key on screen.

| Keys | What they do |
|---|---|
| `Super+D` | open apps |
| `Super+Enter`, `Super+B` | terminal, browser |
| `Super+Y`, `Super+,` | files, settings |
| `Super+W` | close the window |
| `Super+H J K L` or arrows | move between windows (add `Shift` to move the window) |
| `Super+1` to `0` | go to a workspace (add `Shift` to send the window) |
| `Super+O` | all workspaces |
| `Super+F`, `Super+T` | fullscreen, float |
| `Super+V`, `Super+.` | clipboard, emoji |
| `Super+Shift+S` | screenshot |
| `Super+Shift+O` | lock |
| `Super+Esc` | close what is open, or the power menu |

With the mouse, hold `Super` and drag to move a window, or right-drag to
resize it. On the touchpad, swipe three fingers sideways to change workspace
and up to see them all.

## Settings

Press `Super+,`. Changes apply at once. For everything else there is a text
file, `~/.config/jelly/config.toml`: see [docs/settings.md](docs/settings.md).

## Update

Run `jelly-update`, or use **Settings → About**. It downloads the latest
release and checks its signature. The bar updates on the spot.
If Jelly needs a restart, it asks first and reopens your apps afterwards.

## If something goes wrong

- **Locked out?** Press `Ctrl+Alt+F4`, log in, and run `loginctl unlock-sessions`.
- **Stuck?** `Ctrl+Alt+Backspace` ends Jelly (not on the lock screen).
- **Slow?** `jelly msg perf` shows how long frames take and how many came late.
- If the bar crashes, it comes back. Your windows are not affected.

## Not there yet

- Company (802.1X) Wi-Fi.
- Touchscreens and drawing tablets.
- NVIDIA graphics are untested.

## For developers

| Folder | What |
|---|---|
| `crates/jelly` | the compositor |
| `crates/jelly-core`, `crates/jelly-glass` | layout, motion and settings; the glass |
| `shell` | bar, launcher, Settings, Files, Reel |
| `drop` | file transfer |
| `docs` | design and plans |

Want to make an app that looks like Jelly's? See [docs/apps.md](docs/apps.md).
To build, test and send changes, see [CONTRIBUTING.md](CONTRIBUTING.md). To
report a security hole, see [SECURITY.md](SECURITY.md).

Licence: MIT or Apache-2.0, as you like. `NOTICE` says what is borrowed.
