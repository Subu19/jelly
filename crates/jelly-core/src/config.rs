//! The config file: settings, keys, and how actions are written as text.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use serde::Deserialize;
use toml::Spanned;

use crate::desktop::Action;
use crate::dwindle::Direction;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    Liquid,
    Solid,
    Minimal,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Keyboard {
    pub layout: String,
    pub variant: String,
    pub options: String,
    /// Repeats per second.
    pub repeat_rate: i32,
    /// Milliseconds until a held key repeats.
    pub repeat_delay: i32,
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard {
            layout: String::new(),
            variant: String::new(),
            options: String::new(),
            repeat_rate: 30,
            repeat_delay: 300,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Touchpad {
    pub tap: bool,
    pub natural_scroll: bool,
}

impl Default for Touchpad {
    fn default() -> Self {
        Touchpad { tap: true, natural_scroll: true }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub look: Look,
    pub gap: i32,
    /// 0 is calm, 1 is full jelly.
    pub jelly: f32,
    pub terminal: String,
    pub launcher: String,
    /// Shown by the dismiss key when nothing is open.
    pub power_menu: String,
    /// The display device to use instead of the panel's, like
    /// `/dev/dri/card1`.
    pub gpu: Option<PathBuf>,
    pub keyboard: Keyboard,
    pub touchpad: Touchpad,
    keys: BTreeMap<Chord, Binding>,
}

#[derive(Clone, Debug)]
struct Binding {
    /// The keys as shown on screen.
    label: String,
    action: Action,
}

/// The file as written.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct File {
    look: Look,
    gap: i32,
    jelly: f32,
    terminal: String,
    launcher: String,
    power_menu: String,
    gpu: Option<PathBuf>,
    keyboard: Keyboard,
    touchpad: Touchpad,
    keys: BTreeMap<Spanned<String>, Spanned<String>>,
}

impl Default for File {
    fn default() -> Self {
        File {
            look: Look::Liquid,
            gap: 8,
            jelly: 1.0,
            terminal: "alacritty".into(),
            launcher: "rofi -show drun".into(),
            power_menu: POWER_MENU.into(),
            gpu: None,
            keyboard: Keyboard::default(),
            touchpad: Touchpad::default(),
            keys: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError(String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.trim_end())
    }
}

impl std::error::Error for ConfigError {}

/// A key with its modifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Chord {
    pub logo: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The xkb number of the key without modifiers.
    pub key: u32,
}

impl Chord {
    /// Reads `Super+Shift+H`. `names` turns xkb key names into numbers.
    pub fn parse(text: &str, names: &impl Fn(&str) -> Option<u32>) -> Result<Chord, String> {
        let mut chord = Chord::default();
        let mut parts = text.split('+').map(str::trim);
        let name = parts.next_back().unwrap_or_default();
        for modifier in parts {
            match modifier.to_ascii_lowercase().as_str() {
                "super" => chord.logo = true,
                "ctrl" => chord.ctrl = true,
                "alt" => chord.alt = true,
                "shift" => chord.shift = true,
                _ => return Err(format!("unknown modifier `{modifier}`")),
            }
        }
        let mut letters = name.chars();
        let single = letters.next().filter(|c| letters.next().is_none() && c.is_ascii_graphic());
        // For printable ASCII the xkb number is the character code.
        let key = single.map(|c| c.to_ascii_lowercase() as u32).or_else(|| names(name));
        chord.key = key.ok_or_else(|| format!("unknown key `{name}`"))?;
        let free =
            name == "Print" || name.starts_with("XF86") || single.is_none() && is_f_key(name);
        if !(free || chord.logo || chord.ctrl || chord.alt) {
            return Err(format!("`{text}` needs a modifier, or typing it would not work"));
        }
        Ok(chord)
    }
}

fn is_f_key(name: &str) -> bool {
    name.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok())
}

/// Runs in a shell, with `$JELLY` as our own program. Plan 4 replaces it.
const POWER_MENU: &str = r#"
case "$(printf 'Suspend\nLog out\nRestart\nShut down' | rofi -dmenu -i -no-custom -p Power)" in
    Suspend) systemctl suspend ;;
    "Log out") "$JELLY" msg quit ;;
    Restart) systemctl reboot ;;
    "Shut down") systemctl poweroff ;;
esac"#;

