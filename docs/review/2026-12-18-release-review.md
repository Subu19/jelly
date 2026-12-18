# Jelly: release review

18 December 2026, at commit `f7ce828` (the screenshot tool). Written for the
question: is this ready for other people to install, and what stands in the
way?

**Short answer: not yet, but it is close, and the foundations are better than
the question expects.** The motion core and the compositor are sound. What
is missing is at the edges: installing on anything but your laptop, what
happens when something fails, and a shell that looks the same everywhere.

How this was done: four reviewers read the code by area (compositor, core
and glass, shell, screenshot tool), about 30,000 lines; a few files were only
searched, and they are listed at the end. The 20 numbered findings were then
each opened and confirmed in the code by hand; the smaller ones in the list
after them were not all re-checked. The `jelly-core` tests were run (126
pass). **Nothing was run on real hardware**: this review was made on a Mac,
where the compositor and shell do not build. Every statement about
smoothness comes from reading, not from watching. Findings marked *unsure*
name the one check that settles them.

## What this repo does

Jelly is a Wayland compositor (the program that draws every window and reads
every key) for Linux laptops, with its own bar, launcher, panels, lock
screen and screenshot tool. The load assumed here: one person on one laptop,
one or two monitors, up to 165 Hz, all day, with their real work open.
"Breaks" therefore means: locked out, session lost, a frame late, or a
setting gone.

## Fixed on this branch

These were small. All tests were then run on the Linux laptop, on this
branch at `683dbeb` (results below the table). Each is one of
the numbered findings below.

| | Change | Checked by |
|---|---|---|
| 1 | `install.sh` installs the lock screen's PAM file only where its include exists | reading; needs one lock on Ubuntu |
| 2 | README starts the trial session with `exec` | – |
| 3 | The watchdog allows 60 s for the first sign of life | unit test, passes |
| 4 | Settings no longer treat an unreadable `config.toml` as empty | builds; no test of its own |
| 5 | Wi-Fi and Bluetooth panels show "working…" and what went wrong | unit test, passes |
| 6 | Esc right after Enter in the screenshot tool no longer saves | builds; no test of its own |
| 8 | A spring given a non-number recovers; `[goo]` settings are clamped | unit tests, pass |
| – | `rust-toolchain.toml` names the Rust version the shell needs | – |
| – | README: what to install to build, more runtime packages, two wrong sentences, pictures | – |
| – | `CONTRIBUTING.md`, `SECURITY.md` | – |

On the laptop (CachyOS, Intel graphics), in a clone of its own so the
working folder was not touched:

| Suite | Result |
|---|---|
| compositor unit tests | 14 passed |
| whole sessions (`crates/jelly/tests`), with the GPU | 88 passed |
| `jelly-core` | 126 passed |
| `jelly-glass`, unit and lens | 16 passed |
| shell | 52 passed |

Nothing failed. This shows the changes build and break no test. It does
not show them on screen: nobody has yet looked at the Wi-Fi error line,
locked and unlocked, or started a slow session.

One CI run was started and then stopped, by choice: checks are done on the
laptop for now. Before it stopped it showed that the shell with these
changes compiles on Linux, and that `cargo clippy -- -D warnings` in `shell`
fails on 10 older style warnings (`audio.rs:112`, `bar.rs:57`,
`device.rs:55`, `notices.rs:96`, `panel.rs:169`, `radio.rs:231` and `236`,
`main.rs:288`, `607` and `788`). The compositor's run did not finish.

Everything else below is still open.

## Must fix before anyone else installs it

1. **The lock screen refuses every password outside Arch** (`dist/jelly.pam:2`, `install.sh`, `crates/jelly/src/password.rs:131-135`)
   - **What this is:** The lock screen checks the password with rules in `/etc/pam.d/jelly`, which say "use `system-local-login`".
   - **Problem:** That file exists on Arch only. On Ubuntu or Fedora the rules point at nothing, every password fails, and the user is locked out until they find another terminal.
   - **Fix:** Done here: the file is installed only where `system-local-login` exists; elsewhere Jelly already falls back to `login`. *Unsure* until one person locks and unlocks on Ubuntu.
   - **If we skip it:** The first non-Arch user loses their session at the first lock.

