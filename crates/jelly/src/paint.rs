//! What can be on a screen, and the shaders that draw it.

use std::rc::Rc;

use jelly_glass::{GlassElement, GlassPrograms};
use smithay::{
    backend::renderer::{
        element::{
            Element, Id, Kind, RenderElement, UnderlyingStorage,
            memory::MemoryRenderBufferRenderElement,
            render_elements,
            solid::SolidColorRenderElement,
            surface::{WaylandSurfaceRenderElement, WaylandSurfaceTexture},
            utils::{CropRenderElement, RescaleRenderElement},
        },
        gles::{
            GlesError, GlesFrame, GlesPixelProgram, GlesRenderer, GlesTexProgram, GlesTexture,
            Uniform, UniformName, UniformType,
        },
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform, user_data::UserDataMap},
};

/// Moved, stretched and cut to a part of the screen.
pub type Fitted<E> = CropRenderElement<RescaleRenderElement<E>>;

render_elements! {
    pub Scene<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Window=Rounded<Fitted<WaylandSurfaceRenderElement<GlesRenderer>>>,
    Ghost=Rounded<Fitted<Still>>,
    Picture=MemoryRenderBufferRenderElement<GlesRenderer>,
    Plain=SolidColorRenderElement,
    Still=Still,
    Frame=Frame,
    Mark=Mark,
    Glass=GlassElement,
}

pub struct Shaders {
    pub glass: Rc<GlassPrograms>,
    rounded: GlesTexProgram,
    frame: GlesPixelProgram,
    mark: GlesPixelProgram,
    pub wall: GlesPixelProgram,
}

impl Shaders {
    pub fn new(renderer: &mut GlesRenderer) -> Result<Shaders, Box<dyn std::error::Error>> {
        let name = |name, kind| UniformName::new(name, kind);
        let shape = include_str!("shape.glsl");
        let rounded = include_str!("rounded.frag").replace("//_SHAPE_", shape);
        let frame = include_str!("frame.frag").replace("//_SHAPE_", shape);
        let rounded_names = [name("u_rect", UniformType::_4f), name("u_look", UniformType::_2f)];
        let frame_names = [
            name("u_fill", UniformType::_4f),
            name("u_edge", UniformType::_4f),
            name("u_look", UniformType::_4f),
        ];
        Ok(Shaders {
            glass: Rc::new(GlassPrograms::new(renderer)?),
            rounded: renderer.compile_custom_texture_shader(rounded, &rounded_names)?,
            frame: renderer.compile_custom_pixel_shader(frame, &frame_names)?,
            mark: renderer.compile_custom_pixel_shader(
                include_str!("pointer.frag"),
                &[
                    name("u_shape", UniformType::_4f),
                    name("u_move", UniformType::_4f),
                    name("u_fill", UniformType::_4f),
                    name("u_edge", UniformType::_4f),
                    name("u_accent", UniformType::_4f),
                    name("u_unit", UniformType::_1f),
                    name("u_place", UniformType::_4f),
                ],
            )?,
            wall: renderer.compile_custom_pixel_shader(include_str!("wall.frag"), &[])?,
        })
    }

    /// Rounds the corners of `clip`, in output pixels.
    pub fn round<E: Element>(
        &self,
        inner: E,
        clip: Rectangle<f64, Physical>,
        radius: f32,
        zoom: f32,
    ) -> Rounded<E> {
        Rounded { inner, clip, radius, zoom, program: self.rounded.clone() }
    }

    pub fn frame(
        &self,
        id: Id,
        place: Rectangle<f64, Physical>,
        radius: f32,
        look: FrameLook,
    ) -> Frame {
        Frame { id, place, radius, look, program: self.frame.clone() }
    }

    /// Jelly's pointer with its hotspot at `at`, `unit` screen pixels to
    /// one of its own.
    pub fn mark(&self, id: Id, at: Point<f64, Physical>, unit: f32, look: MarkLook) -> Mark {
        Mark { id, at, unit, look, program: self.mark.clone() }
    }
}

