//! One piece of glass on an output.

use std::{cell::RefCell, rc::Rc};

use jelly_core::blob::GlassShape;
use smithay::{
    backend::renderer::{
        Frame, FrameContext,
        element::{Element, Id, RenderElement},
        gles::{
            GlesError, GlesFrame, GlesRenderer, GlesTexture,
            ffi::{self, Gles2, types::*},
        },
        utils::CommitCounter,
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform, user_data::UserDataMap},
};

use crate::{GlassPrograms, GlassStyle, Rung};

const MAX_SHAPES: usize = 8;
/// Blur levels of the backdrop. The lens looks no further than the last.
const LEVELS: i32 = 6;

/// Glass made of 1 to 8 shapes, which melt together when they are closer than
/// `fuse` pixels. Shapes are in output pixels.
///
/// Give it a new commit whenever the shapes or the style change. Changing the
/// rung needs none.
pub struct GlassElement {
    programs: Rc<GlassPrograms>,
    id: Id,
    commit: CommitCounter,
    shapes: Vec<GlassShape>,
    fuse: f32,
    style: GlassStyle,
    rung: Rung,
    bounds: Rectangle<i32, Physical>,
    /// The part of the backdrop the lens can look at.
    reach: Rectangle<i32, Physical>,
}

impl GlassElement {
    pub fn new(
        programs: Rc<GlassPrograms>,
        id: Id,
        commit: CommitCounter,
        mut shapes: Vec<GlassShape>,
        fuse: f32,
        style: GlassStyle,
        rung: Rung,
    ) -> Self {
        debug_assert!((1..=MAX_SHAPES).contains(&shapes.len()), "{} glass shapes", shapes.len());
        shapes.truncate(MAX_SHAPES);
        // The smooth union swells by up to a quarter of `fuse`.
        let widest = shapes.iter().map(|s| s.fuse).fold(fuse, f32::max);
        let swell = widest.max(0.0) * 0.25 + 2.0;
        let shadow =
            if style.shadow > 0.0 { style.shadow_radius * 2.0 + style.shadow_y.abs() } else { 0.0 };
        // Light spills in from `depth * 0.8 + 6` away, looked up softly.
        let spill = if style.light_spill > 0.0 && rung != Rung::Solid {
            style.depth * 0.8 + 6.0 + 14.0
        } else {
            0.0
        };
        // Each rung captures different blur levels, so changing it has to count
        // as a change even when the caller's commit stays the same.
        let count = commit.distance(Some(CommitCounter::default())).unwrap_or(0);
        let commit = CommitCounter::from(count.wrapping_mul(4).wrapping_add(rung as usize));
        let reach = spill.max(style.outer_refraction * (1.0 + style.dispersion) + style.blur * 2.0);
        GlassElement {
            programs,
            id,
            commit,
            bounds: grown(&shapes, swell + shadow.max(reach)),
            reach: grown(&shapes, swell + reach),
            shapes,
            fuse,
            style,
            rung,
        }
    }

    /// Everything this element draws or looks at: the shapes, their shadow
    /// and the reach of the bend.
    pub fn padded_bounds(&self) -> Rectangle<i32, Physical> {
        self.bounds
    }
}

/// Stretch by `1 + s` along a direction and shrink by the same across it, as
/// a symmetric matrix `[xx, xy, yy]`. `inverse` undoes it.
fn stretch_matrix(stretch: [f32; 2], inverse: bool) -> [f32; 3] {
    let amount = stretch[0].hypot(stretch[1]);
    if amount < 1e-5 {
        return [1.0, 0.0, 1.0];
    }
    let (x, y) = (stretch[0] / amount, stretch[1] / amount);
    let along = if inverse { 1.0 / (1.0 + amount) } else { 1.0 + amount };
    let across = 1.0 / along;
    [along * x * x + across * y * y, (along - across) * x * y, along * y * y + across * x * x]
}

/// The smallest pixel rectangle around all shapes, grown by `by`.
fn grown(shapes: &[GlassShape], by: f32) -> Rectangle<i32, Physical> {
    let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
    for shape in shapes {
        let m = stretch_matrix(shape.stretch, false);
        let [hx, hy] = shape.half;
        let half = [m[0].abs() * hx + m[1].abs() * hy, m[1].abs() * hx + m[2].abs() * hy];
        for axis in 0..2 {
            let extent = half[axis] + shape.wobble.abs() + by;
            min[axis] = min[axis].min(shape.center[axis] - extent);
            max[axis] = max[axis].max(shape.center[axis] + extent);
        }
    }
    Rectangle::from_extremities(
        Point::from((min[0].floor() as i32, min[1].floor() as i32)),
        Point::from((max[0].ceil() as i32, max[1].ceil() as i32)),
    )
}

