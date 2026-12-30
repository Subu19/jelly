#!/bin/sh
# Installs Jelly as a session to pick on the login screen: built from this
# code, or, unpacked from a release, as it came.
# Run it as yourself: it asks for your password when it copies the files.
#
#   ./install.sh            build and install
#   ./install.sh build      only build, into target/release
#                           (build compositor, build shell: one of them)
#   ./install.sh remove     take it out again. Your settings stay.
set -eu
cd "$(dirname "$0")"

session=/usr/share/wayland-sessions/jelly.desktop
# For a login manager that starts the session by itself.
locked=/usr/share/wayland-sessions/jelly-locked.desktop
pam=/etc/pam.d/jelly
target=/usr/lib/systemd/user/jelly-session.target
portals=/usr/share/xdg-desktop-portal/jelly-portals.conf
portal=/usr/share/xdg-desktop-portal/portals/jelly.portal
# Files, offered for folders. Being offered does not make it the default.
files=/usr/share/applications/jelly-files.desktop
# Reel, the video player: its launcher tile, and "Open with" for videos.
reel=/usr/share/applications/jelly-reel.desktop
# Offered for AppImages: asks to install them.
appimage=/usr/share/applications/jelly-appimage.desktop
# Jelly's default apps (Reel for videos), read only in a Jelly session.
mimeapps=/usr/share/applications/jelly-mimeapps.list
ananicy=/etc/ananicy.d/jelly.rules
# The hotspot gets a second Wi-Fi interface where the card can do both.
hotspot_rules=/etc/udev/rules.d/80-jelly-hotspot.rules

[ "$(id -u)" -ne 0 ] || { echo "Run this as yourself, not as root." >&2; exit 1; }

build() {
    [ "${1:-}" = shell ] || cargo build --release -p jelly
    [ "${1:-}" != compositor ] || return 0
    # The shell needs Rust 1.100.1 or later. A private one may be in target/.
    own=$PWD/target/toolchain/bin
    if [ -x "$own/cargo" ]; then
        (cd shell && RUSTC=$own/rustc PATH=$own:$PATH "$own/cargo" build --release)
    else
        (cd shell && cargo build --release)
    fi
    (cd drop && cargo build --release)
    # Not over a program that is running.
    for built in shell/target/release/jelly-shell shell/target/release/jelly-reel drop/target/release/jelly-dropd; do
        program=${built##*/}
        cp "$built" "target/release/$program.new"
        mv "target/release/$program.new" "target/release/$program"
    done
}

case "${1:-install}" in
build)
    build "${2:-}"
    ;;
install)
    # A release comes built, and says what it is in VERSION.
    if [ -f VERSION ]; then
        version=$(cat VERSION)
    else
        build
        from=$(git remote get-url origin 2>/dev/null | sed -nE 's#^.*github\.com[:/]##; s#\.git$##p') || from=
        version="$(git describe --tags --always 2>/dev/null || echo source) $(git log -1 --format=%ct 2>/dev/null || date +%s) ${from:-Subu19/jelly}"
    fi
    mkdir -p target
    sed "s|^from='@FROM@'\$|from='${version##* }'|" dist/jelly-update >target/jelly-update
    # What is new, read before the copy changes it.
    changed=
    for program in jelly jelly-shell; do
        cmp -s "target/release/$program" "/usr/local/bin/$program" || changed="$changed $program"
    done
    sudo sh dist/install-files
    # What jelly-update compares the releases with.
    state=${XDG_STATE_HOME:-$HOME/.local/state}/jelly
    mkdir -p "$state" && echo "$version" >"$state/installed"
    systemctl --user daemon-reload || true
    # A Jelly that runs takes a new shell at once; a new compositor waits
    # for a restart, so open apps are not cut off.
    running=
    for socket in "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"/jelly-*.sock; do
        [ -S "$socket" ] || continue
        display=${socket##*/jelly-}
        running=${display%.sock}
    done
    if [ -z "$running" ]; then
        # Every login screen is enabled under this name.
        if [ -e /etc/systemd/system/display-manager.service ]; then
            echo "Done. Log out and pick Jelly on the login screen."
        else
            echo "Done. There is no login screen here: log in on a text console and run: exec jelly session"
        fi
    else
        case "$changed " in
        *" jelly "*) echo "Done. Restart Jelly to finish: on the island, or Settings, About." ;;
        *jelly-shell*)
            if WAYLAND_DISPLAY=$running /usr/local/bin/jelly msg reload-shell; then
                echo "Done. The bar restarted."
            else
                echo "Done. The bar starts anew at the next log in."
            fi
            ;;
        *) echo "Done." ;;
        esac
    fi
    ;;
remove)
    systemctl --user stop jelly-dropd.service 2>/dev/null || true
    [ ! -x /usr/local/bin/jelly-drop-port ] || sudo /usr/local/bin/jelly-drop-port close
    sudo rm -f /usr/local/bin/jelly-dropd /usr/local/bin/jelly-drop-port \
        /usr/lib/systemd/user/jelly-dropd.service /usr/share/dbus-1/services/org.jelly.Drop.service
    sudo rm -f /usr/local/bin/jelly /usr/local/bin/jelly-shell /usr/local/bin/jelly-update /usr/local/bin/jelly-reel \
        /usr/local/bin/jelly-hotspot "$hotspot_rules" /usr/share/polkit-1/actions/org.jelly.hotspot.policy \
        "$session" "$pam" "$target" "$portals" "$portal" "$files" "$ananicy" "$locked" "$reel" "$mimeapps" "$appimage"
    for icon in dist/icons/hicolor/*/apps/*.png; do
        sudo rm -f "/usr/share/icons/hicolor/${icon#dist/icons/hicolor/}"
    done
    systemctl --user daemon-reload || true
    ;;
*)
    sed -n '2,8p' "$0"
    exit 1
    ;;
esac
