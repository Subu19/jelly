//! The settings app: a list of what is worth changing often, written into
//! `config.toml` with its comments and everything else kept.

use jelly_core::config::Config;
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
const ACCELERATIONS: &[&str] = &["adaptive", "flat"];
const ACCENTS: &[&str] =
    &["#ffb570", "#ff7a8a", "#c68be8", "#6aa7e8", "#6ad1d1", "#8fcf8a", "#e8c46a", "#dfe6ea"];

const fn number(min: f64, max: f64, by: f64, whole: bool, unit: &'static str) -> Kind {
    Kind::Number { min, max, by, whole, unit, zero: "" }
}

const fn minutes() -> Kind {
    Kind::Number { min: 0.0, max: 120.0, by: 5.0, whole: false, unit: " min", zero: "never" }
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
                kind: number(0.0, 30.0, 2.0, false, " px"),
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
                path: &["gap"],
                label: "Gap between windows",
                kind: number(0.0, 32.0, 2.0, true, " px"),
                get: |c| Current::Number(f64::from(c.gap)),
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
                label: "Off while typing",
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
            Some(Kind::Number { min, max, .. }) => {
                ((self.number(label) - min) / (max - min)).clamp(0.0, 1.0) as f32
            }
            _ => 0.0,
        }
    }

    pub fn set_level(&mut self, label: &str, level: f32) -> Result<(), String> {
        let Some(s) = setting(label) else { return Err(format!("no {label}")) };
        let Kind::Number { min, max, by, whole, .. } = s.kind else {
            return Err(format!("{label} is not a number"));
        };
        let raw = min + f64::from(level.clamp(0.0, 1.0)) * (max - min);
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

    pub fn scale(&self, monitor: &str) -> f64 {
        self.config.scale(monitor)
    }

    pub fn set_scale(&mut self, monitor: &str, scale: f64) -> Result<(), String> {
        self.put(&["scale", monitor], Value::from(scale))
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

    /// The command of the terminal or the launcher.
    pub fn command(&self, key: &str) -> &str {
        match key {
            "terminal" => &self.config.terminal,
            _ => &self.config.launcher,
        }
    }

    pub fn set_command(&mut self, key: &str, command: &str) -> Result<(), String> {
        match command.trim() {
            "" => Err(format!("the {key} needs a command")),
            command => self.put(&[key], Value::from(command)),
        }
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
        doc.set_scale("eDP-1", 1.25).unwrap();
        assert_eq!(doc.scale("eDP-1"), 1.25);
        assert_eq!(doc.colors("Accent")[0], [0xff, 0xb5, 0x70]);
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
}
