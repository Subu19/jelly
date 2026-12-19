//! Listens to what plays, only while its bars can be seen, and turns it
//! into a few bands for the pill and the master in the middle.

use std::{
    io::Read,
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::link::{News, Teller};

pub const BANDS: usize = 8;
const RATE: f32 = 11025.0;
/// About 30 times a second.
const CHUNK: usize = 368;
/// Below this every band is silence.
const QUIET: f32 = 0.02;
/// About 2 s of chunks: an open stream that plays nothing shows no bars.
const HUSH: usize = 60;

/// The loudness of each band, 0 to 1, low to high.
pub type Levels = [f32; BANDS];

/// The last levels heard, for views to watch.
#[derive(Default)]
pub struct Heard(pub Levels);

/// Goertzel at log-spaced pitches: cheaper than a full FFT for 8 numbers.
pub fn bands(samples: &[i16]) -> Levels {
    let mut out = [0.0; BANDS];
    if samples.is_empty() {
        return out;
    }
    let n = samples.len() as f32;
    for (band, level) in out.iter_mut().enumerate() {
        // 60 Hz to about 4.5 kHz.
        let pitch = 60.0 * (75.0f32).powf(band as f32 / (BANDS - 1) as f32);
        let w = 2.0 * std::f32::consts::PI * pitch / RATE;
        let k = 2.0 * w.cos();
        let (mut s1, mut s2) = (0.0f32, 0.0f32);
        for (i, sample) in samples.iter().enumerate() {
            // A Hann window, so pitches do not leak into each other.
            let hann = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n).cos();
            let s = f32::from(*sample) / 32768.0 * hann + k * s1 - s2;
            (s2, s1) = (s1, s);
        }
        let power = (s1 * s1 + s2 * s2 - k * s1 * s2).max(0.0).sqrt() / n;
        // Loud music sits near 0.05 here; spread it out on a log scale.
        *level = ((power * 400.0).ln_1p() / 3.0).clamp(0.0, 1.0);
    }
    out
}

/// Fast up, slow down, as eyes like it.
pub fn smooth(old: &Levels, new: &Levels) -> Levels {
    std::array::from_fn(|i| if new[i] > old[i] { new[i] } else { old[i] * 0.82 + new[i] * 0.18 })
}

/// Whether to listen: something plays, and bars that show it can be seen.
/// Music shows in the pill; an app's sound only while the visualizer is on.
/// On a bare monitor only the master in the middle shows it, when it moves.
pub fn wanted(music: bool, apps: bool, state: &jelly_core::ipc::State) -> bool {
    let pill = music || apps && !state.still;
    let middle = (music || apps) && !state.still;
    !state.unseen
        && (state.monitors.iter())
            .filter(|monitor| !monitor.covered)
            .any(|monitor| if monitor.bare { middle } else { pill })
}

/// Counts quiet chunks; true once it has been quiet long enough to stop.
fn hushed(quiet: &mut usize, raw: &Levels) -> bool {
    *quiet = if raw.iter().all(|level| *level < QUIET) { *quiet + 1 } else { 0 };
    *quiet >= HUSH
}

/// Watches which apps play sound, asking again only when the sound server
/// says a stream came, went or changed: the loudest by its volume.
pub fn watch_streams(tell: Teller) {
    std::thread::spawn(move || {
        let ask = || {
            let playing = crate::system::playing();
            let loudest = crate::system::loudest(&playing);
            loudest.map(|stream| (stream.name.clone(), stream.app_id.clone()))
        };
        let heard = std::cell::RefCell::new(None);
        let fresh = || {
            *heard.borrow_mut() = ask();
            tell.unbounded_send(News::Sounding(heard.borrow().clone())).is_ok()
        };
        crate::device::sound_events(fresh, |line| {
            if !line.contains("sink-input") {
                return true;
            }
            let now = ask();
            if *heard.borrow() == now {
                return true;
            }
            *heard.borrow_mut() = now.clone();
            tell.unbounded_send(News::Sounding(now)).is_ok()
        });
    });
}

/// Starts or stops listening. Stopping ends the recorder. Never blocks:
/// the recorder is started and ended on the listening thread.
#[derive(Default)]
pub struct Listener {
    running: Option<Recorder>,
}

/// The recorder that runs now, shared with its thread, and whether to stop.
#[derive(Clone, Default)]
struct Recorder {
    child: Arc<Mutex<Option<Child>>>,
    stop: Arc<AtomicBool>,
}

