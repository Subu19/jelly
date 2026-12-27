//! The timer in the island: how it is typed, and what is left of it.

use std::time::{Duration, SystemTime};

/// Longer is an alarm clock, which this is not.
const MOST: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timer {
    /// All of it, with the minutes added since.
    pub whole: Duration,
    /// By the clock on the wall, which goes on while the computer sleeps.
    ends: SystemTime,
    /// What was left when it was paused.
    paused: Option<Duration>,
}

impl Timer {
    pub fn new(whole: Duration, now: SystemTime) -> Timer {
        Timer { whole, ends: now + whole, paused: None }
    }

    /// Never more than all of it, should the clock on the wall be set back.
    pub fn left(&self, now: SystemTime) -> Duration {
        let left = self.ends.duration_since(now).unwrap_or_default();
        self.paused.unwrap_or(left).min(self.whole)
    }

    /// How far along it is, 0 to 1.
    pub fn done(&self, now: SystemTime) -> f32 {
        1.0 - self.left(now).as_secs_f32() / self.whole.as_secs_f32().max(1.0)
    }

    pub fn paused(&self) -> bool {
        self.paused.is_some()
    }

    pub fn pause(&mut self, on: bool, now: SystemTime) {
        let left = self.left(now);
        self.ends = now + left;
        self.paused = on.then_some(left);
    }

    pub fn add(&mut self, more: Duration, now: SystemTime) {
        let left = self.left(now) + more;
        self.whole += more;
        self.ends = now + left;
        self.paused = self.paused.map(|_| left);
    }
}

/// `timer 10` is ten minutes; `timer 90s`, `timer 1h 30m` say what they are.
pub fn typed(text: &str) -> Option<Duration> {
    let text = text.trim().to_lowercase();
    let mut rest = text.strip_prefix("timer")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let mut all = 0u64;
    while !rest.trim_start().is_empty() {
        rest = rest.trim_start();
        let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        let count: u64 = rest[..digits].parse().ok()?;
        rest = rest[digits..].trim_start();
        let word = rest.find(|c: char| !c.is_alphabetic()).unwrap_or(rest.len());
        let each = match &rest[..word] {
            "s" | "sec" | "secs" | "second" | "seconds" => 1,
            "" | "m" | "min" | "mins" | "minute" | "minutes" => 60,
            "h" | "hour" | "hours" => 3600,
            _ => return None,
        };
        all = all.checked_add(count.checked_mul(each)?)?;
        rest = &rest[word..];
    }
    let time = Duration::from_secs(all);
    (!time.is_zero() && time <= MOST).then_some(time)
}

/// "10 minutes", "1 hour 30 minutes", "90 seconds".
pub fn said(time: Duration) -> String {
    let secs = time.as_secs();
    let many = |n: u64, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    match (secs / 3600, secs % 3600 / 60, secs % 60) {
        (0, _, s) if s > 0 => many(secs, "second"),
        (0, m, _) => many(m, "minute"),
        (h, 0, _) => many(h, "hour"),
        (h, m, _) => format!("{} {}", many(h, "hour"), many(m, "minute")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_timer_is_read_as_people_type_it() {
        for (text, time) in [
            ("timer 10", 600),
            ("Timer 5 min", 300),
            ("timer 90s", 90),
            ("timer 1h30", 5400),
            ("timer 1h 30m ", 5400),
            ("timer 24 hours", 86400),
        ] {
            assert_eq!(typed(text), Some(secs(time)), "{text}");
        }
        for text in ["timer", "timer ", "timers 3", "timer 0", "timer x", "timer 25h", "timer -1"] {
            assert_eq!(typed(text), None, "{text}");
        }
        assert_eq!(typed(&format!("timer {}", u64::MAX)), None);
    }

    #[test]
    fn a_pause_keeps_what_is_left_and_a_minute_more_is_a_minute_more() {
        let start = SystemTime::UNIX_EPOCH + secs(1_000_000);
        let mut timer = Timer::new(secs(600), start);
        assert_eq!(timer.left(start + secs(60)), secs(540));
        timer.pause(true, start + secs(60));
        assert_eq!(timer.left(start + secs(500)), secs(540));
        timer.add(secs(60), start + secs(500));
        assert_eq!(timer.left(start + secs(700)), secs(600));
        timer.pause(false, start + secs(700));
        assert_eq!(timer.left(start + secs(710)), secs(590));
        assert_eq!(timer.left(start + secs(9_000)), secs(0));
        assert_eq!(timer.left(start - secs(9_000)), timer.whole, "a clock set back");
        assert!((timer.done(start + secs(1_300)) - 1.0).abs() < 0.01);
    }

    #[test]
    fn a_time_is_said_in_words() {
        let words = [(60, "1 minute"), (90, "90 seconds"), (5400, "1 hour 30 minutes")];
        words.iter().for_each(|&(n, words)| assert_eq!(said(secs(n)), words));
    }
}
