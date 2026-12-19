//! Monitors: the ways they can be driven, and how they are turned.

use serde::{Deserialize, Serialize};

use crate::geom::IRect;

/// A way a monitor can be driven.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeInfo {
    pub width: i32,
    pub height: i32,
    /// In thousandths of a hertz.
    pub refresh: i32,
    /// What the monitor itself asks for.
    pub preferred: bool,
    /// A smaller size drawn and scaled up to fill the monitor, which does not
    /// have it itself.
    #[serde(default)]
    pub scaled: bool,
}

/// The sizes other systems offer below a monitor's own, by shape.
const COMMON_SIZES: [(i32, i32); 19] = [
    // 16:9
    (3840, 2160),
    (3200, 1800),
    (2560, 1440),
    (1920, 1080),
    (1600, 900),
    (1366, 768),
    (1280, 720),
    // 16:10
    (2880, 1800),
    (2560, 1600),
    (1920, 1200),
    (1680, 1050),
    (1440, 900),
    (1280, 800),
    // 3:2
    (2160, 1440),
    (1920, 1280),
    (1500, 1000),
    // 21:9
    (3440, 1440),
    (2560, 1080),
    // 4:3, for old games
    (1024, 768),
];

/// Smaller sizes to draw at and scale up to the whole monitor, as Windows and
/// macOS offer them: the common sizes of the same shape below its own, at
/// every rate it has at its own size. Sizes it has already are left out.
pub fn scaled_modes(modes: &[ModeInfo]) -> Vec<ModeInfo> {
    let Some(own) = modes.iter().find(|m| m.preferred).or(modes.first()) else {
        return Vec::new();
    };
    let shape = f64::from(own.width) / f64::from(own.height);
    let mut rates: Vec<i32> = modes
        .iter()
        .filter(|m| (m.width, m.height) == (own.width, own.height))
        .map(|m| m.refresh)
        .collect();
    rates.sort_by_key(|r| std::cmp::Reverse(*r));
    rates.dedup();
    // 1366 x 768 is not quite 16:9.
    let same_shape = |w: i32, h: i32| (f64::from(w) / f64::from(h) / shape - 1.0).abs() < 0.01;
    let had = |w: i32, h: i32| modes.iter().any(|m| (m.width, m.height) == (w, h));
    let sizes = COMMON_SIZES
        .into_iter()
        .filter(|&(w, h)| w < own.width && h < own.height && same_shape(w, h) && !had(w, h));
    sizes
        .flat_map(|(width, height)| {
            rates.iter().map(move |&refresh| ModeInfo {
                width,
                height,
                refresh,
                preferred: false,
                scaled: true,
            })
        })
        .collect()
}

/// How a monitor is turned, counterclockwise, and whether it is mirrored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transform {
    #[default]
    #[serde(rename = "normal")]
    Normal,
    #[serde(rename = "90")]
    R90,
    #[serde(rename = "180")]
    R180,
    #[serde(rename = "270")]
    R270,
    #[serde(rename = "flipped")]
    Flipped,
    #[serde(rename = "flipped-90")]
    Flipped90,
    #[serde(rename = "flipped-180")]
    Flipped180,
    #[serde(rename = "flipped-270")]
    Flipped270,
}

/// The mode asked for in the config: `"2560x1440@165"`, `"2560x1440"` for
/// the fastest at that size, or `"preferred"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum WantedMode {
    /// The fastest at the size the monitor prefers.
    #[default]
    Preferred,
    Size {
        width: i32,
        height: i32,
        hertz: Option<f64>,
    },
}

impl std::str::FromStr for WantedMode {
    type Err = String;

    fn from_str(text: &str) -> Result<WantedMode, String> {
        if text == "preferred" {
            return Ok(WantedMode::Preferred);
        }
        let wrong = || format!("`{text}` is not a mode like 2560x1440@165 or preferred");
        let (size, hertz) = match text.split_once('@') {
            Some((size, hertz)) => (size, Some(hertz.parse::<f64>().map_err(|_| wrong())?)),
            None => (text, None),
        };
        let (width, height) = size.split_once('x').ok_or_else(wrong)?;
        let (width, height) =
            (width.parse().map_err(|_| wrong())?, height.parse().map_err(|_| wrong())?);
        if width <= 0 || height <= 0 || hertz.is_some_and(|hz| !(hz > 0.0 && hz < 1000.0)) {
            return Err(wrong());
        }
        Ok(WantedMode::Size { width, height, hertz })
    }
}

