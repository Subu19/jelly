# Working on Jelly

The rules are in [CLAUDE.md](CLAUDE.md), for people and agents alike. The
standard a change is held to is [docs/engineering.md](docs/engineering.md);
how the agents work together is [docs/agents.md](docs/agents.md).

## Build and test

The libraries to install are in the [README](README.md#install).

```sh
dev/check          # only what your change needs
dev/check full     # everything, with clippy
```

`crates/jelly/tests` starts whole sessions without a display. They need a
GPU and skip themselves without one, so **run them on a real machine before
you send a change to the compositor**. There is no CI yet; this is the check.

To try a build without touching the session you use, see "To try it" in the
README.

## Where things live

- `crates/jelly-core`: layout, springs and settings. No graphics, so every
  rule here has a test. New rules go here first.
- `crates/jelly-glass`: the lens shader.
- `crates/jelly`: the compositor. It carries out what the core decides.
- `shell`: bar, launcher, panels, settings. A workspace of its own.

## Changes

- One change per pull request, with a test when it fixes a bug in the core
  or the shell's data (`pages.rs`, `settings.rs`, `radio.rs`, `find.rs`).
- Nothing slow on the compositor's main loop or the shell's UI thread:
  processes, D-Bus, files and pictures go to a thread.
- Everything that moves runs on a `Spring` from `jelly-core`, so it can be
  interrupted. No timers that step a position.
- Commit messages say what the user sees: `fix: sliders stay where they are
  let go`.
- `main` is what `jelly-update` installs on people's laptops. It must always
  build and log in.
