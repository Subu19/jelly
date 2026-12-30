# Jelly

A Wayland compositor (Rust, Smithay) with its own shell (GPUI): bar, launcher, panels, Settings, Files, lock screen. It is someone's daily desktop: a late frame, a lost session or a fan that spins for nothing is a bug.

You are probably an agent. These rules are the same for every agent and every human, so that ten of us build one product and not ten.

## Map

| Where | What | Rule |
|---|---|---|
| `crates/jelly-core` | layout, springs, settings, IPC types, theme tokens. No graphics | every rule has a unit test; new logic goes here first |
| `crates/jelly-glass` | the lens shader and its quality ladder (`Rung`) | |
| `crates/jelly` | the compositor. Carries out what core decides | session tests in `tests/session.rs` |
| `shell/` | the GPUI shell, a Cargo workspace of its own | |
| `shell/jelly-ui/` | the toolkit the shell and Jelly's apps are drawn with | parts in `src/ui/`, tokens in `src/theme.rs`; plan in [docs/jelly-ui.md](docs/jelly-ui.md) |
| `shell/<app>/` | Jelly's apps (`shell/reel/`; Files next): a crate and a program each, `jelly-<app>`, built on `jelly-ui` alone | follow [docs/apps.md](docs/apps.md) |
| `drop/` | Drop, files to and from phones: `jelly-dropd`, a program of its own with no window | only `src/engine.rs` touches LocalSend's engine; `engine/` is a copy, never edited. [docs/drop.md](docs/drop.md) |
| `dist/`, `install.sh` | what gets installed, and the updater | `jelly-update` installs the latest release on real laptops; `dev/release` makes one from `main` ([docs/releases.md](docs/releases.md)) |

Find code with CodeGraph (`codegraph_explore`, or `codegraph explore "<question>"`) before grep, when `.codegraph/` exists.

## The laws

Break one only with the owner's word, and say so in the pull request.

1. **Work only when seen.** Every thread, process, timer, stream and redraw has a reason a user could see right now. It stops entirely when hidden, covered by a fullscreen window, locked, or the screens are off. How: [docs/engineering.md](docs/engineering.md).
2. **Never block the two hot threads**: the compositor's main loop and the shell's UI thread. Processes, D-Bus, files and pictures go to a thread.
3. **Events, not polling.** A sleep loop or repeating timer carries a `// cost:` comment: why no event exists, how often it wakes, when it stops. `dev/check` refuses one without.
4. **Reuse before you write.** Parts come from `shell/jelly-ui/src/ui/`, colours and sizes from its `theme.rs`, motion from `Spring` (`jelly-core`), glass from the four materials in `pane::style`. A new part, token, IPC message, thread, config key or dependency is listed under "New things" in the pull request, with why what exists did not fit.
5. **Looks follow [docs/design.md](docs/design.md).** Do not decide a look per screen. A mismatch on one screen is fixed in the shared part, for all of them.
6. **Old and new work together.** A new IPC field gets `#[serde(default)]`: the shell reloads without the compositor.
7. **Fail soft.** A missing service leaves its control out. No `unwrap` on anything the outside world decides. A compositor crash costs the user their session.
8. **Finished, or said to be a slice.** Empty state, error state, keyboard, both tones, two monitors. Not done: say exactly what is missing.

## How work flows

Full version: [docs/agents.md](docs/agents.md). In short:

- **Fix lane** (the default): do it yourself, no workers. Several small fixes from one message go on one branch, one build, one pull request.
- **Feature lane**: a short spec with its cost ledger, then builders (`.claude/agents/builder.md`) on slices that share no files, then one reviewer, then the lead lands everything ready with **one** full test run.
- Check with `dev/check`. It picks the smallest set of checks for what you changed. `dev/check full` is for the lead, before landing.
- Jelly builds on Linux only. Never build on macOS; only `cargo fmt` runs anywhere.
- Never push to `main`. Pull request, then merge.
- Commit messages say what the user sees: `fix: sliders stay where they are let go`.

## Done means

- `dev/check` passes on a Linux machine, and you say which tier ran.
- Anything that draws or runs in the background: the cost ledger is in the pull request, with `jelly msg perf` before and after.
- You say what you did not check, and what only eyes on a real screen can judge. Nothing is "verified on screen" unless a person looked.
