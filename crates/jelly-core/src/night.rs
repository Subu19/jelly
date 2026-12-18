//! Night light: the screen turns warmer from evening to morning.

/// From 20:00 to 7:00, in minutes after midnight.
pub fn is_night(minutes: u32) -> bool {
    !(7 * 60..20 * 60).contains(&minutes)
}

/// Red, green and blue at night: about 3400 K.
const WARM: [f32; 3] = [1.0, 0.8, 0.6];

/// A gamma ramp of `len` steps for red, green and blue: plain by day,
/// warm at night.
pub fn ramp(len: usize, warm: bool) -> [Vec<u16>; 3] {
    let last = len.saturating_sub(1).max(1) as f32;
    WARM.map(|scale| {
        let scale = if warm { scale } else { 1.0 };
        (0..len).map(|i| (i as f32 / last * scale * 65535.0).round() as u16).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_runs_from_eight_to_seven() {
        assert!(is_night(20 * 60));
        assert!(is_night(23 * 60 + 59));
        assert!(is_night(0));
        assert!(is_night(6 * 60 + 59));
        assert!(!is_night(7 * 60));
        assert!(!is_night(13 * 60));
        assert!(!is_night(19 * 60 + 59));
    }

    #[test]
    fn by_day_nothing_changes_and_at_night_blue_drops_most() {
        let [r, g, b] = ramp(256, false);
        assert_eq!((r[0], r[255], g[128], b[255]), (0, 65535, g[128], 65535));
        assert_eq!(r, b, "plain: all three alike");
        let [r, g, b] = ramp(256, true);
        assert_eq!(r[255], 65535, "red stays");
        assert!(g[255] < r[255] && b[255] < g[255], "{} {} {}", r[255], g[255], b[255]);
        assert!(b[255] > 30_000, "warm, not orange: {}", b[255]);
        assert!(r.windows(2).all(|w| w[0] <= w[1]), "never darker as it gets brighter");
    }
}
