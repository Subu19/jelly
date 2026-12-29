# Releases

A release is what `jelly-update` installs on every machine. Merging to `main`
changes nothing for anyone until a release is made.

## Making one

```sh
git switch main && git pull
make release V=v0.2.0     # the same as: dev/release publish v0.2.0
```

`make build V=v0.2.0` stops before publishing, with the archive in
`target/release-out`. It needs Docker; publishing needs `gh`, signed in.

It builds only what is committed, inside Debian 13 (`dev/release.Dockerfile`),
whatever the machine runs. The first build takes a while; later ones reuse
Docker volumes named `jelly-release-*`, which are emptied past 20 GB.

## What is in it

| File | What |
|---|---|
| `jelly-x86_64.tar.gz` | the programs, `dist/`, `install.sh` and `VERSION` |
| `VERSION` | tag, commit time, repository: what `jelly-update check` reads |

A release is newer when its commit is: a build from your own code that is newer
than the latest release is left alone.

## Who can release

Anyone who may push to the repository: GitHub's permissions are the only
check. Releases install as root and are not signed, so a stolen account or
token of any of them reaches every machine that updates. Keep two-factor login
on, and remove people who should no longer release.

A fork releases to its own repository: the updater follows the one the
release was built from.

## Where it runs

x86_64, systemd, glibc 2.41 or newer. Other machines, ARM among them, build
from the code with `./install.sh`. Debian 13 and Ubuntu do not package
`xwayland-satellite`, so X11 apps need it installed by hand there.
