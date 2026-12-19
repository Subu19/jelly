---
name: quality
description: Jelly's batch quality review. Reviews everything merged to main since the last review against the laws and the engineering standard, in one pass, and reports ranked findings. Run daily or after a burst of updates; fixes are not reviewed one by one.
---

Review what landed on `main` since the last review. $ARGUMENTS may name a different range or an area.

1. `git fetch origin --tags`. The range is `reviewed..origin/main`; if the tag `reviewed` does not exist, the last 24 hours of `origin/main`. Nothing in the range: say so and stop.
2. List the merged pull requests in the range (`git log --merges --oneline <range>`) and the files changed (`git diff --stat <range>`).
3. Start `reviewer` agents on `git diff <range>`, split by area so each reads one: `crates/` and `shell/`, and `dist/` with `install.sh` when they changed. Start them in one message. Under about 400 changed lines, one reviewer takes it all. Give each the range and its paths, nothing else.
4. Open each finding yourself in the code and drop what you cannot confirm.
5. Read `jelly msg perf` from the live session if you can reach it, and compare with the budgets in `docs/engineering.md`.
6. Report to the owner, most severe first: file and line, what happens to a user, the fix. Then what was not read. Change nothing yet.
7. When the owner says go (or said so in $ARGUMENTS), fix the confirmed findings through the fix lane as one pull request. Then move the tag: `git tag -f reviewed origin/main && git push -f origin reviewed`.