/// Corner radius and exponent of the corner curve. The curvature ramps up
/// along the edge instead of jumping; a superellipse of extent 1.35r and
/// exponent 2.83 touches a circle of radius r on the diagonal. From
/// rust-glass.
fn corner(shape: &GlassShape) -> [f32; 2] {
    let half = shape.half[0].min(shape.half[1]);
    let r = shape.radius.clamp(0.01, half.max(0.01));
    let room = ((half - r) / (r * 0.35)).clamp(0.0, 1.0);
    [r + r * 0.35 * room, 2.0 + 0.83 * room]
}

/// What was behind the glass when it was last captured.
struct Backdrop {
    texture: GlesTexture,
    size: Size<i32, Buffer>,
    /// Size of the filled part.
    region: Size<i32, Physical>,
    /// Output position to texture pixel, column by column.
    to_tex: [f32; 9],
}

type Cache = RefCell<Option<Backdrop>>;

impl GlassElement {
    /// The settings in the order of the `u_s` defines in glass.frag.
    fn settings(&self) -> [f32; 24] {
        let s = &self.style;
        let min_half = self
            .shapes
            .iter()
            .map(|shape| shape.half[0].min(shape.half[1]))
            .fold(f32::MAX, f32::min)
            .max(0.25);
        // The curved part cannot be wider than the glass, and the bend scales
        // with it so small pieces keep the same look.
        let k = (min_half * 0.98 / s.depth.max(0.1)).min(1.0);
        [
            s.refraction * k.max(0.35) * s.opacity,
            s.depth * k,
            s.outer_refraction * k * s.opacity,
            s.outer_depth * k,
            s.dispersion,
            s.blur * s.opacity.max(0.0).sqrt(),
            s.opacity,
            s.saturation,
            s.range.0,
            s.range.1,
            s.rim * (1.0 - 0.28 * s.darkness),
            s.rim_width,
            s.rim_base,
            s.dark_edge,
            s.light_spill * s.opacity,
            s.inner_glow * (1.0 - 0.4 * s.darkness),
            s.inner_shadow,
            s.darkness,
            self.fuse,
            s.shadow * s.opacity,
            s.shadow_radius.max(0.1),
            s.shadow_y,
            s.shadow_tint,
            s.iris,
        ]
    }

    /// Blur levels this rung looks at, besides the sharp one.
    fn blur_levels(&self) -> i32 {
        match self.rung {
            // Matches `blur_lod` in glass.frag.
            Rung::SingleSample if self.style.blur < 0.35 => 0,
            Rung::SingleSample => {
                ((1.0 + self.style.blur * 0.75).log2().ceil() as i32).min(LEVELS - 1)
            }
            _ => LEVELS - 1,
        }
    }
}

/// Maps output positions to framebuffer pixels, column by column.
fn to_framebuffer(projection: &[f32; 9], fb: Size<i32, Physical>) -> [f32; 9] {
    let (w, h) = (fb.w as f32 * 0.5, fb.h as f32 * 0.5);
    let p = projection;
    [p[0] * w, p[1] * h, 0.0, p[3] * w, p[4] * h, 0.0, p[6] * w + w, p[7] * h + h, 1.0]
}

/// Where a rectangle of the output (left, top, right, bottom) lies in the
/// framebuffer, as `gl_FragCoord` counts.
pub fn on_framebuffer(frame: &GlesFrame<'_, '_>, rect: [f32; 4]) -> [f32; 4] {
    let output = frame.output_size();
    let fb = if swaps_axes(frame.transformation()) { (output.h, output.w).into() } else { output };
    let m = to_framebuffer(frame.projection(), fb);
    let at = |x: f32, y: f32| (m[0] * x + m[3] * y + m[6], m[1] * x + m[4] * y + m[7]);
    let (a, b) = (at(rect[0], rect[1]), at(rect[2], rect[3]));
    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
}

fn map(m: &[f32; 9], p: Point<i32, Physical>) -> Point<i32, Physical> {
    let (x, y) = (p.x as f32, p.y as f32);
    ((m[0] * x + m[3] * y + m[6]).round() as i32, (m[1] * x + m[4] * y + m[7]).round() as i32)
        .into()
}

fn swaps_axes(transform: Transform) -> bool {
    matches!(
        transform,
        Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
    )
}

