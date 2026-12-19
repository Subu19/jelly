//! Screen sharing: a monitor or a window, streamed to PipeWire for video
//! calls and recorders. The shell's portal asks for it once the user chose
//! what to share; the app then reads the stream from PipeWire.
//!
//! Frames go straight into GPU memory (DMA-BUF) when the app can read it,
//! else into shared memory. One is made only when what is shared changed,
//! and never faster than the app asked for. A window is drawn on its own,
//! so it is shared whole wherever it is: behind others, or on another
//! workspace.

use std::{
    cell::RefCell,
    collections::HashMap,
    io::{Cursor, Write},
    net::Shutdown,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    rc::Rc,
    time::{Duration, Instant},
};

use jelly_core::{
    dwindle::WindowId,
    ipc::{CastInfo, CastTarget, Reply, thumbnail_dir},
};
use pipewire::{
    self as pw,
    context::ContextRc,
    core::CoreRc,
    loop_::Timeout,
    main_loop::MainLoopRc,
    properties::properties,
    spa::{
        self,
        param::{
            ParamType,
            format::{FormatProperties, MediaSubtype, MediaType},
            video::{VideoFormat, VideoInfoRaw},
        },
        pod::{
            ChoiceValue, Object, Pod, PodPropFlags, Property, PropertyFlags, Value,
            deserialize::PodDeserializer, serialize::PodSerializer,
        },
        utils::{Choice, ChoiceEnum, ChoiceFlags, Direction, Fraction, Id, SpaTypes},
    },
    stream::{StreamFlags, StreamListener, StreamRc, StreamState},
};
use smithay::{
    backend::{
        allocator::{
            Allocator, Buffer, Fourcc, Modifier,
            dmabuf::{AsDmabuf, Dmabuf},
            gbm::{GbmAllocator, GbmBufferFlags},
        },
        renderer::{
            element::{AsRenderElements, utils::RescaleRenderElement},
            gles::GlesRenderer,
        },
    },
    output::Output,
    reexports::calloop::{
        Interest, Mode, PostAction, RegistrationToken,
        generic::Generic,
        timer::{TimeoutAction, Timer},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Physical, Point, Scale},
};
use tracing::{info, warn};

use crate::{backend::Backend, paint::Scene, state::Jelly};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// The layouts we draw in, as the GPU and PipeWire name them: the same
/// bytes in memory.
const FORMATS: [(Fourcc, VideoFormat); 4] = [
    (Fourcc::Xrgb8888, VideoFormat::BGRx),
    (Fourcc::Argb8888, VideoFormat::BGRA),
    (Fourcc::Xbgr8888, VideoFormat::RGBx),
    (Fourcc::Abgr8888, VideoFormat::RGBA),
];
/// Never more often than this, whatever the app asks.
const MAX_FPS: u32 = 60;

/// The connection to PipeWire, made with the first share and kept.
pub struct PipeWire {
    main: MainLoopRc,
    _context: ContextRc,
    core: CoreRc,
}

impl PipeWire {
    fn connect(jelly: &Jelly) -> Res<PipeWire> {
        pw::init();
        let main = MainLoopRc::new(None)?;
        let context = ContextRc::new(&main, None)?;
        let core = context.connect_rc(None).map_err(|_| "PipeWire is not running")?;
        // Its loop runs inside ours: everything stays on this thread.
        let fd = main.loop_().fd().try_clone_to_owned()?;
        let source = Generic::new(fd, Interest::READ, Mode::Level);
        let added = jelly.handle.insert_source(source, |_, _, jelly| {
            if let Some(pipewire) = &jelly.pipewire {
                pipewire.main.loop_().iterate(Timeout::None);
            }
            Ok(PostAction::Continue)
        });
        added.map_err(|error| error.error)?;
        Ok(PipeWire { main, _context: context, core })
    }
}

/// One screen being shared.
pub struct Cast {
    /// Dropped before the stream: it is hooked into it.
    _listener: StreamListener<Rc<RefCell<Shared>>>,
    stream: StreamRc,
    shared: Rc<RefCell<Shared>>,
    pub target: CastTarget,
    cursor: bool,
    /// The connection that asked, by its number, and a handle to cut it when
    /// what is shared is gone: the portal then ends the session.
    conn: u64,
    link: UnixStream,
    /// What is shared changed since the last frame.
    fresh: bool,
    last: Option<Instant>,
    /// Wakes the loop for a frame held back to keep the pace.
    wake: Option<RegistrationToken>,
    /// Kept from frame to frame: only what changed is drawn again.
    painter: crate::capture::Painter,
}

/// What PipeWire's callbacks and the compositor both see.
struct Shared {
    /// Waits for the node, to tell the portal.
    asker: Option<UnixStream>,
    info: CastInfo,
    streaming: bool,
    ended: bool,
    /// What we offer: the size, the frame rate, and the layouts of GPU
    /// memory for each format.
    size: (i32, i32),
    fps: u32,
    dma: Vec<(Fourcc, Vec<Modifier>)>,
    gbm: Option<GbmAllocator<smithay::backend::drm::DrmDeviceFd>>,
    agreed: Option<Agreed>,
    /// The buffers we made for PipeWire, by the file of their first part.
    slots: HashMap<RawFd, Slot>,
}

