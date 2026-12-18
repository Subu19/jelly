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

build() {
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
    sed "s|@REPO@|'$PWD'|" dist/jelly-update > target/jelly-update
    sudo sh -eu -c '
        install -Dm755 -t /usr/local/bin target/release/jelly target/release/jelly-shell
        install -Dm755 target/jelly-update /usr/local/bin/jelly-update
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
    ' sh "$session" "$pam" "$target" "$portals" "$portal" "$files" "$ananicy"
    # What jelly-update compares the repository with.
    state=${XDG_STATE_HOME:-$HOME/.local/state}/jelly
    mkdir -p "$state" && git rev-parse HEAD >"$state/installed" 2>/dev/null || true
    systemctl --user daemon-reload || true
    echo "Done. Log out and pick Jelly on the login screen."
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
