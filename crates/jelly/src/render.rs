//! What is on each monitor, when it is drawn, and how long that takes.

use std::{
    collections::VecDeque,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use jelly_core::{
    desktop::{Action, Role},
    geom::IRect,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            element::{
                Id, Kind, RenderElementStates,
                memory::MemoryRenderBufferRenderElement,
                render_elements,
                solid::SolidColorRenderElement,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
                utils::CropRenderElement,
            },
            gles::{GlesRenderer, GlesTexture},
            utils::CommitCounter,
        },
    },
    desktop::{
        PopupManager, layer_map_for_output,
        utils::{
            OutputPresentationFeedback, send_frames_surface_tree,
            surface_presentation_feedback_flags_from_states,
        },
    },
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::Output,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{IsAlive, Logical, Physical, Point, Rectangle, Size, Transform},
    wayland::{compositor::with_states, shell::wlr_layer::Layer},
};
use tracing::{info, warn};

use crate::{
    backend::{Backend, Drawn},
    label::Labels,
    state::{Jelly, KeyList, REFRESH_FALLBACK, Screen, area},
};

render_elements! {
    pub Scene<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Cut=CropRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    Picture=MemoryRenderBufferRenderElement<GlesRenderer>,
    Plain=SolidColorRenderElement,
}

pub const BACKGROUND: [f32; 4] = [0.055, 0.06, 0.085, 1.0];
const STRIP: [f32; 4] = [0.13, 0.14, 0.19, 1.0];
const RIM: [f32; 4] = [0.62, 0.72, 0.95, 1.0];
const RIM_URGENT: [f32; 4] = [0.95, 0.65, 0.2, 1.0];
const TEXT: [u8; 3] = [215, 220, 232];
const QUIET: [u8; 3] = [150, 157, 175];
const RIM_WIDTH: i32 = 2;
/// The list of keys: size of the text and height of a row.
const KEY_TEXT: f32 = 15.0;
const KEY_ROW: i32 = 28;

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
}

impl Perf {
    fn add(&mut self, time: Duration) {
        self.frames += 1;
        self.cpu_ms.push_back(time.as_secs_f32() * 1000.0);
        if self.cpu_ms.len() > 512 {
            self.cpu_ms.pop_front();
        }
    }