/// What the app and we settled on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Agreed {
    fourcc: Fourcc,
    /// `None`: shared memory.
    modifier: Option<Modifier>,
    size: (i32, i32),
    fps: u32,
}

enum Slot {
    /// `drawn`: the painter's frame count when last drawn into, 0 never.
    Gpu {
        dmabuf: Dmabuf,
        drawn: u64,
    },
    Memory {
        _fd: OwnedFd,
        map: *mut u8,
        len: usize,
    },
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Slot::Memory { map, len, .. } = self {
            // SAFETY: mapped by us in `add_buffer`, at this length.
            unsafe { libc::munmap(map.cast(), *len) };
        }
    }
}

impl Shared {
    fn answer(&mut self, reply: &Reply) {
        let Some(mut asker) = self.asker.take() else { return };
        let Ok(mut line) = serde_json::to_vec(reply) else { return };
        line.push(b'\n');
        let _ = asker.write_all(&line);
    }

    /// Every format we can make, as PipeWire wants it offered.
    fn offers(&self) -> Vec<Vec<u8>> {
        let gpu = FORMATS.iter().filter_map(|(code, video)| {
            let (_, modifiers) = self.dma.iter().find(|(known, _)| known == code)?;
            let modifiers = (!modifiers.is_empty()).then_some(Mods::Choice(modifiers))?;
            Some(format_pod(*video, modifiers, self.size, self.fps))
        });
        let memory =
            FORMATS.iter().map(|(_, video)| format_pod(*video, Mods::None, self.size, self.fps));
        // Ours first: the app takes the first it can read.
        gpu.filter(|_| self.gbm.is_some()).chain(memory).collect()
    }
}

/// The GPU memory layouts in a format.
enum Mods<'a> {
    /// Shared memory.
    None,
    /// For the app to choose from.
    Choice(&'a [Modifier]),
    /// Chosen.
    One(Modifier),
}

fn serialize(object: Object) -> Vec<u8> {
    let written = PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(object));
    written.map(|(cursor, _)| cursor.into_inner()).unwrap_or_default()
}

fn id(key: FormatProperties, value: u32) -> Property {
    Property::new(key.as_raw(), Value::Id(Id(value)))
}

/// One format we offer, or the one chosen.
fn format_pod(video: VideoFormat, mods: Mods, (w, h): (i32, i32), fps: u32) -> Vec<u8> {
    let mut properties = vec![
        id(FormatProperties::MediaType, MediaType::Video.as_raw()),
        id(FormatProperties::MediaSubtype, MediaSubtype::Raw.as_raw()),
        id(FormatProperties::VideoFormat, video.as_raw()),
    ];
    let long = |m: &Modifier| u64::from(*m) as i64;
    let modifier = match mods {
        Mods::None => None,
        Mods::Choice(list) => Some((
            PropertyFlags::MANDATORY | PropertyFlags::DONT_FIXATE,
            Value::Choice(ChoiceValue::Long(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Enum {
                    default: long(&list[0]),
                    alternatives: list.iter().map(long).collect(),
                },
            ))),
        )),
        Mods::One(one) => Some((PropertyFlags::MANDATORY, Value::Long(long(&one)))),
    };
    if let Some((flags, value)) = modifier {
        properties.push(Property { key: FormatProperties::VideoModifier.as_raw(), flags, value });
    }
    let size = spa::utils::Rectangle { width: w as u32, height: h as u32 };
    properties.push(Property::new(FormatProperties::VideoSize.as_raw(), Value::Rectangle(size)));
    // Frames come when something changes: no fixed rate.
    let none = Fraction { num: 0, denom: 1 };
    properties
        .push(Property::new(FormatProperties::VideoFramerate.as_raw(), Value::Fraction(none)));
    let range = ChoiceEnum::Range {
        default: Fraction { num: fps, denom: 1 },
        min: Fraction { num: 1, denom: 1 },
        max: Fraction { num: fps, denom: 1 },
    };
    let most = Value::Choice(ChoiceValue::Fraction(Choice(ChoiceFlags::empty(), range)));
    properties.push(Property::new(FormatProperties::VideoMaxFramerate.as_raw(), most));
    serialize(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties,
    })
}

/// How many buffers of what kind, once the format is agreed.
fn buffers_pod(agreed: &Agreed) -> Vec<u8> {
    use spa::sys::*;
    let stride = agreed.size.0 * 4;
    let kind = match agreed.modifier {
        Some(_) => 1u32 << SPA_DATA_DmaBuf,
        None => 1u32 << SPA_DATA_MemFd,
    } as i32;
    let int = |key, value| Property::new(key, Value::Int(value));
    let count = ChoiceEnum::Range { default: 4, min: 2, max: 8 };
    let kinds = ChoiceEnum::Flags { default: kind, flags: vec![kind] };
    serialize(Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![
            Property::new(
                SPA_PARAM_BUFFERS_buffers,
                Value::Choice(ChoiceValue::Int(Choice(ChoiceFlags::empty(), count))),
            ),
            int(SPA_PARAM_BUFFERS_blocks, 1),
            int(SPA_PARAM_BUFFERS_size, stride * agreed.size.1),
            int(SPA_PARAM_BUFFERS_stride, stride),
            Property::new(
                SPA_PARAM_BUFFERS_dataType,
                Value::Choice(ChoiceValue::Int(Choice(ChoiceFlags::empty(), kinds))),
            ),
        ],
    })
}