/// Counts as another version for every other set of values.
pub fn fingerprint(values: impl Iterator<Item = f32>) -> CommitCounter {
    let hash = values.fold(17u64, |hash, value| {
        (hash ^ u64::from(value.to_bits())).wrapping_mul(0x0100_0000_01b3).rotate_left(23)
    });
    CommitCounter::from(hash as usize)
}

/// How far corners reach along the edges, see shape.glsl.
fn corner_reach(radius: f32) -> f64 {
    f64::from(radius) * 1.35
}

/// Cuts an element to a rectangle with round corners.
pub struct Rounded<E> {
    inner: E,
    clip: Rectangle<f64, Physical>,
    radius: f32,
    /// Below 1 it is drawn smaller than it is and needs more samples.
    zoom: f32,
    program: GlesTexProgram,
}

impl<E: Element> Element for Rounded<E> {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }

    /// Without the corners, where something behind shows.
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        let place = self.inner.geometry(scale);
        let reach = corner_reach(self.radius);
        let (from, to) = (self.clip.loc, self.clip.loc + self.clip.size);
        let part = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let (x0, y0) = (x0.ceil() as i32, y0.ceil() as i32);
            let (w, h) = ((x1.floor() as i32 - x0).max(0), (y1.floor() as i32 - y0).max(0));
            Rectangle::<i32, Physical>::new((x0, y0).into(), (w, h).into())
        };
        let bands = [
            part(from.x, from.y + reach, to.x, to.y - reach),
            part(from.x + reach, from.y, to.x - reach, from.y + reach),
            part(from.x + reach, to.y - reach, to.x - reach, to.y),
        ];
        let regions = self.inner.opaque_regions(scale);
        let cut = regions.iter().flat_map(|region| {
            let region = Rectangle::new(region.loc + place.loc, region.size);
            bands.iter().filter_map(move |band| band.intersection(region))
        });
        cut.filter(|r| !r.is_empty()).map(|r| Rectangle::new(r.loc - place.loc, r.size)).collect()
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl<E: RenderElement<GlesRenderer>> RenderElement<GlesRenderer> for Rounded<E> {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let (from, to) = (self.clip.loc, self.clip.loc + self.clip.size);
        let place = [from.x as f32, from.y as f32, to.x as f32, to.y as f32];
        let uniforms = vec![
            Uniform::new("u_rect", jelly_glass::on_framebuffer(frame, place)),
            Uniform::new("u_look", (self.radius, self.zoom)),
        ];
        frame.override_default_tex_program(self.program.clone(), uniforms);
        let result = self.inner.draw(frame, src, dst, damage, opaque_regions, cache);
        frame.clear_tex_program_override();
        result
    }
}

/// A texture that does not change any more, like the last picture of a window
/// that was closed.
#[derive(Clone, Debug)]
pub struct Still {
    id: Id,
    texture: GlesTexture,
    src: Rectangle<f64, Buffer>,
    place: Rectangle<f64, Physical>,
    transform: Transform,
    alpha: f32,
    opaque: bool,
    /// Changes when the texture does, so what it covers is drawn again.
    commit: CommitCounter,
}

impl Still {
    pub fn new(
        id: Id,
        texture: GlesTexture,
        place: Rectangle<f64, Physical>,
        opaque: bool,
    ) -> Still {
        use smithay::backend::renderer::Texture;
        let src = Rectangle::from_size(texture.size().to_f64());
        let (transform, alpha, commit) = (Transform::Normal, 1.0, CommitCounter::default());
        Still { id, texture, src, place, transform, alpha, opaque, commit }
    }

    /// Only the middle of the picture, as much as fills its place without
    /// stretching it: a video wallpaper on a monitor of another shape.
    pub fn fill(mut self) -> Still {
        let (w, h) = (self.src.size.w, self.src.size.h);
        let (pw, ph) = (self.place.size.w, self.place.size.h);
        if w > 0.0 && h > 0.0 && pw > 0.0 && ph > 0.0 {
            let by = (pw / w).max(ph / h);
            let size = Size::from((pw / by, ph / by));
            let at = Point::from(((w - size.w) / 2.0, (h - size.h) / 2.0));
            self.src = Rectangle::new(self.src.loc + at, size);
        }
        self
    }

