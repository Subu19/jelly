//! The monitors on the Displays page: as the compositor says they are, the
//! changes waiting to be tried, and what is written once they are kept.

use std::{collections::BTreeMap, path::Path};

use jelly_core::{
    ipc::OutputInfo,
    outputs::{self, ModeInfo, OutputConfig, Placing, Transform, WantedMode},
};

use crate::settings::Doc;

#[derive(Default)]
pub struct Displays {
    /// Every monitor, off ones too, as the compositor said last.
    pub screens: Vec<OutputInfo>,
    /// The one the rows are about, by place.
    pub chosen: usize,
    /// Whole settings the user wants, by connector, not tried yet.
    pub staged: BTreeMap<String, OutputConfig>,
    /// Sent to the compositor, which asks on every monitor whether to keep
    /// them: exactly these, by connector, are written if kept.
    pub trying: Option<BTreeMap<String, OutputConfig>>,
    /// Said under the canvas, like "Reverted".
    pub said: Option<String>,
    /// The list of sizes is open.
    pub sizes_open: bool,
}

/// A monitor drawn on the canvas, in logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub label: String,
    pub rect: [i32; 4],
    pub builtin: bool,
    pub primary: bool,
    pub on: bool,
}

/// A side of a neighbour to move a monitor to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

/// Hertz from thousandths, to two places: 165003 is 165, 59940 is 59.94.
pub fn hertz(refresh: i32) -> f64 {
    (f64::from(refresh) / 10.0).round() / 100.0
}

/// "165 Hz", "59.94 Hz".
pub fn rate_label(refresh: i32) -> String {
    format!("{} Hz", hertz(refresh))
}

/// The sizes a monitor can be driven at, largest first, and whether it
/// prefers each.
pub fn sizes(modes: &[ModeInfo]) -> Vec<(i32, i32, bool)> {
    let mut sizes: Vec<(i32, i32, bool)> = Vec::new();
    for m in modes {
        match sizes.iter_mut().find(|(w, h, _)| (*w, *h) == (m.width, m.height)) {
            Some(size) => size.2 |= m.preferred,
            None => sizes.push((m.width, m.height, m.preferred)),
        }
    }
    sizes.sort_by_key(|(w, h, _)| std::cmp::Reverse((i64::from(*w) * i64::from(*h), *w)));
    sizes
}

/// "1920 × 1080", with "(scaled)" when the monitor shows it by scaling up.
pub fn size_label(width: i32, height: i32, modes: &[ModeInfo]) -> String {
    let scaled = modes.iter().any(|m| m.scaled && (m.width, m.height) == (width, height));
    format!("{width} × {height}{}", if scaled { " (scaled)" } else { "" })
}

/// The rates a size offers, fastest first, one of each as shown.
pub fn rates(modes: &[ModeInfo], (width, height): (i32, i32)) -> Vec<i32> {
    let mut rates: Vec<i32> = modes
        .iter()
        .filter(|m| (m.width, m.height) == (width, height))
        .map(|m| m.refresh)
        .collect();
    rates.sort_by_key(|r| std::cmp::Reverse(*r));
    rates.dedup_by_key(|r| rate_label(*r));
    rates
}

/// The scales offered, with the one in use if it is none of them.
pub fn scales(now: f64) -> Vec<f64> {
    let mut list = vec![1.0, 1.25, 1.5, 1.75, 2.0];
    if !list.iter().any(|s| (s - now).abs() < 0.005) {
        list.push(now);
        list.sort_by(f64::total_cmp);
    }
    list
}

pub const TURNS: [Transform; 4] =
    [Transform::Normal, Transform::R90, Transform::R180, Transform::R270];

/// The key of `[output]` the compositor matches first: make, model and
/// serial, else make and model, else the connector.
pub fn key(info: &OutputInfo) -> String {
    let d = &info.details;
    outputs::keys(&d.make, &d.model, &d.serial, &info.name).swap_remove(0)
}

/// A monitor's name as people know it.
pub fn label(info: &OutputInfo) -> String {
    let d = &info.details;
    match (d.make.is_empty(), d.model.is_empty()) {
        (_, false) => d.model.clone(),
        (false, true) => d.make.clone(),
        _ => info.name.clone(),
    }
}

/// A monitor as it is now, whole, as `[output]` would say it.
pub fn now(info: &OutputInfo) -> OutputConfig {
    let d = &info.details;
    OutputConfig {
        mode: d.mode.map(|m| WantedMode::Size {
            width: m.width,
            height: m.height,
            hertz: Some(hertz(m.refresh)),
        }),
        scale: Some(if d.scale > 0.0 { d.scale } else { 1.0 }),
        position: Some(d.position),
        transform: Some(d.transform),
        enabled: Some(d.enabled),
        vrr: Some(d.vrr),
        primary: d.primary,
    }
}

