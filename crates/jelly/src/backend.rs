//! Where pictures go: a real display, a window, or nowhere.

use std::collections::HashMap;

use jelly_core::{config::Touchpad, desktop::OutputId};
use smithay::{
    backend::{
        allocator::Fourcc,
        drm::DrmNode,
        renderer::{
            Bind, Offscreen,
            damage::OutputDamageTracker,
            element::RenderElementStates,
            gles::{GlesRenderer, GlesTexture},
        },
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    desktop::utils::OutputPresentationFeedback,
    input::keyboard::LedState,
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::EventLoop,
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind,
    },
    utils::{Physical, Size, Transform},
    wayland::presentation::Refresh,
};

use crate::{
    paint::Scene,
    render::{BACKGROUND, refresh_time},
    state::{Jelly, Screen},
    tty::Tty,
};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

pub enum Drawn {
    /// Handed to the display, which reports when it shows.
    OnItsWay,
    /// Visible now.
    Shown,
    /// Nothing had changed.
    Same,
    /// Not shown, and other monitors may have gone dark as well. Draw all
    /// of them again.
    StartOver,
    /// Another session has the display.
    Asleep,
}

pub type Feedback<'a> = &'a dyn Fn(&RenderElementStates) -> OutputPresentationFeedback;

pub enum Backend {
    /// Only while starting and while drawing.
    None,
    Headless(Box<Headless>),
    Window(Box<Nested>),
    Tty(Box<Tty>),
}

impl Backend {
    pub fn renderer(&mut self) -> Option<&mut GlesRenderer> {
        match self {
            Backend::None => None,
            Backend::Headless(headless) => Some(&mut headless.renderer),
            Backend::Window(window) => Some(window.backend.renderer()),
            Backend::Tty(tty) => Some(&mut tty.renderer),
        }
    }

    pub fn draw(&mut self, screen: &Screen, scene: &[Scene], feedback: Feedback) -> Res<Drawn> {
        match self {
            Backend::None => Ok(Drawn::Asleep),
            Backend::Headless(headless) => headless.draw(screen, scene, feedback),
            Backend::Window(window) => window.draw(screen, scene, feedback),
            Backend::Tty(tty) => tty.draw(screen, scene, feedback),
        }
    }

    pub fn set_leds(&mut self, leds: LedState) {
        if let Backend::Tty(tty) = self {
            tty.set_leds(leds);
        }
    }

    /// Turns the monitors off until [`Backend::light_up`]. Returns whether
    /// all of them are.
    pub fn go_dark(&mut self) -> bool {
        if let Backend::Tty(tty) = self { tty.go_dark() } else { true }
    }

    pub fn light_up(&mut self) {
        if let Backend::Tty(tty) = self {
            tty.light_up();
        }
    }

    /// Drives a monitor in another mode. `old` is the one it has now.
    pub fn use_mode(&mut self, id: OutputId, mode: Mode, old: Option<Mode>) -> Res<()> {
        match self {
            Backend::None => Err("nothing to drive".into()),
            Backend::Headless(headless) => {
                // Drawn anew at the new size.
                headless.targets.remove(&id);
                Ok(())
            }
            Backend::Window(_) => Err("a window has the size it is given".into()),
            Backend::Tty(tty) => tty.use_mode(id, mode, old),
        }
    }

    /// Turns one monitor off, or on again with its next picture.
    pub fn set_on(&mut self, id: OutputId, on: bool) {
        match self {
            Backend::Headless(headless) => drop(headless.targets.remove(&id)),
            Backend::Tty(tty) => tty.set_on(id, on),
            _ => {}
        }
    }

    pub fn set_touchpad(&mut self, touchpad: &Touchpad) {
        if let Backend::Tty(tty) = self {
            tty.set_touchpad(touchpad);
        }
    }
}

/// Tells apps their picture is visible, when no display reports it.
fn shown(output: &Output, states: &RenderElementStates, feedback: Feedback) {
    let now = smithay::utils::Clock::<smithay::utils::Monotonic>::new().now();
    feedback(states).presented(now, Refresh::fixed(refresh_time(output)), 0, Kind::empty());
}

fn output(name: &str, size: Size<i32, Physical>, transform: Transform) -> Output {
    let properties = PhysicalProperties {
        size: (0, 0).into(),
        subpixel: Subpixel::Unknown,
        make: "Jelly".into(),
        model: name.into(),
        serial_number: String::new(),
    };
    let output = Output::new(name.into(), properties);
    let mode = Mode { size, refresh: 60_000 };
    output.change_current_state(Some(mode), Some(transform), None, None);
    output.set_preferred(mode);
    output
}