pub const DEFAULT_KEYS: &str = "\
Super+Return = terminal
Super+Space = launcher
Super+Q = close
Super+H = focus left
Super+J = focus down
Super+K = focus up
Super+L = focus right
Super+Shift+H = move left
Super+Shift+J = move down
Super+Shift+K = move up
Super+Shift+L = move right
Super+Ctrl+H = resize left
Super+Ctrl+J = resize down
Super+Ctrl+K = resize up
Super+Ctrl+L = resize right
Super+1 = workspace 1
Super+2 = workspace 2
Super+3 = workspace 3
Super+4 = workspace 4
Super+5 = workspace 5
Super+6 = workspace 6
Super+7 = workspace 7
Super+8 = workspace 8
Super+9 = workspace 9
Super+Shift+1 = send 1
Super+Shift+2 = send 2
Super+Shift+3 = send 3
Super+Shift+4 = send 4
Super+Shift+5 = send 5
Super+Shift+6 = send 6
Super+Shift+7 = send 7
Super+Shift+8 = send 8
Super+Shift+9 = send 9
Super+F = fullscreen
Super+T = float
Super+Shift+T = focus-layer
Super+S = deck
Super+Shift+S = deck-move
Super+] = stack-next
Super+[ = stack-prev
Super+Shift+] = stack-into
Super+Shift+[ = stack-out
Super+Escape = dismiss
Super+Shift+Escape = lock
Super+P = screenshot
Print = screenshot
XF86AudioRaiseVolume = spawn wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+
XF86AudioLowerVolume = spawn wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-
XF86AudioMute = spawn wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle
XF86MonBrightnessUp = spawn brightnessctl set 5%+
XF86MonBrightnessDown = spawn brightnessctl set 5%-";

impl Config {
    /// Reads a config file. Settings left out keep their defaults, and keys
    /// are added to the default ones. See [`Chord::parse`] for `names`.
    pub fn parse(text: &str, names: impl Fn(&str) -> Option<u32>) -> Result<Config, ConfigError> {
        let file: File = toml::from_str(text).map_err(|error| ConfigError(error.to_string()))?;
        let mut keys = BTreeMap::new();
        for line in DEFAULT_KEYS.lines() {
            let (chord, action) = line.split_once(" = ").expect("default keys are well formed");
            let action = action.parse().expect("default keys have known actions");
            let label = label(chord);
            let chord = Chord::parse(chord, &names).expect("default keys have known names");
            keys.insert(chord, Binding { label, action });
        }
        for (chord, action) in &file.keys {
            let line = text[..chord.span().start].matches('\n').count() + 1;
            let error = |message| ConfigError(format!("{message} at line {line}"));
            let label = label(chord.as_ref());
            let chord = Chord::parse(chord.as_ref(), &names).map_err(error)?;
            if action.as_ref() == "none" {
                keys.remove(&chord);
            } else {
                let action = action.as_ref().parse().map_err(error)?;
                keys.insert(chord, Binding { label, action });
            }
        }
        let Keyboard { repeat_rate, repeat_delay, .. } = file.keyboard;
        Ok(Config {
            look: file.look,
            gap: file.gap.clamp(0, 64),
            jelly: if file.jelly.is_nan() { 1.0 } else { file.jelly.clamp(0.0, 1.0) },
            terminal: file.terminal,
            launcher: file.launcher,
            power_menu: file.power_menu,
            gpu: file.gpu,
            keyboard: Keyboard {
                repeat_rate: repeat_rate.clamp(1, 200),
                repeat_delay: repeat_delay.clamp(100, 2000),
                ..file.keyboard
            },
            touchpad: file.touchpad,
            keys,
        })
    }

    pub fn action(&self, chord: Chord) -> Option<&Action> {
        self.keys.get(&chord).map(|binding| &binding.action)
    }

    /// The keys for some actions with a short word for each, to show on
    /// screen. Actions without a key are left out.
    pub fn hints(&self, actions: &[Action]) -> Vec<(String, &'static str)> {
        let binding = |action: &Action| self.keys.values().find(|b| b.action == *action);
        let hint = |action: &Action| binding(action).map(|b| (b.label.clone(), word(action)));
        actions.iter().filter_map(hint).collect()
    }
}

/// `super+escape` as `Super+Esc`.
fn label(keys: &str) -> String {
    let part = |part: &str| match part.trim() {
        "Escape" => "Esc".into(),
        "Return" => "Enter".into(),
        part => {
            let first = part.chars().take(1).flat_map(char::to_uppercase);
            first.chain(part.chars().skip(1)).collect::<String>()
        }
    };
    keys.split('+').map(part).collect::<Vec<_>>().join("+")
}

fn word(action: &Action) -> &'static str {
    match action {
        Action::Focus(_) => "focus",
        Action::Move(_) => "move",
        Action::Resize(_) => "resize",
        Action::FocusLayer => "tiles or floating",
        Action::Close => "close",
        Action::Workspace(_) => "workspace",
        Action::SendToWorkspace(_) => "send to workspace",
        Action::Fullscreen => "fullscreen",
        Action::Float => "float",
        Action::Deck => "deck",
        Action::DeckMove => "into or out of deck",
        Action::StackNext => "next in stack",
        Action::StackPrev => "previous in stack",
        Action::StackInto => "stack",
        Action::StackOut => "unstack",
        Action::Dismiss => "put away",
        Action::Terminal => "terminal",
        Action::Launcher => "launcher",
        Action::Screenshot => "screenshot",
        Action::Lock => "lock",
        Action::Spawn(_) => "run",
        Action::Quit => "quit",
    }
}