impl Displays {
    /// What the compositor said; the choice and the changes stay for the
    /// monitors still there.
    pub fn heard(&mut self, screens: Vec<OutputInfo>) {
        let name = self.screens.get(self.chosen).map(|s| s.name.clone());
        self.staged.retain(|n, _| screens.iter().any(|s| s.name == *n));
        self.chosen = name.and_then(|n| screens.iter().position(|s| s.name == n)).unwrap_or(0);
        self.screens = screens;
    }

    pub fn wanted(&self, at: usize) -> OutputConfig {
        let Some(info) = self.screens.get(at) else { return OutputConfig::default() };
        self.staged.get(&info.name).cloned().unwrap_or_else(|| now(info))
    }

    /// Changes a monitor; a change back to how it is is none.
    pub fn stage(&mut self, at: usize, change: impl FnOnce(&mut OutputConfig)) {
        let Some(info) = self.screens.get(at) else { return };
        let mut wanted = self.wanted(at);
        change(&mut wanted);
        if wanted == now(info) {
            self.staged.remove(&info.name);
        } else {
            self.staged.insert(info.name.clone(), wanted);
        }
        self.said = None;
    }

    pub fn on(&self, at: usize) -> bool {
        self.wanted(at).enabled.unwrap_or(true)
    }

    /// The only monitor on: it cannot be turned off.
    pub fn last_on(&self, at: usize) -> bool {
        self.on(at) && !(0..self.screens.len()).any(|other| other != at && self.on(other))
    }

    /// The mode it is wanted at, as the monitor has it.
    pub fn mode(&self, at: usize) -> Option<ModeInfo> {
        let info = self.screens.get(at)?;
        let wanted = self.wanted(at).mode.unwrap_or_default();
        wanted.pick(&info.details.modes).or(info.details.mode)
    }

    /// Its size in logical pixels as wanted, as the compositor works it out.
    pub fn size(&self, at: usize) -> [i32; 2] {
        let wanted = self.wanted(at);
        let Some(mode) = self.mode(at) else {
            let rect = self.screens.get(at).map_or([0; 4], |s| s.rect);
            return [rect[2], rect[3]];
        };
        let turned = matches!(
            wanted.transform.unwrap_or_default(),
            Transform::R90 | Transform::R270 | Transform::Flipped90 | Transform::Flipped270
        );
        let (w, h) = if turned { (mode.height, mode.width) } else { (mode.width, mode.height) };
        let scale = wanted.scale.unwrap_or(1.0);
        [(f64::from(w) / scale).round() as i32, (f64::from(h) / scale).round() as i32]
    }

    fn placings(&self) -> Vec<Placing> {
        (0..self.screens.len())
            .map(|at| Placing {
                size: self.size(at),
                position: self.wanted(at).position,
                enabled: self.on(at),
            })
            .collect()
    }

    /// Where every monitor goes with this one put at `to`, as the
    /// compositor will place them: the others are placed first and hold
    /// still, and this one snaps edge to edge to the nearest.
    pub fn preview(&self, at: usize, to: [i32; 2]) -> Vec<Option<[i32; 2]>> {
        let mut placings = self.placings();
        if at >= placings.len() {
            return outputs::arrange(&placings);
        }
        placings[at].position = Some(to);
        let mut order: Vec<usize> = (0..placings.len()).filter(|i| *i != at).collect();
        order.push(at);
        let placed = outputs::arrange(&order.iter().map(|i| placings[*i]).collect::<Vec<_>>());
        let mut out = vec![None; placings.len()];
        for (place, i) in placed.into_iter().zip(order) {
            out[i] = place;
        }
        out
    }

    /// Puts a monitor at `to`, snapped. Every monitor that moves is changed.
    pub fn place(&mut self, at: usize, to: [i32; 2]) {
        let places = self.preview(at, to);
        for (i, place) in places.into_iter().enumerate() {
            if let Some(place) = place.filter(|p| self.wanted(i).position != Some(*p)) {
                self.stage(i, |w| w.position = Some(place));
            }
        }
    }

