//! Listens to what plays, only while music plays, and turns it into a few
//! bands for the pill and the master in the middle.

use std::{
    io::Read,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::link::{News, Teller};

pub const BANDS: usize = 8;
const RATE: f32 = 11025.0;
/// About 30 times a second.
const CHUNK: usize = 368;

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

/// Starts or stops listening. Stopping ends the recorder.
#[derive(Default)]
pub struct Listener {
    running: Option<(Child, Arc<AtomicBool>)>,
}

impl Listener {
    pub fn set(&mut self, on: bool, tell: &Teller) {
        match (on, self.running.is_some()) {
            (true, false) => self.running = start(tell.clone()),
            (false, true) => {
                if let Some((mut child, stop)) = self.running.take() {
                    stop.store(true, Ordering::Relaxed);
                    let _ = child.kill();
                    let _ = child.wait();
                }
                let _ = tell.unbounded_send(News::Audio([0.0; BANDS]));
            }
            _ => {}
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some((mut child, _)) = self.running.take() {
            let _ = child.kill();
        }
    }
}

fn start(tell: Teller) -> Option<(Child, Arc<AtomicBool>)> {
    let mut child = Command::new("parec")
        .args([
            "--device=@DEFAULT_MONITOR@",
            "--format=s16le",
            "--rate=11025",
            "--channels=1",
            "--latency-msec=30",
            "--raw",
            "--client-name=jelly",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .inspect_err(|error| log::warn!("cannot listen to the music: {error}"))
        .ok()?;
    let mut out = child.stdout.take()?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::spawn(move || {
        let (mut bytes, mut levels) = (vec![0u8; CHUNK * 2], [0.0; BANDS]);
        while !stopped.load(Ordering::Relaxed) && out.read_exact(&mut bytes).is_ok() {
            let samples: Vec<i16> =
                bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            let new = smooth(&levels, &bands(&samples));
            // Only when it changes enough to see.
            if new.iter().zip(&levels).any(|(a, b)| (a - b).abs() > 0.01) {
                levels = new;
                if tell.unbounded_send(News::Audio(levels)).is_err() {
                    return;
                }
            }
        }
    });
    Some((child, stop))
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
    fn a_low_note_lights_the_low_bands() {
        let low = bands(&tone(70.0));
        let high = bands(&tone(3500.0));
        assert!(low[0] > low[BANDS - 1] * 2.0, "{low:?}");
        assert!(high[BANDS - 1] > high[0] * 2.0, "{high:?}");
        assert_eq!(bands(&[0; CHUNK]), [0.0; BANDS], "silence is still");
        assert!(low.iter().chain(&high).all(|l| (0.0..=1.0).contains(l)));
    }

    #[test]
    fn it_jumps_up_and_falls_slowly() {
        let up = smooth(&[0.0; BANDS], &[1.0; BANDS]);
        assert_eq!(up, [1.0; BANDS]);
        let down = smooth(&up, &[0.0; BANDS]);
        assert!(down[0] > 0.7 && down[0] < 1.0);
    }
}
