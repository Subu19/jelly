#!/bin/sh
# Builds Jelly and installs it as a session to pick on the login screen.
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
    build
    # The updater builds from this very repository.
    # Quoted for the shell whatever the path holds; sed would read | & \\.
    REPO="$PWD" awk '$0 == "repo=@REPO@" { n = split(ENVIRON["REPO"], p, "\047"); q = p[1]; for (i = 2; i <= n; i++) q = q "\047\\\047\047" p[i]; print "repo=\047" q "\047"; next } 1' dist/jelly-update >target/jelly-update
    # What is new, read before the copy changes it.
    changed=
    for program in jelly jelly-shell; do
        cmp -s "target/release/$program" "/usr/local/bin/$program" || changed="$changed $program"
    done
    sudo sh -eu -c '
        # Each next to its place, then renamed over it: a running program
        # is never written into, and one that did not change is left alone.
        for new in target/release/jelly target/release/jelly-shell target/release/jelly-reel target/release/jelly-dropd target/jelly-update; do
            to=/usr/local/bin/${new##*/}
            cmp -s "$new" "$to" && continue
            # A program that cannot even start is not put in place.
            case $new in
            */jelly) "$new" --help >/dev/null ;;
            */jelly-shell | */jelly-reel | */jelly-dropd) "$new" --version >/dev/null ;;
            *) sh -n "$new" ;;
            esac || { echo "$new does not start"; exit 1; }
            install -Dm755 "$new" "$to.new"
            # The one before is kept, for jelly-update back.
            [ ! -e "$to" ] || ln -f "$to" "$to.old"
            mv -f "$to.new" "$to"
        done
        install -Dm644 dist/jelly.desktop "$1"
        install -Dm644 dist/jelly-locked.desktop "$8"
        # Our rules build on those of Arch. Elsewhere the lock screen uses
        # the rules for logging in, which are always there.
        [ ! -e /etc/pam.d/system-local-login ] || install -Dm644 dist/jelly.pam "$2"
        install -Dm644 dist/jelly-session.target "$3"
        install -Dm644 dist/jelly-portals.conf "$4"
        install -Dm644 dist/jelly.portal "$5"
        install -Dm644 dist/jelly-files.desktop "$6"
        install -Dm644 dist/jelly-reel.desktop "${10}"
        for icon in dist/icons/hicolor/*/apps/*.png; do
            install -Dm644 "$icon" "/usr/share/icons/hicolor/${icon#dist/icons/hicolor/}"
        done
        gtk-update-icon-cache -q -t /usr/share/icons/hicolor 2>/dev/null || true
        install -Dm644 dist/jelly-mimeapps.list "${11}"
        install -Dm644 dist/jelly-appimage.desktop "${12}"
        # ananicy (CachyOS) runs the login screen, and so every session, at
        # nice 16: this puts the compositor first again.
        [ ! -d /etc/ananicy.d ] || install -Dm644 dist/jelly.rules "$7"
        install -Dm755 dist/jelly-hotspot /usr/local/bin/jelly-hotspot
        install -Dm644 dist/jelly-hotspot.rules "$9"
        install -Dm644 dist/jelly-hotspot.policy /usr/share/polkit-1/actions/org.jelly.hotspot.policy
        for phy in /sys/class/ieee80211/*; do /usr/local/bin/jelly-hotspot "${phy##*/}"; done
        install -Dm644 dist/jelly-dropd.service /usr/lib/systemd/user/jelly-dropd.service
        install -Dm644 dist/org.jelly.Drop.service /usr/share/dbus-1/services/org.jelly.Drop.service
        install -Dm755 dist/jelly-drop-port /usr/local/bin/jelly-drop-port
        /usr/local/bin/jelly-drop-port open || true
        sh dist/needs
    ' sh "$session" "$pam" "$target" "$portals" "$portal" "$files" "$ananicy" "$locked" "$hotspot_rules" "$reel" "$mimeapps" "$appimage"
    # What jelly-update compares the repository with.
    state=${XDG_STATE_HOME:-$HOME/.local/state}/jelly
    mkdir -p "$state" && git rev-parse HEAD >"$state/installed" 2>/dev/null || true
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
        echo "Done. Log out and pick Jelly on the login screen."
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
