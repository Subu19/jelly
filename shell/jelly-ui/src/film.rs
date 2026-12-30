//! A film under a window's glass ([`Film`]): two surfaces of its own below
//! the window's, a black one the window's size and the picture's over it, on
//! GPUI's Wayland connection as `door.rs` is. Both are subsurfaces placed
//! below the window's surface, so what the window draws (words, controls) lies
//! over the film, and Panel glass is laid between the two: it bends and frosts
//! the film (`jelly_glass_v1` version 3). The picture goes to the compositor
//! as it is, in shared memory, and a new one needs no redraw of the window.
//!
//! Also what floats over a film: [`film_pane`], and [`appear`] for how it
//! comes and goes.

use std::{
    fs::File,
    os::{fd::AsFd, unix::fs::FileExt},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

use gpui::{Bounds, RenderImage, canvas};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    delegate_noop,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_callback,
        wl_compositor::WlCompositor,
        wl_region::WlRegion,
        wl_registry,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};

use super::*;

/// The buffers a picture is copied into: one shown, one on its way, one to
/// spare. All busy, the picture is left out.
const SLOTS: usize = 3;

/// The one connection to the display, never dropped: GPUI may have closed the
/// display first as the program ends, and giving a queue back to that would
/// crash.
static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);

struct Screen {
    conn: Connection,
    queue: EventQueue<Heard>,
    heard: Heard,
}

#[derive(Default)]
struct Heard {
    compositor: Option<WlCompositor>,
    subcompositor: Option<WlSubcompositor>,
    shm: Option<WlShm>,
    viewporter: Option<WpViewporter>,
    /// The version of `jelly_glass_v1` advertised; 0 where there is none.
    glass: u32,
    /// The compositor has named all it has.
    all: bool,
}

