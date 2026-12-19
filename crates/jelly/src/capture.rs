//! Pictures of the screen: for other programs, as files, and of a chosen
//! part.

use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use jelly_core::{geom::IRect, ipc::Event as Told};
use smithay::{
    backend::{
        allocator::{Format, Fourcc, Modifier, dmabuf::Dmabuf, gbm::GbmDevice},
        drm::DrmDeviceFd,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            element::{Id, RenderElement},
            gles::{GlesRenderer, GlesTexture},
        },
    },
    input::pointer::{CursorIcon, CursorImageStatus},
    output::{Output, WeakOutput},
    reexports::{
        calloop::{
            RegistrationToken,
            channel::{self, Event},
            timer::{TimeoutAction, Timer},
        },
        rustix::fs::{OFlags, fcntl_setfl},
        wayland_server::protocol::{wl_buffer::WlBuffer, wl_shm},
    },
    utils::{Logical, Point, Rectangle, Transform},
    wayland::{
        dmabuf::get_dmabuf,
        image_capture_source::{
            ImageCaptureSource, ImageCaptureSourceHandler, OutputCaptureSourceHandler,
            OutputCaptureSourceState,
        },
        image_copy_capture::{
            BufferConstraints, CaptureFailureReason, DmabufConstraints, Frame,
            ImageCopyCaptureHandler, ImageCopyCaptureState, Session, SessionRef,
        },
        selection::data_device::set_data_device_selection,
        shm::{shm_format_to_fourcc, with_buffer_contents, with_buffer_contents_mut},
    },
};
use tracing::{info, warn};

use crate::{
    backend::Backend,
    paint::Scene,
    render::BACKGROUND,
    state::{Jelly, Screen},
};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const FORMATS: [Fourcc; 4] =
    [Fourcc::Xrgb8888, Fourcc::Argb8888, Fourcc::Xbgr8888, Fourcc::Abgr8888];

/// Someone who watches a monitor, like a video call.
pub struct Capture {
    session: Session,
    output: WeakOutput,
    /// The picture they wait for.
    wanted: Option<Frame>,
    /// The monitor changed since their last one.
    fresh: bool,
    /// Kept between frames: their buffers' ages are not known, but every
    /// glass backdrop is made once, not per frame.
    painter: Painter,
    /// When the last one went, for the pace; and the wake for one held back.
    last: Option<Instant>,
    wake: Option<RegistrationToken>,
}

/// Pictures for screen capture at most this often: a 144 Hz monitor need not
/// draw everything twice per refresh for a recorder.
const CAPTURE_PACE: Duration = Duration::from_micros(16_667);

impl Capture {
    pub fn shows(&self, output: &Output) -> bool {
        self.output == *output
    }
}

/// The user chooses a part of the screen.
pub struct Picking {
    pub id: Id,
    from: Option<Point<f64, Logical>>,
}

/// The pixels of a monitor, row by row.
fn capture(
    renderer: &mut GlesRenderer,
    screen: &Screen,
    scene: &[Scene],
    format: Fourcc,
) -> Res<(Vec<u8>, (i32, i32))> {
    let mode = screen.output.current_mode().ok_or("the monitor has no mode")?;
    let scale = screen.output.current_scale().fractional_scale();
    let size = (mode.size.w, mode.size.h);
    Ok((pixels(renderer, size, scale, scene, format)?, size))
}

/// Draws `elements` into memory of this size and reads it back, row by row.
pub fn pixels<E: RenderElement<GlesRenderer>>(
    renderer: &mut GlesRenderer,
    (w, h): (i32, i32),
    scale: f64,
    elements: &[E],
    format: Fourcc,
) -> Res<Vec<u8>> {
    let mut painter = Painter::default();
    painter.pixels(renderer, (w, h), scale, elements, format)
}

/// Draws `elements` into GPU memory another program reads.
pub fn draw_into<E: RenderElement<GlesRenderer>>(
    renderer: &mut GlesRenderer,
    dmabuf: &mut Dmabuf,
    (w, h): (i32, i32),
    scale: f64,
    elements: &[E],
) -> Res<()> {
    Painter::default().draw_into(renderer, dmabuf, 0, (w, h), scale, elements)
}