impl From<WantedMode> for String {
    fn from(mode: WantedMode) -> String {
        match mode {
            WantedMode::Preferred => "preferred".into(),
            WantedMode::Size { width, height, hertz: None } => format!("{width}x{height}"),
            WantedMode::Size { width, height, hertz: Some(hz) } => format!("{width}x{height}@{hz}"),
        }
    }
}

impl TryFrom<String> for WantedMode {
    type Error = String;

    fn try_from(text: String) -> Result<WantedMode, String> {
        text.parse()
    }
}

impl WantedMode {
    /// The mode of `modes` this means, if the monitor has it.
    pub fn pick(&self, modes: &[ModeInfo]) -> Option<ModeInfo> {
        let (width, height, hertz) = match *self {
            WantedMode::Preferred => {
                let first = modes.iter().find(|m| m.preferred).or(modes.first())?;
                (first.width, first.height, None)
            }
            WantedMode::Size { width, height, hertz } => (width, height, hertz),
        };
        let sized = modes.iter().filter(|m| (m.width, m.height) == (width, height));
        match hertz {
            None => sized.max_by_key(|m| m.refresh).copied(),
            // 165 is also 164.999 or 165.003.
            Some(hertz) => {
                let off = |m: &&ModeInfo| (m.refresh as f64 - hertz * 1000.0).abs();
                sized.filter(|m| off(m) < 1000.0).min_by(|a, b| off(a).total_cmp(&off(b))).copied()
            }
        }
    }
}

/// What the config says about one monitor, under `[output."<key>"]`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OutputConfig {
    pub mode: Option<WantedMode>,
    pub scale: Option<f64>,
    /// The top left corner in logical pixels. Left out: to the right of the
    /// others.
    pub position: Option<[i32; 2]>,
    pub transform: Option<Transform>,
    pub enabled: Option<bool>,
    /// Instead of `vrr` of `[display]`.
    pub vrr: Option<bool>,
    pub primary: bool,
}

/// What closing the laptop's lid does when no other monitor is on. With one,
/// the panel turns off unless this is `Nothing`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lid {
    /// Locked, then asleep.
    #[default]
    Suspend,
    Lock,
    /// The screen goes dark as when nobody is there.
    Off,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LidClosed {
    PanelOff,
    Suspend,
    Lock,
    Dark,
    Nothing,
}

/// What to do as the lid closes, as the config says, when another monitor
/// is on or not.
pub fn lid_closed(lid: Lid, another_on: bool) -> LidClosed {
    match lid {
        Lid::Nothing => LidClosed::Nothing,
        _ if another_on => LidClosed::PanelOff,
        Lid::Suspend => LidClosed::Suspend,
        Lid::Lock => LidClosed::Lock,
        Lid::Off => LidClosed::Dark,
    }
}

/// The keys an `[output]` section may have for a monitor, most exact first.
/// Make, model and serial count only when the monitor says them.
pub fn keys(make: &str, model: &str, serial: &str, connector: &str) -> Vec<String> {
    let known = |text: &str| !text.is_empty() && text != "Unknown";
    let mut keys = Vec::new();
    if known(make) && known(model) {
        if known(serial) {
            keys.push(format!("{make} {model} {serial}"));
        }
        keys.push(format!("{make} {model}"));
    }
    keys.push(connector.to_string());
    keys
}

/// A monitor to place: its size in logical pixels, where the config wants
/// it, and whether it is wanted on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placing {
    pub size: [i32; 2],
    pub position: Option<[i32; 2]>,
    pub enabled: bool,
}