/// The layouts a format offers, from a pod's value.
fn modifiers_in(pod: &Pod) -> Vec<Modifier> {
    let Ok((_, value)) = PodDeserializer::deserialize_from::<Value>(pod.as_bytes()) else {
        return Vec::new();
    };
    let of = |v: i64| Modifier::from(v as u64);
    match value {
        Value::Long(one) => vec![of(one)],
        Value::Choice(ChoiceValue::Long(Choice(_, ChoiceEnum::Enum { default, alternatives }))) => {
            let mut all: Vec<_> = alternatives.into_iter().map(of).collect();
            if !all.contains(&of(default)) {
                all.insert(0, of(default));
            }
            all
        }
        _ => Vec::new(),
    }
}

/// The app chose a format. With a choice of GPU layouts left to us, we pick
/// one we can draw into and offer only that; once all is fixed, we say what
/// buffers we make.
fn format_chosen(stream: &pw::stream::Stream, shared: &Rc<RefCell<Shared>>, pod: &Pod) {
    let mut info = VideoInfoRaw::new();
    if info.parse(pod).is_err() {
        return;
    }
    let Some(&(fourcc, video)) = FORMATS.iter().find(|(_, video)| *video == info.format()) else {
        return warn!("a screen share asked for {:?}", info.format());
    };
    let key = Id(FormatProperties::VideoModifier.as_raw());
    let prop = pod.as_object().ok().and_then(|object| object.find_prop(key));
    let mut s = shared.borrow_mut();
    let size = (info.size().width as i32, info.size().height as i32);
    let modifier = match prop {
        Some(prop) if prop.flags().contains(PodPropFlags::DONT_FIXATE) => {
            let offered = modifiers_in(prop.value());
            let tried = s.gbm.as_mut().map(|gbm| {
                let buffer = gbm.create_buffer(size.0 as u32, size.1 as u32, fourcc, &offered);
                buffer.map(|buffer| buffer.format().modifier)
            });
            let mut params = s.offers();
            match tried {
                Some(Ok(chosen)) => {
                    params.insert(0, format_pod(video, Mods::One(chosen), size, s.fps));
                }
                // The next offer is shared memory only.
                _ => {
                    warn!("no GPU memory for a screen share, it goes through memory");
                    s.gbm = None;
                    params = s.offers();
                }
            }
            drop(s);
            let mut pods: Vec<&Pod> = params.iter().filter_map(|p| Pod::from_bytes(p)).collect();
            if let Err(error) = stream.update_params(&mut pods) {
                warn!("could not offer a screen share: {error}");
            }
            return;
        }
        Some(_) => Some(Modifier::from(info.modifier())),
        None => None,
    };
    let max = info.max_framerate();
    let fps = if max.num > 0 && max.denom > 0 { (max.num / max.denom).max(1) } else { s.fps };
    let agreed = Agreed { fourcc, modifier, size, fps: fps.min(s.fps) };
    info!("sharing the screen as {agreed:?}");
    s.agreed = Some(agreed);
    drop(s);
    let buffers = buffers_pod(&agreed);
    let mut pods: Vec<&Pod> = Pod::from_bytes(&buffers).into_iter().collect();
    if let Err(error) = stream.update_params(&mut pods) {
        warn!("could not agree on buffers for a screen share: {error}");
    }
}

