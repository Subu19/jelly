//! A Jelly session without a display, and a small app to use in it.

use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::{fs::DirBuilderExt, net::UnixStream},
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

use jelly_core::{
    desktop::Action,
    ipc::{DeviceInput, OutputInfo, PerfInfo, Reply, Request, WindowInfo},
};
use smithay::{
    backend::allocator::{Fourcc, Modifier},
    reexports::gbm::{BufferObject, BufferObjectFlags},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop, event_created_child,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_data_device, wl_data_device_manager,
        wl_data_offer, wl_data_source, wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat,
        wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::ext::{
    image_capture_source::v1::client::{
        ext_image_capture_source_v1, ext_output_image_capture_source_manager_v1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1, ext_image_copy_capture_manager_v1,
        ext_image_copy_capture_session_v1,
    },
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1},
    fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1},
    idle_inhibit::zv1::client::{zwp_idle_inhibit_manager_v1, zwp_idle_inhibitor_v1},
    keyboard_shortcuts_inhibit::zv1::client::{
        zwp_keyboard_shortcuts_inhibit_manager_v1, zwp_keyboard_shortcuts_inhibitor_v1,
    },
    linux_dmabuf::zv1::client::{zwp_linux_buffer_params_v1, zwp_linux_dmabuf_v1},
    pointer_constraints::zv1::client::{zwp_locked_pointer_v1, zwp_pointer_constraints_v1},
    viewporter::client::{wp_viewport, wp_viewporter},
};
use wayland_protocols::xdg::{
    activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1},
    shell::client::{xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base},
};
use wayland_protocols_misc::{
    zwp_input_method_v2::client::{
        zwp_input_method_keyboard_grab_v2, zwp_input_method_manager_v2, zwp_input_method_v2,
    },
    zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1},
};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

#[allow(non_camel_case_types, non_upper_case_globals, unused, clippy::all)]
pub mod glass {
    use wayland_client;
    use wayland_client::protocol::*;
    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("proto/jelly-glass-v1.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("proto/jelly-glass-v1.xml");
}
use glass::{
    jelly_glass_manager_v1::{self, JellyGlassManagerV1},
    jelly_glass_region_v1::JellyGlassRegionV1,
    jelly_glass_v1::{self, JellyGlassV1},
};

pub const SUPER: u32 = 125;
pub const SHIFT: u32 = 42;
pub const CTRL: u32 = 29;
pub const ALT: u32 = 56;

/// The number of a key on a US keyboard.
pub fn code(key: &str) -> u32 {
    let rows = [(2, "1234567890"), (16, "qwertyuiop[]"), (30, "asdfghjkl"), (44, "zxcvbnm")];
    if let Some(code) = rows.iter().find_map(|(first, row)| Some(first + row.find(key)? as u32)) {
        return code;
    }
    match key {
        "escape" => 1,
        "caps" => 58,
        "backspace" => 14,
        "return" => 28,
        "space" => 57,
        "print" => 99,
        "-" => 12,
        "tab" => 15,
        ";" => 39,
        "/" => 53,
        "up" => 103,
        "left" => 105,
        "right" => 106,
        "down" => 108,
        "delete" => 111,
        "f2" => 60,
        "f10" => 68,
        _ => panic!("unknown key {key}"),
    }
}

pub struct Session {
    child: Child,
    pub dir: PathBuf,
    pub display: String,
    ipc: BufReader<UnixStream>,
}

impl Session {
    /// `None` on machines without a GPU.
    pub fn start(config: &str) -> Option<Session> {
        Session::start_with(config, &[], &[])
    }