/// Where each monitor goes, `None` for those that are off. Positions are
/// kept when they neither overlap nor leave a monitor the pointer cannot
/// reach; the others go left to right. At least one monitor stays on, and
/// the top left of them all is 0, 0.
pub fn arrange(screens: &[Placing]) -> Vec<Option<[i32; 2]>> {
    let on = kept_on(&screens.iter().map(|s| s.enabled).collect::<Vec<_>>());
    let at =
        |i: usize, [x, y]: [i32; 2]| IRect { x, y, w: screens[i].size[0], h: screens[i].size[1] };
    let mut placed: Vec<(usize, IRect)> = Vec::new();
    let fits = |placed: &[(usize, IRect)], rect: IRect| {
        !placed.iter().any(|(_, other)| overlaps(*other, rect))
            && (placed.is_empty() || placed.iter().any(|(_, other)| touches(*other, rect)))
    };
    // Monitors placed by the config, as long as each joins the others.
    let mut waiting: Vec<usize> =
        (0..screens.len()).filter(|&i| on[i] && screens[i].position.is_some()).collect();
    while let Some(k) = waiting
        .iter()
        .position(|&i| fits(&placed, at(i, screens[i].position.expect("only placed ones wait"))))
    {
        let i = waiting.remove(k);
        placed.push((i, at(i, screens[i].position.expect("only placed ones wait"))));
    }
    // The rest from the left, along the top, past whatever is in the way.
    for i in (0..screens.len()).filter(|&i| on[i] && screens[i].position.is_none()) {
        let mut rect = at(i, [0, 0]);
        while let Some((_, other)) = placed.iter().find(|(_, other)| overlaps(*other, rect)) {
            rect.x = other.right();
        }
        if !fits(&placed, rect) {
            rect = beside(&placed, rect);
        }
        placed.push((i, rect));
    }
    // Placed ones that did not join: as close as they can.
    for i in waiting {
        let wanted = at(i, screens[i].position.expect("only placed ones wait"));
        let near = placed.iter().min_by_key(|(_, other)| distance(*other, wanted));
        let rect = near.map_or(wanted, |(_, other)| snap(*other, wanted));
        let rect = if fits(&placed, rect) { rect } else { beside(&placed, rect) };
        placed.push((i, rect));
    }
    let left = placed.iter().map(|(_, r)| r.x).min().unwrap_or(0);
    let top = placed.iter().map(|(_, r)| r.y).min().unwrap_or(0);
    let mut out = vec![None; screens.len()];
    for (i, rect) in placed {
        out[i] = Some([rect.x - left, rect.y - top]);
    }
    out
}

/// Which monitors are on: those wanted on, and the first if none is.
pub fn kept_on(wanted: &[bool]) -> Vec<bool> {
    let none = !wanted.contains(&true);
    wanted.iter().enumerate().map(|(i, on)| *on || none && i == 0).collect()
}

