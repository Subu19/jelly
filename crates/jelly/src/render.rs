//! What is on each monitor, when it is drawn, and how long that takes.

use std::{
    collections::VecDeque,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use jelly_core::config::Look;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            element::RenderElementStates,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    desktop::{
        layer_map_for_output,
        utils::{
            OutputPresentationFeedback, send_frames_surface_tree,
            surface_presentation_feedback_flags_from_states,
        },
    },
    input::pointer::CursorImageStatus,
    output::Output,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{IsAlive, Rectangle, Transform},
};
use tracing::{info, warn};

use crate::{
    backend::{Backend, Drawn},
    paint::Scene,
    state::{Jelly, REFRESH_FALLBACK, Screen},
};

pub const BACKGROUND: [f32; 4] = [0.055, 0.06, 0.085, 1.0];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redraw {
    /// Nothing to do, nothing on its way.
    Idle,
    /// Draw at the end of this turn.
    Queued,
    /// A picture is on its way, or it is too early for the next one.
    /// `again`: something changed since.
    Waiting { again: bool },
}

#[derive(Default)]
pub struct Perf {
    pub frames: u64,
    pub missed: u64,
    cpu_ms: VecDeque<f32>,
    gpu_ms: VecDeque<f32>,
    /// The GPU does not keep up with the motion.
    slow: bool,
}

impl Perf {
    fn add(&mut self, time: Duration) {
        self.frames += 1;
        self.cpu_ms.push_back(time.as_secs_f32() * 1000.0);
        if self.cpu_ms.len() > 512 {
            self.cpu_ms.pop_front();
        }
    }

    /// Adds what the GPU took for a frame, with the time there was for it.
    fn add_gpu(&mut self, time: Duration, frame: Duration) {
        self.gpu_ms.push_back(time.as_secs_f32() * 1000.0);
        if self.gpu_ms.len() > 512 {
            self.gpu_ms.pop_front();
        }
        // One slow frame says nothing, and flickering between two kinds of
        // glass would be worse than either.
        let last: Vec<f32> = self.gpu_ms.iter().rev().take(6).copied().collect();
        let usual = share_of(last, 0.5) / (frame.as_secs_f32() * 1000.0);
        self.slow = usual > if self.slow { 0.3 } else { 0.6 };
    }

    pub fn is_slow(&self) -> bool {
        self.slow
    }

    /// The time that `share` of the last frames stayed under.
    pub fn cpu(&self, share: f32) -> f32 {
        share_of(self.cpu_ms.iter().copied().collect(), share)
    }

    pub fn gpu(&self, share: f32) -> f32 {
        share_of(self.gpu_ms.iter().copied().collect(), share)
    }
}

fn share_of(mut times: Vec<f32>, share: f32) -> f32 {
    times.sort_by(f32::total_cmp);
    let at = (times.len() as f32 * share) as usize;
    times.get(at.min(times.len().saturating_sub(1))).copied().unwrap_or_default()
}

pub fn refresh_time(output: &Output) -> Duration {
    let mode = output.current_mode().filter(|mode| mode.refresh > 0);
    mode.map_or(REFRESH_FALLBACK, |mode| Duration::from_secs_f64(1000.0 / mode.refresh as f64))
}

impl Jelly {
    pub fn queue_redraw(&mut self) {
        for screen in &mut self.screens {
            screen.redraw = match screen.redraw {
                Redraw::Waiting { .. } => Redraw::Waiting { again: true },
                _ => Redraw::Queued,
            };
        }
    }

    /// Runs at the end of every turn of the main loop.
    pub fn finish_turn(&mut self) {
        for at in 0..self.screens.len() {
            if !self.dark && self.screens[at].redraw == Redraw::Queued {
                // Once per frame, however often the mouse reports.
                self.follow_pointer();
                self.draw(at);
            }
        }
        self.tell_state();
        self.popups.cleanup();
        if let Err(error) = self.dh.flush_clients() {
            warn!("could not send to apps: {error}");
        }
    }

