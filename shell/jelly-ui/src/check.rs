//! `jelly-gallery --check <program> [argument]...`: starts an app in a Jelly
//! of its own, with no screen, and says what it misses. The session it is
//! called from is never touched.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::DirBuilderExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use jelly_core::ipc::{Reply, Request, WindowInfo};
use zbus::{blocking::Connection, interface, zvariant::Value};

/// Wakes a second an app may take while it cannot be seen: a few come late.
const HIDDEN_WAKES: u64 = 5;
/// As the kernel numbers them.
const TAB: u32 = 15;

type Failure = Box<dyn std::error::Error>;

/// 0 when nothing is missing, 1 when something is, 2 when it could not look.
pub fn run(program: &[String]) -> i32 {
    match check(program) {
        Ok(found) => {
            for (what, good) in &found {
                println!("{}  {what}", if *good { "ok     " } else { "MISSING" });
            }
            println!("not looked at: names for screen readers, and how it looks");
            i32::from(found.iter().any(|(_, good)| !good))
        }
        Err(error) => {
            eprintln!("jelly-gallery: could not check: {error}");
            2
        }
    }
}

/// Stopped when dropped, whatever went wrong.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The settings portal, saying one tone and then the other.
struct Portal(Arc<Mutex<u32>>);

#[interface(name = "org.freedesktop.portal.Settings")]
impl Portal {
    fn read_all(&self, _asked: Vec<String>) -> HashMap<String, HashMap<String, Value<'static>>> {
        let tone = *self.0.lock().unwrap();
        let settings = HashMap::from([("color-scheme".to_string(), Value::from(tone))]);
        HashMap::from([("org.freedesktop.appearance".to_string(), settings)])
    }

    fn read_one(&self, _namespace: &str, key: &str) -> zbus::fdo::Result<Value<'static>> {
        match key {
            "color-scheme" => Ok(Value::from(*self.0.lock().unwrap())),
            _ => Err(zbus::fdo::Error::UnknownProperty(key.into())),
        }
    }
}

struct Jelly {
    ipc: BufReader<UnixStream>,
    folder: PathBuf,
}

impl Jelly {
    fn ask(&mut self, request: &Request) -> Result<Reply, Failure> {
        writeln!(self.ipc.get_mut(), "{}", serde_json::to_string(request)?)?;
        let mut line = String::new();
        self.ipc.read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    }

    fn window(&mut self) -> Result<Option<WindowInfo>, Failure> {
        match self.ask(&Request::Windows)? {
            Reply::Windows(windows) => Ok(windows.into_iter().next()),
            other => Err(format!("asked for windows, got {other:?}").into()),
        }
    }

    /// The same picture is the same file.
    fn picture(&mut self) -> Result<Vec<u8>, Failure> {
        let file = self.folder.join("picture.png");
        let _ = std::fs::remove_file(&file);
        self.ask(&Request::Screenshot(file.clone()))?;
        until("a picture", || Ok(file.exists().then_some(())))?;
        Ok(std::fs::read(file)?)
    }
}

/// Asks again until there is an answer.
fn until<T>(
    what: &str,
    mut answer: impl FnMut() -> Result<Option<T>, Failure>,
) -> Result<T, Failure> {
    let started = Instant::now();
    loop {
        if let Some(answer) = answer()? {
            return Ok(answer);
        }
        if started.elapsed() > Duration::from_secs(20) {
            return Err(format!("waited 20 s for {what}").into());
        }
        // cost: a tool run by hand, for the seconds it looks; it ends with it.
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// How often the threads of a process went to sleep, and so woke up.
fn wakes(pid: u32) -> u64 {
    let tasks = std::fs::read_dir(format!("/proc/{pid}/task")).into_iter().flatten().flatten();
    let status = tasks.filter_map(|task| std::fs::read_to_string(task.path().join("status")).ok());
    status.filter_map(|status| voluntary(&status)).sum()
}

fn voluntary(status: &str) -> Option<u64> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))?
        .trim()
        .parse()
        .ok()
}

fn wait(time: Duration) {
    std::thread::sleep(time);
}