2. **A crash behind the lock screen leaves a logged-in terminal** (`README.md`, `crates/jelly/src/supervisor.rs:104-106`)
   - **What this is:** The README tells people to log in on a text terminal and start Jelly from there.
   - **Problem:** If Jelly crashes or is killed while locked, the supervisor returns to that terminal, which is logged in. The lock itself is sound; this walks around it.
   - **Fix:** Done here: the README says `exec ./target/release/jelly session`, so the login ends with Jelly. Starting from the login screen was always fine.
   - **If we skip it:** A locked laptop is one crash away from open.

3. **The watchdog can kill a healthy session** (`crates/jelly/src/supervisor.rs`, `crates/jelly/src/main.rs`, `start_heartbeat`)
   - **What this is:** A second process ends Jelly when it gives no sign of life for 10 seconds.
   - **Problem:** The 10 seconds started before Jelly could send its first sign: opening the GPU, compiling shaders and setting up every monitor come first. A slow start was killed at login. Also, one lost page flip (the "picture is shown" message from the graphics driver) silences the heartbeat and ends the session without trying to recover.
   - **Fix:** The first half is done here (60 s until the first sign; the price is that a start that truly hangs shows a black screen for a minute, not 10 seconds). Still open: when all screens are stuck for 5 s, reset the card once, as `wake_up` in `tty.rs` already does, before going silent.
   - **If we skip it:** Random "it logged me out" reports that nobody can reproduce.

4. **Settings can destroy `config.toml`** (`shell/src/controls.rs`, `load`; `shell/src/settings.rs`, `save`)
   - **What this is:** The settings sheet reads the config, changes one value and writes it back, keeping comments.
   - **Problem:** A file that could not be read counted as empty, so the first toggle wrote a new file over the user's. Still open: if `config.toml` is a link into a dotfiles folder, saving replaces the link with a plain file.
   - **Fix:** The first is done here. For the second, `std::fs::canonicalize(path)` before writing beside it.
   - **If we skip it:** Someone loses their key bindings to a permission slip.

5. **Wi-Fi and Bluetooth failures were invisible** (`shell/src/pages.rs`, `shell/src/radio.rs:43`)
   - **What this is:** The panels join networks and connect devices in the background.
   - **Problem:** The error was stored and never drawn. A wrong password looked like 45 seconds of nothing, then the same list.
   - **Fix:** Done here: "working…" while a job runs, then the last line of the tool's error under the title. Nobody has seen it on screen yet: a long line may be cut off in the 350-pixel panel. Still open: rows stay clickable during a job, so a second click starts a second `nmcli`.
   - **If we skip it:** Wi-Fi "does not work" for anyone who mistypes once.

6. **The screenshot tool saves something other than what you framed** (`shell/src/shot.rs`, `take`; `crates/jelly/src/capture.rs:182-187, 224-249`)
   - **What this is:** On Enter the shell hides its toolbar, waits 90 ms, and asks the compositor to photograph the live screen again and cut the part out.
   - **Problem:** Four ways to a wrong picture, all with the success flash:
     - Two monitors: the cut is taken from the monitor that has focus at that moment, not the frozen one.
     - A slow frame: the toolbar, handles or a new notification are in the file, because 90 ms is a guess.
     - `~/Pictures` full or read-only: no file and no clipboard, only a log line.
     - A corner dragged onto its opposite: size zero, nothing saved.
   - **Fix:** Build the saved picture in the shell from the frozen pixels plus the marks, which it already holds. Until then: send the monitor's name with the request, give corners a minimum size, copy to the clipboard even when the file fails, and send a failure back so the shell can say so.
   - **If we skip it:** A screenshot tool that sometimes lies is worse than none; people stop trusting it after the first miss.

