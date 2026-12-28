//! The settings app: a list of what is worth changing often, written into
//! `config.toml` with its comments and everything else kept.

use jelly_core::{
    config::{Config, Glass, Ui},
    outputs::OutputConfig,
};
use toml_edit::{DocumentMut, Item, Value};

/// How a setting changes.
pub enum Kind {
    Choice(&'static [&'static str]),
    /// A number from `min` to `max` in steps. `whole` ones are written without
    /// a point, as the config wants them.
    Number {
        min: f64,
        max: f64,
        by: f64,
        whole: bool,
        unit: &'static str,
        zero: &'static str,
        /// The slider runs from `max` to `min`: its words read the other way.
        flip: bool,
    },
    Toggle,
    Color(&'static [&'static str]),
}

pub struct Setting {
    /// Where it is in the file: `["touchpad", "tap"]`.
    pub path: &'static [&'static str],
    pub label: &'static str,
    pub kind: Kind,
    /// Its value now, as the config reads it.
    get: fn(&Config) -> Current,
}

#[derive(Clone, Debug, PartialEq)]
enum Current {
    Number(f64),
    Text(String),
    Bool(bool),
}

const LOOKS: &[&str] = &["liquid", "solid", "minimal"];
const TONES: &[&str] = &["dark", "light"];
/// What Caps Lock does, as `keyboard.caps` takes it.
const CAPS: &[&str] = &["caps", "ctrl-esc", "ctrl", "esc"];
const ACCELERATIONS: &[&str] = &["adaptive", "flat"];
/// What closing the lid does, as `lid` takes it.
pub const LIDS: &[&str] = &["suspend", "lock", "off", "nothing"];
const GLASS_TINTS: &[&str] = &["neutral", "accent", "warm"];
const TEXT_SIZES: &[&str] = &["smaller", "default", "larger"];
const DENSITIES: &[&str] = &["compact", "comfortable"];
/// How a video wallpaper plays, as `wallpaper_plays` takes it.
const PLAYS: &[&str] = &["once", "loop"];
const POINTERS: &[&str] = &["jelly", "system"];
/// The tables the Customise settings write, taken away whole to reset.
const CUSTOMISE: &[&str] = &["glass", "ui"];

/// Jelly's palette, `theme::PALETTE`, amber first.
const ACCENTS: &[&str] =
    &["#f2a65a", "#ef6f8a", "#a98bf0", "#5aa9f2", "#52c7b0", "#7cc46a", "#e3bd4e", "#8b96a3"];

const fn number(min: f64, max: f64, by: f64, whole: bool, unit: &'static str) -> Kind {
    Kind::Number { min, max, by, whole, unit, zero: "", flip: false }
}

const fn minutes() -> Kind {
    Kind::Number {
        min: 0.0,
        max: 120.0,
        by: 5.0,
        whole: false,
        unit: " min",
        zero: "never",
        flip: false,
    }
}