/// What draws the frames of one share or capture, kept between them: the
/// damage tracker, which also holds each glass element's backdrop, and the
/// texture shared memory is read back from. Fresh ones for every frame
/// would draw everything and make every backdrop again.
#[derive(Default)]
pub struct Painter {
    tracker: Option<(OutputDamageTracker, (i32, i32), f64)>,
    texture: Option<(GlesTexture, (i32, i32))>,
    /// Frames drawn, to tell a buffer's age from when it was last drawn.
    pub frames: u64,
}

impl Painter {
    fn tracker(&mut self, size: (i32, i32), scale: f64) -> &mut OutputDamageTracker {
        if self.tracker.as_ref().is_none_or(|(_, s, f)| *s != size || *f != scale) {
            let tracker = OutputDamageTracker::new(size, scale, Transform::Normal);
            self.tracker = Some((tracker, size, scale));
            self.texture = None;
        }
        let (tracker, ..) = self.tracker.as_mut().expect("just made");
        tracker
    }

    /// Into `dmabuf`, last drawn by this painter `age` frames ago (0: never,
    /// or not known), so only what changed since is drawn again.
    pub fn draw_into<E: RenderElement<GlesRenderer>>(
        &mut self,
        renderer: &mut GlesRenderer,
        dmabuf: &mut Dmabuf,
        age: usize,
        size: (i32, i32),
        scale: f64,
        elements: &[E],
    ) -> Res<()> {
        let fresh = self.tracker.as_ref().is_none_or(|(_, s, f)| *s != size || *f != scale);
        let age = if fresh { 0 } else { age };
        self.frames += 1;
        let mut target = renderer.bind(dmabuf)?;
        let tracker = self.tracker(size, scale);
        let drawn = tracker.render_output(renderer, &mut target, age, elements, BACKGROUND)?;
        // shortcut: waits for the GPU, a millisecond or two, only while
        // someone watches; a fence source in the loop would save it.
        drawn.sync.wait()?;
        Ok(())
    }

    /// Into one texture kept for this painter, read back row by row.
    pub fn pixels<E: RenderElement<GlesRenderer>>(
        &mut self,
        renderer: &mut GlesRenderer,
        size: (i32, i32),
        scale: f64,
        elements: &[E],
        format: Fourcc,
    ) -> Res<Vec<u8>> {
        self.tracker(size, scale);
        let age = if self.texture.is_some() { 1 } else { 0 };
        if self.texture.is_none() {
            let texture = renderer.create_buffer(Fourcc::Abgr8888, size.into())?;
            self.texture = Some((texture, size));
        }
        self.frames += 1;
        let (Some((tracker, ..)), Some((texture, _))) = (&mut self.tracker, &mut self.texture)
        else {
            return Err("nothing to draw into".into());
        };
        let mut target = renderer.bind(texture)?;
        tracker.render_output(renderer, &mut target, age, elements, BACKGROUND)?;
        let whole = Rectangle::from_size(size.into());
        let map = renderer.copy_framebuffer(&target, whole, format)?;
        Ok(renderer.map_texture(&map)?.to_vec())
    }
}

/// Draws into a buffer of another program.
fn fill(
    renderer: &mut GlesRenderer,
    painter: &mut Painter,
    screen: &Screen,
    scene: &[Scene],
    buffer: &WlBuffer,
) -> Res<()> {
    let mode = screen.output.current_mode().ok_or("the monitor has no mode")?;
    let scale = screen.output.current_scale().fractional_scale();
    let (w, h) = (mode.size.w, mode.size.h);
    if let Ok(dmabuf) = get_dmabuf(buffer) {
        let mut dmabuf = dmabuf.clone();
        return painter.draw_into(renderer, &mut dmabuf, 0, (w, h), scale, scene);
    }
    let format = with_buffer_contents(buffer, |_, _, data| shm_format_to_fourcc(data.format))?;
    let pixels = painter.pixels(renderer, (w, h), scale, scene, format.ok_or("unknown format")?)?;
    with_buffer_contents_mut(buffer, |to, length, data| {
        let (stride, offset) = (data.stride as usize, data.offset as usize);
        let (row, rows) = (w as usize * 4, h as usize);
        let fits = (data.width, data.height) == (w, h)
            && data.offset >= 0
            && data.stride >= 0
            && stride >= row
            && offset + stride * (rows - 1) + row <= length
            && pixels.len() >= row * rows;
        if !fits {
            return Err("the buffer does not fit");
        }
        for (at, line) in pixels.chunks_exact(row).take(rows).enumerate() {
            // SAFETY: checked above that every row is inside the buffer.
            unsafe { to.add(offset + stride * at).copy_from_nonoverlapping(line.as_ptr(), row) };
        }
        Ok(())
    })??;
    Ok(())
}

