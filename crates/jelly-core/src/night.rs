//! Night light: the screen turns warmer from evening to morning.

/// How warm plain colours are, in kelvin.
pub const PLAIN: u32 = 6500;

/// Whether it is night at `minutes` after midnight, for a night from `from`
/// to `to`, which may cross midnight. The same time for both: never.
pub fn is_night(minutes: u32, from: u32, to: u32) -> bool {
    if from <= to { (from..to).contains(&minutes) } else { !(to..from).contains(&minutes) }
}

/// `"20:00"` as minutes after midnight.
pub fn parse_time(text: &str) -> Option<u32> {
    let (hours, minutes) = text.split_once(':')?;
    let (hours, minutes): (u32, u32) = (hours.parse().ok()?, minutes.parse().ok()?);
    (hours < 24 && minutes < 60 && text.len() <= 5).then_some(hours * 60 + minutes)
}

/// Red, green and blue for a warmth in kelvin: plain at 6500 K, and at
/// 3400 K, the default, 1, 0.8 and 0.6. Blue drops fastest.
fn tint(kelvin: u32) -> [f32; 3] {
    let warmer = (PLAIN - kelvin.clamp(1000, PLAIN)) as f32 / 3100.0;
    [1.0, (1.0 - 0.2 * warmer).max(0.1), (1.0 - 0.4 * warmer).max(0.1)]
}

/// A gamma ramp of `len` steps for red, green and blue at this warmth.
pub fn ramp(len: usize, kelvin: u32) -> [Vec<u16>; 3] {
    let last = len.saturating_sub(1).max(1) as f32;
    tint(kelvin)
        .map(|scale| (0..len).map(|i| (i as f32 / last * scale * 65535.0).round() as u16).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_runs_from_eight_to_seven_by_default() {
        let night = |minutes| is_night(minutes, 20 * 60, 7 * 60);
        assert!(night(20 * 60));
        assert!(night(23 * 60 + 59));
        assert!(night(0));
        assert!(night(6 * 60 + 59));
        assert!(!night(7 * 60));
        assert!(!night(13 * 60));
        assert!(!night(19 * 60 + 59));
    }

    #[test]
    fn a_night_within_one_day_and_an_empty_one() {
        assert!(is_night(2 * 60, 60, 5 * 60) && !is_night(6 * 60, 60, 5 * 60));
        assert!(!is_night(0, 60, 60) && !is_night(60, 60, 60) && !is_night(23 * 60, 60, 60));
    }

    #[test]
    fn times_are_read() {
        assert_eq!(parse_time("20:00"), Some(1200));
        assert_eq!(parse_time("7:30"), Some(450));
        assert_eq!(parse_time("00:00"), Some(0));
        for bad in ["24:00", "12:60", "noon", "12", "12:5:0", "-1:00", ""] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn by_day_nothing_changes_and_at_night_blue_drops_most() {
        let [r, g, b] = ramp(256, PLAIN);
        assert_eq!((r[0], r[255], g[128], b[255]), (0, 65535, g[128], 65535));
        assert_eq!(r, b, "plain: all three alike");
        let [r, g, b] = ramp(256, 3400);
        assert_eq!(r[255], 65535, "red stays");
        assert!(g[255] < r[255] && b[255] < g[255], "{} {} {}", r[255], g[255], b[255]);
        assert!(b[255] > 30_000, "warm, not orange: {}", b[255]);
        assert!(r.windows(2).all(|w| w[0] <= w[1]), "never darker as it gets brighter");
        assert_eq!(tint(3400), [1.0, 0.8, 0.6], "as warm as before by default");
        assert!(tint(2000)[2] < tint(3400)[2] && tint(9000) == tint(PLAIN));
    }
}
