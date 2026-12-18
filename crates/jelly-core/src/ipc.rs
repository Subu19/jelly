//! What `jelly msg` and the compositor say to each other: one JSON value per
//! line, one reply per request.

use std::{collections::BTreeMap, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::desktop::{Action, Adjust};
use crate::outputs::{ModeInfo, OutputConfig, Transform};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Action(Action),
    /// Events follow on this connection, one per line, instead of replies.
    Subscribe,
    FocusWindow(u64),
    /// From the shell: the knobs of the open panel, thumbs of sliders and
    /// switches, the chosen part of a choice and buttons, as
    /// `[x, y, w, h, kind]` from the panel's corner; kind 0 is a thumb, 1 a
    /// held thumb, 2 a clear selection or button, 3 a pressed button. The
    /// compositor makes them glass.
    Knobs(Vec<[f32; 5]>),
    /// What plays now, bass to treble, 0 to 1: the master dances to it.
    Beat([f32; 4]),
    /// From the shell: who holds the screens on (D-Bus apps, the portal, a
    /// video in full screen). Sent again now and then; an old list is dropped
    /// so a dead shell cannot keep the screens on for ever.
    KeepAwake(Vec<String>),
    Windows,
    Outputs,
    Perf,
    Version,
    /// Saves a picture of the focused monitor. The file appears when done.
    Screenshot(PathBuf),
    /// A part of a monitor as it is drawn now, in its logical pixels: x, y,
    /// width, height. Goes to the pictures and the clipboard.
    ScreenshotPart {
        monitor: String,
        part: [i32; 4],
    },
    /// Connects (`Some`, with its size) or disconnects a pretend monitor.
    /// Only works in test runs.
    Monitor {
        name: String,
        size: Option<(i32, i32)>,
    },
    /// Presses a key as if on the keyboard. Only works in test runs.
    Key {
        code: u32,
        pressed: bool,
    },
    /// Moves the pointer. Only works in test runs, like the next three.
    Pointer {
        x: f64,
        y: f64,
    },
    Button {
        code: u32,
        pressed: bool,
    },
    /// Three fingers move on the touchpad, until `SwipeEnd`. `ms` is how
    /// long the move took, for how fast the fingers go.
    Swipe {
        dx: f64,
        dy: f64,
        #[serde(default)]
        ms: u64,
    },
    /// The fingers lift `ms` after their last move, or the touchpad gives up
    /// on them (`cancelled`).
    SwipeEnd {
        #[serde(default)]
        cancelled: bool,
        #[serde(default)]
        ms: u64,
    },
    /// Three or more fingers pinched to this scale and let go.
    Pinch(f64),
    /// Lets milliseconds pass for everything that moves. Only works in test
    /// runs.
    Step(u64),
    /// From the shell: where the active workspace sits in the pill of a
    /// monitor, from its left edge, in layout pixels. `None`: nowhere.
    Selector {
        monitor: String,
        at: Option<(f32, f32)>,
    },
    /// Splits this many test drops out of the island, or takes them back
    /// with 0. A place to feel and tune the goo.
    Goo(u32),
    /// Sets monitors this way for a while, by the keys of `[output]`, without
    /// touching the config. The compositor asks on every monitor whether to
    /// keep them, and puts everything back unless `KeepOutputs` or Enter
    /// comes in time.
    TryOutputs(BTreeMap<String, OutputConfig>),
    KeepOutputs,
    RevertOutputs,
    /// Closes (`true`) or opens the laptop's lid. Only works in test runs.
    Lid(bool),
    /// From the shell's screen sharing portal: streams a monitor or a window
    /// to PipeWire. The reply, [`Reply::Cast`], comes once the stream is
    /// there; it ends when this connection closes, and the compositor closes
    /// the connection when what it shows is gone.
    Cast {
        target: CastTarget,
        /// The pointer is drawn into the picture.
        cursor: bool,
    },
    /// Small pictures of every monitor and window, this wide, for the screen
    /// sharing chooser: written a moment later as PNG files into
    /// [`thumbnail_dir`], named `m-MONITOR.png` and `w-ID.png`.
    Thumbnails(u32),
}

/// What a screen share shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CastTarget {
    Monitor(String),
    Window(u64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Ok,
    Error(String),
    Windows(Vec<WindowInfo>),
    Outputs(Vec<OutputInfo>),
    Perf(PerfInfo),
    Version(String),
    Cast(CastInfo),
}