    /// The time that `share` of the last frames stayed under.
    pub fn cpu(&self, share: f32) -> f32 {
        let mut times: Vec<f32> = self.cpu_ms.iter().copied().collect();
        times.sort_by(f32::total_cmp);
        let at = (times.len() as f32 * share) as usize;
        times.get(at.min(times.len().saturating_sub(1))).copied().unwrap_or_default()
    }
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
            if self.screens[at].redraw == Redraw::Queued {
                self.draw(at);
            }
        }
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
        let scene = self.scene(renderer, at, true);
        let output = self.screens[at].output.clone();
        let feedback = |states: &RenderElementStates| self.feedback(&output, states);
        let drawn = backend.draw(&self.screens[at], &scene, &feedback);
        self.backend = backend;

        let screen = &mut self.screens[at];
        screen.redraw = Redraw::Waiting { again: false };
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
        let drawn =
            move |p: &&jelly_core::desktop::Placement| Some(p.output) == id && p.drawn_in_full();
        self.placements.iter().filter(drawn).filter_map(|place| self.win(place.window))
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
        for layer in layer_map_for_output(output).layers() {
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

    /// Everything on a monitor, front to back. [`Jelly::under`] has the same
    /// order.
    fn scene(&mut self, renderer: &mut GlesRenderer, at: usize, cursor: bool) -> Vec<Scene> {
        let mut scene = Vec::new();
        let screen = &self.screens[at];
        let (id, output) = (screen.id, screen.output.clone());
        let (screen_area, scale) = (screen.area(), output.current_scale().fractional_scale());
        let corner = screen_area.loc;
        if cursor {
            self.add_cursor(&mut scene, renderer, corner, scale);
        }
        let physical = |at: Point<i32, Logical>| (at - corner).to_physical_precise_round(scale);
        let surface = |renderer: &mut GlesRenderer, surface: &WlSurface, at| {
            let at: Point<i32, Physical> = physical(at);
            render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<_>>(
                renderer,
                surface,
                at,
                scale,
                1.0,
                Kind::Unspecified,
            )
        };
        let popups = |renderer: &mut GlesRenderer, scene: &mut Vec<Scene>, root: &WlSurface, at| {
            for (popup, offset) in PopupManager::popups_for_surface(root) {
                let at: Point<i32, Logical> = at + offset - popup.geometry().loc;
                scene
                    .extend(surface(renderer, popup.wl_surface(), at).into_iter().map(Scene::from));
            }
        };
        let layers = |renderer: &mut GlesRenderer, scene: &mut Vec<Scene>, kind| {
            let map = layer_map_for_output(&output);
            for layer in map.layers_on(kind).rev() {
                let Some(place) = map.layer_geometry(layer) else { continue };
                let at = corner + place.loc;
                popups(renderer, scene, layer.wl_surface(), at);
                let layer = surface(renderer, layer.wl_surface(), at);
                scene.extend(layer.into_iter().map(Scene::from));
            }
        };
        let plain = |id: &Id, version: usize, rect: IRect, color: [f32; 4]| {
            let mut rect = area(rect);
            rect.loc -= corner;
            let rect = rect.to_physical_precise_round(scale);
            Scene::from(SolidColorRenderElement::new(
                id.clone(),
                rect,
                CommitCounter::from(version),
                color,
                Kind::Unspecified,
            ))
        };

        let places: Vec<_> =
            self.placements.iter().rev().filter(|p| p.output == id).copied().collect();
        let current = self.desktop.current_output() == Some(id);
        let mut line =
            |labels: &mut Labels, scene: &mut Vec<Scene>, text: &str, color, at| {
                let label = labels.get(text, KEY_TEXT, color, screen_area.size.w, scale);
                scene.extend(label.and_then(|(picture, size)| {
                    self::picture(renderer, &picture, size, physical(at))
                }));
            };
        if current && self.key_list != KeyList::Hidden {
            let list = self.config.key_list();
            let size: Size<i32, Logical> = (620, list.len() as i32 * KEY_ROW + 40).into();
            let from = corner + (screen_area.size - size).downscale(2).to_point();
            for (row, (keys, what)) in list.iter().enumerate() {
                let y = from.y + 20 + row as i32 * KEY_ROW;
                line(&mut self.labels, &mut scene, keys, TEXT, (from.x + 28, y).into());
                line(&mut self.labels, &mut scene, what, QUIET, (from.x + 240, y).into());
            }
            let back = IRect { x: from.x, y: from.y, w: size.w, h: size.h };
            scene.push(plain(&self.key_list_id, 0, back, STRIP));
        } else if current && self.resizing {
            let size: Size<i32, Logical> = (420, KEY_ROW + 16).into();
            let x = corner.x + (screen_area.size.w - size.w) / 2;
            let y = corner.y + screen_area.size.h - size.h - 24;
            let text = "Resizing:  arrows or J K L ;      Enter  done";
            line(&mut self.labels, &mut scene, text, TEXT, (x + 28, y + 8).into());
            scene.push(plain(&self.key_list_id, 0, IRect { x, y, w: size.w, h: size.h }, STRIP));
        }
        layers(renderer, &mut scene, Layer::Overlay);
        if !self.hides_panels(id) {
            layers(renderer, &mut scene, Layer::Top);
        }
        for place in places.iter().filter(|p| p.drawn_in_full()) {
            let Some(win) = self.windows.iter().find(|win| win.id == place.window) else {
                continue;
            };
            popups(renderer, &mut scene, win.surface(), area(place.rect).loc);
        }

        let focused = self.desktop.focused();
        for place in &places {
            let Some(win) = self.windows.iter().find(|win| win.id == place.window) else {
                continue;
            };
            let rect = place.rect;
            if !place.drawn_in_full() {
                let title = title_of(&win.window);
                let label = self.labels.get(&title, 13.0, QUIET, rect.w - 24, scale);
                let middle = |h: i32| rect.y + (rect.h - h) / 2;
                scene.extend(label.and_then(|(picture, size)| {
                    let at = Point::from((rect.x + 12, middle(size.h)));
                    self::picture(renderer, &picture, size, physical(at))
                }));
                scene.push(plain(&win.strip, 0, rect, STRIP));
                continue;
            }
            if place.role == Role::DeckCard {
                let hint = self.deck_hint();
                let label = self.labels.get(&hint, 13.0, TEXT, rect.w, scale);
                scene.extend(label.and_then(|(picture, size)| {
                    // Below the card, or over its end if there is no room.
                    let lowest = corner.y + screen_area.size.h - size.h - 8;
                    let y = (rect.y + rect.h + 10).min(lowest);
                    let at = Point::from((rect.x + (rect.w - size.w) / 2, y));
                    self::picture(renderer, &picture, size, physical(at))
                }));
            }
            let mut inner = area(rect);
            inner.loc -= corner;
            let inner = inner.to_physical_precise_round(scale);
            let origin = area(rect).loc - win.window.geometry().loc;
            let parts = surface(renderer, win.surface(), origin).into_iter();
            let parts =
                parts.filter_map(|part| CropRenderElement::from_element(part, scale, inner));
            scene.extend(parts.map(Scene::from));
            let color = match (focused == Some(win.id), win.urgent) {
                (true, _) => RIM,
                (_, true) => RIM_URGENT,
                _ => continue,
            };
            if place.role != Role::Fullscreen {
                let (x, y, w, h, r) = (rect.x, rect.y, rect.w, rect.h, RIM_WIDTH);
                let sides = [
                    IRect { x: x - r, y: y - r, w: w + 2 * r, h: r },
                    IRect { x: x - r, y: y + h, w: w + 2 * r, h: r },
                    IRect { x: x - r, y, w: r, h },
                    IRect { x: x + w, y, w: r, h },
                ];
                // A new version, or the colour of the last one would stay.
                let version = win.urgent as usize;
                let rim = win.rim.iter().zip(sides);
                scene.extend(rim.map(|(id, side)| plain(id, version, side, color)));
            }
        }
        layers(renderer, &mut scene, Layer::Bottom);
        if places.is_empty() {
            let hint = self.keys_line(&[
                (Action::Terminal, "terminal"),
                (Action::Launcher, "apps"),
                (Action::Deck, "deck"),
                (Action::Dismiss, "power"),
                (Action::Keys, "all keys"),
            ]);
            let label = self.labels.get(&hint, 15.0, QUIET, screen_area.size.w, scale);
            scene.extend(label.and_then(|(picture, size)| {
                let middle = (screen_area.size - size).downscale(2);
                self::picture(renderer, &picture, size, physical(corner + middle.to_point()))
            }));
        }
        layers(renderer, &mut scene, Layer::Background);
        scene
    }

    fn deck_hint(&self) -> String {
        let more = if self.desktop.deck().len() > 1 { "next card" } else { "put away" };
        let mut keys = vec![(Action::Deck, more), (Action::DeckMove, "make it a tile")];
        keys.push((Action::Dismiss, "put away"));
        self.keys_line(&keys)
    }

    /// The keys for some actions as one line, with a word for each.
    fn keys_line(&self, actions: &[(Action, &str)]) -> String {
        let part = |(action, word): &(Action, &str)| {
            let (keys, _) = self.config.hints(std::slice::from_ref(action)).pop()?;
            Some(format!("{keys}  {word}"))
        };
        actions.iter().filter_map(part).collect::<Vec<_>>().join("      ")
    }

    fn add_cursor(
        &mut self,
        scene: &mut Vec<Scene>,
        renderer: &mut GlesRenderer,
        corner: Point<i32, Logical>,
        scale: f64,
    ) {
        if matches!(&self.cursor, CursorImageStatus::Surface(surface) if !surface.alive()) {
            self.cursor = CursorImageStatus::default_named();
        }
        self.drag_icon = self.drag_icon.take().filter(|icon| icon.alive());
        let at = self.pointer.current_location() - corner.to_f64();
        let tree = |renderer: &mut GlesRenderer, surface: &WlSurface, at: Point<f64, Logical>| {
            let at: Point<i32, Physical> = at.to_physical_precise_round(scale);
            render_elements_from_surface_tree(renderer, surface, at, scale, 1.0, Kind::Cursor)
        };
        match self.cursor.clone() {
            CursorImageStatus::Hidden => {}
            CursorImageStatus::Named(icon) => {
                let (image, hotspot) = self.cursors.get(icon);
                let at: Point<f64, Physical> = (at - hotspot.to_f64()).to_physical(scale);
                let kind = Kind::Cursor;
                let cursor = MemoryRenderBufferRenderElement::from_buffer(
                    renderer, at, &image, None, None, None, kind,
                );
                scene.extend(cursor.ok().map(Scene::from));
            }
            CursorImageStatus::Surface(surface) => {
                let hotspot = with_states(&surface, |states| {
                    let data = states.data_map.get::<CursorImageSurfaceData>();
                    data.map(|data| data.lock().unwrap().hotspot).unwrap_or_default()
                });
                scene.extend(tree(renderer, &surface, at - hotspot.to_f64()));
            }
        }
        if let Some(icon) = self.drag_icon.clone() {
            scene.extend(tree(renderer, &icon, at));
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

fn title_of(window: &smithay::desktop::Window) -> String {
    let (app, title) = crate::ipc::names(window);
    if title.is_empty() { app } else { title }
}

fn picture(
    renderer: &mut GlesRenderer,
    picture: &smithay::backend::renderer::element::memory::MemoryRenderBuffer,
    size: smithay::utils::Size<i32, Logical>,
    at: Point<i32, Physical>,
) -> Option<Scene> {
    let source = None;
    let element = MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        at.to_f64(),
        picture,
        None,
        source,
        Some(size),
        Kind::Unspecified,
    );
    element.ok().map(Scene::from)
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