impl Recorder {
    /// Ends it for good; the thread sees `stop` and starts no other.
    fn end(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let child = self.child.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut child) = child {
            let _ = child.kill();
            // Reaped off the UI thread.
            std::thread::spawn(move || child.wait());
        }
    }

    /// Replaces the recorder with one this fast; its output, or `None`
    /// once stopped.
    fn restart(&self, pace: Pace) -> Option<ChildStdout> {
        let mut held = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut old) = held.take() {
            let _ = old.kill();
            let _ = old.wait();
        }
        if self.stop.load(Ordering::Relaxed) {
            return None;
        }
        let mut child = record(pace)?;
        let out = child.stdout.take();
        *held = Some(child);
        out
    }
}

impl Listener {
    pub fn set(&mut self, on: bool, tell: &Teller) {
        match (on, self.running.is_some()) {
            (true, false) => {
                let recorder = Recorder::default();
                let (tell, mine) = (tell.clone(), recorder.clone());
                std::thread::spawn(move || listen(&mine, &tell));
                self.running = Some(recorder);
            }
            (false, true) => {
                if let Some(recorder) = self.running.take() {
                    recorder.end();
                }
                let _ = tell.unbounded_send(News::Audio([0.0; BANDS]));
            }
            _ => {}
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(recorder) = self.running.take() {
            recorder.end();
        }
    }
}

/// How often the recorder hands over what it heard: about 30 times a
/// second while there is sound to show, twice a second while it is quiet.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pace {
    Bars,
    Quiet,
}