7. **Panels cannot scroll** (`shell/src/controls.rs:110`, and the `render` of the same file)
   - **What this is:** Wi-Fi, Bluetooth, sound and notices open as panels sized to their rows, at most 620 pixels tall.
   - **Problem:** Only the settings card scrolls. With 13 Wi-Fi networks or 10 old notices the last rows, "Clear all" and "Wi-Fi settings…" are outside the panel, and the keyboard focus goes to rows nobody can see.
   - **Fix:** Wrap the rows in a scrolling `div`, as the settings card does.
   - **If we skip it:** Unusable Wi-Fi panel in any office or apartment block.

8. **One bad number froze motion for good** (`crates/jelly-core/src/spring.rs`, `crates/jelly-core/src/config.rs`)
   - **What this is:** Everything that moves follows a spring. Programs can send positions to Jelly through its socket, and `[goo]` in the config tunes the drops.
   - **Problem:** A value that is not a number (JSON `1e39` becomes infinity) stayed in the spring for ever, so the screen redrew every frame until restart. `stagger = 35`, typed as milliseconds, made a drop wait 35 seconds while drawing nonstop.
   - **Fix:** Done here, with tests. Still open: the socket itself still accepts such numbers; refuse them in `answer()` (`crates/jelly/src/ipc.rs`). And `Knobs` takes any number of knobs in one message; cap it at 64 (`crates/jelly/src/island.rs`).
   - **If we skip it:** A typo costs a battery.

9. **Nothing checked a change before it reached users** (no `.github/`, `crates/jelly/tests/common/mod.rs:135-139`)
   - **What this is:** There are 88 tests that run whole sessions, and good ones.
   - **Problem:** Nothing runs them unless you remember to. They also need a GPU and skip themselves without one, so a hosted CI would show green without testing the compositor.
   - **Fix:** For now, by hand on the laptop before each push to `main`: `cargo test --workspace && (cd shell && cargo test)`. A git `pre-push` hook makes it hard to forget. Add hosted CI later for format, clippy and the tests that need no GPU.
   - **If we skip it:** A broken login ships because the check was green.

10. **Every push to `main` is a release** (`dist/jelly-update`)
    - **What this is:** `jelly-update` builds and installs whatever is on `main`, then restarts the session.
    - **Problem:** There are no versions. A commit that builds but cannot log in reaches every user at their next update, and there is no way back: the old program was overwritten.
    - **Fix:** Tag releases (`v0.1.0`) and make the updater follow the newest tag. Before installing, copy the running `jelly` to `jelly.old`, and have the supervisor start `jelly.old` when the new one dies within its first 30 seconds.
    - **If we skip it:** One bad afternoon of yours becomes everyone's reinstall.

## Should fix

11. **One animation anywhere slows a fullscreen game** (`crates/jelly/src/render.rs:142-145, 165`)
    - **What this is:** A fullscreen window can go straight to the monitor without Jelly drawing it (direct scanout), with variable refresh.
    - **Problem:** "Something is moving" is one flag for the whole session. A notification growing the pill, or the blob on a second, empty monitor, turns scanout and variable refresh off and on under the game, and makes every monitor redraw its whole scene.
    - **Fix:** Decide `covered` and `again` from that monitor's own state.
    - **If we skip it:** Stutter in games and video each time anything else moves. This is the largest gap to "as smooth as iOS".

12. **The bar makes Jelly redo its whole layout 165 times a second** (`crates/jelly/src/handlers.rs:193-202`)
    - **What this is:** When a bar or panel sends a new picture, Jelly rearranges.
    - **Problem:** Every such picture runs the full `refresh()`: placements, every window, every surface. An animating bar does this each frame.
    - **Fix:** Call `refresh()` only when the size, reserved edge or keyboard wish of the surface changed; otherwise only redraw.
    - **If we skip it:** Wasted time in exactly the frames that should be smoothest.