impl Heard {
    /// All that a film needs is there.
    fn can(&self) -> bool {
        self.compositor.is_some()
            && self.subcompositor.is_some()
            && self.shm.is_some()
            && self.viewporter.is_some()
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for Heard {
    fn event(
        heard: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global { name, interface, version } = event else { return };
        match interface.as_str() {
            "wl_compositor" => heard.compositor = Some(registry.bind(name, version.min(4), qh, ())),
            "wl_subcompositor" => heard.subcompositor = Some(registry.bind(name, 1, qh, ())),
            "wl_shm" => heard.shm = Some(registry.bind(name, 1, qh, ())),
            "wp_viewporter" => heard.viewporter = Some(registry.bind(name, 1, qh, ())),
            "jelly_glass_manager_v1" => heard.glass = version,
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Heard {
    fn event(
        heard: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        heard.all = true;
    }
}

impl Dispatch<WlBuffer, Arc<AtomicBool>> for Heard {
    fn event(
        _: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        busy: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            busy.store(false, Ordering::Release);
        }
    }
}

delegate_noop!(Heard: WlCompositor);
delegate_noop!(Heard: WlSubcompositor);
delegate_noop!(Heard: ignore WlShm);
delegate_noop!(Heard: WlShmPool);
delegate_noop!(Heard: ignore WlSurface);
delegate_noop!(Heard: WlSubsurface);
delegate_noop!(Heard: WlRegion);
delegate_noop!(Heard: WpViewporter);
delegate_noop!(Heard: WpViewport);

/// The screen's state with what the compositor said since taken in.
fn screen() -> MutexGuard<'static, Option<Screen>> {
    let mut screen = SCREEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(Screen { queue, heard, .. }) = screen.as_mut() {
        let _ = queue.dispatch_pending(heard);
    }
    screen
}

struct Layer {
    surface: WlSurface,
    sub: WlSubsurface,
    port: WpViewport,
}

impl Layer {
    /// A surface below `parent` that takes no input.
    fn new(heard: &Heard, parent: &WlSurface, qh: &QueueHandle<Heard>) -> Option<Layer> {
        let compositor = heard.compositor.as_ref()?;
        let surface = compositor.create_surface(qh, ());
        let sub = heard.subcompositor.as_ref()?.get_subsurface(&surface, parent, qh, ());
        let port = heard.viewporter.as_ref()?.get_viewport(&surface, qh, ());
        let nowhere = compositor.create_region(qh, ());
        surface.set_input_region(Some(&nowhere));
        nowhere.destroy();
        Some(Layer { surface, sub, port })
    }

    fn destroy(&self) {
        self.port.destroy();
        self.sub.destroy();
        self.surface.destroy();
    }
}

/// Shared memory the compositor reads: an unnamed file in the runtime folder.
struct Memory {
    file: Arc<File>,
    pool: WlShmPool,
}

fn memory(shm: &WlShm, len: usize, qh: &QueueHandle<Heard>) -> std::io::Result<Memory> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or(std::io::ErrorKind::NotFound)?;
    let name =
        format!("jelly-film-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let path = std::path::Path::new(&dir).join(name);
    let file = File::options().read(true).write(true).create_new(true).open(&path)?;
    std::fs::remove_file(&path)?;
    file.set_len(len as u64)?;
    let size = i32::try_from(len).map_err(|_| std::io::ErrorKind::OutOfMemory)?;
    let pool = shm.create_pool(file.as_fd(), size, qh, ());
    Ok(Memory { file: Arc::new(file), pool })
}

/// The buffers of one picture size.
struct Pool {
    memory: Memory,
    size: (u32, u32),
    slots: [(WlBuffer, Arc<AtomicBool>); SLOTS],
}

impl Pool {
    fn new(shm: &WlShm, size: (u32, u32), qh: &QueueHandle<Heard>) -> std::io::Result<Pool> {
        let (w, h) = size;
        let one = w as usize * h as usize * 4;
        let memory = memory(shm, one * SLOTS, qh)?;
        let slots = std::array::from_fn(|at| {
            let busy = Arc::new(AtomicBool::new(false));
            let buffer = memory.pool.create_buffer(
                (at * one) as i32,
                w as i32,
                h as i32,
                w as i32 * 4,
                wl_shm::Format::Xrgb8888,
                qh,
                busy.clone(),
            );
            (buffer, busy)
        });
        Ok(Pool { memory, size, slots })
    }

    fn destroy(self) {
        self.slots.iter().for_each(|(buffer, _)| buffer.destroy());
        self.memory.pool.destroy();
    }
}

/// Where a film lies: in a window `window` large, within `area` of it
/// (`[x, y, w, h]`, in the window's coordinates), filling that or all shown.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Place {
    window: (i32, i32),
    area: [i32; 4],
    fill: bool,
}

/// What of a `frame` (pixels) is shown, and where in the window: all of it,
/// as large as fits the area, in its middle; or, filling, the area whole with
/// what does not fit cut away evenly on both sides.
fn placed(frame: (u32, u32), area: [i32; 4], fill: bool) -> ([f64; 4], [i32; 4]) {
    let (fw, fh) = (f64::from(frame.0.max(1)), f64::from(frame.1.max(1)));
    let [x, y, w, h] = area;
    let (w, h) = (w.max(1), h.max(1));
    let (aw, ah) = (f64::from(w), f64::from(h));
    if fill {
        let scale = (aw / fw).max(ah / fh);
        let (sw, sh) = ((aw / scale).min(fw), (ah / scale).min(fh));
        return ([(fw - sw) / 2.0, (fh - sh) / 2.0, sw, sh], [x, y, w, h]);
    }
    let scale = (aw / fw).min(ah / fh);
    // A line of black a pixel wide is a mistake of rounding, not a bar.
    let snap = |side: f64, room: i32| {
        let side = (side.round() as i32).clamp(1, room);
        if room - side <= 1 { room } else { side }
    };
    let (dw, dh) = (snap(fw * scale, w), snap(fh * scale, h));
    ([0.0, 0.0, fw, fh], [x + (w - dw) / 2, y + (h - dh) / 2, dw, dh])
}

struct Stage {
    parent: WlSurface,
    layers: Option<(Layer, Layer, WlBuffer, Memory)>,
    pool: Option<Pool>,
    /// The last picture given: shown as soon as there is somewhere to.
    picture: Option<Arc<RenderImage>>,
    place: Option<Place>,
    /// Its surfaces take effect with the window's next picture, not at once.
    held: bool,
    /// A picture is on its surface.
    shown: bool,
    /// Counts the clears, to drop a picture copied for what is gone.
    made: u64,
}

impl Stage {
    /// Tells the surfaces where they lie, and commits them.
    fn arrange(&mut self) {
        let (Some(place), Some((black, film, ..))) = (self.place, &self.layers) else { return };
        black.port.set_destination(place.window.0.max(1), place.window.1.max(1));
        black.surface.commit();
        let size = self.pool.as_ref().filter(|_| self.shown).map(|pool| pool.size);
        if let Some(size) = size {
            aim(film, size, place);
            film.surface.commit();
        }
    }

    fn clear(&mut self) {
        if let Some((black, film, buffer, memory)) = self.layers.take() {
            film.destroy();
            black.destroy();
            buffer.destroy();
            memory.pool.destroy();
        }
        if let Some(pool) = self.pool.take() {
            pool.destroy();
        }
        self.picture = None;
        self.place = None;
        self.held = false;
        self.shown = false;
        self.made += 1;
    }
}

fn aim(film: &Layer, size: (u32, u32), place: Place) {
    let ([sx, sy, sw, sh], [x, y, w, h]) = placed(size, place.area, place.fill);
    film.sub.set_position(x, y);
    film.port.set_source(sx, sy, sw, sh);
    film.port.set_destination(w, h);
}

/// Copies the last picture into a free buffer and shows it. The copy is made
/// with nothing locked.
fn put(stage: &Mutex<Stage>) {
    let (file, offset, picture, at, made) = {
        let mut screen = screen();
        let Some(screen) = screen.as_mut() else { return };
        let mut stage = stage.lock().unwrap_or_else(|e| e.into_inner());
        if stage.layers.is_none() {
            return;
        }
        let Some(picture) = stage.picture.clone() else { return };
        let size = picture.size(0);
        let size = (size.width.0 as u32, size.height.0 as u32);
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        if stage.pool.as_ref().is_none_or(|pool| pool.size != size) {
            let Some(shm) = &screen.heard.shm else { return };
            match Pool::new(shm, size, &screen.queue.handle()) {
                // The old one goes: its buffer is replaced in this commit.
                Ok(pool) => {
                    if let Some(old) = stage.pool.replace(pool) {
                        old.destroy();
                    }
                }
                Err(error) => return log::warn!("film: no shared memory: {error}"),
            }
        }
        let Some(pool) = &stage.pool else { return };
        let free = pool.slots.iter().position(|(_, busy)| !busy.load(Ordering::Acquire));
        let Some(at) = free else { return };
        pool.slots[at].1.store(true, Ordering::Release);
        let offset = at as u64 * u64::from(size.0) * u64::from(size.1) * 4;
        (pool.memory.file.clone(), offset, picture, at, stage.made)
    };
    let written = picture.as_bytes(0).map(|bytes| file.write_all_at(bytes, offset));
    let mut screen = screen();
    let Some(screen) = screen.as_mut() else { return };
    let mut stage = stage.lock().unwrap_or_else(|e| e.into_inner());
    let size = picture.size(0);
    let size = (size.width.0 as u32, size.height.0 as u32);
    // Cleared, or another size since: the buffer it was meant for is gone.
    if stage.made != made || stage.pool.as_ref().is_none_or(|pool| pool.size != size) {
        return;
    }
    let (Some(place), Some((_, film, ..)), Some(pool)) = (stage.place, &stage.layers, &stage.pool)
    else {
        return;
    };
    if !matches!(written, Some(Ok(()))) {
        pool.slots[at].1.store(false, Ordering::Release);
        return;
    }
    film.surface.attach(Some(&pool.slots[at].0), 0, 0);
    film.surface.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
    aim(film, size, place);
    film.surface.commit();
    stage.shown = true;
    let _ = screen.conn.flush();
}

/// A film under a window's own surface. Cheap to clone and to send to a
/// thread: pictures are given there.
#[derive(Clone)]
pub struct Film(Arc<Mutex<Stage>>);

impl Film {
    /// Nothing is shown yet. None where the window is not on Wayland.
    pub fn new(window: &Window) -> Option<Film> {
        let display = HasDisplayHandle::display_handle(window).ok()?.as_raw();
        let RawDisplayHandle::Wayland(display) = display else { return None };
        let surface = HasWindowHandle::window_handle(window).ok()?.as_raw();
        let RawWindowHandle::Wayland(surface) = surface else { return None };
        let mut screen = screen();
        if screen.is_none() {
            // SAFETY: GPUI's display lives as long as the program's windows,
            // and a guest backend never closes it.
            let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
            let conn = Connection::from_backend(backend);
            let queue = conn.new_event_queue();
            conn.display().get_registry(&queue.handle(), ());
            conn.display().sync(&queue.handle(), ());
            *screen = Some(Screen { conn, queue, heard: Heard::default() });
        }
        let conn = &screen.as_ref()?.conn;
        // SAFETY: the surface is this window's.
        let surface = unsafe {
            ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()).ok()?
        };
        let parent = WlSurface::from_id(conn, surface).ok()?;
        Some(Film(Arc::new(Mutex::new(Stage {
            parent,
            layers: None,
            pool: None,
            picture: None,
            place: None,
            held: false,
            shown: false,
            made: 0,
        }))))
    }

    fn stage(&self) -> MutexGuard<'_, Stage> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether this compositor can show one. Before it has answered, yes.
    pub fn usable(&self) -> bool {
        screen().as_ref().is_some_and(|screen| !screen.heard.all || screen.heard.can())
    }

    /// Panel glass is laid between the window's picture and the film. An
    /// older Jelly lays it behind both: what floats over the film is flat
    /// there.
    pub fn glass_between(&self) -> bool {
        screen().as_ref().is_some_and(|screen| screen.heard.glass >= 3)
    }

    /// A picture is on screen, under the window.
    pub fn shown(&self) -> bool {
        self.stage().shown
    }

    /// Which film it is now: another after each [`Film::clear`].
    pub fn run(&self) -> u64 {
        self.stage().made
    }

    /// Shows `picture` (blue first, as GPUI keeps them) from now on, unless
    /// the film it is of, `run`, was cleared since. Copies it: call it off
    /// the UI thread.
    pub fn frame(&self, run: u64, picture: &Arc<RenderImage>) {
        {
            let mut stage = self.stage();
            if stage.made != run {
                return;
            }
            stage.picture = Some(picture.clone());
        }
        put(&self.0);
    }

    /// Takes the film away: its surfaces and its memory go.
    pub fn clear(&self) {
        let mut screen = screen();
        self.stage().clear();
        if let Some(screen) = screen.as_mut() {
            let _ = screen.conn.flush();
        }
    }

    /// Where it lies, told with the window's picture being drawn.
    fn lay(&self, bounds: Bounds<Pixels>, fill: bool, window: &mut Window) {
        let size = window.viewport_size();
        let whole = |v: Pixels| f32::from(v).round() as i32;
        let place = Place {
            window: (whole(size.width), whole(size.height)),
            area: [
                whole(bounds.origin.x),
                whole(bounds.origin.y),
                whole(bounds.size.width),
                whole(bounds.size.height),
            ],
            fill,
        };
        let made = {
            let mut screen = screen();
            let Some(screen) = screen.as_mut() else { return };
            if !screen.heard.all {
                return window.request_animation_frame();
            }
            if !screen.heard.can() {
                return;
            }
            let mut stage = self.stage();
            let mut made = false;
            if stage.layers.is_none() {
                let qh = screen.queue.handle();
                let Some(layers) = layers(&screen.heard, &stage.parent, &qh) else { return };
                stage.layers = Some(layers);
                made = true;
            }
            // A new place takes effect with the window's picture, so the two
            // change together, as at a resize; a new frame of film does not
            // wait for one.
            if made || stage.place != Some(place) {
                stage.place = Some(place);
                if let Some((black, film, ..)) = &stage.layers {
                    black.sub.set_sync();
                    film.sub.set_sync();
                }
                stage.held = true;
                stage.arrange();
                window.request_animation_frame();
            } else if stage.held {
                if let Some((black, film, ..)) = &stage.layers {
                    black.sub.set_desync();
                    film.sub.set_desync();
                    // A frame given while held is applied by the next commit
                    // only: paused, there is none but this one.
                    black.surface.commit();
                    film.surface.commit();
                }
                stage.held = false;
            }
            let _ = screen.conn.flush();
            made
        };
        if made {
            put(&self.0);
        }
    }
}

/// The black surface and the film's over it, both below `parent`, the black
/// one already black.
fn layers(
    heard: &Heard,
    parent: &WlSurface,
    qh: &QueueHandle<Heard>,
) -> Option<(Layer, Layer, WlBuffer, Memory)> {
    let film = Layer::new(heard, parent, qh)?;
    let black = Layer::new(heard, parent, qh)?;
    film.sub.place_below(parent);
    black.sub.place_below(&film.surface);
    // One black pixel, drawn the window's size; a new file is all zeroes.
    let memory = memory(heard.shm.as_ref()?, 4, qh)
        .inspect_err(|error| log::warn!("film: no shared memory: {error}"))
        .ok()?;
    let busy = Arc::new(AtomicBool::new(true));
    let buffer = memory.pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Xrgb8888, qh, busy);
    black.surface.attach(Some(&buffer), 0, 0);
    black.surface.damage_buffer(0, 0, 1, 1);
    Some((black, film, buffer, memory))
}