/// Draws into memory. For tests.
pub struct Headless {
    renderer: GlesRenderer,
    targets: HashMap<OutputId, (GlesTexture, OutputDamageTracker)>,
}

impl Headless {
    pub fn start(jelly: &mut Jelly, size: (i32, i32)) -> Res<()> {
        let node = jelly_glass::panel_render_node("/sys".as_ref()).ok_or("found no GPU")?;
        let renderer = jelly_glass::headless_renderer(&node)?;
        let headless = Headless { renderer, targets: HashMap::new() };
        jelly.backend = Backend::Headless(Box::new(headless));
        jelly.announce_buffers(DrmNode::from_path(&node).ok());
        jelly.gpu();
        jelly.prepare_drawing()?;
        Headless::plug(jelly, "test-1", size);
        Ok(())
    }

    pub fn plug(jelly: &mut Jelly, name: &str, size: (i32, i32)) {
        let output = output(name, size.into(), Transform::Normal);
        // A second way to drive it, for tests that change modes.
        output.add_mode(Mode { size: (size.0 / 2, size.1 / 2).into(), refresh: 30_000 });
        jelly.add_screen(output);
    }

    fn draw(&mut self, screen: &Screen, scene: &[Scene], feedback: Feedback) -> Res<Drawn> {
        let size = screen.output.current_mode().ok_or("the monitor has no mode")?.size;
        let age = usize::from(self.targets.contains_key(&screen.id));
        if age == 0 {
            let buffer = (size.w, size.h).into();
            let texture = self.renderer.create_buffer(Fourcc::Abgr8888, buffer)?;
            let tracker = OutputDamageTracker::from_output(&screen.output);
            self.targets.insert(screen.id, (texture, tracker));
        }
        let (texture, tracker) = self.targets.get_mut(&screen.id).expect("just added");
        let mut target = self.renderer.bind(texture)?;
        let result =
            tracker.render_output(&mut self.renderer, &mut target, age, scene, BACKGROUND)?;
        shown(&screen.output, &result.states, feedback);
        Ok(if result.damage.is_some() { Drawn::Shown } else { Drawn::Same })
    }
}

/// Runs in a window of another desktop.
pub struct Nested {
    backend: WinitGraphicsBackend<GlesRenderer>,
    tracker: OutputDamageTracker,
}

impl Nested {
    pub fn start(event_loop: &EventLoop<'static, Jelly>, jelly: &mut Jelly) -> Res<()> {
        let (backend, events) = winit::init::<GlesRenderer>()?;
        // Windows are drawn upside down.
        let output = output("window", backend.window_size(), Transform::Flipped180);
        let tracker = OutputDamageTracker::from_output(&output);
        jelly.backend = Backend::Window(Box::new(Nested { backend, tracker }));
        jelly.announce_buffers(None);
        jelly.prepare_drawing()?;
        jelly.add_screen(output.clone());
        let source =
            event_loop.handle().insert_source(events, move |event, _, jelly| match event {
                WinitEvent::Resized { size, .. } => {
                    let mode = Mode { size, refresh: 60_000 };
                    output.change_current_state(Some(mode), None, None, None);
                    jelly.arrange_screens();
                }
                WinitEvent::Input(event) => jelly.on_input(event),
                WinitEvent::Focus(false) => jelly.release_keys(),
                WinitEvent::Focus(true) | WinitEvent::Redraw => jelly.queue_redraw(),
                WinitEvent::CloseRequested => jelly.signal.stop(),
            });
        source.map_err(|error| error.error)?;
        Ok(())
    }

    fn draw(&mut self, screen: &Screen, scene: &[Scene], feedback: Feedback) -> Res<Drawn> {
        // This is for trying things out, so it simply draws everything.
        let age = 0;
        let damage = {
            let (renderer, mut target) = self.backend.bind()?;
            let result =
                self.tracker.render_output(renderer, &mut target, age, scene, BACKGROUND)?;
            shown(&screen.output, &result.states, feedback);
            result.damage.cloned()
        };
        let Some(damage) = damage else { return Ok(Drawn::Same) };
        self.backend.submit(Some(&damage))?;
        Ok(Drawn::Shown)
    }
}