/// Headings, each with its settings.
pub const GROUPS: &[(&str, &[Setting])] = &[
    (
        "Look",
        &[
            Setting {
                path: &["look"],
                label: "Look",
                kind: Kind::Choice(LOOKS),
                get: |c| Current::Text(format!("{:?}", c.look).to_lowercase()),
            },
            Setting {
                path: &["tone"],
                label: "Tone",
                kind: Kind::Choice(TONES),
                get: |c| Current::Text(format!("{:?}", c.tone).to_lowercase()),
            },
            Setting {
                path: &["accent"],
                label: "Accent",
                kind: Kind::Color(ACCENTS),
                get: |c| {
                    let [r, g, b] = c.accent;
                    Current::Text(format!("#{r:02x}{g:02x}{b:02x}"))
                },
            },
            Setting {
                path: &["jelly"],
                label: "Jelly",
                kind: number(0.0, 1.0, 0.25, false, ""),
                get: |c| Current::Number(f64::from(c.jelly)),
            },
            Setting {
                path: &["corners"],
                label: "Corners",
                kind: number(0.0, 20.0, 2.0, false, " px"),
                get: |c| Current::Number(f64::from(c.corners)),
            },
            Setting {
                path: &["centre"],
                label: "The master in the middle",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.centre),
            },
            Setting {
                path: &["hot_corner"],
                label: "Hot corner",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.hot_corner),
            },
            Setting {
                path: &["night_light"],
                label: "Night light",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.night_light),
            },
            Setting {
                path: &["night_light_kelvin"],
                label: "Warmth",
                kind: number(1000.0, 6500.0, 100.0, true, " K"),
                get: |c| Current::Number(f64::from(c.night_kelvin)),
            },
            Setting {
                path: &["wallpaper_plays"],
                label: "Live wallpaper",
                kind: Kind::Choice(PLAYS),
                get: |c| Current::Text(format!("{:?}", c.wallpaper_plays).to_lowercase()),
            },
            Setting {
                path: &["pointer"],
                label: "Pointer",
                kind: Kind::Choice(POINTERS),
                get: |c| Current::Text(format!("{:?}", c.pointer).to_lowercase()),
            },
            Setting {
                path: &["gap"],
                label: "Gap between windows",
                kind: number(0.0, 32.0, 2.0, true, " px"),
                get: |c| Current::Number(f64::from(c.gap)),
            },
        ],
    ),
    (
        "Customise",
        &[
            Setting {
                path: &["glass", "clarity"],
                label: "Clarity",
                // Stored as clarity; shown as frost, so the slider runs to soft.
                kind: Kind::Number {
                    min: Glass::CLARITY.0 as f64,
                    max: Glass::CLARITY.1 as f64,
                    by: 0.1,
                    whole: false,
                    unit: "",
                    zero: "",
                    flip: true,
                },
                get: |c| Current::Number(f64::from(c.glass.clarity)),
            },
            Setting {
                path: &["glass", "bend"],
                label: "Bend",
                kind: number(Glass::BEND.0 as f64, Glass::BEND.1 as f64, 0.05, false, ""),
                get: |c| Current::Number(f64::from(c.glass.bend)),
            },
            Setting {
                path: &["glass", "shine"],
                label: "Shine",
                kind: number(Glass::SHINE.0 as f64, Glass::SHINE.1 as f64, 0.1, false, ""),
                get: |c| Current::Number(f64::from(c.glass.shine)),
            },
            Setting {
                path: &["glass", "milk"],
                label: "Tint",
                kind: number(Glass::MILK.0 as f64, Glass::MILK.1 as f64, 0.05, false, ""),
                get: |c| Current::Number(f64::from(c.glass.milk)),
            },
            Setting {
                path: &["glass", "tint"],
                label: "Glass tint",
                kind: Kind::Choice(GLASS_TINTS),
                get: |c| Current::Text(format!("{:?}", c.glass.tint).to_lowercase()),
            },
            Setting {
                path: &["ui", "text"],
                label: "Text size",
                kind: Kind::Choice(TEXT_SIZES),
                get: |c| Current::Text(format!("{:?}", c.ui.text).to_lowercase()),
            },
            Setting {
                path: &["ui", "density"],
                label: "Density",
                kind: Kind::Choice(DENSITIES),
                get: |c| Current::Text(format!("{:?}", c.ui.density).to_lowercase()),
            },
            Setting {
                path: &["ui", "card_clear"],
                label: "Cards",
                kind: number(0.0, 1.0, 0.05, false, ""),
                get: |c| Current::Number(f64::from(c.ui.clear())),
            },
            Setting {
                path: &["ui", "motion"],
                label: "Motion",
                kind: number(Ui::MOTION.0 as f64, Ui::MOTION.1 as f64, 0.1, false, ""),
                get: |c| Current::Number(f64::from(c.ui.motion)),
            },
            Setting {
                path: &["ui", "reduce_motion"],
                label: "Reduce motion",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.ui.reduce_motion),
            },
        ],
    ),
    (
        "Keyboard and touchpad",
        &[
            Setting {
                path: &["keyboard", "repeat_rate"],
                label: "Key repeat",
                kind: number(10.0, 80.0, 5.0, true, " a second"),
                get: |c| Current::Number(f64::from(c.keyboard.repeat_rate)),
            },
            Setting {
                path: &["keyboard", "repeat_delay"],
                label: "Repeat after",
                kind: number(150.0, 800.0, 50.0, true, " ms"),
                get: |c| Current::Number(f64::from(c.keyboard.repeat_delay)),
            },
            Setting {
                path: &["keyboard", "caps"],
                label: "Caps Lock",
                kind: Kind::Choice(CAPS),
                get: |c| {
                    use jelly_core::config::Caps;
                    let at = [Caps::Caps, Caps::CtrlEsc, Caps::Ctrl, Caps::Esc]
                        .iter()
                        .position(|caps| *caps == c.keyboard.caps);
                    Current::Text(CAPS[at.unwrap_or(0)].into())
                },
            },
            Setting {
                path: &["touchpad", "tap"],
                label: "Tap to click",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.touchpad.tap),
            },
            Setting {
                path: &["touchpad", "natural_scroll"],
                label: "Natural scrolling",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.touchpad.natural_scroll),
            },
            Setting {
                path: &["touchpad", "disable_while_typing"],
                label: "Ignore the touchpad while typing",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.touchpad.disable_while_typing),
            },
            Setting {
                path: &["touchpad", "middle_click"],
                label: "Middle click",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.touchpad.middle_click),
            },
            Setting {
                path: &["touchpad", "speed"],
                label: "Touchpad speed",
                kind: number(-1.0, 1.0, 0.1, false, ""),
                get: |c| Current::Number(c.touchpad.speed),
            },
            Setting {
                path: &["touchpad", "scroll_speed"],
                label: "Scroll speed",
                kind: number(0.1, 2.0, 0.1, false, ""),
                get: |c| Current::Number(c.touchpad.scroll_speed),
            },
            Setting {
                path: &["touchpad", "acceleration"],
                label: "Touchpad acceleration",
                kind: Kind::Choice(ACCELERATIONS),
                get: |c| Current::Text(format!("{:?}", c.touchpad.acceleration).to_lowercase()),
            },
            Setting {
                path: &["touchpad", "mouse_speed"],
                label: "Mouse speed",
                kind: number(-1.0, 1.0, 0.1, false, ""),
                get: |c| Current::Number(c.touchpad.mouse_speed),
            },
            Setting {
                path: &["touchpad", "mouse_acceleration"],
                label: "Mouse acceleration",
                kind: Kind::Choice(ACCELERATIONS),
                get: |c| {
                    Current::Text(format!("{:?}", c.touchpad.mouse_acceleration).to_lowercase())
                },
            },
        ],
    ),
    (
        "When idle",
        &[
            Setting {
                path: &["idle", "screen_off_after"],
                label: "Screen off after",
                kind: minutes(),
                get: |c| Current::Number(f64::from(c.idle.screen_off_after)),
            },
            Setting {
                path: &["idle", "lock_after"],
                label: "Lock after",
                kind: minutes(),
                get: |c| Current::Number(f64::from(c.idle.lock_after)),
            },
            Setting {
                path: &["lid"],
                label: "When the lid closes",
                kind: Kind::Choice(LIDS),
                get: |c| Current::Text(format!("{:?}", c.lid).to_lowercase()),
            },
            Setting {
                path: &["idle", "lock_before_sleep"],
                label: "Lock before sleep",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.idle.lock_before_sleep),
            },
        ],
    ),
];