fn record(pace: Pace) -> Option<Child> {
    let latency = match pace {
        Pace::Bars => "--latency-msec=30",
        Pace::Quiet => "--latency-msec=500",
    };
    Command::new("parec")
        .args([
            "--device=@DEFAULT_MONITOR@",
            "--format=s16le",
            "--rate=11025",
            "--channels=1",
            latency,
            "--raw",
            "--client-name=jelly",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .inspect_err(|error| log::warn!("cannot listen to the music: {error}"))
        .ok()
}

/// What to do with a chunk: in quiet, only whether it is quiet still; the
/// bands are worked out only while they are shown.
fn next_pace(pace: Pace, quiet: &mut usize, samples: &[i16]) -> Pace {
    match pace {
        Pace::Quiet if loud(samples) => {
            *quiet = 0;
            Pace::Bars
        }
        Pace::Quiet => Pace::Quiet,
        Pace::Bars if hushed(quiet, &bands(samples)) => Pace::Quiet,
        Pace::Bars => Pace::Bars,
    }
}

/// Sound enough to show: the cheap test the quiet pace makes. Well above
/// what the bands call quiet, so faint noise does not toggle the pace.
fn loud(samples: &[i16]) -> bool {
    let most = 328; // 1 % of full scale
    samples.iter().any(|s| i32::from(*s).abs() > most)
}

/// Listens until stopped: bars while there is sound, a slow, cheap
/// recorder after 2 s of quiet, back to bars at the first sound.
fn listen(recorder: &Recorder, tell: &Teller) {
    let (mut pace, mut quiet, mut levels) = (Pace::Bars, 0, [0.0; BANDS]);
    let mut bytes = vec![0u8; CHUNK * 2];
    'recorders: while let Some(mut out) = recorder.restart(pace) {
        while out.read_exact(&mut bytes).is_ok() {
            if recorder.stop.load(Ordering::Relaxed) {
                return;
            }
            let samples: Vec<i16> =
                bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            let then = pace;
            pace = next_pace(pace, &mut quiet, &samples);
            if pace != then {
                if pace == Pace::Quiet && levels != [0.0; BANDS] {
                    levels = [0.0; BANDS];
                    if tell.unbounded_send(News::Audio(levels)).is_err() {
                        return recorder.end();
                    }
                }
                continue 'recorders;
            }
            if pace == Pace::Quiet {
                continue;
            }
            let new = smooth(&levels, &bands(&samples));
            // Only when it changes enough to see.
            if new.iter().zip(&levels).any(|(a, b)| (a - b).abs() > 0.01) {
                levels = new;
                if tell.unbounded_send(News::Audio(levels)).is_err() {
                    return recorder.end();
                }
            }
        }
        // The recorder ended by itself (the sound server went away).
        if recorder.stop.load(Ordering::Relaxed) {
            return;
        }
        log::warn!("the music recorder stopped");
        return recorder.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(pitch: f32) -> Vec<i16> {
        (0..CHUNK)
            .map(|i| {
                ((2.0 * std::f32::consts::PI * pitch * i as f32 / RATE).sin() * 16000.0) as i16
            })
            .collect()
    }

    #[test]
    fn quiet_slows_the_recorder_and_the_first_sound_brings_the_bars_back() {
        let (silence, note) = (vec![0i16; CHUNK], tone(440.0));
        let mut quiet = 0;
        let mut pace = Pace::Bars;
        for _ in 0..HUSH - 1 {
            pace = next_pace(pace, &mut quiet, &silence);
        }
        assert_eq!(pace, Pace::Bars, "not yet 2 s");
        pace = next_pace(pace, &mut quiet, &silence);
        assert_eq!(pace, Pace::Quiet, "2 s of quiet");
        assert_eq!(next_pace(pace, &mut quiet, &silence), Pace::Quiet);
        assert_eq!(next_pace(pace, &mut quiet, &note), Pace::Bars, "a note wakes it");
        assert_eq!(quiet, 0);
    }

    #[test]
    fn a_low_note_lights_the_low_bands() {
        let low = bands(&tone(70.0));
        let high = bands(&tone(3500.0));
        assert!(low[0] > low[BANDS - 1] * 2.0, "{low:?}");
        assert!(high[BANDS - 1] > high[0] * 2.0, "{high:?}");
        assert_eq!(bands(&[0; CHUNK]), [0.0; BANDS], "silence is still");
        assert!(low.iter().chain(&high).all(|l| (0.0..=1.0).contains(l)));
    }

    #[test]
    fn it_listens_only_while_its_bars_can_be_seen() {
        use jelly_core::ipc::State;
        let monitor = |covered: bool, bare: bool| {
            serde_json::from_value(serde_json::json!({"name": "a", "focused": true,
                "workspace": 1, "covered": covered, "workspaces": [], "bare": bare}))
            .unwrap()
        };
        let on = |monitors: Vec<_>| State { monitors, ..State::default() };
        let pill = on(vec![monitor(false, false)]);
        let sink = |json: &str| {
            let playing = crate::system::streams(json, &String::new, &[], &|_| None);
            crate::system::loudest(&playing).is_some()
        };
        let stream = |props: &str, extra: &str| {
            format!(
                r#"[{{"index":7,"mute":false,"volume":{{"front-left":{{"value_percent":"80%"}}}},"properties":{{{props}}}{extra}}}]"#
            )
        };
        let game = sink(&stream(r#""application.name":"Minecraft""#, ""));
        let ours = sink(&stream(r#""application.name":"jelly""#, ""));
        let paused = sink(&stream(r#""application.name":"Minecraft""#, r#","corked":true"#));
        assert!(wanted(false, game, &pill), "no music, a game plays");
        assert!(!wanted(false, ours, &pill), "only our own listener");
        assert!(!wanted(false, paused, &pill), "a stream on pause");
        assert!(!wanted(false, false, &pill), "nothing plays");
        assert!(wanted(true, false, &pill), "music");
        let still = State { still: true, ..pill.clone() };
        assert!(!wanted(false, game, &still), "the visualizer is off: no view for a game");
        assert!(wanted(true, false, &still), "music keeps its bars in the pill");
        let hidden = State { unseen: true, ..pill.clone() };
        assert!(!wanted(true, game, &hidden), "screens off or locked");
        assert!(!wanted(true, game, &on(vec![monitor(true, false)])), "under a fullscreen game");
        assert!(!wanted(true, game, &on(vec![])), "no monitor");
        let bare = on(vec![monitor(false, true)]);
        assert!(wanted(false, game, &bare), "the master in the middle moves");
        assert!(!wanted(true, false, &State { still: true, ..bare }), "unless it is still");
        let two = on(vec![monitor(true, false), monitor(false, false)]);
        assert!(wanted(true, false, &two), "one monitor still shows it");
    }

    #[test]
    fn a_while_of_silence_stops_the_bars() {
        let mut quiet = 0;
        let loud = bands(&tone(440.0));
        assert!(!hushed(&mut quiet, &loud));
        assert!((1..HUSH).all(|_| !hushed(&mut quiet, &[0.0; BANDS])), "a pause is not silence");
        assert!(hushed(&mut quiet, &[0.0; BANDS]));
        assert!(!hushed(&mut quiet, &loud), "sound again: at once");
    }

    #[test]
    fn it_jumps_up_and_falls_slowly() {
        let up = smooth(&[0.0; BANDS], &[1.0; BANDS]);
        assert_eq!(up, [1.0; BANDS]);
        let down = smooth(&up, &[0.0; BANDS]);
        assert!(down[0] > 0.7 && down[0] < 1.0);
    }
}
