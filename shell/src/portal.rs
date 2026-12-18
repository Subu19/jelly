//! Answers the desktop portal when an app asks for a screenshot, so tools
//! like Flameshot work in Jelly. The picture is the monitor in use.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use jelly_core::ipc::Request;
use zbus::{
    blocking::{Connection, connection::Builder},
    interface,
    zvariant::{ObjectPath, OwnedValue, Value},
};

use crate::link::Requests;

const NAME: &str = "org.freedesktop.impl.portal.desktop.jelly";
const PATH: &str = "/org/freedesktop/portal/desktop";
/// Long enough for a frame on a busy screen.
const WAIT: Duration = Duration::from_secs(3);

struct Screenshot {
    requests: Requests,
}

/// The portal's answers: done, and cancelled or failed.
const DONE: u32 = 0;
const FAILED: u32 = 2;

#[interface(name = "org.freedesktop.impl.portal.Screenshot")]
impl Screenshot {
    fn screenshot(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: &str,
        _parent_window: &str,
        _options: HashMap<&str, Value<'_>>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let Some(path) = self.take() else { return (FAILED, HashMap::new()) };
        let uri = Value::from(format!("file://{}", path.display()));
        let mut results = HashMap::new();
        if let Ok(uri) = OwnedValue::try_from(uri) {
            results.insert("uri".to_string(), uri);
        }
        // The app copies it at once; the file need not stay.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(120));
            let _ = std::fs::remove_file(path);
        });
        (DONE, results)
    }

    // ponytail: no colour picker yet; apps get "cancelled".
    fn pick_color(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: &str,
        _parent_window: &str,
        _options: HashMap<&str, Value<'_>>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        (FAILED, HashMap::new())
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        2
    }
}

impl Screenshot {
    /// Asks Jelly for a picture of the monitor in use, and waits for it.
    fn take(&self) -> Option<PathBuf> {
        let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?;
        let path = Path::new(&dir).join(format!("jelly-screenshot-{}.png", stamp.as_millis()));
        self.requests.send(Request::Screenshot(path.clone()));
        // Jelly writes it whole and then names it, so seen is finished.
        let start = Instant::now();
        while start.elapsed() < WAIT {
            if path.exists() {
                return Some(path);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        log::warn!("no screenshot for the portal");
        None
    }
}

pub fn serve(requests: Requests) -> Option<Connection> {
    let start = || {
        let bus = Builder::session()?
            .serve_at(PATH, Screenshot { requests })?
            .serve_at(PATH, crate::awake::Inhibit)?
            .build()?;
        bus.request_name(NAME)?;
        zbus::Result::Ok(bus)
    };
    start().inspect_err(|error| log::warn!("no screenshot portal: {error}")).ok()
}