/// Every setting in order, as the list shows them.
pub fn all() -> impl Iterator<Item = &'static Setting> {
    GROUPS.iter().flat_map(|(_, settings)| settings.iter())
}

/// Key names are not checked here; Jelly checks them when it reads the file.
fn any_key(name: &str) -> Option<u32> {
    Some(name.bytes().fold(0x10000u32, |sum, b| sum.wrapping_mul(31).wrapping_add(u32::from(b))))
}

/// Puts the value at the path, making tables on the way, and keeps the
/// comments around a value that was there.
fn set(doc: &mut DocumentMut, path: &[&str], value: Value) {
    let Some((last, tables)) = path.split_last() else { return };
    let mut table = doc.as_table_mut() as &mut dyn toml_edit::TableLike;
    for name in tables {
        let item = table.entry(name).or_insert(Item::Table(toml_edit::Table::new()));
        let Some(inner) = item.as_table_like_mut() else { return };
        table = inner;
    }
    match table.get_mut(last).and_then(Item::as_value_mut) {
        Some(old) => {
            let decor = old.decor().clone();
            *old = value;
            *old.decor_mut() = decor;
        }
        None => {
            table.insert(last, Item::Value(value));
        }
    }
}

/// Takes a table away once nothing is left in it.
fn drop_empty(doc: &mut DocumentMut, table: &str) {
    if doc.get(table).and_then(Item::as_table_like).is_some_and(|t| t.is_empty()) {
        doc.remove(table);
    }
}

/// Takes the value at the path away, if it is there.
fn unset(doc: &mut DocumentMut, path: &[&str]) {
    let Some((last, tables)) = path.split_last() else { return };
    let mut table = doc.as_table_mut() as &mut dyn toml_edit::TableLike;
    for name in tables {
        let Some(inner) = table.get_mut(name).and_then(Item::as_table_like_mut) else { return };
        table = inner;
    }
    table.remove(last);
}

/// The config file as text, as Jelly reads it, and as it is being edited.
pub struct Doc {
    doc: DocumentMut,
    config: Config,
}