unsafe fn create_texture(gl: &Gles2, size: Size<i32, Buffer>) -> GLuint {
    let mut texture = 0;
    unsafe {
        gl.GenTextures(1, &mut texture);
        gl.BindTexture(ffi::TEXTURE_2D, texture);
        // 10 bits keep wide, soft gradients from banding.
        gl.TexStorage2D(ffi::TEXTURE_2D, LEVELS, ffi::RGB10_A2, size.w, size.h);
        for (key, value) in [
            (ffi::TEXTURE_MIN_FILTER, ffi::LINEAR_MIPMAP_LINEAR),
            (ffi::TEXTURE_MAG_FILTER, ffi::LINEAR),
            (ffi::TEXTURE_WRAP_S, ffi::CLAMP_TO_EDGE),
            (ffi::TEXTURE_WRAP_T, ffi::CLAMP_TO_EDGE),
        ] {
            gl.TexParameteri(ffi::TEXTURE_2D, key, value as GLint);
        }
        gl.BindTexture(ffi::TEXTURE_2D, 0);
    }
    texture
}

impl Element for GlassElement {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.commit
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        Rectangle::from_size((self.bounds.size.w as f64, self.bounds.size.h as f64).into())
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.bounds
    }

    fn is_framebuffer_effect(&self) -> bool {
        self.rung != Rung::Solid
    }
}