pub fn encode(pixels: &[u8], (w, h): (i32, i32)) -> Res<Vec<u8>> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header()?.write_image_data(pixels)?;
    Ok(file)
}

/// The file appears at once, never half written.
pub fn save(path: &Path, file: &[u8]) -> Res<()> {
    let part = path.with_extension("png.part");
    std::fs::write(&part, file)?;
    Ok(std::fs::rename(part, path)?)
}

/// Keeps only a part of a picture. `part` is inside of it.
fn crop(pixels: &[u8], (w, _): (i32, i32), part: IRect) -> Vec<u8> {
    let rows = pixels.chunks_exact(w as usize * 4);
    let (from, to) = (part.x as usize * 4, part.right() as usize * 4);
    let rows = rows.skip(part.y as usize).take(part.h as usize);
    rows.flat_map(|row| &row[from..to]).copied().collect()
}

impl Jelly {
    /// Saves the focused monitor as a PNG.
    pub fn save_screenshot(&mut self, path: PathBuf) {
        self.take_picture(Aim::File(path), None);
    }

    /// A part of a monitor, in its own logical pixels, for the pictures and
    /// the clipboard. The monitor is named: the focus may have moved since
    /// the user chose the part.
    pub fn screenshot_part(&mut self, monitor: &str, [x, y, w, h]: [i32; 4]) {
        let Some(at) = self.screens.iter().position(|s| s.output.name() == monitor) else {
            return self.not_taken(true, format!("{monitor} is gone"));
        };
        let corner = self.screens[at].area().loc;
        self.picture_of(at, Aim::Keep, Some(IRect { x: corner.x + x, y: corner.y + y, w, h }));
    }