/// A screen share that streams now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CastInfo {
    /// The PipeWire node to connect to.
    pub node: u32,
    /// In logical pixels.
    pub size: [i32; 2],
    /// Where a monitor sits in the layout; windows have none.
    pub position: Option<[i32; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub app_id: String,
    pub title: String,
    pub focused: bool,
    /// It asked for attention and has not been looked at since.
    pub urgent: bool,
    /// `tile`, `float`, `card`, `edge`, `fullscreen` or `hidden`.
    pub role: String,
    /// Where it is on screen: x, y, width, height.
    pub rect: Option<[i32; 4]>,
    /// The size the app has drawn itself at.
    pub size: [i32; 2],
    /// How often the app was told to draw.
    pub frames: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputInfo {
    pub name: String,
    pub focused: bool,
    pub workspace: u8,
    pub rect: [i32; 4],
    /// Not turned off because nobody is there.
    pub on: bool,
    /// In thousandths of a hertz.
    pub refresh: i32,
    /// A fullscreen window that rests may go straight to the display.
    #[serde(default)]
    pub covered: bool,
    /// Glass on it is drawn at its best right now.
    #[serde(default)]
    pub full_glass: bool,
    #[serde(flatten)]
    pub details: MonitorDetails,
}

/// What a monitor is and how it is set, for the display settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorDetails {
    /// From the monitor itself; empty when it does not say.
    pub make: String,
    pub model: String,
    pub serial: String,
    /// Width and height of the picture in millimetres, 0 when unknown.
    pub size_mm: [i32; 2],
    pub modes: Vec<ModeInfo>,
    pub mode: Option<ModeInfo>,
    pub scale: f64,
    pub transform: Transform,
    /// The top left corner, in logical pixels.
    pub position: [i32; 2],
    /// Its refresh rate can follow a fullscreen app.
    pub vrr_supported: bool,
    /// And it is allowed to.
    pub vrr: bool,
    pub enabled: bool,
    /// The laptop's own panel.
    pub builtin: bool,
    /// The one the bar and island are meant for, when only one has them.
    pub primary: bool,
}

/// What the shell shows and does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    State(State),
    Open(Panel),
    /// Opens the Files window, or brings the open one forward.
    Files,
    Adjust(Adjust),
    /// A screenshot is in the pictures and the clipboard.
    PictureSaved,
    /// A screenshot did not get to both: why, in a few words for the user.
    PictureFailed(String),
    /// Caps Lock went on or off.
    CapsLock(bool),
    /// The focused monitor was pictured for the screenshot tool: show it,
    /// frozen, from this file.
    Frozen(PathBuf),
    /// Monitor settings that were tried are kept (`true`) or were put back.
    OutputsKept(bool),
    /// Something Jelly itself has to say, for the island: a title and a body.
    Notice(String, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Panel {
    Launcher,
    Power,
    Clipboard,
    Emoji,
    Notices,
    Wifi,
    Bluetooth,
    Sound,
    /// A window of the shell's, not a panel: nothing waits for a panel.
    Settings,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub monitors: Vec<MonitorState>,
    pub windows: Vec<WindowName>,
    /// Cards in the deck.
    pub deck: usize,
    pub accent: [u8; 3],
    pub terminal: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MonitorState {
    pub name: String,
    pub focused: bool,
    pub workspace: u8,
    /// By a fullscreen window.
    pub covered: bool,
    /// Those with windows, and the one on screen.
    pub workspaces: Vec<u8>,
    /// The master is down in the middle: what opens here grows out of it.
    #[serde(default)]
    pub bare: bool,
    /// Wide, in logical pixels: where beside the pill is.
    #[serde(default)]
    pub width: f32,
    #[serde(default)]
    pub height: f32,
    #[serde(flatten)]
    pub details: MonitorDetails,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowName {
    pub id: u64,
    pub app_id: String,
    pub title: String,
}

/// Where the compositor of a Wayland display listens.
pub fn socket_path(display: &std::ffi::OsStr) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(dir).join(format!("jelly-{}.sock", display.to_string_lossy())))
}

/// Where the pictures for the screen sharing chooser go.
pub fn thumbnail_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(dir).join("jelly-thumbnails"))
}

/// Surfaces of the shell are named after what they are. The pill of a
/// monitor has the monitor's name behind it.
pub const PILL: &str = "jelly-pill:";
/// Left of the bar, and right of it, beside the pill.
pub const WORKSPACES: &str = "jelly-workspaces:";
pub const STATUS: &str = "jelly-status:";
/// The clock on the master in the middle of an empty workspace.
pub const CENTRE: &str = "jelly-centre:";
/// A second activity, in a round drop beside the pill.
pub const BUBBLE: &str = "jelly-bubble:";
pub const PANEL: &str = "jelly-panel";
pub const DROP: &str = "jelly-drop";
/// The screenshot tool: the frozen screen, and the glass toolbar over it.
pub const SHOT: &str = "jelly-shot:";
pub const TOOLS: &str = "jelly-tools:";

