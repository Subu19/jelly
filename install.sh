#!/bin/sh
# Builds Jelly and installs it as a session to pick on the login screen.
# Run it as yourself: it asks for your password when it copies the files.
#
#   ./install.sh            build and install
#   ./install.sh build      only build, into target/release
#   ./install.sh remove     take it out again. Your settings stay.
set -eu
cd "$(dirname "$0")"

session=/usr/share/wayland-sessions/jelly.desktop
pam=/etc/pam.d/jelly
target=/usr/lib/systemd/user/jelly-session.target
portals=/usr/share/xdg-desktop-portal/jelly-portals.conf
portal=/usr/share/xdg-desktop-portal/portals/jelly.portal
# Files, offered for folders. Being offered does not make it the default.
files=/usr/share/applications/jelly-files.desktop
ananicy=/etc/ananicy.d/jelly.rules

[ "$(id -u)" -ne 0 ] || { echo "Run this as yourself, not as root." >&2; exit 1; }

# What a new machine lacks to build at all. Arch only; elsewhere the README
# names the packages.
tools() {
    command -v pacman >/dev/null || return 0
    build='base-devel git seatd libinput libdrm mesa libdisplay-info libxkbcommon wayland pam fontconfig freetype2'
    command -v cargo >/dev/null || build="$build rustup"
    # shellcheck disable=SC2086
    missing=$(pacman -T $build) || true
    if [ -n "$missing" ]; then
        echo "Installing what the build needs:" $missing
        # shellcheck disable=SC2086
        sudo pacman -S --needed --noconfirm $missing
    fi
    # A new rustup has no toolchain yet; ours is named in rust-toolchain.toml.
    if command -v rustup >/dev/null && ! cargo --version >/dev/null 2>&1; then
        rustup toolchain install "$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)" --profile minimal
    fi
}

build() {
    tools
    cargo build --release -p jelly
    # The shell needs Rust 1.100.1 or later. A private one may be in target/.
    own=$PWD/target/toolchain/bin
    if [ -x "$own/cargo" ]; then
        (cd shell && RUSTC=$own/rustc PATH=$own:$PATH "$own/cargo" build --release)
    else
        (cd shell && cargo build --release)
    fi
    # Not over a program that is running.
    cp shell/target/release/jelly-shell target/release/jelly-shell.new
    mv target/release/jelly-shell.new target/release/jelly-shell
}

case "${1:-install}" in
build)
    build
    ;;
install)
    build
    # The updater builds from this very repository.
    sed "s|^repo=@REPO@$|repo='$PWD'|" dist/jelly-update > target/jelly-update
    # What is new, read before the copy changes it.
    changed=
    for program in jelly jelly-shell; do
        cmp -s "target/release/$program" "/usr/local/bin/$program" || changed="$changed $program"
    done
    sudo sh -eu -c '
        # Each next to its place, then renamed over it: a running program
        # is never written into, and one that did not change is left alone.
        for new in target/release/jelly target/release/jelly-shell target/jelly-update; do
            to=/usr/local/bin/${new##*/}
            cmp -s "$new" "$to" && continue
            install -Dm755 "$new" "$to.new"
            mv -f "$to.new" "$to"
        done
        install -Dm644 dist/jelly.desktop "$1"
        # Our rules build on those of Arch. Elsewhere the lock screen uses
        # the rules for logging in, which are always there.
        [ ! -e /etc/pam.d/system-local-login ] || install -Dm644 dist/jelly.pam "$2"
        install -Dm644 dist/jelly-session.target "$3"
        install -Dm644 dist/jelly-portals.conf "$4"
        install -Dm644 dist/jelly.portal "$5"
        install -Dm644 dist/jelly-files.desktop "$6"
        # ananicy (CachyOS) runs the login screen, and so every session, at
        # nice 16: this puts the compositor first again.
        [ ! -d /etc/ananicy.d ] || install -Dm644 dist/jelly.rules "$7"
        sh dist/needs
    ' sh "$session" "$pam" "$target" "$portals" "$portal" "$files" "$ananicy"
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
        systemctl is-enabled display-manager.service >/dev/null 2>&1 ||
            echo "There is no login screen here: log in on a text console and run: exec jelly session"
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
    sudo rm -f /usr/local/bin/jelly /usr/local/bin/jelly-shell /usr/local/bin/jelly-update \
        "$session" "$pam" "$target" "$portals" "$portal" "$files" "$ananicy"
    systemctl --user daemon-reload || true
    ;;
*)
    sed -n '2,7p' "$0"
    exit 1
    ;;
esac