fn check(program: &[String]) -> Result<Vec<(&'static str, bool)>, Failure> {
    let (name, arguments) = program.split_first().ok_or("say which program to check")?;
    let folder = Folder(std::env::temp_dir().join(format!("jelly-check-{}", std::process::id())));
    std::fs::DirBuilder::new().mode(0o700).create(&folder.0)?;
    let at = folder.0.as_path();
    let mut daemon = Running(
        Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| format!("dbus-daemon: {error}"))?,
    );
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().ok_or("no bus")?).read_line(&mut address)?;
    let address = address.trim();
    let tone = Arc::new(Mutex::new(1));
    let portal = zbus::blocking::connection::Builder::address(address)?
        .serve_at("/org/freedesktop/portal/desktop", Portal(tone.clone()))?
        .name("org.freedesktop.portal.Desktop")?
        .build()?;

    let (_jelly, mut jelly, display) = start_jelly(at, address)?;
    let app = Running(
        private(Command::new(name), at, address)
            .args(arguments)
            .env("WAYLAND_DISPLAY", display)
            .spawn()
            .map_err(|error| format!("{name}: {error}"))?,
    );
    let pid = app.0.id();
    until("its window", || Ok(jelly.window()?.filter(|window| window.rect.is_some())))?;
    wait(Duration::from_secs(2));

    let mut found = vec![("it opens a window", true)];
    let frames = |jelly: &mut Jelly| -> Result<u64, Failure> {
        Ok(jelly.window()?.ok_or("its window went away")?.frames)
    };
    let before = frames(&mut jelly)?;
    wait(Duration::from_secs(2));
    found.push(("it draws nothing while nothing happens", frames(&mut jelly)? <= before + 2));

    let dark = jelly.picture()?;
    for pressed in [true, false] {
        jelly.ask(&Request::Key { code: TAB, pressed })?;
    }
    wait(Duration::from_millis(500));
    let keyed = jelly.picture()?;
    found.push(("Tab shows where the keys are", keyed != dark));

    *tone.lock().unwrap() = 2;
    say_light(&portal)?;
    wait(Duration::from_secs(1));
    found.push(("it follows the light tone", jelly.picture()? != keyed));

    jelly.ask(&Request::Action("workspace 2".parse()?))?;
    wait(Duration::from_secs(2));
    let before = wakes(pid);
    wait(Duration::from_secs(3));
    let woken = wakes(pid).saturating_sub(before);
    found.push(("it rests while it cannot be seen", woken <= 3 * HIDDEN_WAKES));
    Ok(found)
}

fn say_light(portal: &Connection) -> zbus::Result<()> {
    portal.emit_signal(
        None::<&str>,
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
        "SettingChanged",
        &("org.freedesktop.appearance", "color-scheme", Value::from(2u32)),
    )
}

/// Kept off the user's own session, files and settings.
fn private(mut command: Command, folder: &Path, bus: &str) -> Command {
    command.env("XDG_RUNTIME_DIR", folder).env("HOME", folder).env("JELLY_TEST", "1");
    command.env("DBUS_SESSION_BUS_ADDRESS", bus).stdin(Stdio::null());
    for name in ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
        command.env_remove(name);
    }
    for name in ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"] {
        command.env_remove(name);
    }
    command
}