13. **The files sheet reads the disk on the drawing thread** (`shell/src/files.rs:39-46, 142-146, 344-347`)
    - **What this is:** Arrow keys preview the folder under the cursor; "Move to trash" runs `gio`.
    - **Problem:** Both wait on the one thread that draws the bar, pill and notices. Arrow onto `node_modules` or a hung network drive and the whole shell stops. A failed trash closes the menu and says nothing.
    - **Fix:** Read on the background executor and swap the column in; run `gio` on a thread and flash on failure.
    - **If we skip it:** The shell freezes in the one place people browse big folders.

14. **Sliders start hundreds of processes** (`shell/src/system.rs:180-186`, `shell/src/controls.rs`, `shell/src/settings.rs`, `set_level`)
    - **What this is:** Dragging volume or brightness runs a command per percent; dragging a settings slider writes the config per percent.
    - **Problem:** One drag from 0 to 100 is about 100 threads and 800 processes, unordered, so "57%" can land after "58%" and the thumb jumps back. A settings drag rewrites and reloads the config up to 100 times.
    - **Fix:** One worker with a "newest value wins" slot and one refresh at the end; skip the save when the value did not change.
    - **If we skip it:** The control people touch most is the least smooth.

15. **Sharing the screen costs frames** (`crates/jelly/src/capture.rs:119-123`)
    - **What this is:** Each shared frame is drawn a second time for the watcher.
    - **Problem:** It makes a new damage tracker (so it redraws everything) and then waits for the GPU on the main loop. The comment there already says so.
    - **Fix:** Keep one tracker per capture and wait for the fence in the event loop.
    - **If we skip it:** Animations drop frames during every video call.

16. **The shell has no design system** (all of `shell/src`)
    - **What this is:** Sizes, colours and corners are typed where they are used.
    - **Problem:** 298 `px(…)` numbers against 2 named ones. 14 font sizes, among them 12, 12.5, 13, 13.5, 14, 14.5 and 15. 16 corner radii. Rows are 30, 40, 46 or 50 high. A chosen row is `accent` at 0.22 in one list, 0.20 in the next and white at 0.08 in files. The shell's ink (`ecf0ee`) is not the compositor's (`dfe6ea`). No font is named, so each machine picks its own.
    - **Fix:** In `shell/src/theme.rs`: a type scale of four sizes, a spacing scale, three radii, one `row()` and one `selected()`, and the ink from `jelly-core::theme`. Then replace literals file by file. See the scorecard below.
    - **If we skip it:** It keeps looking like several apps. This, not speed, is the distance to iOS.

17. **The keys change from one panel to the next** (`shell/src/controls.rs`, `shell/src/panel.rs`, `shell/src/files.rs`, `crates/jelly/src/input.rs:88-108`)
    - **What this is:** Three kinds of panel, and three sets of keys.
    - **Problem:** Typing filters in the launcher and files, but moves (H J K L) in Wi-Fi. Esc closes at once in the launcher but clears the text first in files. Tab is "next row", "next page" or nothing. With Super, L is right; in the overview and resize mode L is up and J is left. The files menu cannot be reached by keyboard at all.
    - **Fix:** One rule everywhere: type filters, arrows move, Esc clears text then closes, Enter acts, Tab goes to the next group. H J K L mean left, down, up, right in every mode.
    - **If we skip it:** "The keyboard comes first" is the first line of the README; this is where it is least true.

18. **Shut down, restart, log out and update run on one Enter** (`shell/src/pages.rs`, `shell/src/find.rs`)
    - **What this is:** The launcher finds "Shut down" when you type `shut`.
    - **Problem:** Enter does it, with unsaved work open. "Update Jelly" rebuilds and then closes every window on one click.
    - **Fix:** A second press: the row turns to "Enter again to shut down" for three seconds.
    - **If we skip it:** Somebody loses a document to a typo.