impl RenderElement<GlesRenderer> for GlassElement {
    fn capture_framebuffer(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        _src: Rectangle<f64, Buffer>,
        _dst: Rectangle<i32, Physical>,
        cache: &UserDataMap,
    ) -> Result<(), GlesError> {
        let mut cache = cache.get_or_insert(Cache::default).borrow_mut();
        let output = frame.output_size();
        let Some(visible) =
            self.reach.intersection(Rectangle::from_size(output)).filter(|r| !r.is_empty())
        else {
            *cache = None;
            return Ok(());
        };

        let fb =
            if swaps_axes(frame.transformation()) { (output.h, output.w).into() } else { output };
        let mut to_tex = to_framebuffer(frame.projection(), fb);
        let (a, b) = (map(&to_tex, visible.loc), map(&to_tex, visible.loc + visible.size));
        let from =
            Rectangle::from_extremities((a.x.min(b.x), a.y.min(b.y)), (a.x.max(b.x), a.y.max(b.y)));
        to_tex[6] -= from.loc.x as f32;
        to_tex[7] -= from.loc.y as f32;

        // Grows in steps and never shrinks, so moving glass rarely allocates.
        // Every level of a multiple of 64 halves evenly.
        let have = cache.as_ref().map_or((0, 0).into(), |b| b.size);
        if have.w < from.size.w || have.h < from.size.h {
            let step = |have: i32, need: i32| have.max((need + 63) / 64 * 64);
            let size: Size<i32, Buffer> =
                (step(have.w, from.size.w), step(have.h, from.size.h)).into();
            let id = frame.with_context(|gl| unsafe { create_texture(gl, size) })?;
            let guard = frame.renderer();
            // SAFETY: `id` was just made in this context and nothing else owns it.
            let texture = unsafe {
                GlesTexture::from_raw(guard.as_ref(), Some(ffi::RGB10_A2), true, id, size)
            };
            *cache = Some(Backdrop { texture, size, region: from.size, to_tex });
        }
        let Some(backdrop) = cache.as_mut() else { return Ok(()) };
        backdrop.region = from.size;
        backdrop.to_tex = to_tex;

        let levels = self.blur_levels();
        let programs = &self.programs;
        let (texture, size, region) = (backdrop.texture.tex_id(), backdrop.size, backdrop.region);
        frame.with_context(|gl| unsafe {
            let (mut target, mut viewport) = (0, [0; 4]);
            gl.GetIntegerv(ffi::DRAW_FRAMEBUFFER_BINDING, &mut target);
            gl.GetIntegerv(ffi::VIEWPORT, viewport.as_mut_ptr());
            let target = target as GLuint;

            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::BLEND);
            let attach = |level| {
                gl.FramebufferTexture2D(
                    ffi::DRAW_FRAMEBUFFER,
                    ffi::COLOR_ATTACHMENT0,
                    ffi::TEXTURE_2D,
                    texture,
                    level,
                )
            };
            gl.BindFramebuffer(ffi::READ_FRAMEBUFFER, target);
            gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, programs.fbo);
            attach(0);
            let (x0, y0) = (from.loc.x, from.loc.y);
            let (x1, y1) = (x0 + region.w, y0 + region.h);
            let (color, nearest) = (ffi::COLOR_BUFFER_BIT, ffi::NEAREST);
            gl.BlitFramebuffer(x0, y0, x1, y1, 0, 0, region.w, region.h, color, nearest);

            gl.ActiveTexture(ffi::TEXTURE0);
            gl.BindTexture(ffi::TEXTURE_2D, texture);
            gl.BindVertexArray(programs.vao);
            gl.UseProgram(programs.downsample);
            for level in 1..=levels {
                // Only the level above is visible, so reading and writing the
                // same texture is allowed.
                gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_BASE_LEVEL, level - 1);
                gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MAX_LEVEL, level - 1);
                attach(level);
                let above = (1 << (level - 1)) as f32;
                gl.Uniform2f(programs.filled, region.w as f32 / above, region.h as f32 / above);
                // Two more pixels than filled: wide lookups read past the end.
                let part = |region: i32, size: i32| ((region >> level) + 3).min(size >> level);
                gl.Viewport(0, 0, part(region.w, size.w), part(region.h, size.h));
                gl.DrawArrays(ffi::TRIANGLES, 0, 3);
            }
            gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_BASE_LEVEL, 0);
            gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MAX_LEVEL, levels);

            gl.UseProgram(0);
            gl.BindVertexArray(0);
            gl.BindTexture(ffi::TEXTURE_2D, 0);
            gl.BindFramebuffer(ffi::FRAMEBUFFER, target);
            gl.Viewport(viewport[0], viewport[1], viewport[2], viewport[3]);
            gl.Enable(ffi::SCISSOR_TEST);
            gl.Enable(ffi::BLEND);
        })
    }

    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        _src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let cache = cache.and_then(|cache| cache.get::<Cache>()).map(|cache| cache.borrow());
        let backdrop = cache.as_ref().and_then(|cache| cache.as_ref());
        if backdrop.is_none() && self.is_framebuffer_effect() {
            return Ok(());
        }
        if self.style.opacity <= 0.001 {
            return Ok(());
        }

        let mut boxes = [[0f32; 4]; MAX_SHAPES];
        let mut corners = [[0f32; 4]; MAX_SHAPES];
        let mut unbend = [[0f32; 4]; MAX_SHAPES];
        for (i, shape) in self.shapes.iter().enumerate() {
            let half = shape.half.map(|h| h.max(0.25));
            let [radius, exponent] = corner(shape);
            let m = stretch_matrix(shape.stretch, true);
            boxes[i] = [shape.center[0], shape.center[1], half[0], half[1]];
            corners[i] = [radius, radius, exponent, shape.wobble];
            unbend[i] = [m[0], m[1], m[2], shape.fuse];
        }
        let count = self.shapes.len() as GLint;
        let settings = self.settings();
        let middle = grown(&self.shapes, 0.0);
        let origin = [
            middle.loc.x as f32 + middle.size.w as f32 * 0.5,
            middle.loc.y as f32 + middle.size.h as f32 * 0.5,
        ];
        let projection = *frame.projection();
        let (program, vao) = (self.programs.lens(self.rung), self.programs.vao);

        frame.with_context(|gl| unsafe {
            gl.UseProgram(program.id);
            gl.BindVertexArray(vao);
            gl.ActiveTexture(ffi::TEXTURE0);
            if let Some(backdrop) = backdrop {
                gl.BindTexture(ffi::TEXTURE_2D, backdrop.texture.tex_id());
                gl.UniformMatrix3fv(program.to_tex, 1, ffi::FALSE, backdrop.to_tex.as_ptr());
                gl.Uniform2f(program.region, backdrop.region.w as f32, backdrop.region.h as f32);
                gl.Uniform2f(program.tex_size, backdrop.size.w as f32, backdrop.size.h as f32);
            }
            gl.UniformMatrix3fv(program.projection, 1, ffi::FALSE, projection.as_ptr());
            gl.Uniform1i(program.count, count);
            gl.Uniform4fv(program.shape_box, count, boxes.as_ptr().cast());
            gl.Uniform4fv(program.corner, count, corners.as_ptr().cast());
            gl.Uniform4fv(program.unbend, count, unbend.as_ptr().cast());
            gl.Uniform4fv(program.tint, 1, self.style.tint.as_ptr());
            gl.Uniform4fv(program.settings, 6, settings.as_ptr());
            gl.Uniform2f(program.origin, origin[0], origin[1]);
            for rect in damage {
                let (x, y) = ((dst.loc.x + rect.loc.x) as f32, (dst.loc.y + rect.loc.y) as f32);
                gl.Uniform4f(program.rect, x, y, x + rect.size.w as f32, y + rect.size.h as f32);
                gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
            }
            gl.BindTexture(ffi::TEXTURE_2D, 0);
            gl.BindVertexArray(0);
            gl.UseProgram(0);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stretching_keeps_the_area_and_undoes() {
        let m = stretch_matrix([0.1, -0.08], false);
        assert!((m[0] * m[2] - m[1] * m[1] - 1.0).abs() < 1e-5);
        let i = stretch_matrix([0.1, -0.08], true);
        assert!((m[0] * i[0] + m[1] * i[1] - 1.0).abs() < 1e-5);
        assert!((m[0] * i[1] + m[1] * i[2]).abs() < 1e-5);
    }
}