    /// Super+Shift+S: the shell's screenshot tool gets the screen frozen;
    /// without the shell, the plain picker.
    pub fn screenshot_tool(&mut self) {
        if self.shell_pid.is_none() {
            return self.start_picking();
        }
        // Not the shared temporary folder: everyone could read the picture.
        let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return self.start_picking() };
        self.take_picture(Aim::Freeze(PathBuf::from(dir).join("jelly-frozen.png")), None);
    }

    /// The whole focused monitor, or a part in layout pixels.
    fn take_picture(&mut self, aim: Aim, part: Option<IRect>) {
        let current = self.desktop.current_output();
        match self.screens.iter().position(|s| Some(s.id) == current) {
            Some(at) => self.picture_of(at, aim, part),
            None => self.not_taken(matches!(aim, Aim::Keep), "no monitor"),
        }
    }

    /// A picture the user asked for did not come about. `tell`: they wait
    /// to hear how it went.
    fn not_taken(&mut self, tell: bool, why: impl std::fmt::Display) {
        warn!("could not take a screenshot: {why}");
        if tell {
            self.tell(&Told::PictureFailed(format!("not taken: {why}")));
        }
    }

    fn picture_of(&mut self, at: usize, aim: Aim, part: Option<IRect>) {
        let keep = matches!(aim, Aim::Keep);
        let mut backend = std::mem::replace(&mut self.backend, Backend::None);
        let picture = backend.renderer().map(|renderer| {
            let scene = self.scene(renderer, at, false);
            capture(renderer, &self.screens[at], &scene, Fourcc::Abgr8888)
        });
        self.backend = backend;
        let (pixels, size) = match picture.unwrap_or_else(|| Err("nothing draws".into())) {
            Ok(picture) => picture,
            Err(error) => return self.not_taken(keep, error),
        };
        let screen = &self.screens[at];
        let (corner, scale) = (screen.area().loc, screen.output.current_scale().fractional_scale());
        let part = part.map(|part| {
            let pixel = |v: i32, most: i32| ((f64::from(v) * scale).round() as i32).clamp(0, most);
            let (x, y) = (part.x - corner.x, part.y - corner.y);
            let (left, top) = (pixel(x, size.0), pixel(y, size.1));
            let (right, bottom) = (pixel(x + part.w, size.0), pixel(y + part.h, size.1));
            IRect { x: left, y: top, w: right - left, h: bottom - top }
        });
        if part.is_some_and(|part| part.w < 1 || part.h < 1) {
            return self.not_taken(keep, "the part is empty");
        }
        let (tell, done) = channel::channel::<Saved>();
        // Packing the picture takes too long for the main loop.
        let freeze = matches!(aim, Aim::Freeze(_));
        std::thread::spawn(move || {
            let (own, path) = match aim {
                Aim::Keep => (true, new_name()),
                Aim::File(path) => (false, path),
                Aim::Freeze(path) => (false, path),
            };
            let file = match part {
                Some(part) => encode(&crop(&pixels, size, part), (part.w, part.h)),
                None => encode(&pixels, size),
            };
            let file = match file {
                Ok(file) => file,
                Err(error) => {
                    warn!("could not take a screenshot: {error}");
                    let _ = tell.send(Saved::Failed(format!("not taken: {error}")));
                    return;
                }
            };
            let unsaved = save(&path, &file).err().map(|error| {
                warn!("could not save {}: {error}", path.display());
                // In a few words: "read-only filesystem", "no storage space".
                error
                    .downcast_ref::<std::io::Error>()
                    .map_or(error.to_string(), |e| e.kind().to_string())
            });
            if unsaved.is_none() {
                info!("screenshot saved as {}", path.display());
            }
            if own {
                // The clipboard has it even when the file failed.
                let _ = tell.send(Saved::Keep(Arc::new(file), unsaved));
            } else if freeze && unsaved.is_none() {
                let _ = tell.send(Saved::Frozen(path));
            }
        });
        let added = self.handle.insert_source(done, move |event, _, jelly| match event {
            Event::Msg(Saved::Keep(file, unsaved)) => {
                let kinds = vec!["image/png".into()];
                set_data_device_selection(&jelly.dh, &jelly.seat, kinds, file);
                jelly.tell(&match unsaved {
                    None => Told::PictureSaved,
                    Some(why) => Told::PictureFailed(format!("copied, but not saved: {why}")),
                });
            }
            Event::Msg(Saved::Failed(why)) if keep => {
                jelly.tell(&Told::PictureFailed(why));
            }
            Event::Msg(Saved::Failed(_)) => {}
            Event::Msg(Saved::Frozen(path)) => {
                // An open panel is in the picture now: the live one goes at
                // once, before a click outside it is spent closing it.
                let panel = jelly.exclusive_layer();
                if let Some(panel) = panel.filter(|l| l.namespace() == jelly_core::ipc::PANEL) {
                    jelly.dismiss_layer(&panel);
                }
                jelly.islands.values_mut().for_each(crate::island::Island::drop_panel);
                jelly.tell(&Told::Frozen(path));
            }
            Event::Closed => {}
        });
        if let Err(error) = added {
            self.not_taken(keep, error);
        }
    }

    pub fn screenshot_of_all(&mut self) {
        self.stop_picking();
        self.take_picture(Aim::Keep, None);
    }

    pub fn screenshot_of_window(&mut self) {
        self.stop_picking();
        let focused = self.desktop.focused();
        let place = self.placements.iter().find(|place| Some(place.window) == focused);
        if let Some(rect) = place.map(|place| place.rect) {
            self.take_picture(Aim::Keep, Some(rect));
        }
    }

    // Choosing a part

    pub fn start_picking(&mut self) {
        if self.picking.is_some() {
            return self.stop_picking();
        }
        self.picking = Some(Picking { id: Id::new(), from: None });
        self.refresh();
        self.cursor = CursorImageStatus::Named(CursorIcon::Crosshair);
    }

    fn stop_picking(&mut self) {
        if self.picking.take().is_some() {
            self.cursor = CursorImageStatus::default_named();
            self.refresh();
            // The picture must not have our own hint in it.
            self.hint_pane.settle();
        }
    }

    /// The chosen part so far.
    pub fn picked(&self) -> Option<IRect> {
        let from = self.picking.as_ref()?.from?;
        let to = self.pointer.current_location();
        let (x, y) = (from.x.min(to.x).round() as i32, from.y.min(to.y).round() as i32);
        let (w, h) = ((from.x - to.x).abs().round() as i32, (from.y - to.y).abs().round() as i32);
        Some(IRect { x, y, w, h })
    }

    /// The button went down or up while choosing.
    pub fn pick(&mut self, pressed: bool) {
        let at = self.pointer.current_location();
        match (&mut self.picking, pressed) {
            (Some(picking), true) => {
                picking.from = Some(at);
                if let Some(screen) = self.screen_at(at).map(|screen| screen.id) {
                    self.desktop.focus_output(screen);
                }
            }
            (Some(Picking { from: Some(_), .. }), false) => {
                let part = self.picked();
                self.stop_picking();
                self.take_picture(Aim::Keep, part);
            }
            _ => {}
        }
        self.queue_redraw();
    }

    // Other programs

    /// A monitor shows something new.
    pub fn mark_captures(&mut self, output: &Output) {
        self.captures.iter_mut().filter(|c| c.shows(output)).for_each(|c| c.fresh = true);
        self.mark_casts(output);
    }

    /// Gives a new picture to everyone who waits for one.
    pub fn serve_captures(&mut self) {
        for at in (0..self.captures.len()).rev() {
            let one = &mut self.captures[at];
            if !one.fresh || one.wanted.is_none() {
                continue;
            }
            // Too soon after the last: held until the pace allows.
            if let Some(wait) = one.last.map(|last| CAPTURE_PACE.saturating_sub(last.elapsed()))
                && !wait.is_zero()
            {
                if one.wake.is_none() {
                    let session = one.session.as_ref();
                    // cost: one wake per held-back picture, at most 60 a second,
                    // only while a recorder asks.
                    let timer = Timer::from_duration(wait);
                    let woken = self.handle.insert_source(timer, move |_, _, jelly| {
                        // The turn ends and the picture goes.
                        for one in jelly.captures.iter_mut().filter(|c| c.session == session) {
                            one.wake = None;
                        }
                        TimeoutAction::Drop
                    });
                    self.captures[at].wake = woken.ok();
                }
                continue;
            }
            let one = &mut self.captures[at];
            let Some(frame) = one.wanted.take() else { continue };
            one.last = Some(Instant::now());
            one.fresh = false;
            let (session, output) = (one.session.as_ref(), one.output.clone());
            let screen = self.screens.iter().position(|screen| output == screen.output);
            let Some(screen) = screen else { continue };
            let size = self.screens[screen].output.current_mode().map(|mode| mode.size);
            let known = session.current_constraints().map(|known| known.size);
            if known.map(|size| (size.w, size.h)) != size.map(|size| (size.w, size.h)) {
                // The monitor has another size now.
                if let Some(new) = self.constraints(&output) {
                    session.update_constraints(new);
                }
                frame.fail(CaptureFailureReason::BufferConstraints);
                self.captures[at].fresh = true;
                continue;
            }
            let mut painter = std::mem::take(&mut self.captures[at].painter);
            let mut backend = std::mem::replace(&mut self.backend, Backend::None);
            let filled = backend.renderer().map(|renderer| {
                let scene = self.scene(renderer, screen, session.draw_cursor());
                fill(renderer, &mut painter, &self.screens[screen], &scene, &frame.buffer())
            });
            self.backend = backend;
            self.captures[at].painter = painter;
            match filled {
                Some(Ok(())) => frame.success(Transform::Normal, None, self.clock.now()),
                failed => {
                    if let Some(Err(error)) = failed {
                        warn!("could not share the screen: {error}");
                    }
                    frame.fail(CaptureFailureReason::Unknown);
                }
            }
        }
    }

    /// What a buffer for pictures of this monitor has to be like.
    fn constraints(&mut self, output: &WeakOutput) -> Option<BufferConstraints> {
        let mode = output.upgrade()?.current_mode()?;
        let shm = vec![
            wl_shm::Format::Xrgb8888,
            wl_shm::Format::Argb8888,
            wl_shm::Format::Xbgr8888,
            wl_shm::Format::Abgr8888,
        ];
        let formats = self.dma_formats(&FORMATS)?;
        let dma = self.render_node.filter(|_| !formats.is_empty());
        let dma = dma.map(|node| DmabufConstraints { node, formats });
        Some(BufferConstraints { size: (mode.size.w, mode.size.h).into(), shm, dma })
    }

    /// The layouts of GPU memory we can draw these formats into and other
    /// programs can read: `None` while nothing draws.
    pub fn dma_formats(&mut self, codes: &[Fourcc]) -> Option<Vec<(Fourcc, Vec<Modifier>)>> {
        let gpu = self.gpu();
        let renderer = self.backend.renderer()?;
        let known = renderer.egl_context().dmabuf_render_formats();
        // Compressed layouts come in several parts, and not every program
        // reads them right: they would show a black screen.
        let plain = |format: &&Format| {
            let parts = |gpu: &GbmDevice<DrmDeviceFd>| {
                gpu.format_modifier_plane_count(format.code, format.modifier)
            };
            format.modifier != Modifier::Invalid && gpu.as_ref().and_then(parts) == Some(1)
        };
        let modifiers = |code: &Fourcc| {
            let of_it = known.iter().filter(|format| format.code == *code).filter(plain);
            (*code, of_it.map(|format| format.modifier).collect::<Vec<_>>())
        };
        let formats = codes.iter().map(modifiers).filter(|(_, list)| !list.is_empty());
        Some(formats.collect())
    }
}