impl Doc {
    pub fn parse(text: &str) -> Result<Doc, String> {
        let doc = text.parse::<DocumentMut>().map_err(|error| error.to_string())?;
        let config = Config::parse(text, any_key).map_err(|error| error.to_string())?;
        Ok(Doc { doc, config })
    }

    pub fn text(&self) -> String {
        self.doc.to_string()
    }

    /// The value as shown: `liquid`, `85 ms`, `on`.
    pub fn shown(&self, setting: &Setting) -> String {
        match ((setting.get)(&self.config), &setting.kind) {
            (Current::Bool(on), _) => if on { "on" } else { "off" }.into(),
            (Current::Number(n), Kind::Number { zero, .. }) if n == 0.0 && !zero.is_empty() => {
                zero.to_string()
            }
            (Current::Number(n), Kind::Number { unit, .. }) => {
                let n = (n * 100.0).round() / 100.0;
                format!("{n}{unit}")
            }
            (Current::Number(n), _) => n.to_string(),
            (Current::Text(text), _) => text,
        }
    }

    /// Puts a value at a path; keeps the file as it was if Jelly would not
    /// take it.
    fn put(&mut self, path: &[&str], value: Value) -> Result<(), String> {
        self.edit(|doc| set(doc, path, value))
    }

    fn edit(&mut self, change: impl FnOnce(&mut DocumentMut)) -> Result<(), String> {
        let before = self.doc.clone();
        change(&mut self.doc);
        let text = self.doc.to_string();
        match Config::parse(&text, any_key) {
            Ok(config) => {
                self.config = config;
                Ok(())
            }
            Err(error) => {
                self.doc = before;
                Err(error.to_string())
            }
        }
    }
}

impl Doc {
    pub fn on(&self, label: &str) -> bool {
        setting(label).is_some_and(|s| (s.get)(&self.config) == Current::Bool(true))
    }

    pub fn number(&self, label: &str) -> f64 {
        match setting(label).map(|s| (s.get)(&self.config)) {
            Some(Current::Number(n)) => n,
            _ => 0.0,
        }
    }

    pub fn shown_by(&self, label: &str) -> String {
        setting(label).map(|s| self.shown(s)).unwrap_or_default()
    }

    /// Where a number is between its least and most, 0 to 1.
    pub fn level(&self, label: &str) -> f32 {
        match setting(label).map(|s| &s.kind) {
            Some(Kind::Number { min, max, flip, .. }) => {
                let level = ((self.number(label) - min) / (max - min)).clamp(0.0, 1.0) as f32;
                if *flip { 1.0 - level } else { level }
            }
            _ => 0.0,
        }
    }

    pub fn set_level(&mut self, label: &str, level: f32) -> Result<(), String> {
        let Some(s) = setting(label) else { return Err(format!("no {label}")) };
        let Kind::Number { min, max, by, whole, flip, .. } = s.kind else {
            return Err(format!("{label} is not a number"));
        };
        let level = f64::from(level.clamp(0.0, 1.0));
        let raw = min + if flip { 1.0 - level } else { level } * (max - min);
        let value = ((raw / by).round() * by).clamp(min, max);
        self.put(s.path, if whole { Value::from(value as i64) } else { Value::from(value) })
    }

    pub fn set_number(&mut self, label: &str, value: f64) -> Result<(), String> {
        let Some(s) = setting(label) else { return Err(format!("no {label}")) };
        let whole = matches!(s.kind, Kind::Number { whole: true, .. });
        self.put(s.path, if whole { Value::from(value as i64) } else { Value::from(value) })
    }

