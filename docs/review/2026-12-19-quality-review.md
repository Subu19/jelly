# Jelly: whole-codebase quality review

19 December 2026, `main` at `0c14239` (#88). Five read-only reviewers, one per area, about 55,000 lines, against the laws in [CLAUDE.md](../../CLAUDE.md) and [engineering.md](../engineering.md).

**How far to trust it.** Nothing was built, run or measured: every cost is read from the code, not from `jelly msg perf`. Findings marked **✔** were opened again in the code by the lead and hold. The others are one reviewer's reading: **open the code and confirm before fixing**. Line numbers are as of `0c14239` and will drift; find the symbol.

**How to work through it.** One pull request per section, in the order below, through the fix lane (`/fix`). Tick a finding off here in the same pull request that fixes it. Compositor changes need their session test on a Linux machine. When all of it is done, set the tag: `git tag -f reviewed origin/main && git push -f origin reviewed`.

## 1. Security and data

- [x] ✔ **Portals answer any caller.** `shell/src/remote.rs:152`, `shell/src/portal.rs:319-445`. InputCapture, RemoteDesktop, Clipboard and ScreenCast never check that the sender is xdg-desktop-portal. Consent is keyed on the caller's own `app_id` and kept in `allowed-input` (`remote.rs:285-300`); ScreenCast `restore_data` skips the chooser (`portal.rs:359, 385`). Any local program using an allowed name gets keyboard and pointer. Fix: refuse senders that do not own `org.freedesktop.portal.Desktop`, as `polkit_asks` (`polkit.rs:181`) does for polkit.
- [x] ✔ **Keyring prompter answers any caller.** `shell/src/keyring.rs:118`. Any program can raise Jelly's password dialog with its own text and get what is typed, encrypted to its own key. `prompts.waiting` (`:140`) has no cap. Fix: only the owner of `org.gnome.keyring` / `org.freedesktop.secrets`; cap the queue.
- [x] ✔ **An app can take over the update notice.** `shell/src/notices.rs:429`. `replaces_id` is taken as given, so `4294967295` (`update::NOTICE`) with an action `restart` runs `Action::Restart` (`main.rs:1391`). `CloseNotification` likewise removes ours. Fix: never accept `update::NOTICE` or shell-owned ids from the bus.
- [x] ✔ **A stale Replace answers another file.** `shell/src/files/mod.rs:1083-1090`, `shell/src/fileops/job.rs:395-400`. Files and a chooser share one Engine and both show the clash dialog; the second keeps it after the first answered, and its answer is accepted for whatever the job asks by then. Fix: clear `Overlay::Clash` when the job is no longer Asking; `Engine::answer` takes the clash's target and drops a stale one.
- [x] ✔ **Names that are not UTF-8.** `shell/src/files/model.rs:174` (also 811, 874). Names are kept with `to_string_lossy()` and paths rebuilt from that (`mod.rs:1006, 1379`). Such a file cannot be opened or deleted, and an action can land on a file that carries the replaced name. Fix: keep the `OsString` beside the shown name.
- [x] ✔ **Trial keys before the lock.** `crates/jelly/src/input.rs:262`. `trial_key` runs before the lock check, and `Request::TryOutputs` is not refused while locked (`ipc.rs:187`): Enter for the password keeps the trial monitor settings. Fix: check the lock first; revert the trial in `lock()`.
- [x] ✔ **Knobs are unchecked.** `crates/jelly/src/ipc.rs:200-206`, `island.rs:353-384`. Any IPC client, any count, any values; each knob is a pane and its own glass element. Fix: shell only, finite only, capped, as `Lenses` just below.
- [x] **Barriers are only checked in the shell.** `crates/jelly/src/eis.rs:246`. Fix: filter with `Barrier::fits` in `set_barriers`.
- [x] **Asked-for devices are not enforced.** `shell/src/remote.rs:183`. `session.devices` is stored but never sent with the link; pointer-only gets both. Fix: send them, or refuse in the compositor. *Moved: issue #104, through `/feature` (a protocol change).*
- [x] **The repo path goes into `sed` unescaped.** `install.sh:45`, `dist/jelly-update:121`. A path with `'`, `|` or `&` writes a broken updater.
- [x] **A trashed file reported as not trashed.** `shell/src/fileops/trash.rs:132`. It is then missing from undo.
- [x] **A named pipe hangs a thread for good.** `shell/src/files/preview.rs:38` (from 238), `thumbs.rs:66`. `File::open` waits for a writer. Fix: only regular files (`symlink_metadata`), or `O_NONBLOCK`.

## 2. Staying up

- [x] ✔ **A compositor crash ends the session.** `crates/jelly/src/supervisor.rs:104` (and `:74`). Any crash or 10 s hang returns FAILURE to the login screen; no restart is tried. Fix: start it again, capped per minute like the shell's `MAX_STARTS`, then give up.
- [x] ✔ **`deny_unknown_fields` across versions.** `crates/jelly-core/src/config.rs:347` (Ui), `:443`, `outputs.rs:185`. After an update the old compositor runs with a new shell: the next config key makes `reload_config` (`state.rs:968`) reject the whole file, the next `OutputConfig` field breaks `TryOutputs`, and `Ui` rides inside `ipc::State`. Fix: drop it from `Ui` and `OutputConfig`; warn on unknown config keys.
- [x] ✔ **reload-shell is refused while locked.** `crates/jelly/src/ipc.rs:186`. `harmless` lets only Lock and Adjust through, though `act()` (`input.rs:464`) allows `ReloadShell`. An update that ends while locked leaves the old shell. Fix: add it to `harmless`.
- [x] **An update keeps no way back.** `dist/jelly-update:126-132`, `install.sh:54-59`. The new compositor is renamed over the old with no copy kept and no check that it starts. Fix: keep `jelly.old`, a `jelly-update back`, and a cheap self-test before the rename.
- [x] **One package blocks all.** `dist/needs:50`. One `pacman -S --noconfirm` for everything: one conflict (tlp against power-profiles-daemon) or unknown name and nothing installs, again on every update. Fix: one at a time, say which failed. **Do this before merging #87, which adds packages.**
- [x] **Polkit agent never registers again.** `shell/src/polkit.rs:365`. After polkitd restarts there is no password dialog and `jelly-update` cannot install. Fix: watch `NameOwnerChanged`.
- [x] **Sound subscriptions die with the sound server.** `shell/src/device.rs:71`, `audio.rs:93`. Both `pactl subscribe` readers end and never restart; `kill()` without `wait()` leaves a zombie. Fix: loop with a backoff, reap, re-ask state.
- [x] **logind listener gives up.** `crates/jelly/src/logind.rs:41`. Without `XDG_SESSION_ID`, or after the system bus drops, suspend sleeps unlocked. Fix: fall back to `/org/freedesktop/login1/session/auto`; restart with a backoff.
- [x] **A hung password check leaves its process.** `crates/jelly/src/lock.rs:310` (`ask` at `:145`). The 30 s timer only bumps `checks`. Fix: keep the child and kill it.
- [x] **Subscribe leaks fds.** `crates/jelly/src/ipc.rs:106`. Every Subscribe line on a connection adds a cloned fd. Fix: one listener per connection, removed with it.
- [x] **A shell reload kills running copies.** `dist/jelly-update:185`, `install.sh:91`, `shell/src/main.rs:1681`. Originals are safe, but `.jelly-<pid>-N.part` (`work.rs:69-73`) stays for good. Fix: no reload while jobs run; remove stale `.part` of dead pids when a folder is read. *Half copies of a dead shell are taken away when their folder is read; a reload is still not held off while copies run.*
- [x] **A question nobody sees blocks the lane.** `shell/src/fileops/work.rs:514-524`, `files/mod.rs:373`. A job asking with no window waits for ever and later jobs to that disk queue behind it. Fix: `FilesView::new` opens the clash overlay for jobs already Asking.
- [x] **A dead share blocks the drives thread.** `shell/src/fileops/drives.rs:126-128`, `:203`. Fix: async query with a timeout.
- [x] **The studio mic filter outlives the shell.** `shell/src/mic.rs:297`, `:420`. The next shell kills and restarts it (an audible cut); `follow` holds the ENGINE lock across 5 s of polling. Fix: adopt a live one; no lock across the wait. *Done in this PR: a new shell takes over one running filter (the controls are set again, no cut); only several or a broken one are ended.*
- [x] **Written in place.** `shell/src/main.rs:1494-1503` (✔ `apps.json`), `main.rs:1420-1437`, `system.rs:176` (`mics.json`), `remote.rs:297` (`allowed-input`). Fix: temp file and rename, off the UI thread, as `Doc::save` (`settings.rs:643`).
- [x] **Absolute pointers only reach the first monitor.** `crates/jelly/src/input.rs:153`.
- [x] **A fresh Arch has nothing to build with.** `install.sh:24`. Addressed by #87; confirm there. *Moved: PR #87, which needs a test on a clean install.*

## 3. Work while unseen: the shell

The model is `audio::wanted`. Each of these needs the same: a pure `wanted(.., &State)`, tested, and the work stopped entirely while it is false.

- [x] ✔ **The recorder does not stop on silence.** `shell/src/audio.rs:173`. After `hushed` the thread only stops sending; `parec` and the analysis run on while any uncorked stream exists. Fix: end the recorder on hush, start again on the next sink-input event.
- [x] ✔ **Settings on the Sound page keeps recording.** `shell/src/controls.rs:219-228, 436-474`. One or two `parec`, 15 notifies a second, when locked, covered or on another workspace; the Bluetooth scan likewise. The file reads neither `unseen` nor `covered`.
- [x] ✔ **The caret wakes Settings twice a second.** `shell/src/ui.rs:1656-1697` (used at `controls.rs:2620-2628`). No stop when unseen, covered or inactive; no `// cost:`.
- [x] ✔ **A share notifies the whole model each second.** `shell/src/main.rs:562-581`. Also when covered by what is shared, and locked. Fix: tick only when seen; a small timer entity only the pill and centre observe.
- [x] ✔ **Every change redraws every view.** `shell/src/main.rs:483`; observers at `bar.rs:75, 157, 313, 392, 679`, `pill.rs:44, 63, 707`, `controls.rs:219-227`. `hear()` ends in a blind `cx.notify()`. Fix: compare first, or split the model per concern as `audio` is.
- [x] ✔ **Each Files window wakes once a second.** `shell/src/files/watch.rs:50`. A 1 s poll only to see the window closed; also `names.lock().unwrap()` (`:66`) and a late `inotify_add_watch` on a closed fd (`mod.rs:790`). Fix: an eventfd written from `Drop`.
- [x] **Audio reaches covered pills.** `shell/src/main.rs:373-379`, `pill.rs:44-45, 592-626`. 30 a second to every monitor's pill, covered or showing no meter; `Request::Beat` is sent with no bare monitor.
- [x] **The progress ring refreshes 8 times a second.** `shell/src/bar.rs:234-242`, `ui.rs:1865-1873, 1892-1908`. For minutes during an update, covered and locked too.
- [x] **Radios re-read on every signal.** `shell/src/radio.rs:490`, `netman.rs:229-253`. Up to 10 a second, each a `GetManagedObjects` plus one `GetSettings` per saved network, with nobody looking. *Done in this PR: saved networks are read once, then again only on NetworkManager's Settings signals; one `GetManagedObjects` per 500 ms burst remains, none while unseen.*
- [x] **The tray re-reads every item on any signal.** `shell/src/tray.rs:377`, `:331`, `notices.rs:332`. Up to 12 a second for an animated icon. Fix: only the sender's item; not while unseen. *Done in this PR: an item's own signal reads only that item, by its sender; the list is read when it changes.*
- [x] **The share chooser redraws thumbnails for ever.** `shell/src/share.rs:146`, `:155`. Every 650 ms, blind notify, textures never dropped.
- [x] **Clock and battery wake every 10 s.** `shell/src/device.rs:59`. Fix: sleep to the minute; UPower signals; park while unseen.
- [x] **A burst of sound events runs many reads at once.** `shell/src/device.rs:83`, `system.rs:299-320`. Seven processes per line, no debounce, no order. Fix: one worker, coalescing, stamped as `radio.rs`.
- [x] **awake wakes every 20 s with nothing held.** `shell/src/awake.rs:213`; `Holds.list` (`:59`) has no cap.
- [x] **Files re-reads busy folders while hidden.** `shell/src/files/mod.rs:797-830` (`:816` clears `counts`). *Done: rereads also wait while no Files window can be seen, on another workspace included.*
- [x] **A search or a count outlives its window.** `shell/src/files/mod.rs:1413-1419`, `preview.rs:190-200`. No `Drop` sets the stop flags.
- [x] **A join leaves a thread and a bus match.** `shell/src/netman.rs:329`. *Done in this PR: the wait is an async stream with an `async-io` deadline; the stream and its match go when it returns.*
- [x] **Transfers grow.** `shell/src/remote.rs:668`, `:310`.
- [x] **Sleeps without `// cost:`.** `media.rs:124`, `radio.rs:503`, `tray.rs:387`, `bluez.rs:192, 361`, `mic.rs:337`, `remote.rs:141`, `portal.rs:72, 109`, `polkit.rs:371`, `device.rs:59`, `awake.rs:214`, `share.rs:149, 163`. One sweep.

## 4. Work while unseen and frame time: the compositor

- [x] ✔ **Covered layers still get frame callbacks.** `crates/jelly/src/render.rs:381`. Only "not locked" filters them, though `scene.rs:300, 355` skip those layers under a fullscreen window. Fix: send only for layers the scene drew.
- [x] ✔ **`queue_redraw` marks every screen.** `crates/jelly/src/render.rs:136`; callers `handlers.rs:179-181`, `input.rs:772` (every pointer motion), `ipc.rs:235` (Beat, 30 a second), `input.rs:129`. A game on one monitor, or a moving mouse, rebuilds the scene of the other each refresh. `frames` does not show it. Fix: queue the outputs concerned. *Per-frame cost not confirmed.* *(Half: commits, pointer motion and the Beat queue only their screens; the other 30 callers still mark all.)*
- [x] ✔ **Glass at rest never steps down.** `crates/jelly/src/scene.rs:228`, `render.rs:298-301`. `rung()` returns `Full` before `is_slow()` is asked, and `perf.rest()` runs whenever ours does not move. Fix: let `is_slow()` lower resting glass; reset only on Idle.
- [x] ✔ **A new tracker per shared frame.** `crates/jelly/src/capture.rs:105, 126` (from `cast.rs:837, 839`). Every shared frame is a full redraw with a fresh backdrop texture per glass element (`jelly-glass element.rs:297-308`), a readback and a copy; the dmabuf path waits on the loop (`:130`). Fix: one tracker and texture per cast, age 1; a fence source. *Done in this PR: one `Painter` (tracker and texture) per cast and per capture; each buffer's age from the frame it last held. The dmabuf `sync.wait` stays (`shortcut:`).*
- [x] ✔ **The first label joins the font thread.** `crates/jelly/src/label.rs:62-63`. On a cold cache the session freezes until the scan ends. Fix: `is_finished()`, no label until then, redraw when ready.
- [x] **Capture has no pacing.** `crates/jelly/src/capture.rs:405`. Up to one extra offscreen render per frame. Fix: the cast's 60 fps cap. *Done in this PR: 60 fps at most, with a one-shot wake so the last change still goes out.*
- [x] **GPU time counts frames that drew nothing.** `crates/jelly/src/render.rs:182-191`. Near-zero samples go into the median the ladder judges by.
- [x] **`win.last` rebuilt every frame.** `crates/jelly/src/scene.rs:456-457`. A Vec, an `Id::new()` and a texture clone per surface, under direct scanout too; used once, at close. *Won't fix: the copy is what a closing window fades from, and the surface is gone by then; keeping it only on change is a moderate change for a small saving.*
- [x] **Swipes refresh more than once a frame.** `crates/jelly/src/overview.rs:461-464`. *Done in this PR: a swipe marks the frame; one refresh as the scene is built.*
- [x] **A failing monitor retries at full rate for ever.** `crates/jelly/src/render.rs:220-228`.
- [x] **The chooser's pictures are drawn on the loop.** `crates/jelly/src/cast.rs:852-892`. *Done in this PR: still on the loop (GL), but each picture keeps a damage-tracked painter, so only what changed is drawn; dropped 3 s after the chooser stops asking.*
- [x] **`sync.wait()` on the loop.** `crates/jelly/src/tty.rs:427-431`, for drivers that need it. *Won't fix: only drivers without fences; dropping the wait risks broken frames there.*
- [x] **Cursor themes read on the loop.** `crates/jelly/src/cursor.rs:47`. *Won't fix: each cursor is read once, then cached.*
- [x] **Spawns on the loop.** `crates/jelly/src/state.rs:1006` (`:1047, 1065, 1085`). Reads `/sys/class/drm` and forks each time. Fix: `OnceLock`, spawn on a thread. *(The fork is on a thread; the NVIDIA check is read once.)*
- [x] **Files on the loop.** `crates/jelly/src/state.rs:968`, `apps.rs:17`, `restart.rs:97, 133`. *Won't fix: once per user action (reload, restart), small files on tmpfs.*
- [x] **Timers with no stop.** `crates/jelly/src/main.rs:222` (heartbeat, 1 s), `:228` (night light every 60 s when off), `supervisor.rs:95` (200 ms), `trial.rs:53`; `lock.rs:206, 391` (the minute clock with the screens off; the idle timer re-armed for ever, floored at 50 ms). *(The idle timer and the lock's minute stop while dark and come back on input; the heartbeat, watchdog, night light and trial carry `// cost:` and stay: each is a sign of life or a short countdown.)*

## 5. The shell's hot thread, memory, and one hand

- [x] ✔ **A slider writes the config per step.** `shell/src/controls.rs:672-683, 994-998`. Read, parse, write, rename in the pointer-move handler. Fix: on release, as Night and Warmth. *(Every config slider writes once let go, also when the mouse-up is missed.)*
- [x] **Opening Settings reads on the UI thread.** `controls.rs:236, 257, 283, 550-555, 2855-2863`, `pages.rs:1734-1757`, `main.rs:474-475`. Fix: as the xkb list at `controls.rs:287`. *Done in this PR: the greeting and About are read on a thread.*
- [x] **`fc-match` waited for in render.** `pages.rs:902`, `theme.rs:319-325`.
- [x] **`parec` spawned and reaped on the UI thread.** `controls.rs:478-487, 112-116`; `main.rs:288` with `audio.rs:129-130, 148`. *Done in this PR: Settings' meters spawn and reap `parec` on their own threads.*
- [x] **A chooser stats on the UI thread.** `files/pick.rs:419`. *Done in this PR: the decision and its stats run on the background executor.*
- [x] **The portal's screenshot polls on its dispatch thread.** `portal.rs:57`, `:71`. 15 ms for up to 3 s, stalling every other portal; a thread asleep 120 s per call. *(In #99; the 120 s sleeping thread per call stays, with its cost.)*
- [x] **A screenshot stays in memory.** `main.rs:164, 489, 509`, `shot.rs:237-247, 268`. About 33 MB at 4K until the next one; decoded twice. *(Freed when the tool is gone; still decoded twice while up.)*
- [x] **Wallpaper thumbnails are never dropped.** `main.rs:183`, `controls.rs:317-338`. *(Those of wallpapers no longer found are dropped.)*
- [x] **Pictures decoded at full size.** `panel.rs:239, 244, 333`, `pill.rs:175, 205, 740`, `bar.rs:368`; `files/preview.rs:420`, `files/view.rs:210` (Quick Look, thumbnails). *Done: GPUI 0.3.0 does decode files full size and keeps them with no eviction. Files already shows thumbnail files and Quick Look means the full picture; icons are small and few. Album covers grew one per song: the old one is now let go on a track change (`shortcut:` the cover shown stays full size).*
- [x] **The launcher searches again on every notify.** `panel.rs:62, 82-97`; thread-local maps `SENT`, `TYPED`, `BLINKS`, `TURNS` (`ui.rs:1526, 1637, 1640, 1823`) keep an entry per window for ever. *(Half: far fewer notifies since #99; the per-window maps start over past 32.)*
- [x] **Two `meter()` parts.** `theme.rs:374` and `ui.rs:1192`. *(Two looks on purpose: the music's is now `ui::music_meter`, beside the mic's.)*
- [x] **The bar's own button, with no name.** `bar.rs:163-175, 284-299`; `pill.rs:218 capsule()` repeats `ui::button`. *Done in this PR: each bar button has a role and a name (with its words, as the battery level).*
- [x] **Raw colours and sizes.** `controls.rs:2112, 2121`, `bar.rs:691`. *Won't fix: the Look picker shows each look in its own colours, by design.*
- [x] **The screenshot tool moves without a Spring.** `shot.rs:249-263, 596-611`. Ignores `motion` and `reduce_motion`. *Done in this PR: the fade follows a Spring at the user's speed, at once with reduced motion; the handles' pop is skipped with reduced motion.*

## 6. The rules themselves

- [x] `docs/engineering.md`: the ledger example says the recorder stops after 2 s of quiet. It does not, until 3.1 is fixed. *(In #99: the example now says what it does.)*
- [x] `dev/check` misses calloop's `TimeoutAction::ToDuration` and `recv_timeout` loops, and reads only added lines. *(It sees them now, takes a cost anywhere in the comment block above, and `dev/check sweep` reads the whole tree: none left.)*

## Found sound

An idle screen draws nothing. Hidden windows get no frame callbacks; none while locked. Casts and captures do no work without a consumer. The lock screen refuses keys, pointer, popups and other IPC. The IPC and eis sockets are 0600, and eis, Cast, Capture and Lenses are for the shell's pid only. PAM runs in its own process. Copies go to a temporary name and are renamed without replacing; a moved original goes only after a whole, synced copy; links are never followed when deleting. Settings are saved whole. The updater is fast-forward only and never writes into a running program. `update.rs`, `copies.rs`, `link.rs`, `known.rs`, `asking.rs` are clean.

## Not read

- `jelly-core`: `stage.rs`, `goo.rs`, `blob.rs`, `theme.rs`, `geom.rs`, most of `desktop.rs`.
- Shell: `controls.rs` render bodies (about 1240-2600), most of `pages.rs`, `ui.rs` 1-440 and 620-1500, `settings.rs` 1-600, `displays.rs` 1-290, `shot.rs` tools, `share.rs` 420-776; in Files, `chrome.rs`, `view.rs`, `pick.rs`, `places.rs`, `icons.rs` only by search.
- Every test module. `glass-bench.rs`, the vertex shaders.
- Open questions: does xwayland-satellite guard the abstract X11 socket of `x11.rs:42`; does `keyring.rs:409` (`to_bytes_be`, unpadded) match gcr when the secret starts with a zero byte; does `dist/jelly.pam` cover what the lock screen's PAM calls ask.
- `audio::wanted` is true for music with the visualizer off. The lead read that as intended (music always shows in the pill); the owner may disagree.