    pub fn start_with(config: &str, args: &[&str], env: &[(&str, &str)]) -> Option<Session> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("jelly-test-{}-{count}", std::process::id()));
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        // Most tests look at what happens, not at how it gets there.
        let look = if config.contains("look") { "" } else { "look = 'minimal'\n" };
        // It breathes, so the screen would never be still.
        let centre = if config.contains("centre") { "" } else { "centre = false\n" };
        std::fs::write(dir.join("config.toml"), format!("{look}{centre}{config}")).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_jelly"));
        command.args(["--headless", "1600x900", "--test", "--config"]);
        command.arg(dir.join("config.toml")).args(args);
        command.env("XDG_RUNTIME_DIR", &dir).env("HOME", &dir).env_remove("RUST_LOG");
        // The shell stays off the real system bus: no password asks, no radios.
        command.env("JELLY_TEST", "1");
        for name in
            ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XDG_CONFIG_HOME", "JELLY_SHELL"]
        {
            command.env_remove(name);
        }
        command.envs(env.iter().copied()).stdin(Stdio::null()).stdout(Stdio::null());
        command.stderr(File::create(dir.join("log")).unwrap());
        let mut child = command.spawn().unwrap();
        let log = || std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        let started = Instant::now();
        let display = loop {
            if let Some((_, rest)) = log().split_once("ready on ")
                && let Some((name, _)) = rest.split_once('\n')
            {
                break name.to_string();
            }
            if child.try_wait().unwrap().is_some() {
                assert!(log().contains("found no GPU"), "{}", log());
                eprintln!("skipped: no GPU here");
                std::fs::remove_dir_all(&dir).unwrap();
                return None;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "{}", log());
            std::thread::sleep(Duration::from_millis(5));
        };
        let ipc =
            BufReader::new(UnixStream::connect(dir.join(format!("jelly-{display}.sock"))).unwrap());
        ipc.get_ref().set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        Some(Session { child, dir, display, ipc })
    }

    pub fn running(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    /// How often the main loop has gone to sleep so far.
    pub fn wakeups(&self) -> u64 {
        let path = format!("/proc/{}/status", self.child.id());
        let status = std::fs::read_to_string(path).unwrap();
        let line = status.lines().find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"));
        line.unwrap().trim().parse().unwrap()
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("log")).unwrap_or_default()
    }

    pub fn ask(&mut self, request: &Request) -> Reply {
        let line = serde_json::to_string(request).unwrap() + "\n";
        self.ipc.get_mut().write_all(line.as_bytes()).unwrap();
        let mut reply = String::new();
        self.ipc.read_line(&mut reply).unwrap();
        serde_json::from_str(&reply).unwrap()
    }

    #[track_caller]
    pub fn act(&mut self, action: &str) {
        let action: Action = action.parse().unwrap();
        assert_eq!(self.ask(&Request::Action(action)), Reply::Ok);
    }

    pub fn windows(&mut self) -> Vec<WindowInfo> {
        let Reply::Windows(windows) = self.ask(&Request::Windows) else { panic!() };
        windows
    }

    #[track_caller]
    pub fn window(&mut self, title: &str) -> WindowInfo {
        let windows = self.windows();
        let found = windows.iter().find(|window| window.title == title);
        found.unwrap_or_else(|| panic!("no window {title} in {windows:#?}")).clone()
    }

    pub fn focused(&mut self) -> String {
        let focused = self.windows().into_iter().find(|window| window.focused);
        focused.map(|window| window.title).unwrap_or_default()
    }

    pub fn outputs(&mut self) -> Vec<OutputInfo> {
        let Reply::Outputs(outputs) = self.ask(&Request::Outputs) else { panic!() };
        outputs
    }

    pub fn workspace(&mut self) -> u8 {
        match self.ask(&Request::Outputs) {
            Reply::Outputs(outputs) => outputs.iter().find(|o| o.focused).unwrap().workspace,
            other => panic!("{other:?}"),
        }
    }

    pub fn perf(&mut self) -> PerfInfo {
        let Reply::Perf(perf) = self.ask(&Request::Perf) else { panic!() };
        perf
    }

    /// Lets time pass for everything that moves.
    pub fn step(&mut self, ms: u64) {
        assert_eq!(self.ask(&Request::Step(ms)), Reply::Ok);
    }

    /// Waits until nothing moves.
    #[track_caller]
    pub fn rest(&mut self, apps: &mut [&mut App]) {
        idle(apps, Duration::from_millis(60));
        wait(apps, || !self.perf().moving);
    }

    pub fn pointer(&mut self, x: i32, y: i32) {
        let at = Request::Pointer { x: x.into(), y: y.into() };
        assert_eq!(self.ask(&at), Reply::Ok);
    }

    pub fn button(&mut self, code: u32, pressed: bool) {
        assert_eq!(self.ask(&Request::Button { code, pressed }), Reply::Ok);
    }

    /// Presses a button at one place and lets go at another.
    pub fn drag(&mut self, code: u32, from: (i32, i32), to: (i32, i32)) {
        self.pointer(from.0, from.1);
        self.button(code, true);
        self.pointer((from.0 + to.0) / 2, (from.1 + to.1) / 2);
        self.pointer(to.0, to.1);
        self.button(code, false);
    }

    /// Swipes with three fingers in small steps.
    pub fn swipe(&mut self, dx: f64, dy: f64) {
        for _ in 0..10 {
            let by = Request::Swipe { dx: dx / 10.0, dy: dy / 10.0, ms: 0 };
            assert_eq!(self.ask(&by), Reply::Ok);
        }
    }

    /// Three fingers move by each step, each taking its milliseconds.
    pub fn fingers(&mut self, steps: &[(f64, f64, u64)]) {
        for &(dx, dy, ms) in steps {
            assert_eq!(self.ask(&Request::Swipe { dx, dy, ms }), Reply::Ok);
        }
    }

    /// The fingers lift `ms` after their last move.
    pub fn lift(&mut self, cancelled: bool, ms: u64) {
        assert_eq!(self.ask(&Request::SwipeEnd { cancelled, ms }), Reply::Ok);
    }

    pub fn key(&mut self, code: u32, pressed: bool) {
        assert_eq!(self.ask(&Request::Key { code, pressed }), Reply::Ok);
    }

    /// Presses and releases keys like `super+shift+h`.
    pub fn press(&mut self, chord: &str) {
        let codes: Vec<u32> = chord
            .split('+')
            .map(|key| match key {
                "super" => SUPER,
                "shift" => SHIFT,
                "ctrl" => CTRL,
                "alt" => ALT,
                key => code(key),
            })
            .collect();
        codes.iter().for_each(|code| self.key(*code, true));
        codes.iter().rev().for_each(|code| self.key(*code, false));
    }

    /// Input as if from a device, `ms` into the test: from a touchpad, or
    /// from a mouse or keyboard.
    pub fn device(&mut self, ms: u64, touchpad: bool, input: DeviceInput) {
        assert_eq!(self.ask(&Request::Device { ms, touchpad, input }), Reply::Ok);
    }

    pub fn monitor(&mut self, name: &str, size: Option<(i32, i32)>) {
        assert_eq!(self.ask(&Request::Monitor { name: name.into(), size }), Reply::Ok);
    }

    /// A picture of the screen: width, height and RGBA bytes.
    pub fn screenshot(&mut self) -> Picture {
        let path = self.dir.join("shot.png");
        let _ = std::fs::remove_file(&path);
        assert_eq!(self.ask(&Request::Screenshot(path.clone())), Reply::Ok);
        wait(&mut [], || path.exists());
        if let Some(dir) = std::env::var_os("JELLY_SHOTS") {
            let name = std::thread::current().name().unwrap_or("shot").to_string();
            static COUNT: AtomicU32 = AtomicU32::new(0);
            let count = COUNT.fetch_add(1, Ordering::Relaxed);
            std::fs::copy(&path, PathBuf::from(dir).join(format!("{name}-{count}.png"))).unwrap();
        }
        Picture::read(&path)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            eprintln!("--- log of jelly ---\n{}", self.log());
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub struct Picture {
    pub w: i32,
    pub pixels: Vec<u8>,
}

impl Picture {
    pub fn read(path: &std::path::Path) -> Picture {
        let file = BufReader::new(File::open(path).unwrap());
        let mut reader = png::Decoder::new(file).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        Picture { w: info.width as i32, pixels }
    }

    /// How many pixels differ.
    pub fn changed(&self, other: &Picture) -> usize {
        let pixels = self.pixels.chunks(4).zip(other.pixels.chunks(4));
        pixels.filter(|(a, b)| a != b).count()
    }

    pub fn at(&self, x: i32, y: i32) -> [u8; 3] {
        let at = ((y * self.w + x) * 4) as usize;
        [self.pixels[at], self.pixels[at + 1], self.pixels[at + 2]]
    }
}

/// Lets the apps run until something is true.
#[track_caller]
pub fn wait(apps: &mut [&mut App], mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    loop {
        apps.iter_mut().for_each(|app| app.run());
        if done() {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "waited for too long");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Lets the apps run for some time.
pub fn idle(apps: &mut [&mut App], time: Duration) {
    let started = Instant::now();
    wait(apps, || started.elapsed() >= time);
}

pub struct TestWindow {
    surface: wl_surface::WlSurface,
    xdg: Option<(xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel)>,
    popup: Option<(xdg_surface::XdgSurface, xdg_popup::XdgPopup)>,
    layer: Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1>,
    color: [u8; 3],
    /// How much it covers, like a see-through terminal.
    alpha: u8,
    /// Draws nothing but clear pixels.
    see_through: bool,
    asked: (i32, i32),
    /// What it draws when it may choose.
    own_size: (i32, i32),
    /// Draws at the monitor's own pixels: the scale it was told, in 120ths,
    /// and how it says where its larger picture goes.
    pub preferred: u32,
    viewport: Option<wp_viewport::WpViewport>,
    /// Draw again after every frame.
    pub animate: bool,
    pub frames: u32,
    pub configures: u32,
    /// Whether the last configure said nobody sees it.
    pub suspended: bool,
    pub close_asked: bool,
}

/// State of the app, filled by events.
pub struct Data {
    /// What `jelly_glass_manager_v1` said last.
    pub glass_drawn: Option<u32>,
    /// Where on its menu the glass that pours out of lies.
    pub region_at: Option<[f64; 2]>,
    compositor: wl_compositor::WlCompositor,
    shm: wl_shm::WlShm,
    dir: PathBuf,
    pub windows: Vec<TestWindow>,
    /// Keys with their state, in order.
    pub keys: Vec<(u32, bool)>,
    /// Every change of them, as xkb counts.
    pub modifiers: Vec<u32>,
    pub keyboard_on: Option<wl_surface::WlSurface>,
    pub serial: u32,
    /// Of the last button.
    pub pressed: u32,
    offers: Vec<wl_data_offer::WlDataOffer>,
    selection: Option<wl_data_offer::WlDataOffer>,
    copied: String,
    token: Option<String>,
    /// Whether a shortcut inhibitor and a pointer lock are in effect.
    pub inhibits: bool,
    pub locked: bool,
    /// Monitors that windows were told they are on.
    pub entered: u32,
    /// Pointer enters and leaves, once [`App::watch_pointer`] asked for them.
    pub pointer_enters: u32,
    /// Of the last enter.
    pub pointer_entered: u32,
    pub pointer_leaves: u32,
    /// What else the pointer did, once watched: moves, buttons, scrolls.
    pub pointer_moves: u32,
    pub pointer_buttons: Vec<(u32, bool)>,
    pub pointer_scrolls: u32,
    /// How often it was told what keys mean.
    pub keymaps: u32,
    /// Keys that it read as an input method.
    pub helped: Vec<(u32, bool)>,
    /// What a picture of the screen has to be like, and how the last one went.
    pub shot_size: (u32, u32),
    pub shot: Option<bool>,
    /// The GPU for it, and the layouts of Xrgb8888 it may have.
    pub shot_gpu: (u64, Vec<u64>),
}

/// Watches the screen, like a video call does.
pub struct Watcher {
    session: ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
    file: File,
}

pub struct App {
    conn: Connection,
    queue: EventQueue<Data>,
    qh: QueueHandle<Data>,
    globals: GlobalList,
    wm: xdg_wm_base::XdgWmBase,
    seat: wl_seat::WlSeat,
    device: wl_data_device::WlDataDevice,
    pub data: Data,
}

impl App {
    pub fn connect(session: &Session) -> App {
        let stream = UnixStream::connect(session.dir.join(&session.display)).unwrap();
        let conn = Connection::from_socket(stream).unwrap();
        let (globals, queue) = registry_queue_init::<Data>(&conn).unwrap();
        let qh = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ()).unwrap();
        seat.get_keyboard(&qh, ());
        let manager: wl_data_device_manager::WlDataDeviceManager =
            globals.bind(&qh, 1..=3, ()).unwrap();
        let data = Data {
            glass_drawn: None,
            region_at: None,
            compositor: globals.bind(&qh, 1..=5, ()).unwrap(),
            shm: globals.bind(&qh, 1..=1, ()).unwrap(),
            dir: session.dir.clone(),
            windows: Vec::new(),
            keys: Vec::new(),
            modifiers: Vec::new(),
            keyboard_on: None,
            serial: 0,
            pressed: 0,
            offers: Vec::new(),
            selection: None,
            copied: String::new(),
            token: None,
            inhibits: false,
            locked: false,
            entered: 0,
            pointer_enters: 0,
            pointer_entered: 0,
            pointer_leaves: 0,
            pointer_moves: 0,
            pointer_buttons: Vec::new(),
            pointer_scrolls: 0,
            keymaps: 0,
            helped: Vec::new(),
            shot_size: (0, 0),
            shot: None,
            shot_gpu: (0, Vec::new()),
        };
        App {
            wm: globals.bind(&qh, 1..=6, ()).unwrap(),
            device: manager.get_data_device(&seat, &qh, ()),
            seat,
            conn,
            queue,
            qh,
            globals,
            data,
        }
    }

    /// An app with one window that is already on screen.
    pub fn open(session: &mut Session, title: &str) -> App {
        let mut app = App::connect(session);
        app.window(session, title);
        app
    }

    pub fn window(&mut self, session: &mut Session, title: &str) -> usize {
        let index = self.prepare(title);
        self.show(session, index, title);
        index
    }

    /// A window that has not been shown yet.
    pub fn prepare(&mut self, title: &str) -> usize {
        let surface = self.data.compositor.create_surface(&self.qh, ());
        let index = self.data.windows.len();
        let xdg = self.wm.get_xdg_surface(&surface, &self.qh, index);
        let toplevel = xdg.get_toplevel(&self.qh, index);
        toplevel.set_title(title.into());
        toplevel.set_app_id("test".into());
        self.add(surface, Some((xdg, toplevel)), None);
        index
    }

    fn add(
        &mut self,
        surface: wl_surface::WlSurface,
        xdg: Option<(xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel)>,
        layer: Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1>,
    ) {
        self.data.windows.push(TestWindow {
            surface,
            xdg,
            popup: None,
            layer,
            color: [200, 60, 60],
            alpha: 255,
            see_through: false,
            asked: (0, 0),
            own_size: (400, 300),
            preferred: 0,
            viewport: None,
            animate: false,
            frames: 0,
            configures: 0,
            suspended: false,
            close_asked: false,
        });
    }

    pub fn toplevel(&self, index: usize) -> &xdg_toplevel::XdgToplevel {
        &self.data.windows[index].xdg.as_ref().unwrap().1
    }

    pub fn set_parent(&self, index: usize, parent: usize) {
        self.toplevel(index).set_parent(Some(self.toplevel(parent)));
    }

    pub fn set_color(&mut self, index: usize, color: [u8; 3]) {
        self.data.windows[index].color = color;
    }

    pub fn set_alpha(&mut self, index: usize, alpha: u8) {
        self.data.windows[index].alpha = alpha;
    }

    /// Makes it clear and asks for the desktop behind it to be frosted, or
    /// stops asking.
    pub fn frost(&mut self, index: usize, on: bool) {
        use wayland_protocols_plasma::blur::client::org_kde_kwin_blur_manager::OrgKdeKwinBlurManager;
        let manager: OrgKdeKwinBlurManager = self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let surface = self.data.windows[index].surface.clone();
        self.data.windows[index].see_through = true;
        if on {
            manager.create(&surface, &self.qh, ()).commit();
        } else {
            manager.unset(&surface);
        }
        self.redraw(index);
    }

    /// Draws at the scale it is told, like an app that is sharp at 125 %.
    pub fn fractional(&mut self, index: usize) {
        let manager: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 =
            self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let viewporter: wp_viewporter::WpViewporter =
            self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let surface = self.data.windows[index].surface.clone();
        manager.get_fractional_scale(&surface, &self.qh, index);
        self.data.windows[index].viewport = Some(viewporter.get_viewport(&surface, &self.qh, ()));
    }

    pub fn set_own_size(&mut self, index: usize, size: (i32, i32)) {
        self.data.windows[index].own_size = size;
    }

    pub fn redraw(&mut self, index: usize) {
        self.data.draw(index, &self.qh);
        self.run();
    }

    pub fn show(&mut self, session: &mut Session, index: usize, title: &str) {
        self.data.windows[index].surface.commit();
        wait(&mut [self], || session.windows().iter().any(|window| window.title == title));
    }

    /// Commits with nothing new to show, as apps do to say hello.
    pub fn commit(&self, index: usize) {
        self.data.windows[index].surface.commit();
    }

    /// Takes the picture away, as apps do to hide a window.
    pub fn unmap(&mut self, index: usize) {
        self.data.windows[index].surface.attach(None, 0, 0);
        self.data.windows[index].surface.commit();
        self.run();
    }

    /// A panel that takes the keyboard, like a launcher.
    pub fn exclusive_panel(&mut self) -> usize {
        self.exclusive_panel_named("launcher")
    }

    pub fn exclusive_panel_named(&mut self, name: &str) -> usize {
        use zwlr_layer_surface_v1::KeyboardInteractivity;
        self.panel(name, KeyboardInteractivity::Exclusive, (500, 60), 60)
    }

    /// A panel that takes the keys only when clicked, like a dropdown terminal.
    pub fn on_demand_panel(&mut self) -> usize {
        use zwlr_layer_surface_v1::KeyboardInteractivity;
        self.panel("dropdown", KeyboardInteractivity::OnDemand, (500, 60), 60)
    }

    /// A surface on top in the middle that takes no keys, like the pill.
    pub fn pill(&mut self, name: &str, size: (u32, u32)) -> usize {
        use zwlr_layer_surface_v1::KeyboardInteractivity;
        self.panel(name, KeyboardInteractivity::None, size, 0)
    }

    /// Asks for another size of a panel, and commits.
    pub fn resize_panel(&mut self, index: usize, (w, h): (u32, u32)) {
        let window = &self.data.windows[index];
        window.layer.as_ref().unwrap().set_size(w, h);
        window.surface.commit();
        self.run();
    }

    /// Hears where the pointer comes and goes, in `pointer_enters` and
    /// `pointer_leaves`.
    pub fn watch_pointer(&mut self) {
        self.seat.get_pointer(&self.qh, ());
        self.run();
    }

    fn panel(
        &mut self,
        name: &str,
        keys: zwlr_layer_surface_v1::KeyboardInteractivity,
        (w, h): (u32, u32),
        zone: i32,
    ) -> usize {
        use zwlr_layer_surface_v1::Anchor;
        let shell: zwlr_layer_shell_v1::ZwlrLayerShellV1 =
            self.globals.bind(&self.qh, 1..=4, ()).unwrap();
        let surface = self.data.compositor.create_surface(&self.qh, ());
        let index = self.data.windows.len();
        let (kind, name) = (zwlr_layer_shell_v1::Layer::Top, name.into());
        let layer = shell.get_layer_surface(&surface, None, kind, name, &self.qh, index);
        layer.set_size(w, h);
        layer.set_anchor(Anchor::Top);
        layer.set_exclusive_zone(zone);
        layer.set_keyboard_interactivity(keys);
        surface.commit();
        self.add(surface, None, Some(layer));
        index
    }

    /// A panel in the middle of the screen over everything, taking the
    /// keys, like the shell's launcher.
    pub fn centred_panel(&mut self, name: &str, (w, h): (u32, u32)) -> usize {
        use zwlr_layer_surface_v1::KeyboardInteractivity;
        let shell: zwlr_layer_shell_v1::ZwlrLayerShellV1 =
            self.globals.bind(&self.qh, 1..=4, ()).unwrap();
        let surface = self.data.compositor.create_surface(&self.qh, ());
        let index = self.data.windows.len();
        let (kind, name) = (zwlr_layer_shell_v1::Layer::Overlay, name.into());
        let layer = shell.get_layer_surface(&surface, None, kind, name, &self.qh, index);
        layer.set_size(w, h);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        surface.commit();
        self.add(surface, None, Some(layer));
        index
    }

    /// Asks for another size for a panel, as the shell does when a row
    /// comes or goes; it draws again at that size once told.
    pub fn set_layer_size(&mut self, index: usize, (w, h): (u32, u32)) {
        let window = &self.data.windows[index];
        window.layer.as_ref().unwrap().set_size(w, h);
        window.surface.commit();
        self.run();
    }

    /// Changes how much edge a panel reserves, and commits.
    pub fn set_exclusive_zone(&mut self, index: usize, zone: i32) {
        let window = &self.data.windows[index];
        window.layer.as_ref().unwrap().set_exclusive_zone(zone);
        window.surface.commit();
        self.run();
    }

    /// The glass of a window or menu, for its regions.
    pub fn glass(&mut self, index: usize) -> JellyGlassV1 {
        let manager: JellyGlassManagerV1 = self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        manager.get_glass(&self.data.windows[index].surface, &self.qh, ())
    }

    /// A piece of glass on it at `[x, y, w, h]`, from the next commit on.
    pub fn region(&mut self, glass: &JellyGlassV1, at: [f64; 4]) -> JellyGlassRegionV1 {
        let region = glass.create_region(&self.qh, ());
        region.set_place(at[0], at[1], at[2], at[3]);
        region
    }

    pub fn has_keyboard(&self, index: usize) -> bool {
        self.data.keyboard_on.as_ref() == Some(&self.data.windows[index].surface)
    }

    /// A see-through menu of window or menu `parent`, of `size`, centred on
    /// `anchor` (x, y, w, h from the parent's corner), like a dropdown.
    pub fn popup(
        &mut self,
        parent: usize,
        anchor: (i32, i32, i32, i32),
        size: (i32, i32),
    ) -> usize {
        let surface = self.data.compositor.create_surface(&self.qh, ());
        let index = self.data.windows.len();
        let xdg = self.wm.get_xdg_surface(&surface, &self.qh, index);
        let positioner = self.wm.create_positioner(&self.qh, ());
        positioner.set_size(size.0, size.1);
        positioner.set_anchor_rect(anchor.0, anchor.1, anchor.2, anchor.3);
        let of = &self.data.windows[parent];
        let of = of.xdg.as_ref().map(|(xdg, _)| xdg).or(of.popup.as_ref().map(|(xdg, _)| xdg));
        let popup = xdg.get_popup(of, &positioner, &self.qh, ());
        positioner.destroy();
        self.add(surface, None, None);
        let window = &mut self.data.windows[index];
        (window.popup, window.own_size, window.see_through) = (Some((xdg, popup)), size, true);
        window.surface.commit();
        self.run();
        index
    }

    pub fn close(&mut self, index: usize) {
        let window = &self.data.windows[index];
        if let Some((xdg, popup)) = &window.popup {
            popup.destroy();
            xdg.destroy();
        }
        if let Some((xdg, toplevel)) = &window.xdg {
            toplevel.destroy();
            xdg.destroy();
        }
        if let Some(layer) = &window.layer {
            layer.destroy();
        }
        window.surface.destroy();
        self.run();
    }

    pub fn copy(&mut self, text: &str) {
        let manager: wl_data_device_manager::WlDataDeviceManager =
            self.globals.bind(&self.qh, 1..=3, ()).unwrap();
        let source = manager.create_data_source(&self.qh, ());
        source.offer("text/plain".into());
        self.data.copied = text.into();
        self.device.set_selection(Some(&source), self.data.serial);
        self.run();
    }

    /// Takes back what it copied, as browsers do just before the next copy.
    pub fn uncopy(&mut self) {
        self.device.set_selection(None, self.data.serial);
    }

    /// Drags this out of its first window; the button is down on it.
    pub fn drag(&mut self, kinds: &[&str], what: &str) {
        while !self.data.pointer_buttons.last().is_some_and(|(_, down)| *down) {
            self.run();
        }
        let manager: wl_data_device_manager::WlDataDeviceManager =
            self.globals.bind(&self.qh, 1..=3, ()).unwrap();
        let source = manager.create_data_source(&self.qh, ());
        kinds.iter().for_each(|kind| source.offer(kind.to_string()));
        source.set_actions(wl_data_device_manager::DndAction::Copy);
        self.data.copied = what.into();
        let from = self.data.windows[0].surface.clone();
        self.device.start_drag(Some(&source), &from, None, self.data.pressed);
        self.run();
    }

    /// Asks for the clipboard. Read the result once the other app has run.
    pub fn paste(&mut self) -> Option<File> {
        self.paste_as("text/plain")
    }

    pub fn paste_as(&mut self, kind: &str) -> Option<File> {
        let offer = self.data.selection.clone()?;
        let (read, write) = std::io::pipe().unwrap();
        offer.receive(kind.into(), write.as_fd());
        self.run();
        Some(File::from(OwnedFd::from(read)))
    }

    /// The same with a pipe that does not wait.
    pub fn paste_slowly(&mut self, kind: &str) -> Option<File> {
        use smithay::reexports::rustix::fs::{OFlags, fcntl_setfl};
        let offer = self.data.selection.clone()?;
        let (read, write) = std::io::pipe().unwrap();
        fcntl_setfl(&write, OFlags::NONBLOCK).unwrap();
        smithay::reexports::rustix::pipe::fcntl_setpipe_size(&write, 4096).unwrap();
        offer.receive(kind.into(), write.as_fd());
        self.run();
        Some(File::from(OwnedFd::from(read)))
    }

    /// Gets a token to bring a window to the front, with or without pointing
    /// at something the user did.
    pub fn token(&mut self, with_input: bool) -> String {
        let activation: xdg_activation_v1::XdgActivationV1 =
            self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let token = activation.get_activation_token(&self.qh, ());
        if with_input {
            token.set_serial(self.data.serial, &self.seat);
        }
        token.commit();
        self.queue.roundtrip(&mut self.data).unwrap();
        self.data.token.take().unwrap()
    }

    pub fn activate(&mut self, index: usize, token: String) {
        let activation: xdg_activation_v1::XdgActivationV1 =
            self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        activation.activate(token, &self.data.windows[index].surface);
        self.run();
    }

    /// Takes all shortcuts, like a virtual machine does.
    pub fn inhibit(&mut self, index: usize) {
        use zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1;
        let manager: ZwpKeyboardShortcutsInhibitManagerV1 =
            self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        manager.inhibit_shortcuts(&self.data.windows[index].surface, &self.seat, &self.qh, ());
        self.run();
    }

    /// Keeps the screens on, like a film does.
    pub fn keep_awake(&mut self, index: usize) -> zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1 {
        let manager: zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1 =
            self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let held = manager.create_inhibitor(&self.data.windows[index].surface, &self.qh, ());
        self.run();
        held
    }

    /// Asks for a named pointer, once it was watched and is over a window.
    pub fn point_as(&mut self, shape: wp_cursor_shape_device_v1::Shape) {
        let manager: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1 =
            self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let pointer = self.seat.get_pointer(&self.qh, ());
        manager.get_pointer(&pointer, &self.qh, ()).set_shape(self.data.pointer_entered, shape);
        self.run();
    }

    /// Holds the pointer in place, like a game does.
    pub fn lock_pointer(&mut self, index: usize) {
        use zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1};
        let constraints: ZwpPointerConstraintsV1 = self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let (surface, pointer) =
            (&self.data.windows[index].surface, self.seat.get_pointer(&self.qh, ()));
        constraints.lock_pointer(surface, &pointer, None, Lifetime::Persistent, &self.qh, ());
        self.run();
    }

    pub fn watch_screen(&mut self) -> Watcher {
        self.watch(ext_image_copy_capture_manager_v1::Options::empty())
    }

    /// The same with the pointer drawn in.
    pub fn watch_screen_and_pointer(&mut self) -> Watcher {
        self.watch(ext_image_copy_capture_manager_v1::Options::PaintCursors)
    }

    fn watch(&mut self, options: ext_image_copy_capture_manager_v1::Options) -> Watcher {
        use ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1;
        use ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1;
        let output: wl_output::WlOutput = self.globals.bind(&self.qh, 1..=4, ()).unwrap();
        let sources: ExtOutputImageCaptureSourceManagerV1 =
            self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let manager: ExtImageCopyCaptureManagerV1 = self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let source = sources.create_source(&output, &self.qh, ());
        let session = manager.create_session(&source, options, &self.qh, ());
        self.queue.roundtrip(&mut self.data).unwrap();
        let path = self.data.dir.join("watched");
        let file =
            File::options().read(true).write(true).create(true).truncate(true).open(path).unwrap();
        Watcher { session, file }
    }

    /// Asks for the next picture. It comes once the screen has changed.
    pub fn want_picture(&mut self, watcher: &Watcher) {
        let (w, h) = (self.data.shot_size.0 as i32, self.data.shot_size.1 as i32);
        watcher.file.set_len((w * h * 4) as u64).unwrap();
        let pool = self.data.shm.create_pool(watcher.file.as_fd(), w * h * 4, &self.qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xbgr8888, &self.qh, ());
        pool.destroy();
        self.want_picture_in(watcher, &buffer);
    }

    /// The same without a copy through the processor, like real programs do.
    pub fn want_gpu_picture(&mut self, watcher: &Watcher) -> BufferObject<()> {
        let (w, h) = self.data.shot_size;
        let (device, modifiers) = &self.data.shot_gpu;
        let path = format!("/dev/dri/renderD{}", smithay::reexports::rustix::fs::minor(*device));
        let gpu = File::options().read(true).write(true).open(path).unwrap();
        let gpu = smithay::reexports::gbm::Device::new(gpu).unwrap();
        let modifiers = modifiers.iter().map(|modifier| Modifier::from(*modifier));
        let (format, flags) = (Fourcc::Xrgb8888, BufferObjectFlags::RENDERING);
        let made =
            gpu.create_buffer_object_with_modifiers2::<()>(w, h, format, modifiers, flags).unwrap();
        let dmabuf: zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1 =
            self.globals.bind(&self.qh, 3..=3, ()).unwrap();
        let params = dmabuf.create_params(&self.qh, ());
        let modifier = u64::from(made.modifier());
        let (high, low) = ((modifier >> 32) as u32, modifier as u32);
        for plane in 0..made.plane_count() as i32 {
            let fd = made.fd_for_plane(plane).unwrap();
            let (offset, stride) = (made.offset(plane), made.stride_for_plane(plane));
            params.add(fd.as_fd(), plane as u32, offset, stride, high, low);
        }
        let none = zwp_linux_buffer_params_v1::Flags::empty();
        let buffer = params.create_immed(w as i32, h as i32, format as u32, none, &self.qh, ());
        self.want_picture_in(watcher, &buffer);
        made
    }

    fn want_picture_in(&mut self, watcher: &Watcher, buffer: &wl_buffer::WlBuffer) {
        let (w, h) = (self.data.shot_size.0 as i32, self.data.shot_size.1 as i32);
        self.data.shot = None;
        let frame = watcher.session.create_frame(&self.qh, ());
        frame.attach_buffer(buffer);
        frame.damage_buffer(0, 0, w, h);
        frame.capture();
        self.run();
    }

    pub fn picture(&self, watcher: &Watcher) -> Picture {
        let mut file = &watcher.file;
        std::io::Seek::rewind(&mut file).unwrap();
        let mut pixels = Vec::new();
        file.read_to_end(&mut pixels).unwrap();
        Picture { w: self.data.shot_size.0 as i32, pixels }
    }

    /// A keyboard for a program. Without a keymap it uses that of the user.
    pub fn virtual_keyboard(
        &mut self,
        keymap: Option<&str>,
    ) -> zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 {
        let manager: zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 =
            self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let keyboard = manager.create_virtual_keyboard(&self.seat, &self.qh, ());
        let path = self.data.dir.join("keymap");
        let text = format!("{}\0", keymap.unwrap_or_default());
        std::fs::write(&path, &text).unwrap();
        let file = File::open(path).unwrap();
        keyboard.keymap(u32::from(keymap.is_some()), file.as_fd(), text.len() as u32);
        self.run();
        keyboard
    }

    /// Reads all keys first, like an input method does.
    pub fn read_keys(&mut self) {
        let manager: zwp_input_method_manager_v2::ZwpInputMethodManagerV2 =
            self.globals.bind(&self.qh, 1..=1, ()).unwrap();
        let method = manager.get_input_method(&self.seat, &self.qh, ());
        method.grab_keyboard(&self.qh, ());
        self.queue.roundtrip(&mut self.data).unwrap();
    }

    /// Asks for a monitor it was told about at the start.
    pub fn bind_last_output(&self) {
        let outputs = self.globals.contents().clone_list();
        let output = outputs.iter().rfind(|global| global.interface == "wl_output").unwrap();
        let registry = self.globals.registry();
        registry.bind::<wl_output::WlOutput, _, _>(
            output.name,
            output.version.min(4),
            &self.qh,
            (),
        );
    }

    pub fn connected(&mut self) -> bool {
        self.queue.roundtrip(&mut self.data).is_ok()
    }

    pub fn run(&mut self) {
        self.queue.dispatch_pending(&mut self.data).unwrap();
        self.conn.flush().unwrap();
        if let Some(guard) = self.conn.prepare_read() {
            let _ = guard.read();
        }
        self.queue.dispatch_pending(&mut self.data).unwrap();
        self.conn.flush().unwrap();
    }
}

impl Data {
    fn draw(&mut self, index: usize, qh: &QueueHandle<Data>) {
        let window = &mut self.windows[index];
        let pick = |asked, own| if asked > 0 { asked } else { own };
        let (w, h) =
            (pick(window.asked.0, window.own_size.0), pick(window.asked.1, window.own_size.1));
        let (w, h) = match (&window.viewport, window.preferred) {
            (Some(viewport), scale) if scale > 0 => {
                viewport.set_destination(w, h);
                let at = |v: i32| (f64::from(v) * f64::from(scale) / 120.0).round() as i32;
                (at(w), at(h))
            }
            _ => (w, h),
        };
        // Shared memory holds colors already multiplied by their alpha.
        let a = window.alpha;
        let [r, g, b] = window.color.map(|c| (u16::from(c) * u16::from(a) / 255) as u8);
        let path = self.dir.join("buffer");
        let mut file =
            File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let pixel = if window.see_through { [0; 4] } else { [b, g, r, a] };
        file.write_all(&pixel.repeat((w * h) as usize)).unwrap();
        let pool = self.shm.create_pool(file.as_fd(), w * h * 4, qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, ());
        pool.destroy();
        window.surface.attach(Some(&buffer), 0, 0);
        window.surface.damage_buffer(0, 0, w, h);
        window.surface.frame(qh, index);
        window.surface.commit();
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, usize> for Data {
    fn event(
        data: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            data.windows[*index].preferred = scale;
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, usize> for Data {
    fn event(
        data: &mut Self,
        xdg: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        index: &usize,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
            data.windows[*index].configures += 1;
            data.draw(*index, qh);
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, usize> for Data {
    fn event(
        data: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, states } => {
                data.windows[*index].asked = (width, height);
                let suspended = u32::from(xdg_toplevel::State::Suspended).to_ne_bytes();
                data.windows[*index].suspended = states.as_chunks::<4>().0.contains(&suspended);
            }
            xdg_toplevel::Event::Close => data.windows[*index].close_asked = true,
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, usize> for Data {
    fn event(
        data: &mut Self,
        layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        index: &usize,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                data.windows[*index].asked = (width as i32, height as i32);
                data.draw(*index, qh);
            }
            zwlr_layer_surface_v1::Event::Closed => data.windows[*index].close_asked = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Data {
    fn event(
        data: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter { serial, .. } => {
                data.pointer_enters += 1;
                data.pointer_entered = serial;
            }
            wl_pointer::Event::Leave { .. } => data.pointer_leaves += 1,
            wl_pointer::Event::Motion { .. } => data.pointer_moves += 1,
            wl_pointer::Event::Button { button, state, serial, .. } => {
                data.pressed = serial;
                let pressed = state == WEnum::Value(wl_pointer::ButtonState::Pressed);
                data.pointer_buttons.push((button, pressed));
            }
            wl_pointer::Event::Axis { .. } => data.pointer_scrolls += 1,
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, usize> for Data {
    fn event(
        data: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        index: &usize,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        data.windows[*index].frames += 1;
        if data.windows[*index].animate {
            data.draw(*index, qh);
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Data {
    fn event(
        data: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { serial, surface, .. } => {
                data.keyboard_on = Some(surface);
                data.serial = serial;
            }
            wl_keyboard::Event::Keymap { .. } => data.keymaps += 1,
            wl_keyboard::Event::Leave { .. } => data.keyboard_on = None,
            wl_keyboard::Event::Key { serial, key, state, .. } => {
                data.serial = serial;
                let pressed = state == WEnum::Value(wl_keyboard::KeyState::Pressed);
                data.keys.push((key, pressed));
            }
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                data.modifiers.push(mods_depressed);
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2, ()> for Data {
    fn event(
        data: &mut Self,
        _: &zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_input_method_keyboard_grab_v2::Event::Key { key, state, .. } = event {
            data.helped.push((key, state == WEnum::Value(wl_keyboard::KeyState::Pressed)));
        }
    }
}

impl Dispatch<ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1, ()> for Data {
    fn event(
        data: &mut Self,
        _: &ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        let numbers = |bytes: Vec<u8>| {
            let (parts, _) = bytes.as_chunks();
            parts.iter().map(|part| u64::from_ne_bytes(*part)).collect::<Vec<_>>()
        };
        match event {
            Event::BufferSize { width, height } => data.shot_size = (width, height),
            Event::DmabufDevice { device } => data.shot_gpu.0 = numbers(device)[0],
            Event::DmabufFormat { format, modifiers } if format == Fourcc::Xrgb8888 as u32 => {
                data.shot_gpu.1 = numbers(modifiers);
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1, ()> for Data {
    fn event(
        data: &mut Self,
        frame: &ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => data.shot = Some(true),
            ext_image_copy_capture_frame_v1::Event::Failed { .. } => data.shot = Some(false),
            _ => return,
        }
        frame.destroy();
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Data {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for Data {
    fn event(
        data: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => data.offers.push(id),
            wl_data_device::Event::Selection { id } => data.selection = id,
            _ => {}
        }
    }

    event_created_child!(Data, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

impl Dispatch<wl_data_source::WlDataSource, ()> for Data {
    fn event(
        data: &mut Self,
        _: &wl_data_source::WlDataSource,
        event: wl_data_source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_source::Event::Send { fd, .. } = event {
            File::from(fd).write_all(data.copied.as_bytes()).unwrap();
        }
    }
}

impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, ()> for Data {
    fn event(
        data: &mut Self,
        _: &xdg_activation_token_v1::XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            data.token = Some(token);
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for Data {
    fn event(
        _: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Data {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Data: ext_image_capture_source_v1::ExtImageCaptureSourceV1);
delegate_noop!(Data: xdg_positioner::XdgPositioner);
delegate_noop!(Data: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(Data: wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
impl Dispatch<JellyGlassV1, ()> for Data {
    fn event(
        data: &mut Self,
        _: &JellyGlassV1,
        event: jelly_glass_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let jelly_glass_v1::Event::RegionAt { x, y } = event;
        data.region_at = Some([x, y]);
    }
}

delegate_noop!(Data: JellyGlassRegionV1);

impl Dispatch<JellyGlassManagerV1, ()> for Data {
    fn event(
        data: &mut Self,
        _: &JellyGlassManagerV1,
        event: jelly_glass_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let jelly_glass_manager_v1::Event::Drawn { glass } = event;
        data.glass_drawn = Some(glass);
    }
}

delegate_noop!(Data: ignore xdg_popup::XdgPopup);
delegate_noop!(Data: wayland_protocols_plasma::blur::client::org_kde_kwin_blur_manager::OrgKdeKwinBlurManager);
delegate_noop!(Data: wayland_protocols_plasma::blur::client::org_kde_kwin_blur::OrgKdeKwinBlur);
delegate_noop!(Data: ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1);
delegate_noop!(Data: ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(Data: ignore zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1);
delegate_noop!(Data: ignore zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1);
delegate_noop!(Data: zwp_input_method_manager_v2::ZwpInputMethodManagerV2);
delegate_noop!(Data: ignore zwp_input_method_v2::ZwpInputMethodV2);
delegate_noop!(Data: zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1);
delegate_noop!(Data: zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1);
delegate_noop!(Data: wl_compositor::WlCompositor);
delegate_noop!(Data: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(Data: wp_viewporter::WpViewporter);
delegate_noop!(Data: wp_viewport::WpViewport);
delegate_noop!(Data: wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(Data: wl_shm_pool::WlShmPool);
delegate_noop!(Data: xdg_activation_v1::XdgActivationV1);
delegate_noop!(Data: zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(Data: ignore wl_data_offer::WlDataOffer);
delegate_noop!(Data: ignore wl_seat::WlSeat);
delegate_noop!(Data: ignore wl_shm::WlShm);
delegate_noop!(Data: ignore wl_output::WlOutput);
delegate_noop!(Data: zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(Data: zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1);
delegate_noop!(Data: zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1);
delegate_noop!(Data: zwp_pointer_constraints_v1::ZwpPointerConstraintsV1);

impl Dispatch<wl_surface::WlSurface, ()> for Data {
    fn event(
        data: &mut Self,
        _: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_surface::Event::Enter { .. } => data.entered += 1,
            wl_surface::Event::Leave { .. } => data.entered -= 1,
            _ => {}
        }
    }
}

impl Dispatch<zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1, ()> for Data {
    fn event(
        data: &mut Self,
        _: &zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
        event: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        data.inhibits = matches!(event, zwp_keyboard_shortcuts_inhibitor_v1::Event::Active);
    }
}

impl Dispatch<zwp_locked_pointer_v1::ZwpLockedPointerV1, ()> for Data {
    fn event(
        data: &mut Self,
        _: &zwp_locked_pointer_v1::ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        data.locked = matches!(event, zwp_locked_pointer_v1::Event::Locked);
    }
}

/// Reads all of a pipe without waiting forever.
pub fn read_all(apps: &mut [&mut App], mut file: File) -> String {
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        file.read_to_string(&mut text).map(|_| text)
    });
    wait(apps, || reader.is_finished());
    reader.join().unwrap().unwrap()
}