    fn draw(&mut self, at: usize) {
        let started = Instant::now();
        let mut backend = std::mem::replace(&mut self.backend, Backend::None);
        let Some(renderer) = backend.renderer() else {
            self.backend = backend;
            return;
        };
        let output = self.screens[at].output.clone();
        self.animate(refresh_time(&output));
        let scene = self.scene(renderer, at, true);
        let id = self.screens[at].id;
        let covered = self.lock.is_none()
            && !self.moving
            && self.stage.overview_shown() == 0.0
            && self.hides_panels(id);
        if std::mem::replace(&mut self.screens[at].covered, covered) != covered {
            self.suggest_buffers(at);
        }
        if let Some(timer) = &mut self.gpu_timer {
            timer.begin(renderer);
        }
        let feedback = |states: &RenderElementStates| self.feedback(&output, states);
        let drawn = backend.draw(&self.screens[at], &scene, &feedback);
        if let (Some(timer), Some(renderer)) = (&mut self.gpu_timer, backend.renderer()) {
            for time in timer.end(renderer) {
                self.perf.add_gpu(time, refresh_time(&output));
            }
        }
        self.backend = backend;

        let screen = &mut self.screens[at];
        screen.redraw = Redraw::Waiting { again: self.moving };
        match drawn {
            Ok(Drawn::OnItsWay) => {
                screen.flip_since = Some(Instant::now());
                self.perf.add(started.elapsed());
            }
            Ok(drawn @ (Drawn::Shown | Drawn::Same)) => {
                if matches!(drawn, Drawn::Shown) {
                    self.perf.add(started.elapsed());
                }
                self.wait_a_frame(at);
            }
            Ok(Drawn::StartOver) => {
                self.wait_a_frame(at);
                return self.queue_redraw();
            }
            // Resuming draws everything again.
            Ok(Drawn::Asleep) => {
                screen.redraw = Redraw::Idle;
                return;
            }
            Err(error) => {
                // Once is enough, it may fail at every refresh.
                if screen.failing_since.is_none() {
                    warn!("could not draw on {}: {error}", output.name());
                    screen.failing_since = Some(Instant::now());
                }
                screen.redraw = Redraw::Waiting { again: true };
                self.wait_a_frame(at);
                return;
            }
        }
        self.screens[at].failing_since = None;
        self.send_frames(&output);
    }

    /// A fullscreen app should draw to memory the display can read itself.
    fn suggest_buffers(&self, at: usize) {
        let screen = &self.screens[at];
        let (Some(usual), Some(near)) = (&self.buffers, &screen.near) else { return };
        let best = if screen.covered && self.config.display.direct { near } else { usual };
        for win in self.drawn_windows(&screen.output) {
            let output = |_: &WlSurface, _: &_| Some(screen.output.clone());
            win.window.send_dmabuf_feedback(&screen.output, output, |_, _| best);
        }
    }

    /// Whether anything may move by itself.
    pub fn animates(&self) -> bool {
        self.config.look != Look::Minimal
    }

    /// Moves everything that moves on to this moment.
    fn animate(&mut self, frame: Duration) {
        if !self.options.manual_time {
            let now = Instant::now();
            // After a rest the first picture already shows some motion. A
            // hiccup must not make things jump.
            let passed = self.last_step.replace(now).map_or(frame, |last| now - last);
            self.step(passed.min(Duration::from_millis(34)));
        }
    }

    pub fn step(&mut self, time: Duration) {
        let dt = time.as_secs_f32();
        self.moving = self.stage.step(dt) | self.keys_pane.step(dt) | self.hint_pane.step(dt);
        if let Some(lock) = &mut self.lock {
            self.moving |= lock.pane.step(dt);
        }
        for island in self.islands.values_mut() {
            self.moving |= island.step(dt);
        }
        if !self.moving {
            self.last_step = None;
        }
        let stage = &self.stage;
        self.ghosts.retain(|ghost| stage.closing().any(|id| id == ghost.id));
    }

    /// Paces drawing when no display tells us when the next frame is due.
    fn wait_a_frame(&mut self, at: usize) {
        let screen = &mut self.screens[at];
        let (id, time) = (screen.id, refresh_time(&screen.output));
        let timer = self.handle.insert_source(Timer::from_duration(time), move |_, _, jelly| {
            if let Some(screen) = jelly.screens.iter_mut().find(|screen| screen.id == id) {
                screen.timer = None;
            }
            jelly.frame_done(id);
            TimeoutAction::Drop
        });
        match timer {
            Ok(timer) => screen.timer = Some(timer),
            Err(error) => {
                warn!("could not set a timer: {error}");
                screen.redraw = Redraw::Idle;
            }
        }
    }

    /// The last picture is on screen and the next one can be drawn.
    pub fn frame_done(&mut self, id: jelly_core::desktop::OutputId) {
        let Some(screen) = self.screens.iter_mut().find(|screen| screen.id == id) else { return };
        let again = matches!(screen.redraw, Redraw::Waiting { again: true } | Redraw::Queued);
        if again
            && let Some(since) = screen.flip_since
            && since.elapsed() > refresh_time(&screen.output) * 3 / 2
        {
            self.perf.missed += 1;
        }
        screen.flip_since = None;
        screen.redraw = if again { Redraw::Queued } else { Redraw::Idle };
    }