const DIRECTIONS: [(&str, Direction); 4] = [
    ("left", Direction::Left),
    ("right", Direction::Right),
    ("up", Direction::Up),
    ("down", Direction::Down),
];

/// Actions that are a single word.
const PLAIN: [(&str, Action); 16] = [
    ("focus-layer", Action::FocusLayer),
    ("close", Action::Close),
    ("fullscreen", Action::Fullscreen),
    ("float", Action::Float),
    ("deck", Action::Deck),
    ("deck-move", Action::DeckMove),
    ("stack-next", Action::StackNext),
    ("stack-prev", Action::StackPrev),
    ("stack-into", Action::StackInto),
    ("stack-out", Action::StackOut),
    ("dismiss", Action::Dismiss),
    ("terminal", Action::Terminal),
    ("launcher", Action::Launcher),
    ("screenshot", Action::Screenshot),
    ("lock", Action::Lock),
    ("quit", Action::Quit),
];

impl FromStr for Action {
    type Err = String;

    fn from_str(text: &str) -> Result<Action, String> {
        if let Some((_, action)) = PLAIN.iter().find(|(name, _)| *name == text) {
            return Ok(action.clone());
        }
        let (name, rest) = text.split_once(' ').unwrap_or((text, ""));
        let direction = DIRECTIONS.iter().find(|(name, _)| *name == rest).map(|(_, dir)| *dir);
        let number = rest.parse().ok().filter(|n| (1..=99).contains(n));
        let action = match name {
            "focus" => direction.map(Action::Focus),
            "move" => direction.map(Action::Move),
            "resize" => direction.map(Action::Resize),
            "workspace" => number.map(Action::Workspace),
            "send" => number.map(Action::SendToWorkspace),
            "spawn" => Some(rest).filter(|r| !r.is_empty()).map(|r| Action::Spawn(r.into())),
            _ => None,
        };
        action.ok_or_else(|| format!("unknown action `{text}`"))
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = |dir| DIRECTIONS.iter().find(|(_, d)| *d == dir).map_or("", |(name, _)| *name);
        match self {
            Action::Focus(dir) => write!(f, "focus {}", name(*dir)),
            Action::Move(dir) => write!(f, "move {}", name(*dir)),
            Action::Resize(dir) => write!(f, "resize {}", name(*dir)),
            Action::Workspace(number) => write!(f, "workspace {number}"),
            Action::SendToWorkspace(number) => write!(f, "send {number}"),
            Action::Spawn(command) => write!(f, "spawn {command}"),
            plain => {
                let found = PLAIN.iter().find(|(_, action)| action == plain);
                f.write_str(found.map_or("", |(name, _)| *name))
            }
        }
    }
}

impl TryFrom<String> for Action {
    type Error = String;

    fn try_from(text: String) -> Result<Action, String> {
        text.parse()
    }
}