    /// Moves a monitor to a side of its nearest neighbour that is on.
    pub fn shift(&mut self, at: usize, side: Side) {
        let rect = |i: usize| {
            let ([x, y], [w, h]) = (self.wanted(i).position.unwrap_or_default(), self.size(i));
            [x, y, w, h]
        };
        let [x, y, w, h] = rect(at);
        let middle = |[x, y, w, h]: [i32; 4]| (i64::from(x * 2 + w), i64::from(y * 2 + h));
        let (mx, my) = middle([x, y, w, h]);
        let near = (0..self.screens.len()).filter(|i| *i != at && self.on(*i)).min_by_key(|i| {
            let (nx, ny) = middle(rect(*i));
            (nx - mx).pow(2) + (ny - my).pow(2)
        });
        let Some([nx, ny, nw, nh]) = near.map(rect) else { return };
        let to = match side {
            Side::Left => [nx - w, ny],
            Side::Right => [nx + nw, ny],
            Side::Up => [nx, ny - h],
            Side::Down => [nx, ny + nh],
        };
        self.place(at, to);
    }

    /// The monitors to draw: those on where they are wanted, those off in a
    /// row past them.
    pub fn tiles(&self, moving: Option<(usize, [i32; 2])>) -> Vec<Tile> {
        let places = match moving {
            Some((at, to)) => self.preview(at, to),
            None => (0..self.screens.len()).map(|i| self.wanted(i).position).collect(),
        };
        let mut right = 0;
        let mut tiles: Vec<Tile> = (0..self.screens.len())
            .map(|at| {
                let ([w, h], [x, y]) = (self.size(at), places[at].unwrap_or_default());
                if self.on(at) {
                    right = right.max(x + w);
                }
                let info = &self.screens[at];
                Tile {
                    label: label(info),
                    rect: [x, y, w, h],
                    builtin: info.details.builtin,
                    primary: info.details.primary,
                    on: self.on(at),
                }
            })
            .collect();
        for tile in tiles.iter_mut().filter(|t| !t.on) {
            tile.rect[0] = right + 200;
            tile.rect[1] = 0;
            right = tile.rect[0] + tile.rect[2];
        }
        tiles
    }

    /// What `TryOutputs` carries: the whole settings of each changed
    /// monitor, by the key the compositor matches first.
    pub fn payload(&self) -> BTreeMap<String, OutputConfig> {
        self.staged
            .iter()
            .filter_map(|(name, wanted)| {
                let info = self.screens.iter().find(|s| s.name == *name)?;
                Some((key(info), wanted.clone()))
            })
            .collect()
    }

    /// The trial is sent: the changes now wait for an answer.
    pub fn tried(&mut self) -> BTreeMap<String, OutputConfig> {
        let payload = self.payload();
        self.trying = Some(std::mem::take(&mut self.staged));
        self.said = None;
        payload
    }

    /// The compositor's answer. Kept: what was tried goes into the config
    /// file at `path`, comments and all. Put back: nothing is written.
    pub fn settle(&mut self, kept: bool, path: &Path) -> Result<(), String> {
        // Someone else's trial, as from `jelly msg`: theirs to write.
        let Some(tried) = self.trying.take() else { return Ok(()) };
        self.sizes_open = false;
        if !kept {
            self.said = Some("Reverted".into());
            return Ok(());
        }
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("not saved: {error}")),
        };
        let mut doc = Doc::parse(&text)?;
        for (name, wanted) in tried {
            let Some(info) = self.screens.iter().find(|s| s.name == name) else { continue };
            // Which is primary stays as the file says: kept from the
            // monitor it would pin the bar to one where it only fell.
            let primary = doc.output(info).primary;
            doc.set_output(&key(info), &OutputConfig { primary, ..wanted })?;
        }
        doc.save(path)?;
        self.said = Some("Kept".into());
        Ok(())
    }
}

/// Makes one monitor the primary in the file, and no other.
pub fn make_primary(doc: &mut Doc, screens: &[OutputInfo], at: usize) -> Result<(), String> {
    for (i, info) in screens.iter().enumerate() {
        let mut found = doc.output(info);
        if found.primary != (i == at) {
            found.primary = i == at;
            doc.set_output(&key(info), &found)?;
        }
    }
    Ok(())
}

/// Lets a monitor's refresh follow fullscreen apps, or not, in the file.
pub fn set_vrr(doc: &mut Doc, info: &OutputInfo, on: bool) -> Result<(), String> {
    let found = doc.output(info);
    doc.set_output(&key(info), &OutputConfig { vrr: Some(on), ..found })
}

/// Pixels on the canvas from logical ones: `x + logical * scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