/// Use for: the place of a film in a window, which it fills; what of the
/// window it leaves over is black. `fill` crops the picture to leave none of
/// the place black. The window needs a see-through background while a film
/// is [`Film::shown`].
pub fn film(film: &Film, fill: bool) -> impl IntoElement {
    let film = film.clone();
    canvas(|_, _, _| {}, move |bounds, _, window, _| film.lay(bounds, fill, window)).size_full()
}

/// Use for: what floats over a film (its controls, its title, a notice): a
/// pane of Panel glass that bends and frosts the film, showing `shown` of
/// itself (0 to 1). Flat in the Solid and Minimal looks, under something the
/// window draws over its panes, and on a Jelly that cannot lay glass between
/// the two. With no film on screen it is a [`float`] as any other. `el` must
/// be `.relative()`.
pub fn film_pane<E: Styled + ParentElement + InteractiveElement + FluentBuilder>(
    el: E,
    radius: Option<f32>,
    shown: f32,
    film: Option<&Film>,
    window: &Window,
) -> E {
    let Some(film) = film.filter(|film| film.shown()) else {
        return float(el, radius, Material::Panel, window).opacity(shown);
    };
    let rounded = |el: E| match radius {
        Some(r) => el.rounded(px(r)),
        None => el.rounded_full(),
    };
    let id = window.window_handle().window_id().as_u64();
    let glass = liquid() && !covered(id) && film.glass_between();
    let el = rounded(el).opacity(shown);
    match glass {
        true => el.bg(theme::lens_fill(0.0)).child(lens_spot(shown, radius, Material::Panel)),
        false => el.bg(theme::float_fill().opacity(0.92)),
    }
}