/// PipeWire wants a buffer: we make its memory ourselves.
///
/// # Safety
/// `buffer` comes from PipeWire, with the parts our buffers param asked for.
unsafe fn add_buffer(shared: &Rc<RefCell<Shared>>, buffer: *mut pw::sys::pw_buffer) {
    use spa::sys::*;
    let mut s = shared.borrow_mut();
    let Some(agreed) = s.agreed else { return };
    // SAFETY: see above.
    let spa = unsafe { (*buffer).buffer };
    if spa.is_null() || unsafe { (*spa).n_datas } < 1 {
        return;
    }
    // SAFETY: there is at least one part.
    let data = unsafe { &mut *(*spa).datas };
    let (w, h) = (agreed.size.0 as u32, agreed.size.1 as u32);
    let wants = |kind: u32| data.type_ & (1 << kind) != 0;
    let made = match agreed.modifier {
        Some(modifier) if wants(SPA_DATA_DmaBuf) => {
            let Some(gbm) = s.gbm.as_mut() else { return };
            let made = match gbm.create_buffer(w, h, agreed.fourcc, &[modifier]) {
                Ok(made) => made.export(),
                Err(error) => return warn!("no GPU memory for a screen share: {error}"),
            };
            let dmabuf = match made {
                Ok(dmabuf) => dmabuf,
                Err(error) => return warn!("no GPU memory for a screen share: {error}"),
            };
            let (fd, offset, stride) = {
                let fd = dmabuf.handles().next().map(|fd| fd.as_raw_fd());
                (fd, dmabuf.offsets().next(), dmabuf.strides().next())
            };
            let (Some(fd), Some(offset), Some(stride)) = (fd, offset, stride) else { return };
            data.type_ = SPA_DATA_DmaBuf;
            data.flags = SPA_DATA_FLAG_READWRITE;
            data.fd = i64::from(fd);
            data.mapoffset = 0;
            data.maxsize = stride * h;
            data.data = std::ptr::null_mut();
            // SAFETY: every part has its chunk.
            if let Some(chunk) = unsafe { data.chunk.as_mut() } {
                (chunk.offset, chunk.stride, chunk.size) = (offset, stride as i32, stride * h);
            }
            (fd, Slot::Gpu { dmabuf, drawn: 0 })
        }
        None if wants(SPA_DATA_MemFd) => {
            let len = (w * 4 * h) as usize;
            // SAFETY: plain calls with checked results.
            let fd =
                unsafe { libc::memfd_create(c"jelly-screen-share".as_ptr(), libc::MFD_CLOEXEC) };
            if fd < 0 {
                return warn!("no memory for a screen share");
            }
            // SAFETY: just made, owned by nobody else.
            let owned = unsafe { OwnedFd::from_raw_fd(fd) };
            if unsafe { libc::ftruncate(fd, len as libc::off_t) } < 0 {
                return warn!("no memory for a screen share");
            }
            let flags = libc::PROT_READ | libc::PROT_WRITE;
            let map =
                unsafe { libc::mmap(std::ptr::null_mut(), len, flags, libc::MAP_SHARED, fd, 0) };
            if map == libc::MAP_FAILED {
                return warn!("no memory for a screen share");
            }
            data.type_ = SPA_DATA_MemFd;
            data.flags = SPA_DATA_FLAG_READWRITE;
            data.fd = i64::from(fd);
            data.mapoffset = 0;
            data.maxsize = len as u32;
            data.data = map;
            if let Some(chunk) = unsafe { data.chunk.as_mut() } {
                (chunk.offset, chunk.stride, chunk.size) = (0, (w * 4) as i32, len as u32);
            }
            (fd, Slot::Memory { _fd: owned, map: map.cast(), len })
        }
        _ => return,
    };
    s.slots.insert(made.0, made.1);
}

/// The file of a buffer's first part.
///
/// # Safety
/// `buffer` comes from PipeWire.
unsafe fn fd_of(buffer: *mut pw::sys::pw_buffer) -> Option<RawFd> {
    // SAFETY: see above.
    let spa = unsafe { buffer.as_ref()?.buffer.as_ref()? };
    (spa.n_datas > 0).then(|| unsafe { (*spa.datas).fd as RawFd })
}

impl Cast {
    fn new(
        jelly: &Jelly,
        target: CastTarget,
        cursor: bool,
        conn: u64,
        link: UnixStream,
    ) -> Res<Cast> {
        let pipewire = jelly.pipewire.as_ref().ok_or("PipeWire is not running")?;
        let (size, _) = jelly.cast_size(&target).ok_or("nothing to share")?;
        let fps = jelly.cast_fps(&target);
        let info = jelly.cast_info(&target).ok_or("nothing to share")?;
        let gbm = jelly.gbm.clone().map(|gpu| GbmAllocator::new(gpu, GbmBufferFlags::RENDERING));
        let shared = Rc::new(RefCell::new(Shared {
            asker: Some(link.try_clone()?),
            info,
            streaming: false,
            ended: false,
            size,
            fps,
            dma: Vec::new(),
            gbm,
            agreed: None,
            slots: HashMap::new(),
        }));
        let stream = StreamRc::new(
            pipewire.core.clone(),
            "jelly-screen-share",
            properties! {
                *pw::keys::MEDIA_CLASS => "Video/Source",
                *pw::keys::MEDIA_ROLE => "Screen",
                *pw::keys::NODE_NAME => "jelly-screen-share",
            },
        )?;
        let listener = stream
            .add_local_listener_with_user_data(shared.clone())
            .state_changed(|stream, shared, _, new| {
                let mut s = shared.borrow_mut();
                s.streaming = matches!(new, StreamState::Streaming);
                match new {
                    StreamState::Paused | StreamState::Streaming if s.asker.is_some() => {
                        let info = CastInfo { node: stream.node_id(), ..s.info.clone() };
                        s.answer(&Reply::Cast(info));
                    }
                    StreamState::Error(why) => {
                        warn!("a screen share failed: {why}");
                        s.answer(&Reply::Error(why));
                        s.ended = true;
                    }
                    StreamState::Unconnected => s.ended = true,
                    _ => {}
                }
            })
            .param_changed(|stream, shared, id, pod| {
                if let Some(pod) = pod.filter(|_| id == ParamType::Format.as_raw()) {
                    format_chosen(stream, shared, pod);
                }
            })
            .add_buffer(|_, shared, buffer| {
                // SAFETY: straight from PipeWire.
                unsafe { add_buffer(shared, buffer) }
            })
            .remove_buffer(|_, shared, buffer| {
                // SAFETY: straight from PipeWire.
                if let Some(fd) = unsafe { fd_of(buffer) } {
                    shared.borrow_mut().slots.remove(&fd);
                }
            })
            .register()?;
        Ok(Cast {
            _listener: listener,
            stream,
            shared,
            target,
            cursor,
            conn,
            link,
            fresh: true,
            last: None,
            wake: None,
            painter: Default::default(),
        })
    }