/// Fits all the tiles in `w` by `h` pixels, in the middle.
pub fn frame(tiles: &[Tile], w: f32, h: f32) -> Frame {
    let left = tiles.iter().map(|t| t.rect[0]).min().unwrap_or(0);
    let top = tiles.iter().map(|t| t.rect[1]).min().unwrap_or(0);
    let right = tiles.iter().map(|t| t.rect[0] + t.rect[2]).max().unwrap_or(1);
    let bottom = tiles.iter().map(|t| t.rect[1] + t.rect[3]).max().unwrap_or(1);
    let (bw, bh) = ((right - left).max(1) as f32, (bottom - top).max(1) as f32);
    let pad = 24.0;
    let scale = ((w - 2.0 * pad) / bw).min((h - 2.0 * pad) / bh).max(0.001);
    Frame {
        x: (w - bw * scale) / 2.0 - left as f32 * scale,
        y: (h - bh * scale) / 2.0 - top as f32 * scale,
        scale,
    }
}

#[cfg(test)]
mod tests {
    use jelly_core::ipc::MonitorDetails;

    use super::*;

    fn mode(width: i32, height: i32, refresh: i32, preferred: bool) -> ModeInfo {
        ModeInfo { width, height, refresh, preferred, scaled: false }
    }

    fn screen(name: &str, model: &str, serial: &str, size: (i32, i32), x: i32) -> OutputInfo {
        let modes = vec![mode(size.0, size.1, 60_000, true), mode(1280, 720, 60_000, false)];
        OutputInfo {
            name: name.into(),
            focused: false,
            workspace: 1,
            rect: [x, 0, size.0, size.1],
            on: true,
            refresh: 60_000,
            covered: false,
            full_glass: false,
            details: MonitorDetails {
                make: if model.is_empty() { String::new() } else { "Dell".into() },
                model: model.into(),
                serial: serial.into(),
                mode: Some(modes[0]),
                modes,
                scale: 1.0,
                position: [x, 0],
                enabled: true,
                builtin: name.starts_with("eDP"),
                primary: x == 0,
                ..MonitorDetails::default()
            },
        }
    }

    fn two() -> Displays {
        let mut displays = Displays::default();
        displays.heard(vec![
            screen("eDP-1", "", "", (1920, 1080), 0),
            screen("DP-1", "U2720Q", "ABC", (2560, 1440), 1920),
        ]);
        displays
    }

    #[test]
    fn the_key_is_the_most_exact_the_compositor_matches() {
        assert_eq!(key(&screen("DP-1", "U2720Q", "ABC", (10, 10), 0)), "Dell U2720Q ABC");
        assert_eq!(key(&screen("DP-1", "U2720Q", "", (10, 10), 0)), "Dell U2720Q");
        assert_eq!(key(&screen("eDP-1", "", "", (10, 10), 0)), "eDP-1");
    }

    #[test]
    fn a_staged_change_is_tried_whole_by_its_key() {
        let mut displays = two();
        assert!(displays.payload().is_empty());
        displays.stage(1, |w| w.transform = Some(Transform::R90));
        let payload = displays.payload();
        assert_eq!(payload.keys().collect::<Vec<_>>(), ["Dell U2720Q ABC"]);
        let sent = &payload["Dell U2720Q ABC"];
        assert_eq!(sent.transform, Some(Transform::R90));
        // The rest as it is, or the compositor would reset it.
        assert_eq!(
            sent.mode,
            Some(WantedMode::Size { width: 2560, height: 1440, hertz: Some(60.0) })
        );
        assert_eq!(
            (sent.position, sent.enabled, sent.scale),
            (Some([1920, 0]), Some(true), Some(1.0))
        );
        // Turned back, it is no change.
        displays.stage(1, |w| w.transform = Some(Transform::Normal));
        assert!(displays.payload().is_empty());
        // Turned, it is taller than wide.
        displays.stage(1, |w| w.transform = Some(Transform::R270));
        assert_eq!(displays.size(1), [1440, 2560]);
    }

    #[test]
    fn a_dragged_monitor_snaps_to_its_neighbour_as_arrange_would() {
        let mut displays = two();
        // Dropped below and a little apart: it lands against the bottom.
        let preview = displays.preview(1, [300, 1500]);
        assert_eq!(preview, [Some([0, 0]), Some([300, 1080])]);
        // The compositor places them again from these: nothing moves.
        let again: Vec<Placing> = (0..2)
            .map(|i| Placing { size: displays.size(i), position: preview[i], enabled: true })
            .collect();
        assert_eq!(outputs::arrange(&again), preview);
        displays.place(1, [300, 1500]);
        assert_eq!(displays.wanted(1).position, Some([300, 1080]));
        assert!(!displays.staged.contains_key("eDP-1"), "the other stayed put");
        // To the left: the first is pushed right, so both are changed.
        displays.shift(1, Side::Left);
        assert_eq!(displays.wanted(1).position, Some([0, 0]));
        assert_eq!(displays.wanted(0).position, Some([2560, 0]));
        assert_eq!(displays.staged.len(), 2);
    }