/// How far something that comes and goes over a film is there (0 to 1), on a
/// spring, and how far below its place it still is: none with reduced motion,
/// which only fades.
pub fn appear(id: impl Into<ElementId>, on: bool, window: &mut Window, cx: &mut App) -> (f32, f32) {
    const RISE: f32 = 8.0;
    let tuning = Tuning { response: 0.25, damping: 1.0 };
    let target = f32::from(u8::from(on));
    let value = stepped(
        id.into(),
        || Spring::new(target),
        |spring, dt| {
            let moving = spring.step(target, tuning, dt);
            (spring.value, moving)
        },
        window,
        cx,
    );
    let shown = value.clamp(0.0, 1.0);
    let rise = if jelly_core::spring::reduced() { 0.0 } else { (1.0 - shown) * RISE };
    (shown, rise)
}

#[cfg(test)]
mod film_tests {
    use super::placed;

    #[test]
    fn a_film_fits_in_its_place_or_fills_it() {
        // The same shape: the whole of both, fitting or filling.
        for fill in [false, true] {
            let (source, dest) = placed((960, 540), [0, 0, 1920, 1080], fill);
            assert_eq!((source, dest), ([0.0, 0.0, 960.0, 540.0], [0, 0, 1920, 1080]));
        }
        // A wide film in a taller place: black above and below.
        let (_, dest) = placed((1920, 800), [0, 0, 960, 600], false);
        assert_eq!(dest, [0, 100, 960, 400]);
        // Filling it instead: its sides are cut, evenly.
        let (source, dest) = placed((1920, 800), [0, 0, 960, 600], true);
        assert_eq!(dest, [0, 0, 960, 600]);
        assert_eq!(source, [320.0, 0.0, 1280.0, 800.0]);
        // Beside a playlist under it, in its own part of the window.
        let (_, dest) = placed((100, 100), [10, 20, 300, 200], false);
        assert_eq!(dest, [60, 20, 200, 200]);
    }

    #[test]
    fn a_pixel_of_rounding_is_no_black_line() {
        let (_, dest) = placed((960, 540), [0, 0, 1012, 569], false);
        assert_eq!(dest, [0, 0, 1012, 569]);
        // Nothing has no size: still a valid one.
        let (_, dest) = placed((960, 540), [0, 0, 0, 0], false);
        assert!(dest[2] > 0 && dest[3] > 0);
    }
}