    fn connect(&self, dma: Vec<(Fourcc, Vec<Modifier>)>) -> Res<()> {
        self.shared.borrow_mut().dma = dma;
        let offers = self.shared.borrow().offers();
        let mut pods: Vec<&Pod> = offers.iter().filter_map(|p| Pod::from_bytes(p)).collect();
        let flags = StreamFlags::DRIVER | StreamFlags::ALLOC_BUFFERS;
        self.stream.connect(Direction::Output, None, flags, &mut pods)?;
        Ok(())
    }

    /// Offers everything anew at another size.
    fn resize(&self, size: (i32, i32)) {
        let offers = {
            let mut s = self.shared.borrow_mut();
            (s.size, s.agreed) = (size, None);
            s.offers()
        };
        let mut pods: Vec<&Pod> = offers.iter().filter_map(|p| Pod::from_bytes(p)).collect();
        if let Err(error) = self.stream.update_params(&mut pods) {
            warn!("could not resize a screen share: {error}");
        }
    }

    pub fn shows_window(&self, id: WindowId) -> bool {
        self.target == CastTarget::Window(id.0)
    }
}

impl Jelly {
    /// The portal asked to share a monitor or a window. The answer goes to
    /// `link` once PipeWire has the stream.
    pub fn start_cast(
        &mut self,
        target: CastTarget,
        cursor: bool,
        conn: u64,
        link: UnixStream,
    ) -> Res<()> {
        if self.pipewire.is_none() {
            self.pipewire = Some(PipeWire::connect(self)?);
        }
        let codes: Vec<Fourcc> = FORMATS.iter().map(|(code, _)| *code).collect();
        let dma = self.dma_formats(&codes).unwrap_or_default();
        let cast = Cast::new(self, target, cursor, conn, link)?;
        cast.connect(dma)?;
        info!("sharing {:?}", cast.target);
        self.casts.push(cast);
        // The chooser is done.
        self.thumb_painters.clear();
        Ok(())
    }

    /// The portal's connection closed: the shares it asked for end.
    pub fn end_casts_of(&mut self, conn: u64) {
        let (gone, kept): (Vec<Cast>, Vec<Cast>) =
            std::mem::take(&mut self.casts).into_iter().partition(|c| c.conn == conn);
        self.casts = kept;
        self.drop_casts(gone);
    }

    fn drop_casts(&mut self, gone: Vec<Cast>) {
        for cast in gone {
            info!("stopped sharing {:?}", cast.target);
            if let Some(wake) = cast.wake {
                self.handle.remove(wake);
            }
            let _ = cast.link.shutdown(Shutdown::Both);
        }
    }

    /// A monitor was drawn.
    pub fn mark_casts(&mut self, output: &Output) {
        let name = CastTarget::Monitor(output.name());
        self.casts.iter_mut().filter(|c| c.target == name).for_each(|c| c.fresh = true);
    }

    /// A window drew something new.
    pub fn cast_committed(&mut self, root: &WlSurface) {
        let Some(win) = self.windows.iter().find(|win| win.surface() == root) else { return };
        let id = win.id;
        self.casts.iter_mut().filter(|c| c.shows_window(id)).for_each(|c| c.fresh = true);
    }

    /// The size of what is shared in pixels, and their scale.
    fn cast_size(&self, target: &CastTarget) -> Option<((i32, i32), f64)> {
        match target {
            CastTarget::Monitor(name) => {
                let screen = self.screens.iter().find(|s| s.output.name() == *name)?;
                let mode = screen.output.current_mode()?;
                Some(((mode.size.w, mode.size.h), screen.output.current_scale().fractional_scale()))
            }
            CastTarget::Window(id) => {
                let win = self.win(WindowId(*id))?;
                let scale = self.window_scale(win.id);
                let size =
                    win.window.geometry().size.to_f64().to_physical(scale).to_i32_round::<i32>();
                (size.w > 0 && size.h > 0).then_some(((size.w, size.h), scale))
            }
        }
    }

    /// The scale of the monitor a window is on, or of the one in use.
    fn window_scale(&self, id: WindowId) -> f64 {
        let on = self.visible.iter().find(|(_, window)| *window == id).map(|(on, _)| *on);
        let on = on.or(self.desktop.current_output());
        let screen = self.screens.iter().find(|s| Some(s.id) == on).or(self.screens.first());
        screen.map_or(1.0, |s| s.output.current_scale().fractional_scale())
    }

    fn cast_fps(&self, target: &CastTarget) -> u32 {
        let name = match target {
            CastTarget::Monitor(name) => Some(name.clone()),
            CastTarget::Window(_) => None,
        };
        let screen = self.screens.iter().find(|s| Some(s.output.name()) == name);
        let screen = screen.or(self.screens.first());
        let refresh = screen.and_then(|s| s.output.current_mode()).map_or(60_000, |m| m.refresh);
        ((refresh + 500) / 1000).clamp(1, MAX_FPS as i32) as u32
    }

