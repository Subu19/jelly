---
name: feature
description: Jelly's feature lane. Designs a feature with its cost ledger, cuts it into slices that share no files, runs builders and one reviewer, and lands it with a single full test run. Use for a new surface, a new protocol, or work across compositor and shell.
---

Build $ARGUMENTS through the feature lane of `docs/agents.md`.

1. **Design the whole thing**, as its owner: what a daily user needs from it, not only what was asked. Look at how the nearest existing feature is built (CodeGraph) and at `docs/design.md`.
2. **Write the spec** in the conversation, under 30 lines:
   - what the user sees
   - each state from `docs/engineering.md`, with what the feature does in it
   - the cost ledger
   - the slices, and the files each owns
   - new things (parts, tokens, IPC, config keys, dependencies), each with why
   Go on without waiting, unless a choice is costly to undo.
3. **Land the contract first**, yourself, if slices share an IPC message, config key or jelly-ui part.
4. **One `builder` per slice**, at most three at once, all started in one message. Brief each with the template in `docs/agents.md`: fifteen lines, no rules, no theories. One slice only: build it yourself instead.
5. **One `reviewer`** on the whole feature's diff. Give it the branches, not your opinion. Fix what it confirms.
6. **Land**: merge the ready pull requests into one local branch, `dev/check full` once, then merge them.
7. **Tell the owner**: what they can now do, whether to restart Jelly, the perf numbers before and after, and what only their eyes can judge.