    /// The same place with another picture in it, like a new wallpaper.
    pub fn version(mut self, version: usize) -> Still {
        self.commit = CommitCounter::from(version);
        self
    }

    /// What a window shows, relative to `origin`.
    pub fn of_surface(
        element: &WaylandSurfaceRenderElement<GlesRenderer>,
        origin: Point<i32, Physical>,
        scale: f64,
    ) -> Option<Still> {
        let WaylandSurfaceTexture::Texture(texture) = element.texture() else { return None };
        let mut place = element.geometry(scale.into());
        place.loc -= origin;
        Some(Still {
            id: Id::new(),
            texture: texture.clone(),
            src: element.src(),
            place: place.to_f64(),
            transform: element.transform(),
            alpha: 1.0,
            opaque: false,
            commit: CommitCounter::default(),
        })
    }

    /// What of this picture lies in `from`, drawn at `to`, and only where
    /// that is in `room`.
    pub fn piece(
        &self,
        from: Rectangle<f64, Physical>,
        to: Rectangle<f64, Physical>,
        room: Rectangle<f64, Physical>,
        alpha: f32,
    ) -> Option<Still> {
        if from.size.w <= 0.0 || from.size.h <= 0.0 || alpha <= 0.0 {
            return None;
        }
        // Stretched from its place to its new one, then cut.
        let (bx, by) = (to.size.w / from.size.w, to.size.h / from.size.h);
        let (at, size) = (self.place.loc, self.place.size);
        let there = Rectangle::<f64, Physical>::new(
            (to.loc.x + (at.x - from.loc.x) * bx, to.loc.y + (at.y - from.loc.y) * by).into(),
            (size.w * bx, size.h * by).into(),
        );
        let place = there.intersection(to)?.intersection(room)?;
        if place.size.w < 0.5 || place.size.h < 0.5 {
            return None;
        }
        let (sx, sy) = (self.src.size.w / there.size.w, self.src.size.h / there.size.h);
        let src = Rectangle::new(
            Point::from((
                self.src.loc.x + (place.loc.x - there.loc.x) * sx,
                self.src.loc.y + (place.loc.y - there.loc.y) * sy,
            )),
            Size::from((place.size.w * sx, place.size.h * sy)),
        );
        Some(Still { id: Id::new(), src, place, alpha, opaque: false, ..self.clone() })
    }

    pub fn at(&self, origin: Point<i32, Physical>, alpha: f32) -> Still {
        let mut still = self.clone();
        still.place.loc += origin.to_f64();
        still.alpha = alpha;
        still
    }
}

impl Element for Still {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.commit
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.src
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.place.to_i32_round()
    }

    fn transform(&self) -> Transform {
        self.transform
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        let whole = Rectangle::from_size(self.geometry(scale).size);
        if self.opaque && self.alpha >= 1.0 {
            OpaqueRegions::from_slice(&[whole])
        } else {
            OpaqueRegions::default()
        }
    }

    fn alpha(&self) -> f32 {
        self.alpha
    }
}

impl RenderElement<GlesRenderer> for Still {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        _cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let (texture, transform) = (&self.texture, self.transform);
        frame.render_texture_from_to(
            texture,
            src,
            dst,
            damage,
            opaque_regions,
            transform,
            self.alpha,
            None,
            &[],
        )
    }

    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        None
    }
}

/// Colors are not premultiplied. Lengths are in output pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameLook {
    pub fill: [f32; 4],
    /// The line around it, outside.
    pub edge: [f32; 4],
    pub edge_width: f32,
    /// Strength and reach of the shadow.
    pub shadow: f32,
    pub reach: f32,
    pub alpha: f32,
}

/// A rectangle with round corners, a line around it and a shadow.
pub struct Frame {
    id: Id,
    place: Rectangle<f64, Physical>,
    radius: f32,
    look: FrameLook,
    program: GlesPixelProgram,
}

impl Frame {
    fn pad(&self) -> f64 {
        f64::from(self.look.reach.max(self.look.edge_width + 1.0)).ceil()
    }
}

impl Element for Frame {
    fn id(&self) -> &Id {
        &self.id
    }