impl From<Action> for String {
    fn from(action: Action) -> String {
        action.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands in for xkb: names get made-up numbers.
    fn names(name: &str) -> Option<u32> {
        let known =
            ["Return", "Space", "Tab", "Escape", "Print", "F1", "Left", "Right", "Up", "Down"];
        let media =
            name.strip_prefix("XF86").map(|n| n.bytes().fold(7, |a, b| a * 31 % 9973 + b as u32));
        media.or_else(|| known.iter().position(|k| *k == name).map(|at| 0xff00 + at as u32))
    }

    fn parse(text: &str) -> Result<Config, ConfigError> {
        Config::parse(text, names)
    }

    fn action(config: &Config, keys: &str) -> Option<Action> {
        let chord = Chord::parse(keys, &names).unwrap();
        config.action(chord).cloned()
    }

    #[test]
    fn empty_config_is_default() {
        let config = parse("").unwrap();
        assert_eq!((config.look, config.gap, config.jelly), (Look::Liquid, 8, 1.0));
        assert_eq!(config.terminal, "alacritty");
        assert_eq!(action(&config, "Super+H"), Some(Action::Focus(Direction::Left)));
        assert_eq!(action(&config, "Super+Shift+3"), Some(Action::SendToWorkspace(3)));
        assert_eq!(action(&config, "Super+Escape"), Some(Action::Dismiss));
        assert_eq!(action(&config, "Super+Print"), None);
    }

    #[test]
    fn user_key_overrides() {
        let config = parse("[keys]\n\"shift+super+h\" = \"spawn foot -e 'top'\"").unwrap();
        assert_eq!(action(&config, "Super+Shift+H"), Some(Action::Spawn("foot -e 'top'".into())));
        assert_eq!(action(&config, "Super+H"), Some(Action::Focus(Direction::Left)));
    }

    #[test]
    fn none_removes_a_key() {
        let config = parse("[keys]\n\"Super+H\" = \"none\"").unwrap();
        assert_eq!(action(&config, "Super+H"), None);
    }

    #[test]
    fn mistakes_name_the_line() {
        for (text, line, word) in [
            ("[keys]\n\n\"Super+Nope\" = \"close\"", 3, "Nope"),
            ("[keys]\n\"Super+A\" = \"focus sideways\"", 2, "focus sideways"),
            ("[keys]\n\"Hyper+A\" = \"close\"", 2, "Hyper"),
            ("[keys]\n\"A\" = \"close\"", 2, "modifier"),
            ("[keys]\n\"Super+A\" = \"workspace 0\"", 2, "workspace 0"),
            ("\ngapp = 3", 2, "gapp"),
            ("look = \"shiny\"", 1, "shiny"),
            ("gap = ", 1, ""),
        ] {
            let error = parse(text).unwrap_err().to_string();
            assert!(error.contains(&format!("line {line}")), "{text:?}: {error}");
            assert!(error.contains(word), "{text:?}: {error}");
        }
    }

    #[test]
    fn values_are_clamped() {
        let config = parse("gap = 100000\njelly = -3.0").unwrap();
        assert_eq!((config.gap, config.jelly), (64, 0.0));
        assert_eq!(parse("gap = -1\njelly = nan").unwrap().gap, 0);
        assert_eq!(parse("jelly = nan").unwrap().jelly, 1.0);
        let config = parse("[keyboard]\nrepeat_rate = 0\nrepeat_delay = 1").unwrap();
        assert_eq!((config.keyboard.repeat_rate, config.keyboard.repeat_delay), (1, 100));
    }

    #[test]
    fn hints_follow_rebinding() {
        let config = parse("").unwrap();
        let hints = config.hints(&[Action::Deck, Action::Dismiss]);
        assert_eq!(hints[0], ("Super+S".to_string(), "deck"));
        assert_eq!(hints[1], ("Super+Esc".to_string(), "put away"));
        let text = "[keys]\n\"Super+Escape\" = \"none\"\n\"super+d\" = \"dismiss\"";
        let hints = parse(text).unwrap().hints(&[Action::Dismiss]);
        assert_eq!(hints, vec![("Super+D".to_string(), "put away")]);
        let none = parse("[keys]\n\"Super+Escape\" = \"none\"").unwrap();
        assert!(none.hints(&[Action::Dismiss]).is_empty());
    }

    #[test]
    fn every_action_has_a_default_key() {
        let config = parse("").unwrap();
        let dirs = [Direction::Left, Direction::Right, Direction::Up, Direction::Down];
        let mut wanted = vec![
            Action::FocusLayer,
            Action::Close,
            Action::Fullscreen,
            Action::Float,
            Action::Deck,
            Action::DeckMove,
            Action::StackNext,
            Action::StackPrev,
            Action::StackInto,
            Action::StackOut,
            Action::Dismiss,
            Action::Terminal,
            Action::Launcher,
            Action::Screenshot,
            Action::Lock,
        ];
        for dir in dirs {
            wanted.extend([Action::Focus(dir), Action::Move(dir), Action::Resize(dir)]);
        }
        for n in 1..=9 {
            wanted.extend([Action::Workspace(n), Action::SendToWorkspace(n)]);
        }
        for action in wanted {
            assert!(
                !config.hints(std::slice::from_ref(&action)).is_empty(),
                "{action:?} has no key"
            );
        }
    }

    #[test]
    fn no_default_key_is_used_twice() {
        assert_eq!(parse("").unwrap().keys.len(), DEFAULT_KEYS.lines().count());
    }

    #[test]
    fn actions_survive_text() {
        for line in DEFAULT_KEYS.lines() {
            let text = line.split_once('=').unwrap().1.trim();
            assert_eq!(text.parse::<Action>().unwrap().to_string(), text);
        }
    }
}