    fn feedback(
        &self,
        output: &Output,
        states: &RenderElementStates,
    ) -> OutputPresentationFeedback {
        let mut feedback = OutputPresentationFeedback::new(output);
        let flags = |surface: &WlSurface, _: &_| {
            surface_presentation_feedback_flags_from_states(surface, None, states)
        };
        for win in self.drawn_windows(output) {
            let on = |_: &_, _: &_| Some(output.clone());
            win.window.take_presentation_feedback(&mut feedback, on, flags);
        }
        for layer in layer_map_for_output(output).layers() {
            layer.take_presentation_feedback(&mut feedback, |_, _| Some(output.clone()), flags);
        }
        feedback
    }

    fn drawn_windows(&self, output: &Output) -> impl Iterator<Item = &crate::state::Win> {
        let id = self.screens.iter().find(|s| s.output == *output).map(|s| s.id);
        let here = self.visible.iter().filter(move |(on, _)| Some(*on) == id);
        here.filter_map(|(_, window)| self.win(*window))
    }

    /// Tells visible apps that it is time for their next picture. Hidden ones
    /// hear nothing and so draw nothing.
    fn send_frames(&mut self, output: &Output) {
        let time: Duration = self.clock.now().into();
        let on = |_: &_, _: &_| Some(output.clone());
        let mut told = Vec::new();
        for win in self.drawn_windows(output) {
            win.window.send_frame(output, time, None, on);
            told.push(win.id);
        }
        for win in self.windows.iter_mut().filter(|win| told.contains(&win.id)) {
            win.frames += 1;
        }
        let seen = self.lock.is_none();
        for layer in layer_map_for_output(output).layers().filter(|_| seen) {
            layer.send_frame(output, time, None, on);
        }
        let cursor = match &self.cursor {
            CursorImageStatus::Surface(surface) => Some(surface),
            _ => None,
        };
        for surface in cursor.into_iter().chain(&self.drag_icon).filter(|s| s.alive()) {
            send_frames_surface_tree(surface, output, time, None, on);
        }
    }

    /// Saves the focused monitor as a PNG, by default among the pictures.
    pub fn save_screenshot(&mut self, path: Option<PathBuf>) {
        let current = self.desktop.current_output();
        let Some(at) = self.screens.iter().position(|s| Some(s.id) == current) else { return };
        let path = path.unwrap_or_else(|| {
            let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
            let name = format!("jelly-{}.png", now.unwrap_or_default().as_millis());
            let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
            let pictures = home.join("Pictures");
            if pictures.is_dir() { pictures.join(name) } else { home.join(name) }
        });
        let mut backend = std::mem::replace(&mut self.backend, Backend::None);
        let picture = backend.renderer().map(|renderer| {
            let scene = self.scene(renderer, at, false);
            capture(renderer, &self.screens[at], &scene)
        });
        self.backend = backend;
        match picture {
            Some(Ok((pixels, size))) => {
                // Packing the picture takes too long for the main loop.
                std::thread::spawn(move || match write_png(&path, &pixels, size) {
                    Ok(()) => info!("screenshot saved as {}", path.display()),
                    Err(error) => warn!("could not save {}: {error}", path.display()),
                });
            }
            Some(Err(error)) => warn!("could not take a screenshot: {error}"),
            None => {}
        }
    }
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn capture(
    renderer: &mut GlesRenderer,
    screen: &Screen,
    scene: &[Scene],
) -> Res<(Vec<u8>, (i32, i32))> {
    let mode = screen.output.current_mode().ok_or("the monitor has no mode")?;
    let scale = screen.output.current_scale().fractional_scale();
    let size = mode.size;
    let mut texture: GlesTexture =
        renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())?;
    let mut target = renderer.bind(&mut texture)?;
    OutputDamageTracker::new(size, scale, Transform::Normal).render_output(
        renderer,
        &mut target,
        0,
        scene,
        BACKGROUND,
    )?;
    let whole = Rectangle::from_size((size.w, size.h).into());
    let map = renderer.copy_framebuffer(&target, whole, Fourcc::Abgr8888)?;
    Ok((renderer.map_texture(&map)?.to_vec(), (size.w, size.h)))
}

/// The file appears at once, never half written.
fn write_png(path: &PathBuf, pixels: &[u8], (w, h): (i32, i32)) -> Res<()> {
    let part = path.with_extension("png.part");
    let mut encoder = png::Encoder::new(std::fs::File::create(&part)?, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header()?.write_image_data(pixels)?;
    Ok(std::fs::rename(part, path)?)
}