/// The monitor a piece of the bar belongs to, from its name.
pub fn monitor_of(namespace: &str) -> Option<&str> {
    [PILL, WORKSPACES, STATUS, CENTRE, BUBBLE, SHOT, TOOLS]
        .iter()
        .find_map(|prefix| namespace.strip_prefix(prefix))
}

/// Whether a surface is one of the small pieces beside the pill.
pub fn is_beside(namespace: &str) -> bool {
    [WORKSPACES, STATUS, BUBBLE, TOOLS].iter().any(|prefix| namespace.starts_with(prefix))
}

/// Counters since the start, and times over the last few hundred frames.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PerfInfo {
    /// Frames that changed something on screen.
    pub frames: u64,
    /// Frames that came later than the next refresh while drawing nonstop.
    pub missed: u64,
    /// Times the whole layout was redone.
    #[serde(default)]
    pub refreshes: u64,
    /// Those of them that came while something of Jelly's own moved. The
    /// rest came while only apps drew, under the best glass.
    #[serde(default)]
    pub missed_moving: u64,
    /// Times Jelly itself heard of a new frame late: it was busy, or the
    /// machine gave it no time. No glass is to blame for these.
    #[serde(default)]
    pub stalls: u64,
    /// Frames the display read straight from a fullscreen app's picture,
    /// with nothing drawn by Jelly.
    #[serde(default)]
    pub scanout_frames: u64,
    pub cpu_ms_p50: f32,
    pub cpu_ms_p95: f32,
    pub gpu_ms_p50: f32,
    pub gpu_ms_p95: f32,
    /// Something is in motion right now.
    pub moving: bool,
    /// All workspaces are shown.
    pub overview: bool,
    pub locked: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_pieces_name_their_monitor() {
        assert_eq!(monitor_of("jelly-pill:eDP-1"), Some("eDP-1"));
        assert_eq!(monitor_of("jelly-workspaces:HDMI-A-1"), Some("HDMI-A-1"));
        assert_eq!(monitor_of("jelly-status:eDP-1"), Some("eDP-1"));
        assert_eq!(monitor_of("jelly-panel"), None);
        assert!(is_beside("jelly-status:x") && !is_beside("jelly-pill:x"));
        // A second activity floats beside the pill as a round drop.
        assert!(is_beside("jelly-bubble:eDP-1"));
        assert_eq!(monitor_of("jelly-bubble:eDP-1"), Some("eDP-1"));
        // The screenshot tool: the frozen screen on its monitor, and its
        // glass toolbar, which buds like the pieces beside the pill.
        assert_eq!(monitor_of("jelly-shot:eDP-1"), Some("eDP-1"));
        assert!(is_beside("jelly-tools:eDP-1") && !is_beside("jelly-shot:eDP-1"));
        assert_eq!(monitor_of("jelly-tools:eDP-1"), Some("eDP-1"));
    }
    use crate::dwindle::Direction;

    #[test]
    fn messages_round_trip_as_one_line() {
        let requests = [
            Request::Action(Action::Focus(Direction::Left)),
            Request::Action(Action::Spawn("echo 'a\nb'".into())),
            Request::Windows,
            Request::Key { code: 30, pressed: true },
            Request::ScreenshotPart { monitor: "eDP-1".into(), part: [10, 20, 300, 200] },
            Request::Cast { target: CastTarget::Monitor("eDP-1".into()), cursor: true },
            Request::Cast { target: CastTarget::Window(7), cursor: false },
            Request::Thumbnails(256),
        ];
        for request in requests {
            let line = serde_json::to_string(&request).unwrap();
            assert!(!line.contains('\n'));
            assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), request);
        }
        for reply in [
            Reply::Error("no \"such\" thing".into()),
            Reply::Cast(CastInfo { node: 42, size: [1920, 1080], position: Some([0, 0]) }),
        ] {
            let line = serde_json::to_string(&reply).unwrap();
            assert_eq!(serde_json::from_str::<Reply>(&line).unwrap(), reply);
        }
        assert!(serde_json::from_str::<Request>("{\"Action\":\"fly\"}").is_err());
        for event in [
            Event::Frozen("/run/user/1000/jelly-frozen.png".into()),
            Event::PictureFailed("copied, but not saved: permission denied".into()),
        ] {
            let line = serde_json::to_string(&event).unwrap();
            assert_eq!(serde_json::from_str::<Event>(&line).unwrap(), event);
        }
    }
}
