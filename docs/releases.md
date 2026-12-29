# Releases

A release is what `jelly-update` installs on every machine. Merging to `main`
changes nothing for anyone until a release is made.

## Making one

```sh
git switch main && git pull
dev/release publish v0.2.0
```

`dev/release build v0.2.0` stops before publishing, with the archive in
`target/release-out`. It needs Docker; publishing needs `gh`, signed in.

It builds only what is committed, inside Debian 13 (`dev/release.Dockerfile`),
whatever the machine runs. The first build takes a while; later ones reuse
Docker volumes named `jelly-release-*`, which are emptied past 20 GB.

## What is in it

| File | What |
|---|---|
| `jelly-x86_64.tar.gz` | the programs, `dist/`, `install.sh` and `VERSION` |
| `jelly-x86_64.tar.gz.sig` | its signature |
| `VERSION` | tag, commit time, repository: what `jelly-update check` reads |
| `release.pub` | the public half of the key |

A release is newer when its commit is: a build from your own code that is newer
than the latest release is left alone.

## The key

Releases install as root, so whoever holds the key controls every machine that
updates from it.

- It is `~/.config/jelly-release/key`. Keep a copy somewhere safe: without it,
  installed machines accept no further update until reinstalled by hand.
- To put a passphrase on it: `ssh-keygen -p -f ~/.config/jelly-release/key`.
- A machine checks against the key it already has
  (`/usr/local/share/jelly/release.pub`), never the one in the download.

A fork makes its own key, puts the public half in `dist/release.pub` as
`jelly ssh-ed25519 AAAA…`, and releases to its own repository.

## Where it runs

x86_64, systemd, glibc 2.41 or newer. Other machines, ARM among them, build
from the code with `./install.sh`. Debian 13 and Ubuntu do not package
`xwayland-satellite`, so X11 apps need it installed by hand there.
