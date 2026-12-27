//! What is on each monitor, when it is drawn, and how long that takes.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use jelly_core::{config::Look, desktop::OutputId};
use smithay::{
    backend::renderer::element::RenderElementStates,
    desktop::{
        layer_map_for_output,
        utils::{
            OutputPresentationFeedback, send_frames_surface_tree,
            surface_presentation_feedback_flags_from_states,
        },
    },
    input::pointer::{CursorIcon, CursorImageStatus},
    output::Output,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::IsAlive,
};
use tracing::warn;

use crate::{
    backend::{Backend, Drawn},
    state::{Jelly, REFRESH_FALLBACK},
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
    /// Full reconciliations of windows and panels.
    pub refreshes: u64,
    pub missed_moving: u64,
    pub stalls: u64,
    cpu_ms: VecDeque<f32>,
    gpu_ms: VecDeque<f32>,
    /// The GPU does not keep up with the motion.
    slow: bool,
    /// How long the GPU has kept well within its time while slow.
    calm: Duration,
    /// GPU times since the last rest: older ones judge no more.
    fresh: usize,
    /// Waiting to see whether nothing draws for [`QUIET_FOR`].
    pub resting: bool,
}

/// Above this share of the frame time the GPU is slow.
const SLOW: f32 = 0.6;
/// Below this share, for [`CALM_FOR`] without a break, it has caught up.
const CALM: f32 = 0.3;
const CALM_FOR: Duration = Duration::from_secs(2);
/// Nothing drawn for this long: the best glass comes back.
const QUIET_FOR: Duration = Duration::from_secs(1);
/// A monitor failing this long is retried once a second.
const FAILING_FOR: Duration = Duration::from_secs(5);
/// GPU time under this was a frame that drew nothing.
const DREW_NOTHING: Duration = Duration::from_micros(100);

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
        // A frame where nothing changed takes next to nothing, and would
        // pull the median down until a slow GPU looked fast.
        if time < DREW_NOTHING {
            return;
        }
        self.gpu_ms.push_back(time.as_secs_f32() * 1000.0);
        if self.gpu_ms.len() > 512 {
            self.gpu_ms.pop_front();
        }
        // One slow frame says nothing.
        self.fresh += 1;
        if self.fresh < 3 {
            return;
        }
        let last: Vec<f32> = self.gpu_ms.iter().rev().take(self.fresh.min(6)).copied().collect();
        let usual = share_of(last, 0.5) / (frame.as_secs_f32() * 1000.0);
        self.judge(usual, frame);
    }

    /// `usual`: the share of the frame time the GPU takes. The time measured
    /// depends on the glass picked, so going back to better glass waits until
    /// the GPU has been calm for a while: no flicker between two kinds.
    fn judge(&mut self, usual: f32, frame: Duration) {
        if usual > SLOW {
            (self.slow, self.calm) = (true, Duration::ZERO);
        } else if self.slow && usual < CALM {
            self.calm += frame;
            if self.calm >= CALM_FOR {
                self.rest();
            }
        } else {
            self.calm = Duration::ZERO;
        }
    }

    /// Nothing draws any more: the next frames start with the best glass.
    fn rest(&mut self) {
        (self.slow, self.calm, self.fresh) = (false, Duration::ZERO, 0);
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
        self.queue_redraw_where(|_| true);
    }

    /// Only the screens `on` picks: what changed shows on them alone.
    pub fn queue_redraw_where(&mut self, on: impl Fn(OutputId) -> bool) {
        for screen in self.screens.iter_mut().filter(|screen| on(screen.id)) {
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
        self.serve_captures();
        self.serve_casts();
        self.menu_open &= self.pointer.is_grabbed();
        self.tell_carried();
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
            && !self.screens[at].shifting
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

        if matches!(drawn, Ok(Drawn::OnItsWay | Drawn::Shown)) {
            self.mark_captures(&output);
        }
        let screen = &mut self.screens[at];
        // Motion on another monitor is no reason to draw this one again.
        screen.redraw = Redraw::Waiting { again: screen.moving };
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
                // Failing for a while: try once a second, not every refresh.
                let long = screen.failing_since.is_some_and(|at| at.elapsed() > FAILING_FOR);
                screen.redraw = Redraw::Waiting { again: true };
                match long {
                    true => self.wait_for(at, Duration::from_secs(1)),
                    false => self.wait_a_frame(at),
                }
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
        // Before the step, so a popup that just came moves from this frame.
        self.track_popovers();
        self.follow_parts();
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
        let stage = self.stage.step(dt);
        // A window gone back into its island: the island takes the drop in.
        for output in self.stage.landed() {
            if let Some(island) = self.islands.get_mut(&output) {
                island.take_in();
            }
        }
        // The panes are only drawn on the monitor with focus.
        let mut panes = self.keys_pane.step(dt) | self.hint_pane.step(dt);
        if let Some(lock) = &mut self.lock {
            panes |= lock.pane.step(dt);
        }
        let (mut islands, mut landed) = (Vec::new(), false);
        let hid: Vec<_> =
            self.islands.keys().filter(|id| self.hides_panels(**id)).copied().collect();
        for (id, island) in &mut self.islands {
            // The shell's windows growing out of the island or going back:
            // their glass is the island's, and one going back follows it.
            let (body, low) = (island.body_now(), island.low());
            let area = self.desktop.areas(*id).map(|(area, _)| area);
            let area = area.map(|a| jelly_core::geom::Rect {
                x: a.x as f32,
                y: a.y as f32,
                w: a.w as f32,
                h: a.h as f32,
            });
            island.windows = match area {
                Some(area) => self.stage.sprouting(*id, area, body),
                None => Vec::new(),
            };
            let moves = island.step(dt, hid.contains(id));
            // Back on the bar or gone down: the pill takes clicks or not.
            let lands = low != island.low();
            if moves || lands {
                islands.push(*id);
            }
            landed |= lands;
        }
        if landed {
            self.place_islands();
        }
        let popped = self.step_popovers(dt);
        // Jelly's pointer trails the hotspot, on the monitor it is on.
        let at = self.pointer.current_location();
        let shown = self.droplet_shown();
        let calm = !shown || !self.animates() || jelly_core::spring::reduced();
        let icon = match self.cursor {
            CursorImageStatus::Named(icon) => icon,
            _ => CursorIcon::Default,
        };
        let to = [at.x as f32, at.y as f32];
        let pointer = self.cursors.droplet.step(to, icon, calm, dt);
        // cost: a busy pointer's spinner turns every frame, only while it
        // is shown; it stops with the busy cursor, or when hidden or covered.
        let pointer = pointer || !calm && self.cursors.droplet.spins();
        let current = self.desktop.current_output();
        for screen in &mut self.screens {
            let id = screen.id;
            let others =
                panes && current == Some(id) || islands.contains(&id) || popped.contains(&id);
            let here = pointer && screen.area().to_f64().contains(at);
            screen.moving = self.stage.moving_on(id) || others || here;
            screen.shifting = self.stage.shifting_on(id) || others;
            // It may have started while another monitor was drawn.
            if screen.moving && screen.redraw == Redraw::Idle {
                screen.redraw = Redraw::Queued;
            }
        }
        self.moving = stage || panes || !islands.is_empty() || !popped.is_empty() || pointer;
        if !self.moving {
            self.last_step = None;
        }
        let stage = &self.stage;
        self.ghosts.retain(|ghost| stage.closing().any(|id| id == ghost.id));
    }

    /// Paces drawing when no display tells us when the next frame is due.
    fn wait_a_frame(&mut self, at: usize) {
        let time = refresh_time(&self.screens[at].output);
        self.wait_for(at, time);
    }

    // cost: no display event comes for a monitor that cannot draw or a
    // backend without vblank; one wake per refresh, or per second while
    // a monitor keeps failing, and only while something is queued.
    fn wait_for(&mut self, at: usize, time: Duration) {
        let screen = &mut self.screens[at];
        let id = screen.id;
        // cost: said above `wait_for`.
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
        let moving = self.moving;
        let Some(screen) = self.screens.iter_mut().find(|screen| screen.id == id) else { return };
        let again = matches!(screen.redraw, Redraw::Waiting { again: true } | Redraw::Queued);
        if again
            && let Some(since) = screen.flip_since
            && since.elapsed() > refresh_time(&screen.output) * 3 / 2
        {
            self.perf.missed += 1;
            self.perf.missed_moving += u64::from(moving);
        }
        screen.flip_since = None;
        screen.redraw = if again { Redraw::Queued } else { Redraw::Idle };
        self.rest_if_quiet();
    }

    /// Once nothing draws at all, one more picture with the best glass; while
    /// something behind the glass still does (a video), the GPU's time keeps
    /// judging it.
    fn rest_if_quiet(&mut self) {
        let idle = self.screens.iter().all(|screen| screen.redraw == Redraw::Idle);
        if !idle || self.perf.resting || !self.perf.is_slow() {
            return;
        }
        let drawn = self.perf.frames;
        // cost: nobody says that nothing will be drawn; one wake, only after
        // a slow GPU came to rest, and one a second while it draws on slowly.
        let timer =
            self.handle.insert_source(Timer::from_duration(QUIET_FOR), move |_, _, jelly| {
                jelly.perf.resting = false;
                if jelly.perf.frames != drawn {
                    jelly.rest_if_quiet();
                } else if jelly.perf.is_slow() && !jelly.dark {
                    jelly.perf.rest();
                    jelly.queue_redraw();
                }
                TimeoutAction::Drop
            });
        self.perf.resting = timer.is_ok();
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
        let id = self.screens.iter().find(|s| s.output == *output).map(|s| s.id);
        let (top, below) = (self.unlit.iter())
            .find(|(on, ..)| Some(*on) == id)
            .map_or((false, false), |&(_, top, below)| (top, below));
        // Only the layers the last scene drew: under a fullscreen window the
        // bar and panels wait, as hidden windows do.
        let drawn = |layer: &&smithay::desktop::LayerSurface| match layer.layer() {
            smithay::wayland::shell::wlr_layer::Layer::Overlay => true,
            smithay::wayland::shell::wlr_layer::Layer::Top => !top,
            _ => !below,
        };
        for layer in layer_map_for_output(output).layers().filter(|_| seen).filter(drawn) {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(5);
    /// Frames in [`CALM_FOR`].
    const HOLD: usize = (CALM_FOR.as_millis() / FRAME.as_millis()) as usize;

    fn feed(perf: &mut Perf, usual: f32, frames: usize) {
        (0..frames).for_each(|_| perf.judge(usual, FRAME));
    }

    #[test]
    fn frames_that_drew_nothing_do_not_hide_a_slow_gpu() {
        let mut perf = Perf::default();
        let frame = Duration::from_millis(16);
        for _ in 0..3 {
            perf.add_gpu(Duration::from_millis(12), frame);
            perf.add_gpu(Duration::from_micros(5), frame);
            perf.add_gpu(Duration::from_micros(5), frame);
        }
        assert!(perf.is_slow());
        assert!(perf.gpu(0.5) > 10.0);
    }

    #[test]
    fn trips_when_the_gpu_is_late() {
        let mut perf = Perf::default();
        feed(&mut perf, 0.5, 1000);
        assert!(!perf.is_slow());
        feed(&mut perf, 0.7, 1);
        assert!(perf.is_slow());
    }

    #[test]
    fn a_brief_dip_does_not_clear_it() {
        let mut perf = Perf::default();
        feed(&mut perf, 0.7, 1);
        feed(&mut perf, 0.1, HOLD - 1);
        feed(&mut perf, 0.4, 1);
        feed(&mut perf, 0.1, HOLD - 1);
        assert!(perf.is_slow(), "the calm has to last without a break");
    }

    #[test]
    fn clears_after_calm_for_the_hold() {
        let mut perf = Perf::default();
        feed(&mut perf, 0.7, 1);
        feed(&mut perf, 0.1, HOLD - 1);
        assert!(perf.is_slow());
        feed(&mut perf, 0.1, 1);
        assert!(!perf.is_slow());
    }

    #[test]
    fn clears_at_once_when_motion_ends() {
        let mut perf = Perf::default();
        feed(&mut perf, 0.7, 1);
        perf.rest();
        assert!(!perf.is_slow());
    }

    #[test]
    fn slow_frames_before_a_rest_judge_no_more() {
        let mut perf = Perf::default();
        let frame = Duration::from_millis(16);
        (0..6).for_each(|_| perf.add_gpu(Duration::from_millis(14), frame));
        assert!(perf.is_slow());
        perf.rest();
        // The one picture with the best glass, itself slow.
        perf.add_gpu(Duration::from_millis(14), frame);
        assert!(!perf.is_slow(), "one says nothing");
    }

    #[test]
    fn never_flickers() {
        let mut perf = Perf::default();
        let mut flips = 0;
        let mut was = perf.is_slow();
        for at in 0..HOLD * 10 {
            perf.judge(if at % 2 == 0 { 0.9 } else { 0.05 }, FRAME);
            flips += usize::from(perf.is_slow() != was);
            was = perf.is_slow();
        }
        assert_eq!(flips, 1, "it trips once and stays");
        // Late now and then, calm long enough in between: better glass comes
        // back, but never sooner than a hold after it went.
        let mut perf = Perf::default();
        let (mut tripped, mut cleared) = (Vec::new(), Vec::new());
        for at in 0..HOLD * 10 {
            let was = perf.is_slow();
            perf.judge(if at % (HOLD * 3 / 2) == 0 { 0.9 } else { 0.05 }, FRAME);
            match (was, perf.is_slow()) {
                (false, true) => tripped.push(at),
                (true, false) => cleared.push(at),
                _ => {}
            }
        }
        assert!(cleared.len() >= 5, "it recovers: {cleared:?}");
        for (trip, clear) in tripped.iter().zip(&cleared) {
            assert!(clear - trip >= HOLD, "{tripped:?} {cleared:?}");
        }
    }
}
