# How Jelly is engineered

A feature is not done when it works. It is done when it costs nothing while nobody is looking, never makes a frame late, and survives the machine around it changing. This page is the standard; [design.md](design.md) is the standard for looks.

## Budgets

Read them with `jelly msg perf`, on a real session, with no build running.

| When | Budget | How to read it |
|---|---|---|
| Nothing moves | The compositor draws no frames. The shell does not wake | `frames` does not grow; `Session::wakeups()` in the session tests |
| Something of ours moves | Every frame on time | `missed_moving` and `stalls` do not grow over ten opens and closes |
| Any frame | CPU and GPU each under half the refresh interval at p95 (3 ms at 165 Hz) | `cpu_ms_p95`, `gpu_ms_p95` |
| A fullscreen app | Jelly draws nothing and runs nothing periodic | `scanout_frames` grows; `frames` does not |
| Locked, screens off | Only what unlocks or wakes it runs | `State.unseen` |
| A key or click | Answered in the next frame | nothing slow on the two hot threads |

A change that moves a number the wrong way says so in its pull request. "Feels smooth" is not a number.

## The states every feature answers for

Before building, say what the feature does in each. "Nothing" is the usual right answer.

| State | Signal that exists today |
|---|---|
| Its surface is closed, or on another workspace | the view's own open state |
| A fullscreen window covers its monitor | `MonitorState.covered` (shell: `Model::covered()`) |
| Locked, or the screens are off | `State.unseen` |
| The user turned the effect off | its setting, such as `State.still` for the visualizer |
| Reduce motion, the `solid` and `minimal` looks | `[ui] reduce_motion`, `State.lenses`, `Rung::Solid` |
| Sleep and wake | treat like unseen; state is asked again on wake, never assumed |
| Two monitors, one unplugged mid-use | per-monitor state, never "the" screen |
| Its service is missing or dies (no BlueZ, PipeWire restarts) | leave the control out; reconnect on the service's own signal |
| An older compositor with a newer shell | `#[serde(default)]` fields mean "off" when missing |
| On battery, power saver | no signal yet. Add one to `State` rather than asking the system from each feature |

If the signal you need is not in `jelly_core::ipc::State`, add it there once, for everyone. Never work it out privately.

## The pattern: one `wanted()` per worker

`shell/src/audio.rs` is the model. The music meter records and analyses sound, which is costly, so one pure function decides whether it runs at all:

```rust
pub fn wanted(music: bool, apps: bool, state: &State) -> bool
```

It is false when locked, when the screens are off, under a fullscreen game, and when nothing plays. Its unit test names each case. While it is false, the recorder process is not running: not idle, gone.

Every background worker follows this:

1. A pure `wanted(inputs, &State) -> bool`, unit-tested for each state above.
2. It starts when that turns true.
3. It stops **entirely** when it turns false: the helper process is ended, the stream closed, the thread parked on a channel. Not "skips drawing while still computing".
4. When it comes back it asks for fresh state; it does not replay what it missed.

## Rules

**Work**
- Events before polling: D-Bus signals, inotify, PipeWire and Pulse subscriptions, Wayland events. A sleep, a timer, a `recv_timeout` or `wait_timeout`, or a calloop `ToDuration` needs a `// cost:` comment on it or in the comment block just above: why no event exists, how often, when it stops. A one-shot deadline says so. `dev/check` fails a change without it; `dev/check sweep` lists any in the whole tree.
- Nothing redraws when nothing changed. Compare before `cx.notify()`. In the compositor, an element's commit changes only when it would look different (see `pane::glass`).
- A frame callback or `request_animation_frame` ends when the motion rests. Springs report when they are at rest: use it.
- Off the hot threads: spawning, D-Bus calls, file reads, picture decoding, anything that can wait on the outside world.
- Pictures are decoded once, off-thread, at the size shown, and kept in a cache with a cap.
- Everything that grows has a cap: queues, caches, histories, logs.

**Glass and motion**
- Glass is the costly part. It is `Rung::Reduced` while it moves and on a slow GPU, `Full` at rest; the two look alike, so a window never changes as it settles. `SingleSample` shows and saves little: nothing steps down to it. New glass uses an existing material and takes the rung it is given.
- Real lenses only while touched or moving (`ui::lenses`); the shell's drawn look at rest.
- Everything that moves runs on a `Spring`, can be interrupted, and reverses from where it is. No timer steps a position.

**Staying up**
- The compositor never panics on input from a client, a file or a device. `unwrap` and `expect` are for what the code itself guarantees.
- A missing program or service is a control left out and one line in the log, not an error dialog and not a crash.
- Settings are written whole, then renamed into place. Programs are never written over while they run.
- Anything with rights (PAM, polkit, portals, remote input) is checked at the boundary, where the request comes in.

## The cost ledger

Every pull request that adds a thread, process, timer, stream, surface, shader work or a redraw source carries this table. The reviewer checks it against the code.

| What runs | What the user sees for it | Starts when | Stops when | Cost while running | Cost while unseen |
|---|---|---|---|---|---|
| `parec` + FFT thread | bars in the pill | music plays and the pill shows | paused, covered, locked; after 2 s of quiet it slows to 2 wakes/s with no FFT, back at the first sound | 1 process, 30 wakes/s | none: process ended |
| `ffmpeg` + a thread per play | a video wallpaper moving | once: unlocked, screens woken, a monitor left bare; loop: while seen | the play ends; locked, screens off, another VT, fullscreen on every monitor | 1 process decoding on the processor at ≤1920 wide, one full texture upload and a redraw of the uncovered monitors per video frame; for its first 0.6 s a blend with the picture that was there, on the play's thread | none: process ended. As it goes out of sight it dissolves back to its first picture: 0.6 s of blends and uploads on a thread that then ends, skipped with the screens off |
| a niced `ffmpeg` bake, once | a looping video wallpaper's seamless copy (last second dissolves into the first), in `$XDG_CACHE_HOME/jelly/walls/` | loop only; the original plays until the copy exists | killed when the wallpaper changes or stops looping | one niced, idle-IO `ffmpeg` for a minute or so, once per wallpaper and size | none: the copy is a file; old copies are swept |
| The jelly pointer's springs, glass and glyph | the lens trailing the pointer and taking each kind's shape, a press, a busy spinner | the pointer moves, is pressed or changes kind; a busy cursor is shown | the springs have settled and no busy cursor shows; Minimal or reduced motion stills the spinner; over fullscreen the system cursor (plane) takes over; hidden, locked | the monitor recomposited per pointer move, one small glass capture and one small shader square; a busy spinner: that every frame | none |

A row whose last cell is not "none" needs a reason.

## Checklist

- [ ] Each state in the table above has an answer, and the "off" ones are tested in a `wanted()`
- [ ] No new sleep or timer without `// cost:`
- [ ] Nothing slow on the compositor loop or the UI thread
- [ ] `frames` stays still when the feature is idle on screen
- [ ] Opens, closes and is interrupted mid-way without a missed frame
- [ ] Missing service, empty list, error and loading each have a look
- [ ] Parts, tokens, springs and materials are existing ones; new things are listed
- [ ] Old compositor with this shell, and this compositor with an old shell, both start