    /// What the portal tells the app: the size in logical pixels and, for a
    /// monitor, where it is.
    fn cast_info(&self, target: &CastTarget) -> Option<CastInfo> {
        match target {
            CastTarget::Monitor(name) => {
                let area = self.screens.iter().find(|s| s.output.name() == *name)?.area();
                let (size, position) = ([area.size.w, area.size.h], [area.loc.x, area.loc.y]);
                Some(CastInfo { node: 0, size, position: Some(position) })
            }
            CastTarget::Window(id) => {
                let size = self.win(WindowId(*id))?.window.geometry().size;
                Some(CastInfo { node: 0, size: [size.w, size.h], position: None })
            }
        }
    }

    /// What is shared, drawn at `scale`.
    fn cast_scene(
        &mut self,
        renderer: &mut GlesRenderer,
        target: &CastTarget,
        scale: f64,
        cursor: bool,
    ) -> Option<Vec<Scene>> {
        match target {
            CastTarget::Monitor(name) => {
                let at = self.screens.iter().position(|s| s.output.name() == *name)?;
                Some(self.scene(renderer, at, cursor))
            }
            CastTarget::Window(id) => {
                let win = self.win(WindowId(*id))?;
                // Its own edges at the corner, without the shadow it draws.
                let corner =
                    win.window.geometry().loc.to_f64().to_physical(scale).to_i32_round::<i32>();
                let at = Point::<i32, Physical>::from((-corner.x, -corner.y));
                Some(win.window.render_elements(renderer, at, Scale::from(scale), 1.0))
            }
        }
    }

    /// Gives a new frame to every share whose picture changed. Runs at the
    /// end of every turn of the main loop.
    pub fn serve_casts(&mut self) {
        let mut gone = Vec::new();
        for at in 0..self.casts.len() {
            if self.casts[at].shared.borrow().ended {
                gone.push(at);
                continue;
            }
            let target = self.casts[at].target.clone();
            let Some((size, scale)) = self.cast_size(&target) else {
                gone.push(at);
                continue;
            };
            let cast = &mut self.casts[at];
            let (agreed, streaming, offered) = {
                let s = cast.shared.borrow();
                (s.agreed, s.streaming, s.size)
            };
            if offered != size {
                cast.resize(size);
                cast.fresh = true;
                continue;
            }
            let Some(agreed) = agreed.filter(|_| streaming && cast.fresh) else { continue };
            // A window stays still while the screen is locked.
            if matches!(target, CastTarget::Window(_)) && self.lock.is_some() {
                continue;
            }
            let pace = Duration::from_secs(1) / agreed.fps;
            if let Some(wait) = cast.last.map(|last| pace.saturating_sub(last.elapsed()))
                && !wait.is_zero()
            {
                if cast.wake.is_none() {
                    let id = cast.conn;
                    // cost: one wake per frame a paced cast skips; none without a consumer.
                    let timer = Timer::from_duration(wait);
                    let woken = self.handle.insert_source(timer, move |_, _, jelly| {
                        // The turn ends and the frame comes.
                        for cast in jelly.casts.iter_mut().filter(|c| c.conn == id) {
                            cast.wake = None;
                        }
                        TimeoutAction::Drop
                    });
                    self.casts[at].wake = woken.ok();
                }
                continue;
            }
            match self.cast_frame(at, &target, agreed, scale) {
                Ok(true) => {
                    let cast = &mut self.casts[at];
                    (cast.fresh, cast.last) = (false, Some(Instant::now()));
                    if let CastTarget::Window(id) = target {
                        self.keep_drawing(WindowId(id));
                    }
                }
                // No buffer free: the app is busy with the last ones.
                Ok(false) => {}
                Err(error) => {
                    warn!("could not share the screen: {error}");
                    self.casts[at].fresh = false;
                }
            }
        }
        let gone = gone.into_iter().rev().map(|at| self.casts.remove(at)).collect();
        self.drop_casts(gone);
    }

    /// A shared window hears it may draw again, even where nobody sees it.
    fn keep_drawing(&self, id: WindowId) {
        let (Some(win), Some(screen)) = (self.win(id), self.screens.first()) else { return };
        let output = screen.output.clone();
        let time: Duration = self.clock.now().into();
        win.window.send_frame(&output, time, None, |_, _| Some(output.clone()));
    }

    /// Draws one frame into a free buffer of the stream. `false`: none was free.
    fn cast_frame(
        &mut self,
        at: usize,
        target: &CastTarget,
        agreed: Agreed,
        scale: f64,
    ) -> Res<bool> {
        let cast = &self.casts[at];
        let cursor = cast.cursor;
        let stream = cast.stream.clone();
        let shared = cast.shared.clone();
        let mut painter = std::mem::take(&mut self.casts[at].painter);
        // SAFETY: handed back with `queue_raw_buffer` below.
        let buffer = unsafe { stream.dequeue_raw_buffer() };
        if buffer.is_null() {
            self.casts[at].painter = painter;
            return Ok(false);
        }
        let mut backend = std::mem::replace(&mut self.backend, Backend::None);
        let drawn = match backend.renderer() {
            Some(renderer) => {
                let to = (target, &shared, buffer);
                self.fill_cast(renderer, &mut painter, to, agreed, scale, cursor)
            }
            None => Err("nothing draws".into()),
        };
        self.backend = backend;
        self.casts[at].painter = painter;
        // SAFETY: dequeued above. An empty one tells the app nothing new.
        unsafe {
            if drawn.is_err()
                && let Some(spa) = (*buffer).buffer.as_mut()
                && spa.n_datas > 0
                && let Some(chunk) = (*spa.datas).chunk.as_mut()
            {
                chunk.size = 0;
            }
            stream.queue_raw_buffer(buffer);
        }
        // We drive: the frame goes out now, not with some later cycle.
        if let Err(error) = stream.trigger_process() {
            warn!("could not send a frame of a screen share: {error}");
        }
        drawn.map(|_| true)
    }