19. **Two places where motion is not on a spring** (`crates/jelly/src/render.rs:73-75`, `crates/jelly-core/src/centre.rs:88`)
    - **What this is:** The glass lowers its quality when the GPU is late. The blob moves with the music.
    - **Problem:** The quality switch measures a cost that depends on the quality it picked, so on a slow GPU it can flip every few frames, and each flip redraws all glass (*unsure*: needs a slow GPU to see). The music level arrives 30 times a second and is applied raw to shapes drawn 165 times a second: visible steps beside otherwise smooth motion.
    - **Fix:** Once "slow", stay slow until motion ends. Run the four music bands through four `Spring`s.
    - **If we skip it:** Shimmer on weak laptops and a blob that ticks.

20. **Wi-Fi, apps and watchers go stale** (`shell/src/radio.rs`, `load`, `shell/src/main.rs`, `shell/src/device.rs:71-91`, `shell/src/audio.rs`)
    - **What this is:** Lists and indicators the shell fills once.
    - **Problem:** Hidden networks are dropped with no "Other…" row. Company networks (802.1X) get a plain password box that must fail. A saved network is matched by its profile name, so "Home 1" asks again. The list refreshes only when the panel opens. Apps are read once at start, so a newly installed app is missing until restart. When `pactl subscribe` exits, the orange "microphone in use" dot keeps its last value for ever.
    - **Fix:** Rescan while the panel is open; hand 802.1X and hidden networks to `nmtui` or a settings row and say so; reload apps when the launcher opens; restart the two watchers with a short wait.
    - **If we skip it:** A privacy light that can be wrong, and small "it's broken" moments every day.

**Left out: 31 smaller findings.** The ones worth knowing:

- Apps cannot start their own move or resize (no `move_request` in the compositor): dragging a GTK header bar does nothing.
- Menus of bars other than Jelly's close at once (`handlers.rs:316-320`). *Unsure*, try waybar.
- On a monitor at scale 2 the pointer is a 24-pixel picture stretched, and new menus get the first monitor's scale (`cursor.rs`, `handlers.rs`).
- Keys do not repeat on the lock screen: holding Backspace removes one letter (`input.rs:238-241`).
- The lock screen never calls `pam_acct_mgmt`, so an expired account still unlocks; a timed-out password check leaves its helper running (`password.rs`, `lock.rs`).
- A mistake in the config at login silently means all defaults, with one log line (`main.rs:154-158`). Show a notice.
- The clipboard keeper puts back a password that a tool cleared on purpose, if the tool did not mark it (`copies.rs:290-294`). Say so in the README, or add a switch.
- Up to 480 MB of copied pictures are kept (`copies.rs:32-35`).
- The frozen screenshot can stay on disk, and lands in `/tmp` when `XDG_RUNTIME_DIR` is unset (`capture.rs:195-197`).
- Undo in the middle of a drag bends the mark before it (`shot.rs`, `drag_to`).
- The text tool leaves empty marks to undo and cannot type with an input method.
- The sound panel's "default output" mark is the charging bolt (`controls.rs`, `Tail::Check`).
- "Time left" can read a mouse's battery (`system.rs:86-88`).
- `look = "minimal"` promises that nothing moves, but the music meter still does: the shell is never told the look.
- Variable refresh is reported to apps as a fixed rate (`tty.rs:672-673`).
- 16 `ponytail:` comments are left in the source. Reword them before publishing.
- Dead outside tests: `Goo::hit`, `Goo::is_open`, `Tuning::SNAP`, `SMOOTH`, `BOUNCY`, `GlassElement::padded_bounds`.
- Written twice: the notice card (`pill.rs`), the volume parser, the command runner, the power actions, the restart limiter.

## Consistency scorecard (the shell)

