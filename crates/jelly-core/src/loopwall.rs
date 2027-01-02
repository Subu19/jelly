//! A looping video wallpaper's seamless copy: its last seconds dissolve into
//! its first, so replaying shows no jump. And how a play begins: out of the
//! picture that was there. The rules are here; `jelly`'s `wall.rs` runs
//! ffmpeg with them.

use std::path::Path;

/// Clips shorter than this are not baked: too little to dissolve.
pub const MIN_SECS: f64 = 1.5;

/// Where a clip of `secs` is cut: the dissolve's length, and the middle that
/// plays whole before it. The copy is `[fade, secs - fade]`, then the tail
/// `[secs - fade, secs]` dissolving into the head `[0, fade]`: it ends where
/// the middle starts, so it loops with no joint. `None` for a short clip.
pub fn cuts(secs: f64) -> Option<(f64, (f64, f64))> {
    if !secs.is_finite() || secs < MIN_SECS {
        return None;
    }
    let fade = if secs < 3.0 { secs / 3.0 } else { 1.0 };
    Some((fade, (fade, secs - fade)))
}

/// How long a play takes to dissolve out of the picture it found, and a
/// wallpaper that goes out of sight to dissolve back to its first.
pub const BEGIN_SECS: f64 = 0.6;

/// How much of picture `n` (from 0) of a play shows over the picture that was
/// there, of 256: eased at both ends. `None` once it shows whole.
pub fn begins(n: u32, rate: f64) -> Option<u16> {
    let t = (f64::from(n) + 1.0) / (rate * BEGIN_SECS);
    (t < 1.0).then(|| (t * t * (3.0 - 2.0 * t) * 256.0) as u16)
}

/// Lays `over` of 256 of `picture` over `from`, in place. Pictures of other
/// sizes are left as they are.
pub fn dissolve(from: &[u8], picture: &mut [u8], over: u16) {
    if from.len() != picture.len() {
        return;
    }
    let over = over.min(256);
    for (new, old) in picture.iter_mut().zip(from) {
        *new = ((u16::from(*old) * (256 - over) + u16::from(*new) * over) >> 8) as u8;
    }
}

/// The copy's file stem: the same for the same file at the same time and
/// size, another when any changes.
pub fn cache_key(path: &Path, mtime: u64, w: i32, h: i32) -> String {
    // FNV-1a: stable across runs and builds, which `DefaultHasher` is not promised to be.
    let key = format!("{}\0{mtime}\0{w}x{h}", path.display());
    let hash =
        key.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    format!("{hash:016x}")
}

/// The ffmpeg arguments that bake the copy of `input` into `out` (a `.mp4`
/// name), at `w`x`h` and `rate` pictures a second. `None` for a short clip.
pub fn bake_args(
    input: &Path,
    out: &Path,
    secs: f64,
    rate: f64,
    w: i32,
    h: i32,
) -> Option<Vec<String>> {
    let (fade, (from, to)) = cuts(secs)?;
    let (tail, f) = (secs - fade, fade);
    let graph = format!(
        "[0:v]scale={w}:{h},fps={rate},setsar=1,format=yuv420p,split=3[a][b][c];\
         [a]trim=start={from:.3}:end={to:.3},setpts=PTS-STARTPTS[mid];\
         [b]trim=start={tail:.3}:end={secs:.3},setpts=PTS-STARTPTS[tail];\
         [c]trim=start=0:end={f:.3},setpts=PTS-STARTPTS[head];\
         [tail][head]xfade=transition=fade:duration={f:.3}:offset=0[x];\
         [mid][x]concat=n=2:v=1:a=0[v]"
    );
    let s = |x: &str| x.to_string();
    Some(vec![
        s("-nostdin"),
        s("-loglevel"),
        s("error"),
        s("-y"),
        s("-i"),
        input.display().to_string(),
        s("-an"),
        s("-filter_complex"),
        graph,
        s("-map"),
        s("[v]"),
        s("-c:v"),
        s("libx264"),
        s("-crf"),
        s("18"),
        s("-preset"),
        s("veryfast"),
        s("-pix_fmt"),
        s("yuv420p"),
        s("-movflags"),
        s("+faststart"),
        s("-f"),
        s("mp4"),
        out.display().to_string(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_follow_the_length() {
        assert_eq!(cuts(10.0), Some((1.0, (1.0, 9.0))));
        assert_eq!(cuts(3.0), Some((1.0, (1.0, 2.0))));
        let (fade, (from, to)) = cuts(2.4).unwrap();
        assert!((fade - 0.8).abs() < 1e-9 && (from - 0.8).abs() < 1e-9 && (to - 1.6).abs() < 1e-9);
    }

    #[test]
    fn short_clips_are_not_baked() {
        assert_eq!(cuts(1.4), None);
        assert!(cuts(1.5).is_some());
        assert_eq!(cuts(f64::NAN), None);
        assert!(bake_args("a.mp4".as_ref(), "b.mp4".as_ref(), 1.0, 30.0, 8, 8).is_none());
    }

    #[test]
    fn a_play_begins_out_of_the_picture_that_was_there() {
        let shares: Vec<u16> = (0..).map_while(|n| begins(n, 60.0)).collect();
        assert!((34..=36).contains(&shares.len()), "0.6 s at 60: {}", shares.len());
        assert!(shares[0] < 4 && *shares.last().unwrap() > 250, "no step at either end");
        assert!(shares.windows(2).all(|w| w[0] <= w[1] && w[1] - w[0] < 14), "{shares:?}");

        let mix = |over| {
            let mut picture = [255, 0, 100, 255];
            dissolve(&[0, 255, 100, 255], &mut picture, over);
            picture
        };
        assert_eq!(mix(0), [0, 255, 100, 255]);
        assert_eq!(mix(128), [127, 127, 100, 255]);
        assert_eq!(mix(256), [255, 0, 100, 255]);
        let mut other = [9; 8];
        dissolve(&[0; 4], &mut other, 128);
        assert_eq!(other, [9; 8], "another size is left alone");
    }

    #[test]
    fn the_key_follows_the_file_and_size() {
        let p = Path::new("/w/a.mp4");
        let k = cache_key(p, 1, 1920, 1080);
        assert_eq!(k, cache_key(p, 1, 1920, 1080));
        assert_ne!(k, cache_key(p, 2, 1920, 1080));
        assert_ne!(k, cache_key(p, 1, 1280, 720));
        assert_ne!(k, cache_key(Path::new("/w/b.mp4"), 1, 1920, 1080));
    }

    #[test]
    fn the_graph_trims_where_it_cuts() {
        let a = bake_args("a.mp4".as_ref(), "o.mp4".as_ref(), 10.0, 30.0, 1920, 1080)
            .unwrap()
            .join(" ");
        assert!(a.contains("trim=start=1.000:end=9.000"));
        assert!(a.contains("trim=start=9.000:end=10.000"));
        assert!(a.contains("trim=start=0:end=1.000"));
        assert!(a.contains("xfade=transition=fade:duration=1.000"));
        assert!(a.contains("scale=1920:1080"));
    }
}