    /// Made of everything that changes the picture but not its place.
    fn current_commit(&self) -> CommitCounter {
        let look = &self.look;
        let sizes = [self.radius, look.edge_width, look.shadow, look.reach, look.alpha];
        let within = self.place.loc - self.place.loc.to_i32_floor::<i32>().to_f64();
        let part =
            [within.x as f32, within.y as f32, self.place.size.w as f32, self.place.size.h as f32];
        let all = look.fill.iter().chain(&look.edge).chain(&sizes).chain(&part);
        fingerprint(all.copied())
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        let size = self.geometry(1.0.into()).size;
        Rectangle::from_size((f64::from(size.w), f64::from(size.h)).into())
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        let pad = self.pad();
        let mut place = self.place;
        place.loc -= Point::from((pad, pad));
        place.size += Size::from((2.0 * pad, 2.0 * pad));
        place.to_i32_up()
    }
}

impl RenderElement<GlesRenderer> for Frame {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _opaque_regions: &[Rectangle<i32, Physical>],
        _cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let look = &self.look;
        let uniforms = [
            Uniform::new("u_fill", look.fill),
            Uniform::new("u_edge", look.edge),
            Uniform::new("u_look", (self.radius, look.edge_width, look.shadow, self.pad() as f32)),
        ];
        let size: Size<i32, Buffer> = (dst.size.w, dst.size.h).into();
        let program = &self.program;
        frame.render_pixel_shader_to(program, src, dst, size, Some(damage), look.alpha, &uniforms)
    }
}

/// What Jelly's pointer shows: see pointer.frag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkLook {
    pub shape: [f32; 4],
    pub motion: [f32; 4],
    pub fill: [f32; 4],
    pub edge: [f32; 4],
    pub accent: [f32; 4],
    pub from_angle: f32,
    /// The radius of the drop's belly.
    pub round: f32,
}

/// Jelly's pointer, drawn by its shader around the hotspot.
pub struct Mark {
    id: Id,
    at: Point<f64, Physical>,
    unit: f32,
    look: MarkLook,
    program: GlesPixelProgram,
}

impl Mark {
    /// Where the hotspot lies from the middle of its whole-pixel square.
    fn within(&self) -> [f32; 2] {
        let within = self.at - self.at.to_i32_round::<i32>().to_f64();
        [within.x as f32, within.y as f32]
    }
}

/// Half the square it is drawn in, in its own pixels: the arrow, its badge,
/// the trail and the shadow fit.
const MARK_REACH: f64 = 34.0;

impl Element for Mark {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        let l = &self.look;
        let within = self.within();
        let place = [within[0], within[1], self.unit, l.from_angle, l.round];
        let all = l.shape.iter().chain(&l.motion).chain(&l.fill).chain(&l.edge).chain(&l.accent);
        fingerprint(all.chain(&place).copied())
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        let size = self.geometry(1.0.into()).size;
        Rectangle::from_size((f64::from(size.w), f64::from(size.h)).into())
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        let reach = (MARK_REACH * f64::from(self.unit)).ceil();
        // Whole pixels around the hotspot, so it lies in the middle.
        let at = self.at.to_i32_round::<i32>();
        let reach = reach as i32;
        Rectangle::new((at.x - reach, at.y - reach).into(), (2 * reach, 2 * reach).into())
    }
}

impl RenderElement<GlesRenderer> for Mark {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _opaque_regions: &[Rectangle<i32, Physical>],
        _cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let l = &self.look;
        let uniforms = [
            Uniform::new("u_shape", l.shape),
            Uniform::new("u_move", l.motion),
            Uniform::new("u_fill", l.fill),
            Uniform::new("u_edge", l.edge),
            Uniform::new("u_accent", l.accent),
            Uniform::new("u_unit", self.unit),
            Uniform::new("u_place", (self.within()[0], self.within()[1], l.from_angle, l.round)),
        ];
        let size: Size<i32, Buffer> = (dst.size.w, dst.size.h).into();
        frame.render_pixel_shader_to(&self.program, src, dst, size, Some(damage), 1.0, &uniforms)
    }
}