/// Where a picture goes.
enum Aim {
    /// The pictures folder and the clipboard.
    Keep,
    /// A file someone asked for.
    File(PathBuf),
    /// A file for the screenshot tool, which is told when it is there.
    Freeze(PathBuf),
}

enum Saved {
    /// With why it is not in the pictures, if it is not.
    Keep(Arc<Vec<u8>>, Option<String>),
    Frozen(PathBuf),
    Failed(String),
}

fn new_name() -> PathBuf {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let name = format!("jelly-{}.png", now.unwrap_or_default().as_millis());
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let pictures = home.join("Pictures");
    if pictures.is_dir() { pictures.join(name) } else { home.join(name) }
}

/// Hands a picture from the clipboard to an app.
pub fn give(file: Arc<Vec<u8>>, to: std::os::fd::OwnedFd) {
    // The app may read slowly, or never.
    std::thread::spawn(move || {
        // Some apps hand over a pipe that does not wait for them.
        let _ = fcntl_setfl(&to, OFlags::empty());
        let _ = File::from(to).write_all(&file);
    });
}

impl ImageCaptureSourceHandler for Jelly {}

impl OutputCaptureSourceHandler for Jelly {
    fn output_capture_source_state(&mut self) -> &mut OutputCaptureSourceState {
        &mut self.capture_source_state
    }