| Area | State | What to do |
|---|---|---|
| Colours | Partly named. 21 `white().opacity(x)` with 8 different strengths; one raw orange | Name five surfaces and three inks; nothing else allowed |
| Sizes, corners, spacing | Not named | A spacing scale (4, 8, 12, 16, 24) and three radii |
| Type | 14 sizes, no font | Four sizes, one named font with a fallback |
| Rows and lists | Three kinds | One row, one selected state |
| Motion | All in the compositor, which is right. Inside panels nothing moves: text and rows swap at once | Keep it so, but fade list changes through the existing springs |
| Keys | Three models | Finding 17 |
| Empty, loading, error | Mixed wording and capitals; errors only in settings | One `Note` style, one tone: "Looking…", "Nothing here", then the reason |
| Reduced motion | `minimal` not passed to the shell | Add `look` to the state the shell receives |

## What is good, and should stay

This is not politeness; these are the reasons the project is worth finishing.

- **The motion core is right.** One spring type for everything, solved exactly, so the result does not depend on the frame rate. Velocity is kept when a target changes. Motion comes to a real rest, and an idle desktop draws nothing.
- **Layout is plain data with heavy tests.** Tiling is tested with 10,000 and 20,000 random steps and exact area checks; no seams.
- **Slow work is kept off the main loop** in the compositor almost everywhere: passwords, D-Bus, wallpaper, PNG, clipboard.
- **The lock screen fails closed.** While locked nothing but wallpaper and the lock are drawn, all pointer input is dropped, and if drawing fails the screen is empty, not open.
- **Sandboxed apps are refused** screen capture, the clipboard manager, fake keys and panels.
- **The shell separates data from drawing**, which is why its logic has tests, and why finding 5 was a ten-line fix.
- **Settings are written safely**: checked before saving, rolled back on a mistake, comments kept.
- **No panic that an app can trigger was found.** But note: nothing catches a panic either. One is the end of the session.

## The road to 0.1.0

In this order. Each step is small.

1. Merge this branch. Its tests pass on the laptop. Then look once at each fix on screen: a wrong Wi-Fi password, a lock and unlock, Esc right after Enter in the screenshot tool. Mind commit `3294b4c` on `whole-desktop`, which changes the same Wi-Fi page.
2. Findings 6 and 7 (screenshot truth, scrolling panels). These are what a first user hits in the first hour.
3. Finding 10: tag `v0.1.0-rc1`, make the updater follow tags and keep the old program.
4. One install on a machine that is not yours: another distribution, another GPU (AMD is enough). Fix what that shows. This matters more than any item below.
5. Findings 11 and 12 (smoothness under load), measured with `jelly msg perf` before and after.
6. Finding 16, one file at a time, starting with `theme.rs`.
7. An AUR package (`jelly-git`), so installing is not `git clone` plus `sudo`.

Housekeeping for the repository:

- Move `spikes/`, `prototype/` and `docs/superpowers/` out (a `lab` branch, or delete; history keeps them). They are yours, so this review did not touch them.
- Delete the branches `usable-compositor` and `whole-desktop` if `main` holds them.
- Turn on GitHub's private vulnerability reporting; `SECURITY.md` points at it.
- Add `description` and `repository` to the Cargo manifests, and a description and topics to the GitHub page.

## Verdict

Healthy at the core, not ready at the edges. Fix 6 and 7, tag releases
(10), and test on one machine that is not yours.

Lean: about −200 lines possible from the dead and doubled code listed above, 0 dependencies.

## Not checked

- Anything on real hardware: frame times, the glass quality switch, variable refresh, sharpness at scale 1.25 and 1.5, the watchdog's timing.
- Whether the library lists in the README are complete: nothing was built from them.
- `crates/jelly/src/pane.rs` and `paint.rs` were only searched; `glass-bench.rs` was not read; test bodies were sampled.
- GPUI's own behaviour (picture caches, input methods): its source was not at hand.
- `nmcli` leaving a saved profile after a failed join; which password managers leave the clipboard hint out.
