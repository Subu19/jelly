---
name: fix
description: Jelly's fix lane. One or several small fixes or tweaks, done by the lead itself and delivered as one pull request in minutes. Use for bugs, wrong looks and small additions the owner points out.
---

Deliver $ARGUMENTS through the fix lane of `docs/agents.md`. Speed matters here: the owner is waiting.

1. List every separate thing asked for. All of them go on one branch off `origin/main`.
2. For a bug the owner saw on their machine: read the live session log and `coredumpctl` there first. They have found what tests missed.
3. Find each cause with CodeGraph, including every caller of what you change. Fix causes, in shared code, once.
4. Do it yourself. No workers. If one item turns out to be a feature (a new surface, a new protocol, both compositor and shell), take it out, finish the rest, and say it needs `/feature`.
5. A fix in `jelly-core` or the shell's data gets a test. A fix that touches something running in the background is checked against law 1.
6. Format, then `dev/check` on the build machine. Nothing more.
7. One pull request, merge it, and tell the owner in a line per item: what changed, and whether to restart Jelly (the compositor changed) or not.