    fn output_source_created(&mut self, source: ImageCaptureSource, output: &Output) {
        source.user_data().insert_if_missing_threadsafe(|| output.downgrade());
    }
}

impl ImageCopyCaptureHandler for Jelly {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState {
        &mut self.capture_state
    }

    fn capture_constraints(&mut self, source: &ImageCaptureSource) -> Option<BufferConstraints> {
        let output = source.user_data().get::<WeakOutput>()?.clone();
        self.constraints(&output)
    }

    fn new_session(&mut self, session: Session) {
        let Some(output) = session.source().user_data().get::<WeakOutput>().cloned() else {
            return session.stop();
        };
        let painter = Painter::default();
        let (last, wake) = (None, None);
        self.captures.push(Capture {
            session,
            output,
            wanted: None,
            fresh: true,
            painter,
            last,
            wake,
        });
    }

    fn frame(&mut self, session: &SessionRef, frame: Frame) {
        match self.captures.iter_mut().find(|capture| capture.session == *session) {
            Some(capture) => capture.wanted = Some(frame),
            None => frame.fail(CaptureFailureReason::Stopped),
        }
    }

    fn frame_aborted(&mut self, frame: smithay::wayland::image_copy_capture::FrameRef) {
        for capture in &mut self.captures {
            if capture.wanted.as_ref().is_some_and(|wanted| **wanted == frame) {
                capture.wanted = None;
            }
        }
    }

    fn session_destroyed(&mut self, session: SessionRef) {
        self.captures.retain(|capture| capture.session != session);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_cut_out() {
        // 3 by 2, every pixel has its number.
        let pixels: Vec<u8> = (0..6).flat_map(|n| [n; 4]).collect();
        let part = IRect { x: 1, y: 0, w: 2, h: 2 };
        let cut = crop(&pixels, (3, 2), part);
        assert_eq!(cut.iter().step_by(4).copied().collect::<Vec<_>>(), [1, 2, 4, 5]);
    }
}