    fn list(label: &str) -> &'static [&'static str] {
        match setting(label).map(|s| &s.kind) {
            Some(Kind::Choice(list) | Kind::Color(list)) => list,
            _ => &[],
        }
    }

    pub fn choice(&self, label: &str) -> usize {
        let now = self.shown_by(label);
        Self::list(label).iter().position(|item| *item == now).unwrap_or(0)
    }

    pub fn set_choice(&mut self, label: &str, at: usize) -> Result<(), String> {
        let (Some(s), Some(value)) = (setting(label), Self::list(label).get(at)) else {
            return Err(format!("no {label} {at}"));
        };
        self.put(s.path, Value::from(*value))
    }

    pub fn flip(&mut self, label: &str) -> Result<(), String> {
        let Some(s) = setting(label) else { return Err(format!("no {label}")) };
        self.put(s.path, Value::from(!self.on(label)))
    }

    pub fn colors(&self, label: &str) -> Vec<[u8; 3]> {
        let rgb = |hex: &&str| {
            let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
            [(n >> 16) as u8, (n >> 8) as u8, n as u8]
        };
        Self::list(label).iter().map(rgb).collect()
    }

    /// What `[output]` says about a monitor, by the most exact key there is.
    pub fn output(&self, info: &jelly_core::ipc::OutputInfo) -> OutputConfig {
        let d = &info.details;
        self.config.output(&d.make, &d.model, &d.serial, &info.name)
    }

    /// Writes a monitor's whole section, `[output."<key>"]`: what it does
    /// not say is taken away, so no older line is left to mix in.
    pub fn set_output(&mut self, key: &str, output: &OutputConfig) -> Result<(), String> {
        let word = |text: String| Some(Value::from(text));
        let fields: [(&str, Option<Value>); 7] = [
            ("mode", output.mode.and_then(|mode| word(String::from(mode)))),
            ("scale", output.scale.map(Value::from)),
            (
                "position",
                output
                    .position
                    .map(|[x, y]| Value::Array([i64::from(x), i64::from(y)].into_iter().collect())),
            ),
            (
                "transform",
                output.transform.and_then(|t| {
                    serde_json::to_value(t).ok()?.as_str().map(|t| Value::from(t.to_string()))
                }),
            ),
            ("enabled", output.enabled.map(Value::from)),
            ("vrr", output.vrr.map(Value::from)),
            ("primary", output.primary.then(|| Value::from(true))),
        ];
        self.edit(|doc| {
            // Only `[output."<key>"]` headers, no empty `[output]` above.
            let outputs = doc.entry("output").or_insert(Item::Table(toml_edit::Table::new()));
            if let Some(outputs) = outputs.as_table_mut() {
                outputs.set_implicit(true);
            }
            for (field, value) in fields {
                match value {
                    Some(value) => set(doc, &["output", key, field], value),
                    None => unset(doc, &["output", key, field]),
                }
            }
        })
    }

    /// When night starts or ends, in minutes after midnight.
    pub fn night_time(&self, from: bool) -> u32 {
        if from { self.config.night_from } else { self.config.night_to }
    }

    pub fn set_night_time(&mut self, from: bool, minutes: u32) -> Result<(), String> {
        let key = if from { "night_light_from" } else { "night_light_to" };
        let minutes = minutes % (24 * 60);
        self.put(&[key], Value::from(format!("{:02}:{:02}", minutes / 60, minutes % 60)))
    }

    /// The picture on the desktop; `None` is Jelly's own.
    pub fn wallpaper(&self) -> Option<&std::path::Path> {
        self.config.wallpaper.as_deref()
    }

    pub fn set_wallpaper(&mut self, path: Option<&std::path::Path>) -> Result<(), String> {
        match path {
            Some(path) => self.put(&["wallpaper"], Value::from(path.to_string_lossy().as_ref())),
            None => self.edit(|doc| drop(doc.remove("wallpaper"))),
        }
    }

    /// Keyboard layouts with their variants, as xkb pairs them: by place.
    pub fn layouts(&self) -> Vec<(String, String)> {
        let keys = &self.config.keyboard;
        let variants: Vec<&str> = keys.variant.split(',').collect();
        let layouts = keys.layout.split(',').map(str::trim).filter(|l| !l.is_empty());
        let pair = |(at, layout): (usize, &str)| {
            (layout.to_string(), variants.get(at).unwrap_or(&"").trim().to_string())
        };
        layouts.enumerate().map(pair).collect()
    }

    pub fn set_layouts(&mut self, layouts: &[(String, String)]) -> Result<(), String> {
        let join = |part: fn(&(String, String)) -> &str| {
            layouts.iter().map(part).collect::<Vec<_>>().join(",")
        };
        let (layout, variant) = (join(|l| &l.0), join(|l| &l.1));
        // No variants at all: just commas, which would only puzzle a reader.
        let variant = if variant.chars().all(|c| c == ',') { String::new() } else { variant };
        self.edit(|doc| {
            set(doc, &["keyboard", "layout"], Value::from(layout));
            set(doc, &["keyboard", "variant"], Value::from(variant));
        })
    }

    /// The xkb option that switches layouts, like `grp:alt_shift_toggle`.
    pub fn switch(&self) -> Option<&str> {
        self.config.keyboard.options.split(',').find(|o| o.starts_with("grp:"))
    }

    /// Changes only the switch among the options.
    pub fn set_switch(&mut self, switch: &str) -> Result<(), String> {
        let others = self.config.keyboard.options.split(',');
        let others = others.filter(|o| !o.is_empty() && !o.starts_with("grp:"));
        let options: Vec<&str> = others.chain([switch]).collect();
        self.put(&["keyboard", "options"], Value::from(options.join(",")))
    }

    /// The command of the terminal or the launcher, or the accent as a
    /// colour like `#f2a65a`.
    pub fn command(&self, key: &str) -> String {
        match key {
            "terminal" => self.config.terminal.clone(),
            "accent" => {
                let [r, g, b] = self.config.accent;
                format!("#{r:02x}{g:02x}{b:02x}")
            }
            _ => self.config.launcher.clone(),
        }
    }

    pub fn set_command(&mut self, key: &str, command: &str) -> Result<(), String> {
        match command.trim() {
            "" => Err(format!("the {key} needs a command")),
            hex if key == "accent" && !hex.starts_with('#') => {
                self.put(&[key], Value::from(format!("#{hex}")))
            }
            command => self.put(&[key], Value::from(command)),
        }
    }

    /// The user's font; empty is Jelly's own.
    pub fn font(&self) -> &str {
        &self.config.ui.font
    }

    pub fn set_font(&mut self, font: &str) -> Result<(), String> {
        match font {
            "" => self.edit(|doc| {
                unset(doc, &["ui", "font"]);
                drop_empty(doc, "ui");
            }),
            font => self.put(&["ui", "font"], Value::from(font)),
        }
    }

    /// Back to Jelly's own glass, type, space, font and motion: their
    /// tables go whole, so an older Jelly reads the file again.
    pub fn reset_customise(&mut self) -> Result<(), String> {
        self.edit(|doc| CUSTOMISE.iter().for_each(|table| drop(doc.remove(table))))
    }

    /// The accent is one of Jelly's palette.
    pub fn accent_is_own(&self) -> bool {
        ACCENTS.contains(&self.command("accent").as_str())
    }

    /// Every key and what it does, as the config says it: `spawn foot`.
    pub fn bindings(&self) -> Vec<(String, String)> {
        self.config
            .bindings()
            .map(|(keys, action)| (keys.to_string(), action.to_string()))
            .collect()
    }

    /// Written beside and moved over it, so Jelly never reads half a file.
    pub fn save(&self, path: &std::path::Path) -> Result<(), String> {
        let new = path.with_extension("toml.new");
        let folder = path.parent().map_or(Ok(()), std::fs::create_dir_all);
        folder
            .and_then(|()| std::fs::write(&new, self.text()))
            .and_then(|()| std::fs::rename(&new, path))
            .map_err(|error| format!("not saved: {error}"))
    }
}

