//! What `jelly msg` and the compositor say to each other: one JSON value per
//! line, one reply per request.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::desktop::Action;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Action(Action),
    Windows,
    Outputs,
    Perf,
    Version,
    /// Saves a picture of the focused monitor. The file appears when done.
    Screenshot(PathBuf),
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
    /// Three fingers move on the touchpad, until `SwipeEnd`.
    Swipe {
        dx: f64,
        dy: f64,
    },
    SwipeEnd,
    /// Lets milliseconds pass for everything that moves. Only works in test
    /// runs.
    Step(u64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Ok,
    Error(String),
    Windows(Vec<WindowInfo>),
    Outputs(Vec<OutputInfo>),
    Perf(PerfInfo),
    Version(String),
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
    /// In thousandths of a hertz.
    pub refresh: i32,
}

/// Counters since the start, and times over the last few hundred frames.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PerfInfo {
    /// Frames that changed something on screen.
    pub frames: u64,
    /// Frames that came later than the next refresh while drawing nonstop.
    pub missed: u64,
    pub cpu_ms_p50: f32,
    pub cpu_ms_p95: f32,
    pub gpu_ms_p50: f32,
    pub gpu_ms_p95: f32,
    /// Something is in motion right now.
    pub moving: bool,
    /// All workspaces are shown.
    pub overview: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dwindle::Direction;

    #[test]
    fn messages_round_trip_as_one_line() {
        let requests = [
            Request::Action(Action::Focus(Direction::Left)),
            Request::Action(Action::Spawn("echo 'a\nb'".into())),
            Request::Windows,
            Request::Key { code: 30, pressed: true },
        ];
        for request in requests {
            let line = serde_json::to_string(&request).unwrap();
            assert!(!line.contains('\n'));
            assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), request);
        }
        let reply = Reply::Error("no \"such\" thing".into());
        let line = serde_json::to_string(&reply).unwrap();
        assert_eq!(serde_json::from_str::<Reply>(&line).unwrap(), reply);
        assert!(serde_json::from_str::<Request>("{\"Action\":\"fly\"}").is_err());
    }
}