    fn fill_cast(
        &mut self,
        renderer: &mut GlesRenderer,
        painter: &mut crate::capture::Painter,
        (target, shared, buffer): (&CastTarget, &Rc<RefCell<Shared>>, *mut pw::sys::pw_buffer),
        agreed: Agreed,
        scale: f64,
        cursor: bool,
    ) -> Res<()> {
        // SAFETY: a buffer of this stream, just dequeued.
        let fd = unsafe { fd_of(buffer) }.ok_or("an empty buffer")?;
        let scene = self.cast_scene(renderer, target, scale, cursor).ok_or("nothing to share")?;
        let mut s = shared.borrow_mut();
        match s.slots.get_mut(&fd).ok_or("a buffer that is not ours")? {
            Slot::Gpu { dmabuf, drawn } => {
                let age = if *drawn == 0 { 0 } else { (painter.frames + 1 - *drawn) as usize };
                painter.draw_into(renderer, dmabuf, age, agreed.size, scale, &scene)?;
                *drawn = painter.frames;
                Ok(())
            }
            Slot::Memory { map, len, .. } => {
                let read = painter.pixels(renderer, agreed.size, scale, &scene, agreed.fourcc)?;
                let count = read.len().min(*len);
                // SAFETY: our mapping, `len` long.
                unsafe { map.copy_from_nonoverlapping(read.as_ptr(), count) };
                Ok(())
            }
        }
    }

    // Small pictures for the chooser

    /// Draws every monitor and window this wide and writes them as PNG
    /// files for the shell's chooser.
    pub fn thumbnails(&mut self, width: u32) {
        let Some(dir) = thumbnail_dir() else { return };
        let width = f64::from(width.clamp(16, 1024));
        let mut backend = std::mem::replace(&mut self.backend, Backend::None);
        let mut made = Vec::new();
        let mut painters = std::mem::take(&mut self.thumb_painters);
        let mut kept = HashMap::new();
        if let Some(renderer) = backend.renderer() {
            for at in 0..self.screens.len() {
                let output = self.screens[at].output.clone();
                let (Some(mode), scale) = (output.current_mode(), output.current_scale()) else {
                    continue;
                };
                let k = (width / f64::from(mode.size.w)).min(1.0);
                let size = small(mode.size.w, mode.size.h, k);
                let scene = self.scene(renderer, at, false);
                let origin = Point::<i32, Physical>::from((0, 0));
                let scene: Vec<_> = scene
                    .into_iter()
                    .map(|e| RescaleRenderElement::from_element(e, origin, k))
                    .collect();
                let name = format!("m-{}", output.name());
                let mut painter = painters.remove(&name).unwrap_or_default();
                let fractional = scale.fractional_scale();
                match painter.pixels(renderer, size, fractional, &scene, Fourcc::Abgr8888) {
                    Ok(read) => made.push((name.clone(), read, size)),
                    Err(error) => warn!("no picture of {}: {error}", output.name()),
                }
                kept.insert(name, painter);
            }
            for win in &self.windows {
                let geometry = win.window.geometry();
                if geometry.size.w <= 0 || geometry.size.h <= 0 {
                    continue;
                }
                let k = width / f64::from(geometry.size.w);
                let size = small(geometry.size.w, geometry.size.h, k);
                let corner = geometry.loc.to_f64().to_physical(k).to_i32_round::<i32>();
                let at = Point::<i32, Physical>::from((-corner.x, -corner.y));
                let scene: Vec<Scene> =
                    win.window.render_elements(renderer, at, Scale::from(k), 1.0);
                let name = format!("w-{}", win.id.0);
                let mut painter = painters.remove(&name).unwrap_or_default();
                match painter.pixels(renderer, size, k, &scene, Fourcc::Abgr8888) {
                    Ok(read) => made.push((name.clone(), read, size)),
                    Err(error) => warn!("no picture of a window: {error}"),
                }
                kept.insert(name, painter);
            }
        }
        self.backend = backend;
        // Those of windows gone are dropped with the rest of `painters`.
        self.thumb_painters = kept;
        self.forget_thumbs_later();
        // Packing them takes too long for the main loop.
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(&dir);
            let names: Vec<String> = made.iter().map(|(name, ..)| format!("{name}.png")).collect();
            for (name, read, size) in made {
                let path = dir.join(format!("{name}.png"));
                let saved = crate::capture::encode(&read, size)
                    .and_then(|file| crate::capture::save(&path, &file));
                if let Err(error) = saved {
                    warn!("could not save {}: {error}", path.display());
                }
            }
            // Windows closed since: their pictures go.
            let old = std::fs::read_dir(&dir).into_iter().flatten().flatten();
            for entry in old {
                let (path, name) = (entry.path(), entry.file_name());
                let png = path.extension().is_some_and(|end| end == "png");
                if png && !names.iter().any(|kept| name == kept.as_str()) {
                    let _ = std::fs::remove_file(path);
                }
            }
        });
    }
}