/// Every keyboard layout xkb knows, code and name, from its list.
pub fn xkb_layouts(list: &str) -> Vec<(String, String)> {
    let section = list.split("\n! ").find_map(|part| part.strip_prefix("layout\n"));
    let pair = |line: &str| {
        let (code, name) = line.trim().split_once(char::is_whitespace)?;
        Some((code.to_string(), name.trim().to_string()))
    };
    section.map(|lines| lines.lines().filter_map(pair).collect()).unwrap_or_default()
}

pub const XKB_LIST: &str = "/usr/share/X11/xkb/rules/evdev.lst";

/// A setting by its label.
pub fn setting(label: &str) -> Option<&'static Setting> {
    all().find(|s| s.label == label)
}

/// Where Jelly reads its config: the folder Jelly says, else the usual one.
pub fn config_path() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    if let Some(path) = std::env::var_os("JELLY_CONFIG") {
        return Some(path.into());
    }
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".config"));
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(home)?;
    Some(config.join("jelly/config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(label: &str) -> &'static Setting {
        all().find(|s| s.label == label).unwrap()
    }

    #[test]
    fn defaults_show_without_a_file() {
        let doc = Doc::parse("").unwrap();
        assert_eq!(doc.shown(find("Look")), "liquid");
        assert_eq!(doc.shown(find("Gap between windows")), "8 px");
        assert_eq!(doc.shown(find("Tap to click")), "on");
        assert_eq!(doc.shown(find("Screen off after")), "10 min");
    }

    #[test]
    fn changes_keep_comments_and_the_rest() {
        let text = "# my setup\nlook = 'solid' # plain\n\n[keys]\n\"Super+Y\" = \"spawn foot\"\n";
        let mut doc = Doc::parse(text).unwrap();
        doc.set_choice("Look", 2).unwrap();
        doc.flip("Tap to click").unwrap();
        doc.set_number("Gap between windows", 10.0).unwrap();
        let out = doc.text();
        assert!(out.starts_with("# my setup\nlook = \"minimal\" # plain\n"), "{out}");
        assert!(out.contains("\"Super+Y\" = \"spawn foot\""), "{out}");
        assert!(out.contains("gap = 10\n"), "whole numbers stay whole: {out}");
        assert!(out.contains("[touchpad]\ntap = false"), "{out}");
        assert_eq!(doc.shown(find("Look")), "minimal");
        assert!(Doc::parse(&out).is_ok());
    }

    #[test]
    fn a_broken_file_is_not_made_worse() {
        assert!(Doc::parse("look = 'shiny'\n").is_err());
        assert!(Doc::parse("look = \n").is_err());
    }

    #[test]
    fn sliders_and_choices_write_the_file() {
        let mut doc = Doc::parse("").unwrap();
        doc.set_level("Gap between windows", 0.5).unwrap();
        assert_eq!(doc.shown_by("Gap between windows"), "16 px");
        assert!(doc.text().contains("gap = 16\n"), "{}", doc.text());
        doc.set_choice("Look", 2).unwrap();
        assert_eq!(doc.choice("Look"), 2);
        assert!(!doc.on("Night light"));
        doc.flip("Night light").unwrap();
        assert!(doc.on("Night light"));
        assert_eq!(doc.colors("Accent")[0], crate::theme::AMBER);
        doc.set_choice("Tone", 1).unwrap();
        assert!(doc.text().contains("tone = \"light\""), "{}", doc.text());
        doc.set_number("Lock after", 0.0).unwrap();
        assert_eq!(doc.shown_by("Lock after"), "never");
        doc.set_level("Touchpad speed", 0.75).unwrap();
        assert_eq!(doc.shown_by("Touchpad speed"), "0.5");
        doc.set_choice("Mouse acceleration", 1).unwrap();
        assert!(doc.text().contains("mouse_acceleration = \"flat\""), "{}", doc.text());
    }

    #[test]
    fn layouts_keep_their_variants_and_the_switch_the_other_options() {
        let text =
            "[keyboard]\nlayout = 'us,de'\nvariant = ',nodeadkeys'\noptions = 'caps:escape'\n";
        let mut doc = Doc::parse(text).unwrap();
        let pair = |l: &str, v: &str| (l.to_string(), v.to_string());
        assert_eq!(doc.layouts(), [pair("us", ""), pair("de", "nodeadkeys")]);
        doc.set_layouts(&[pair("de", "nodeadkeys"), pair("fr", "")]).unwrap();
        assert!(doc.text().contains("layout = \"de,fr\""), "{}", doc.text());
        assert!(doc.text().contains("variant = \"nodeadkeys,\""), "{}", doc.text());
        doc.set_layouts(&[pair("us", ""), pair("fr", "")]).unwrap();
        assert!(doc.text().contains("variant = \"\""), "{}", doc.text());
        assert_eq!(doc.switch(), None);
        doc.set_switch("grp:alt_shift_toggle").unwrap();
        doc.set_switch("grp:caps_toggle").unwrap();
        assert_eq!(doc.switch(), Some("grp:caps_toggle"));
        assert!(doc.text().contains("options = \"caps:escape,grp:caps_toggle\""), "{}", doc.text());
        assert_eq!(Doc::parse("").unwrap().layouts(), []);
        assert!(doc.set_command("terminal", " ").is_err());
        doc.set_command("terminal", "foot").unwrap();
        assert_eq!(doc.command("terminal"), "foot");
    }

    #[test]
    fn night_hours_warmth_and_the_lid_are_written() {
        let mut doc = Doc::parse("").unwrap();
        assert_eq!((doc.night_time(true), doc.night_time(false)), (20 * 60, 7 * 60));
        doc.set_night_time(false, 6 * 60 + 30).unwrap();
        assert!(doc.text().contains("night_light_to = \"06:30\""), "{}", doc.text());
        doc.set_number("Warmth", 2800.0).unwrap();
        assert!(doc.text().contains("night_light_kelvin = 2800\n"), "{}", doc.text());
        assert_eq!(doc.choice("When the lid closes"), 0);
        doc.set_choice("When the lid closes", 2).unwrap();
        assert!(doc.text().contains("lid = \"off\""), "{}", doc.text());
    }

    #[test]
    fn frost_reads_old_clarity_the_other_way_round_and_keeps_the_stored_value() {
        let soft = Doc::parse("[glass]\nclarity = 0.5\n").unwrap();
        assert_eq!(soft.level("Clarity"), 1.0, "frosted is the soft end");
        assert_eq!(soft.number("Clarity"), 0.5, "the file still says clarity");
        assert_eq!(soft.level("Tint"), 0.5, "tint as designed unless set");
        let mut doc = Doc::parse("").unwrap();
        doc.set_level("Clarity", 1.0).unwrap();
        assert!(doc.text().contains("clarity = 0.5"), "{}", doc.text());
    }

    #[test]
    fn customise_writes_only_what_changed_and_resets_whole() {
        let mut doc = Doc::parse("# mine\ngap = 4\n").unwrap();
        assert_eq!(doc.shown_by("Clarity"), "1");
        assert_eq!(doc.choice("Glass tint"), 0);
        assert_eq!(doc.choice("Text size"), 1, "default");
        assert_eq!(doc.choice("Density"), 1, "comfortable");
        assert_eq!(doc.number("Cards"), 0.0, "solid");
        assert!(!doc.on("Reduce motion"));
        assert_eq!(doc.text(), "# mine\ngap = 4\n", "nothing written until changed");
        doc.set_level("Clarity", 0.0).unwrap(); // the sharp end
        doc.set_choice("Glass tint", 1).unwrap();
        doc.set_choice("Text size", 2).unwrap();
        doc.set_level("Cards", 1.0).unwrap();
        doc.flip("Reduce motion").unwrap();
        doc.set_font("Cantarell").unwrap();
        let text = doc.text();
        assert!(text.contains("[glass]\nclarity = 2.0\ntint = \"accent\""), "{text}");
        assert!(text.contains("text = \"larger\""), "{text}");
        assert!(text.contains("reduce_motion = true"), "{text}");
        assert!(text.contains("card_clear = 1.0"), "{text}");
        assert_eq!(doc.font(), "Cantarell");
        let again = Doc::parse(&text).unwrap();
        assert_eq!((again.shown_by("Clarity"), again.choice("Text size")), ("2".into(), 2));
        doc.reset_customise().unwrap();
        assert_eq!(doc.text(), "# mine\ngap = 4\n");
        doc.set_font("Cantarell").unwrap();
        doc.set_font("").unwrap();
        assert_eq!(doc.text(), "# mine\ngap = 4\n", "no empty [ui] left for an older Jelly");
    }

    #[test]
    fn a_custom_accent_is_typed_as_a_colour() {
        let mut doc = Doc::parse("").unwrap();
        assert!(doc.accent_is_own());
        doc.set_command("accent", "12ab9f").unwrap();
        assert_eq!(doc.command("accent"), "#12ab9f");
        assert!(!doc.accent_is_own());
        assert!(doc.set_command("accent", "#nothex").is_err());
        assert_eq!(doc.command("accent"), "#12ab9f", "a wrong colour keeps the one there");
    }

    #[test]
    fn xkb_layouts_are_read_from_their_section() {
        let list = "! model\n  pc105  Generic 105-key PC\n\n! layout\n  us              English (US)\n  de              German\n\n! variant\n  intl            us: English (intl.)\n";
        let pair = |c: &str, n: &str| (c.to_string(), n.to_string());
        assert_eq!(xkb_layouts(list), [pair("us", "English (US)"), pair("de", "German")]);
        assert_eq!(xkb_layouts(""), []);
    }

    #[test]
    fn a_wallpaper_is_set_and_taken_away() {
        let mut doc = Doc::parse("# mine\ngap = 4\n").unwrap();
        assert_eq!(doc.wallpaper(), None);
        doc.set_wallpaper(Some(std::path::Path::new("/home/me/sea.jpg"))).unwrap();
        assert_eq!(doc.wallpaper(), Some(std::path::Path::new("/home/me/sea.jpg")));
        assert!(doc.text().contains("wallpaper = \"/home/me/sea.jpg\""), "{}", doc.text());
        doc.set_wallpaper(None).unwrap();
        assert_eq!((doc.wallpaper(), doc.text().as_str()), (None, "# mine\ngap = 4\n"));
    }

    #[test]
    fn how_a_video_plays_and_the_pointer_are_written_and_read_back() {
        let mut doc = Doc::parse("").unwrap();
        assert_eq!(
            (doc.shown_by("Live wallpaper"), doc.shown_by("Pointer")),
            ("once".into(), "jelly".into())
        );
        doc.set_choice("Live wallpaper", 1).unwrap();
        doc.set_choice("Pointer", 1).unwrap();
        let text = doc.text();
        assert!(text.contains("wallpaper_plays = \"loop\""), "{text}");
        assert!(text.contains("pointer = \"system\""), "{text}");
        let again = Doc::parse(&text).unwrap();
        assert_eq!((again.choice("Live wallpaper"), again.choice("Pointer")), (1, 1));
    }
}