    #[test]
    fn rates_belong_to_their_size_and_read_as_people_say_them() {
        let modes = [
            mode(2560, 1440, 165_003, false),
            mode(2560, 1440, 59_951, true),
            mode(2560, 1440, 165_000, false),
            mode(1920, 1080, 60_000, false),
            mode(1920, 1080, 59_940, false),
        ];
        assert_eq!(rates(&modes, (2560, 1440)), [165_003, 59_951]);
        assert_eq!(rates(&modes, (1920, 1080)), [60_000, 59_940]);
        assert_eq!(rate_label(165_003), "165 Hz");
        assert_eq!(rate_label(59_940), "59.94 Hz");
        assert_eq!(sizes(&modes), [(2560, 1440, true), (1920, 1080, false)]);
        assert_eq!(size_label(1920, 1080, &modes), "1920 × 1080");
        let scaled = [ModeInfo { scaled: true, ..mode(1600, 900, 165_003, false) }];
        assert_eq!(size_label(1600, 900, &scaled), "1600 × 900 (scaled)");
        assert_eq!(scales(1.25), [1.0, 1.25, 1.5, 1.75, 2.0]);
        assert_eq!(scales(1.6), [1.0, 1.25, 1.5, 1.6, 1.75, 2.0]);
    }

    #[test]
    fn the_last_monitor_on_cannot_be_turned_off() {
        let mut displays = two();
        assert!(!displays.last_on(0) && !displays.last_on(1));
        displays.stage(1, |w| w.enabled = Some(false));
        assert!(displays.last_on(0), "the other is off");
        assert!(!displays.last_on(1), "an off one is not the last on");
        let mut one = Displays::default();
        one.heard(vec![screen("eDP-1", "", "", (1920, 1080), 0)]);
        assert!(one.last_on(0));
    }

    fn temp(name: &str, text: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("jelly-displays-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn kept_settings_are_written_for_the_changed_monitors_only() {
        let before = "# mine\ngap = 4\n";
        let path = temp("keep", before);
        let mut displays = two();
        displays.stage(1, |w| w.scale = Some(1.5));
        displays.tried();
        assert!(displays.staged.is_empty(), "tried, no longer waiting");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "nothing before Keep");
        displays.settle(true, &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(before), "{text}");
        assert!(text.contains("[output.\"Dell U2720Q ABC\"]\n"), "{text}");
        assert!(text.contains("scale = 1.5"), "{text}");
        assert!(text.contains("mode = \"2560x1440@60\""), "{text}");
        assert!(!text.contains("eDP-1"), "the other is not written: {text}");
        assert!(!text.contains("[output]\n"), "no empty table: {text}");
        let doc = Doc::parse(&text).unwrap();
        assert_eq!(doc.output(&displays.screens[1]).scale, Some(1.5));
        assert_eq!(displays.said.as_deref(), Some("Kept"));
        // A second answer, or one to another's trial, writes nothing.
        std::fs::write(&path, before).unwrap();
        displays.settle(true, &path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn reverted_settings_write_nothing() {
        let before = "# mine\n[output.\"DP-1\"]\nscale = 2.0\n";
        let path = temp("revert", before);
        let mut displays = two();
        displays.stage(0, |w| w.enabled = Some(false));
        displays.tried();
        displays.settle(false, &path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert_eq!(displays.said.as_deref(), Some("Reverted"));
        assert!(displays.staged.is_empty() && displays.trying.is_none());
    }

    #[test]
    fn one_primary_and_vrr_are_written_at_once() {
        let displays = two();
        let mut doc = Doc::parse("[output.\"eDP-1\"]\nprimary = true\n").unwrap();
        make_primary(&mut doc, &displays.screens, 1).unwrap();
        assert!(doc.output(&displays.screens[1]).primary);
        assert!(!doc.output(&displays.screens[0]).primary);
        set_vrr(&mut doc, &displays.screens[1], true).unwrap();
        let found = doc.output(&displays.screens[1]);
        assert_eq!((found.vrr, found.primary), (Some(true), true), "the rest is kept");
    }
}