fn start_jelly(folder: &Path, bus: &str) -> Result<(Running, Jelly, String), Failure> {
    let (config, log) = (folder.join("config.toml"), folder.join("log"));
    // The master breathes, so the screen would never be still.
    std::fs::write(&config, "look = 'solid'\ncentre = false\n")?;
    let jelly = std::env::var_os("JELLY").unwrap_or("jelly".into());
    let mut command = private(Command::new(&jelly), folder, bus);
    command.args(["--headless", "1600x900", "--test", "--config"]).arg(&config);
    command.env_remove("JELLY_SHELL").env_remove("RUST_LOG");
    command.stdout(Stdio::null()).stderr(std::fs::File::create(&log)?);
    let child = command.spawn().map_err(|error| format!("{}: {error}", jelly.display()))?;
    let mut running = Running(child);
    let display = until("Jelly", || {
        let said = std::fs::read_to_string(&log)?;
        if running.0.try_wait()?.is_some() {
            return Err(format!("Jelly ended:\n{said}").into());
        }
        let ready = said.split_once("ready on ").and_then(|(_, rest)| rest.split_once('\n'));
        Ok(ready.map(|(name, _)| name.to_string()))
    })?;
    let ipc = UnixStream::connect(folder.join(format!("jelly-{display}.sock")))?;
    Ok((running, Jelly { ipc: BufReader::new(ipc), folder: folder.into() }, display))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_that_sleeps_and_wakes_is_counted() {
        assert_eq!(voluntary("Name:\tx\nvoluntary_ctxt_switches:\t12\nnon"), Some(12));
        assert_eq!(voluntary("nonvoluntary_ctxt_switches:\t3\n"), None);
        let before = wakes(std::process::id());
        (0..20).for_each(|_| wait(Duration::from_millis(1)));
        assert!(wakes(std::process::id()) >= before + 20);
    }

    /// Three buttons under a screen that has its own Enter and Space; each
    /// says when it is pressed, in the file `JELLY_TAB_APP` names.
    struct Three(PathBuf, gpui::FocusHandle);

    fn say(to: &Path, word: &str) {
        let mut file = std::fs::File::options().append(true).create(true).open(to).unwrap();
        writeln!(file, "{word}").unwrap();
    }

    impl gpui::Render for Three {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use crate::prelude::*;
            let screen = self.0.clone();
            let buttons = ["first", "second", "third"].map(|name| {
                let to = self.0.clone();
                Button::new(name, name).on_click(move |_, _, _| say(&to, name))
            });
            div()
                .track_focus(&self.1)
                .size_full()
                .p(px(40.0))
                .flex()
                .flex_col()
                .items_start()
                .gap(px(20.0))
                .on_key_down(move |event, _, _| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        say(&screen, "screen");
                    }
                })
                .children(buttons)
        }
    }

    /// Needs a built `jelly` in `JELLY`, as `--check` does.
    #[test]
    fn tab_goes_round_the_controls_and_enter_presses() {
        const NAME: &str = "check::tests::tab_goes_round_the_controls_and_enter_presses";
        if let Some(to) = std::env::var_os("JELLY_TAB_APP") {
            let to = PathBuf::from(to);
            crate::app::App::new("org.jelly.TabTest")
                .window("Tab", |window, cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus, cx);
                    Three(to, focus)
                })
                .run();
            return;
        }
        if std::env::var_os("JELLY").is_none() {
            return eprintln!("skipped: JELLY names no jelly");
        }
        const ESC: u32 = 1;
        const ENTER: u32 = 28;
        const SHIFT: u32 = 42;
        const SPACE: u32 = 57;
        const LEFT_BUTTON: u32 = 0x110;
        let folder = Folder(std::env::temp_dir().join(format!("jelly-tab-{}", std::process::id())));
        std::fs::DirBuilder::new().mode(0o700).create(&folder.0).unwrap();
        let at = folder.0.as_path();
        // A bus that starts nothing: the desktop's own portal, started on a
        // bus of its own, takes longer than a test waits.
        let config = at.join("bus.conf");
        std::fs::write(
            &config,
            "<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>\
             <policy context='default'><allow send_destination='*' eavesdrop='true'/>\
             <allow eavesdrop='true'/><allow own='*'/></policy></busconfig>",
        )
        .unwrap();
        let mut daemon = Running(
            Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--print-address"])
                .stdout(Stdio::piped())
                .spawn()
                .expect("dbus-daemon"),
        );
        let mut address = String::new();
        BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
        let address = address.trim();
        let (_jelly, mut jelly, display) = start_jelly(at, address).unwrap();
        let said = at.join("said");
        let _app = Running(
            private(Command::new(std::env::current_exe().unwrap()), at, address)
                .args(["--exact", NAME, "--nocapture"])
                .env("WAYLAND_DISPLAY", display)
                .env("JELLY_TAB_APP", &said)
                .spawn()
                .unwrap(),
        );
        let rect =
            until("its window", || Ok(jelly.window()?.and_then(|window| window.rect))).unwrap();
        wait(Duration::from_secs(2));

        fn key(jelly: &mut Jelly, code: u32) {
            for pressed in [true, false] {
                jelly.ask(&Request::Key { code, pressed }).unwrap();
            }
            wait(Duration::from_millis(200));
        }
        fn back(jelly: &mut Jelly) {
            jelly.ask(&Request::Key { code: SHIFT, pressed: true }).unwrap();
            key(jelly, TAB);
            jelly.ask(&Request::Key { code: SHIFT, pressed: false }).unwrap();
        }
        // In the order drawn, and round the end.
        for press in [ENTER, SPACE, ENTER, ENTER] {
            key(&mut jelly, TAB);
            key(&mut jelly, press);
        }
        // Back round the start.
        back(&mut jelly);
        key(&mut jelly, ENTER);
        // Esc gives Space back to the screen.
        key(&mut jelly, ESC);
        key(&mut jelly, SPACE);
        // So does a click, here on the first button.
        let (x, y) = (f64::from(rect[0]) + 60.0, f64::from(rect[1]) + 60.0);
        jelly.ask(&Request::Pointer { x, y }).unwrap();
        for pressed in [true, false] {
            jelly.ask(&Request::Button { code: LEFT_BUTTON, pressed }).unwrap();
            wait(Duration::from_millis(200));
        }
        key(&mut jelly, SPACE);

        let said = std::fs::read_to_string(said).unwrap();
        assert_eq!(
            said.lines().collect::<Vec<_>>(),
            ["first", "second", "third", "first", "third", "screen", "first", "screen"],
        );
    }
}