fn overlaps(a: IRect, b: IRect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// They share a piece of an edge the pointer can cross, not just a corner.
fn touches(a: IRect, b: IRect) -> bool {
    let across = |a0: i32, a1: i32, b0: i32, b1: i32| a0.max(b0) < a1.min(b1);
    (a.right() == b.x || b.right() == a.x) && across(a.y, a.bottom(), b.y, b.bottom())
        || (a.bottom() == b.y || b.bottom() == a.y) && across(a.x, a.right(), b.x, b.right())
}

fn distance(a: IRect, b: IRect) -> i64 {
    let gap = |a0: i32, a1: i32, b0: i32, b1: i32| (b0 - a1).max(a0 - b1).max(0) as i64;
    gap(a.x, a.right(), b.x, b.right()).pow(2) + gap(a.y, a.bottom(), b.y, b.bottom()).pow(2)
}

/// `rect` moved against the side of `to` it is mostly towards, sharing at
/// least a pixel of that side.
fn snap(to: IRect, mut rect: IRect) -> IRect {
    let along = |at: i32, size: i32, start: i32, end: i32| at.clamp(start - size + 1, end - 1);
    let dx = rect.x * 2 + rect.w - to.x * 2 - to.w;
    let dy = rect.y * 2 + rect.h - to.y * 2 - to.h;
    if dx.abs() >= dy.abs() {
        rect.x = if dx >= 0 { to.right() } else { to.x - rect.w };
        rect.y = along(rect.y, rect.h, to.y, to.bottom());
    } else {
        rect.y = if dy >= 0 { to.bottom() } else { to.y - rect.h };
        rect.x = along(rect.x, rect.w, to.x, to.right());
    }
    rect
}

/// Right of the rightmost, level with its top: always free and joined.
fn beside(placed: &[(usize, IRect)], rect: IRect) -> IRect {
    let last = placed.iter().map(|(_, r)| *r).max_by_key(|r| r.right());
    last.map_or(IRect { x: 0, y: 0, ..rect }, |last| IRect { x: last.right(), y: last.y, ..rect })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(w: i32, h: i32, position: Option<[i32; 2]>) -> Placing {
        Placing { size: [w, h], position, enabled: true }
    }

    /// No two overlap and all are joined by edges.
    fn sound(screens: &[Placing], out: &[Option<[i32; 2]>]) {
        let rects: Vec<IRect> = (0..screens.len())
            .filter_map(|i| {
                let [x, y] = out[i]?;
                Some(IRect { x, y, w: screens[i].size[0], h: screens[i].size[1] })
            })
            .collect();
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert!(!overlaps(*a, *b), "{a:?} overlaps {b:?}");
            }
        }
        let mut joined = vec![0];
        while let Some(next) = (0..rects.len())
            .find(|i| !joined.contains(i) && joined.iter().any(|&j| touches(rects[j], rects[*i])))
        {
            joined.push(next);
        }
        assert_eq!(joined.len(), rects.len(), "unreachable: {rects:?}");
    }

    #[test]
    fn without_positions_they_go_left_to_right_in_order() {
        let screens = [screen(1600, 900, None), screen(2560, 1440, None), screen(800, 600, None)];
        let out = arrange(&screens);
        assert_eq!(out, [Some([0, 0]), Some([1600, 0]), Some([4160, 0])]);
        sound(&screens, &out);
    }

    #[test]
    fn positions_are_honoured_and_the_rest_fit_around() {
        // The second above the first.
        let screens = [screen(1600, 900, None), screen(1600, 900, Some([0, -900]))];
        assert_eq!(arrange(&screens), [Some([0, 900]), Some([0, 0])]);
        // One without a position goes past them.
        let screens = [screen(1600, 900, Some([1600, 0])), screen(800, 600, None)];
        let out = arrange(&screens);
        assert_eq!(out, [Some([0, 0]), Some([1600, 0])]);
        sound(&screens, &out);
        let screens = [screen(1000, 1000, Some([0, 0])), screen(500, 500, Some([1000, 250]))];
        assert_eq!(arrange(&screens), [Some([0, 0]), Some([1000, 250])]);
    }

    #[test]
    fn overlaps_and_gaps_are_closed() {
        // Both want the same place.
        let screens = [screen(1600, 900, Some([0, 0])), screen(1600, 900, Some([0, 0]))];
        let out = arrange(&screens);
        assert_eq!(out, [Some([0, 0]), Some([1600, 0])]);
        sound(&screens, &out);
        // One far away comes back to the side it is on.
        let screens = [screen(1600, 900, Some([0, 0])), screen(800, 600, Some([5000, 2000]))];
        let out = arrange(&screens);
        assert_eq!(out, [Some([0, 0]), Some([1600, 899])]);
        sound(&screens, &out);
        // Corner to corner is no way across.
        let screens = [screen(100, 100, Some([0, 0])), screen(100, 100, Some([100, 100]))];
        sound(&screens, &arrange(&screens));
        // A chain given out of order still holds together.
        let screens = [
            screen(100, 100, Some([0, 0])),
            screen(100, 100, Some([200, 0])),
            screen(100, 100, Some([100, 0])),
        ];
        assert_eq!(arrange(&screens), [Some([0, 0]), Some([200, 0]), Some([100, 0])]);
    }

    #[test]
    fn the_last_monitor_on_stays_on() {
        let off = |s: Placing| Placing { enabled: false, ..s };
        let screens = [off(screen(1600, 900, None)), off(screen(800, 600, None))];
        assert_eq!(arrange(&screens), [Some([0, 0]), None]);
        let screens = [off(screen(1600, 900, None)), screen(800, 600, None)];
        assert_eq!(arrange(&screens), [None, Some([0, 0])]);
        assert!(arrange(&[]).is_empty());
    }

    #[test]
    fn the_lid_turns_the_panel_off_only_beside_another_monitor() {
        for lid in [Lid::Suspend, Lid::Lock, Lid::Off] {
            assert_eq!(lid_closed(lid, true), LidClosed::PanelOff);
        }
        assert_eq!(lid_closed(Lid::Suspend, false), LidClosed::Suspend);
        assert_eq!(lid_closed(Lid::Lock, false), LidClosed::Lock);
        assert_eq!(lid_closed(Lid::Off, false), LidClosed::Dark);
        assert_eq!(lid_closed(Lid::Nothing, true), LidClosed::Nothing);
        assert_eq!(lid_closed(Lid::Nothing, false), LidClosed::Nothing);
        assert_eq!(Lid::default(), Lid::Suspend);
    }

    #[test]
    fn config_keys_go_from_exact_to_connector() {
        assert_eq!(
            keys("Dell", "U2720Q", "ABC", "DP-1"),
            ["Dell U2720Q ABC", "Dell U2720Q", "DP-1"]
        );
        assert_eq!(keys("Dell", "U2720Q", "", "DP-1"), ["Dell U2720Q", "DP-1"]);
        assert_eq!(keys("Unknown", "Unknown", "Unknown", "eDP-1"), ["eDP-1"]);
    }

    #[test]
    fn modes_are_read_and_found() {
        let size = |width, height, hertz| WantedMode::Size { width, height, hertz };
        assert_eq!("2560x1440@165".parse(), Ok(size(2560, 1440, Some(165.0))));
        assert_eq!("1920x1080".parse(), Ok(size(1920, 1080, None)));
        assert_eq!("preferred".parse(), Ok(WantedMode::Preferred));
        for text in ["2560x1440@165", "1920x1080@59.94", "1920x1080", "preferred"] {
            assert_eq!(String::from(text.parse::<WantedMode>().unwrap()), text, "written back");
        }
        for bad in ["", "2560", "2560x", "x1440", "0x0", "2560x1440@", "2560x1440@-5", "fast"] {
            assert!(bad.parse::<WantedMode>().is_err(), "{bad}");
        }
        let mode = |width, height, refresh, preferred| ModeInfo {
            width,
            height,
            refresh,
            preferred,
            scaled: false,
        };
        let modes = [
            mode(2560, 1440, 60_000, true),
            mode(2560, 1440, 165_003, false),
            mode(1920, 1080, 60_000, false),
            mode(1920, 1080, 59_940, false),
        ];
        assert_eq!(WantedMode::Preferred.pick(&modes), Some(modes[1]), "the fastest at its size");
        assert_eq!(size(2560, 1440, Some(165.0)).pick(&modes), Some(modes[1]));
        assert_eq!(size(1920, 1080, Some(59.94)).pick(&modes), Some(modes[3]));
        assert_eq!(size(1920, 1080, None).pick(&modes), Some(modes[2]));
        assert_eq!(size(1920, 1080, Some(144.0)).pick(&modes), None);
        assert_eq!(size(800, 600, None).pick(&modes), None);
    }

    #[test]
    fn smaller_sizes_keep_the_shape_and_rates() {
        let mode = |width, height, refresh, preferred| ModeInfo {
            width,
            height,
            refresh,
            preferred,
            scaled: false,
        };
        // The laptop's panel: one size at two rates.
        let panel = [mode(2560, 1440, 165_003, true), mode(2560, 1440, 60_001, false)];
        let scaled = scaled_modes(&panel);
        let sizes: Vec<_> = scaled.iter().map(|m| (m.width, m.height)).collect();
        let pairs = |size| [size, size];
        assert_eq!(
            sizes,
            [(1920, 1080), (1600, 900), (1366, 768), (1280, 720)].map(pairs).concat()
        );
        assert!(scaled.iter().all(|m| m.scaled && !m.preferred));
        assert_eq!(scaled[0].refresh, 165_003);
        assert_eq!(scaled[1].refresh, 60_001);
        // Sizes it has are not offered twice, and none are above its own.
        let monitor = [
            mode(1920, 1200, 60_000, true),
            mode(1680, 1050, 60_000, false),
            mode(2560, 1600, 30_000, false),
        ];
        let sizes: Vec<_> = scaled_modes(&monitor).iter().map(|m| (m.width, m.height)).collect();
        assert_eq!(sizes, [(1440, 900), (1280, 800)]);
        let mut seen = std::collections::HashSet::new();
        assert!(scaled.iter().all(|m| seen.insert((m.width, m.height, m.refresh))));
        assert!(scaled_modes(&[]).is_empty());
        assert!(scaled_modes(&[mode(1280, 720, 60_000, true)]).is_empty(), "nothing smaller");
    }

    #[test]
    fn a_scaled_mode_is_saved_like_any_other() {
        let config: OutputConfig = toml::from_str("mode = '1920x1080@165.003'").unwrap();
        let text = toml::to_string(&config).unwrap();
        assert_eq!(toml::from_str::<OutputConfig>(&text).unwrap(), config);
        let scaled = scaled_modes(&[ModeInfo {
            width: 2560,
            height: 1440,
            refresh: 165_003,
            preferred: true,
            scaled: false,
        }]);
        assert_eq!(config.mode.unwrap().pick(&scaled), Some(scaled[0]));
        // A mode from an older compositor, without `scaled`, still reads.
        let old: ModeInfo = serde_json::from_str(
            r#"{"width":1920,"height":1080,"refresh":60000,"preferred":false}"#,
        )
        .unwrap();
        assert!(!old.scaled);
    }
}