impl Jelly {
    /// The chooser asks every 650 ms while open; once it stops (a share
    /// chosen, or none), what drew its pictures goes.
    fn forget_thumbs_later(&mut self) {
        const STOPPED: Duration = Duration::from_secs(3);
        let now = Instant::now();
        if let Some((asked, _)) = &mut self.thumbs_asked {
            *asked = now;
            return;
        }
        // cost: one wake each 3 s while the chooser is open, and one after.
        let timer = Timer::from_duration(STOPPED);
        let added = self.handle.insert_source(timer, |_, _, jelly| {
            let asked = jelly.thumbs_asked.as_ref().map(|(asked, _)| asked.elapsed());
            match asked {
                Some(since) if since < STOPPED => {
                    // cost: as above.
                    TimeoutAction::ToDuration(STOPPED - since)
                }
                _ => {
                    jelly.thumbs_asked = None;
                    jelly.thumb_painters.clear();
                    TimeoutAction::Drop
                }
            }
        });
        if let Ok(token) = added {
            self.thumbs_asked = Some((now, token));
        }
    }
}

fn small(w: i32, h: i32, k: f64) -> (i32, i32) {
    let side = |v: i32| ((f64::from(v) * k).round() as i32).max(1);
    (side(w), side(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(bytes: &[u8]) -> Object {
        match PodDeserializer::deserialize_from::<Value>(bytes).unwrap().1 {
            Value::Object(object) => object,
            other => panic!("not an object: {other:?}"),
        }
    }

    fn prop(object: &Object, key: FormatProperties) -> Option<&Property> {
        object.properties.iter().find(|p| p.key == key.as_raw())
    }

    #[test]
    fn gpu_formats_come_first_and_leave_the_layout_open() {
        let linear = Modifier::Linear;
        let shared = Shared {
            asker: None,
            info: CastInfo { node: 0, size: [1, 1], position: None },
            streaming: false,
            ended: false,
            size: (1920, 1080),
            fps: 60,
            dma: vec![(Fourcc::Xrgb8888, vec![linear])],
            gbm: None,
            agreed: None,
            slots: HashMap::new(),
        };
        // Without a GPU allocator only shared memory is offered, all four.
        let offers = shared.offers();
        assert_eq!(offers.len(), 4);
        for offer in &offers {
            let object = object(offer);
            assert_eq!(object.id, ParamType::EnumFormat.as_raw());
            assert!(prop(&object, FormatProperties::VideoModifier).is_none());
            let size = prop(&object, FormatProperties::VideoSize).unwrap();
            let want = spa::utils::Rectangle { width: 1920, height: 1080 };
            assert_eq!(size.value, Value::Rectangle(want));
        }
        // A choice of layouts is mandatory and left for us to fix.
        let open = object(&format_pod(VideoFormat::BGRx, Mods::Choice(&[linear]), (8, 8), 30));
        let modifier = prop(&open, FormatProperties::VideoModifier).unwrap();
        assert!(modifier.flags.contains(PropertyFlags::MANDATORY | PropertyFlags::DONT_FIXATE));
        let fixed = object(&format_pod(VideoFormat::BGRx, Mods::One(linear), (8, 8), 30));
        let modifier = prop(&fixed, FormatProperties::VideoModifier).unwrap();
        assert!(!modifier.flags.contains(PropertyFlags::DONT_FIXATE));
        assert_eq!(modifier.value, Value::Long(u64::from(linear) as i64));
    }

    #[test]
    fn layouts_are_read_back_from_a_choice() {
        let list = [Modifier::Linear, Modifier::from(0x0100_0000_0000_0001)];
        let pod = format_pod(VideoFormat::BGRA, Mods::Choice(&list), (8, 8), 60);
        let pod = Pod::from_bytes(&pod).unwrap();
        let key = Id(FormatProperties::VideoModifier.as_raw());
        let prop = pod.as_object().unwrap().find_prop(key).unwrap();
        assert_eq!(modifiers_in(prop.value()), list);
    }

    #[test]
    fn buffers_say_what_memory_they_are() {
        let agreed = Agreed { fourcc: Fourcc::Xrgb8888, modifier: None, size: (100, 50), fps: 30 };
        let object = object(&buffers_pod(&agreed));
        let int = |key| object.properties.iter().find(|p| p.key == key).map(|p| p.value.clone());
        assert_eq!(int(spa::sys::SPA_PARAM_BUFFERS_stride), Some(Value::Int(400)));
        assert_eq!(int(spa::sys::SPA_PARAM_BUFFERS_size), Some(Value::Int(20_000)));
        let memory = (1u32 << spa::sys::SPA_DATA_MemFd) as i32;
        let kinds = ChoiceEnum::Flags { default: memory, flags: vec![memory] };
        let kinds = Value::Choice(ChoiceValue::Int(Choice(ChoiceFlags::empty(), kinds)));
        assert_eq!(int(spa::sys::SPA_PARAM_BUFFERS_dataType), Some(kinds));
    }
}
