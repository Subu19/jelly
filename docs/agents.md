# How agents build Jelly

Most of Jelly is written by agents: one lead the owner talks to, and workers the lead starts. This page is how they work so that updates arrive in minutes and all look like one hand wrote them. The rules themselves are in [CLAUDE.md](../CLAUDE.md), which every agent loads by itself: never copy them into a brief.

## What made it slow, and what replaces it

| Before | Now |
|---|---|
| A worker per issue, each with its own build, tests, pull request and merge of `main` | Small things are done by the lead, together, on one branch |
| Every worker ran every test | `dev/check` runs only what the changed files need |
| Five or six builds at once on one laptop | At most three builders; each `CARGO_BUILD_JOBS=4` |
| The full suite per pull request | One full run for everything landing together |
| Workers met in the same files and rebased | Slices share no files; a shared contract lands first |
| Each worker chose its own parts and looks | Reuse is law 4; new things are listed and reviewed |

## Two lanes

**Fix lane.** For anything the lead can hold in its head: a bug, a wrong look, a small addition. Most requests.

1. Read the code with CodeGraph. Find the cause, not the symptom.
2. Fix it yourself. Take every small thing from the same message onto the same branch.
3. `dev/check` on the build machine.
4. One pull request, merge, one line to the owner: what changed, and whether Jelly needs a restart (compositor changed) or not (shell only).

No worker, no reviewer, no full suite. Typing `/fix` starts this lane.

**Feature lane.** For a new surface, a new protocol, or anything across compositor and shell. Typing `/feature` starts it.

1. **Spec**, by the lead, in the conversation, under 30 lines: what the user sees, the states from [engineering.md](engineering.md) with an answer each, the cost ledger, the slices and which files each owns.
2. **Contract first.** If slices share an IPC message, a config key or a jelly-ui part, the lead lands that alone before anyone builds on it.
3. **Build.** One `builder` per slice, at most three at once. Each runs `dev/check`, opens a pull request, and stops.
4. **Review.** One `reviewer` reads the whole feature's diff against the laws and the ledger. Its findings go back to the lead, who fixes small ones directly.
5. **Land.** The lead merges every ready pull request into one local branch, runs `dev/check full` once, then merges them. If the run fails, the lead finds which one broke it and lands the rest.

## Review in batches

Fixes are not reviewed one by one: that would cost more time than the fixes. Instead `/quality` reviews everything merged since the tag `reviewed`, in one pass, split by area, and moves the tag when its findings are fixed. Run it daily, or after a burst of updates. A feature is still reviewed once before it lands, because it adds things that run.

## Slices

- A slice owns files. Two slices never edit the same file.
- Hot files have one owner at a time: `shell/src/main.rs`, `bar.rs`, `pages.rs`, jelly-ui's `ui/menu.rs` and `theme.rs`, `crates/jelly-core/src/ipc.rs`, `crates/jelly/src/state.rs`. If two slices need one, the lead makes the shared change first.
- A slice that cannot be checked alone is too small or cut in the wrong place.

## The brief

Fifteen lines or fewer. A fresh agent every time; never resume a finished one.

```
Goal: <what the user sees when this is done>
Slice: <files you own>
Not yours: <files others own; the contract you build against>
States: <the non-obvious answers from the spec>
Done when: <test name, or the perf number, or the picture>
Where: <folder on the build machine>, branch <name>
```

Not in a brief: the rules, the map, how to build, your own guess at the cause. A worker handed a theory returns it confirmed.

## Which model does what

- Lead: the strongest model there is. It designs, cuts slices, reviews and lands.
- Builder and reviewer: Sonnet 5.6, set in `.claude/agents/`. The reviewer never reviews code it wrote.
- Mechanical sweeps (rename, move, format): Sonnet class.
- Nothing smaller writes code for Jelly.

## Checking

| Command | Runs | For |
|---|---|---|
| `dev/check` | format, the sleep rule, then only what the changed paths need: core tests, the changed shell modules' tests, a compile of what depends on them | every change |
| `dev/check session <name>` | one session test | a compositor change |
| `dev/check full` | everything, with clippy | the lead, once per landing |
| `dev/check sweep` | every sleep and timer in the tree without a `// cost:` | before a quality review |

Tests have missed real bugs that the live log showed at once. For anything a user reported, read the session log and `coredumpctl` on the machine before writing a test.

## The build machine

Jelly builds only on Linux. The lead knows where the build machine is from its own notes; that never goes in the repository.

- One folder per builder, cloned once and reused. `sccache` and `mold` in `~/.cargo/config.toml` make a fresh folder cheap.
- `CARGO_BUILD_JOBS=4` per builder. Someone is using that machine.
- Never touch the folder the updater installs from. Never install or restart a live session unless the owner asks.
- Remove a worktree when its pull request is merged.

## Landing on `main`

Releases are cut from `main` and installed on people's laptops ([releases.md](releases.md)). It always builds and logs in. Never push to it; never merge what did not pass `dev/check`.
