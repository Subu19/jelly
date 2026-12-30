//! Glass that bends what is behind it, drawn by the compositor.
//!
//! [`GlassElement`] is a framebuffer effect: when anything below it changes,
//! Smithay redraws that area and asks the element to capture it. The capture
//! is halved a few times, which gives cheap blur at any radius, and the lens
//! shader then looks up where each pixel's bent ray lands.
//!
//! The optics are derived from rust-glass, see NOTICE.

mod element;
mod gpu;
mod programs;
mod timer;

pub use element::{GlassElement, MAX_SHAPES, on_framebuffer};
pub use gpu::{headless_renderer, panel_render_node};
pub use programs::GlassPrograms;
pub use timer::GpuTimer;

/// How much work a panel takes per pixel. Every rung of glass bends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rung {
    /// Smooth blur, color fringes from 8 samples, light from the surroundings.
    Full,
    /// Plain blur lookups and 4 samples.
    Reduced,
    /// One bent sample, no color fringes.
    SingleSample,
    /// Not glass: a panel in one color that moves the same way. Never looks at
    /// what is behind it. For the `solid` theme.
    Solid,
}

#[derive(Debug, thiserror::Error)]
pub enum GlassError {
    #[error("glass shader: {0}")]
    Shader(String),
    #[error("GPU setup: {0}")]
    Setup(String),
    #[error(transparent)]
    Gles(#[from] smithay::backend::renderer::gles::GlesError),
}

/// The optics of the glass. Lengths are in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassStyle {
    /// How far the curved edge bends the backdrop towards the middle.
    pub refraction: f32,
    /// Width of the curved edge.
    pub depth: f32,
    /// Bend the other way, in a thin ring at the outline.
    pub outer_refraction: f32,
    pub outer_depth: f32,
    /// How much more red bends than blue, as a fraction of the bend.
    pub dispersion: f32,
    /// Blur radius of the backdrop.
    pub blur: f32,
    /// Blur at the outline, as a part of `blur`: low keeps the bend sharp
    /// on a frosted face, like a thick slab with a ground middle.
    pub rim_blur: f32,
    /// Brightness that black and white map to.
    pub range: (f32, f32),
    pub saturation: f32,
    /// The bright edge that catches the light.
    pub rim: f32,
    pub rim_width: f32,
    /// Part of the bright edge that shows whatever the light direction.
    pub rim_base: f32,
    pub dark_edge: f32,
    /// Light from the surroundings that spills onto the edge.
    pub light_spill: f32,
    pub inner_glow: f32,
    pub inner_shadow: f32,
    pub shadow: f32,
    pub shadow_radius: f32,
    pub shadow_y: f32,
    /// How much of the color behind the glass its shadow carries.
    pub shadow_tint: f32,
    /// 0 for light glass, 1 for dark.
    pub darkness: f32,
    /// Color of the glass. Alpha is its strength.
    pub tint: [f32; 4],
    /// 0 is gone, 1 is fully there.
    pub opacity: f32,
    /// How much the rim splits light like a prism: gold, rose and blue
    /// around the outline. 0 keeps it white.
    pub iris: f32,
    /// Light where a press fell: x and y in output pixels, and its strength,
    /// 0 to 1.
    pub glow: [f32; 3],
    /// The highlights turned as the control is pulled sideways, in radians.
    pub tilt: f32,
}

impl GlassStyle {
    /// The default theme: clear, dark enough for white text, strong bend.
    pub fn liquid() -> Self {
        GlassStyle {
            refraction: 48.0,
            depth: 36.0,
            outer_refraction: 5.0,
            outer_depth: 5.0,
            dispersion: 0.22,
            blur: 1.2,
            rim_blur: 0.45,
            range: (0.04, 0.86),
            saturation: 1.5,
            rim: 1.0,
            rim_width: 1.1,
            rim_base: 0.34,
            dark_edge: 0.22,
            light_spill: 0.22,
            inner_glow: 0.20,
            inner_shadow: 0.07,
            shadow: 0.24,
            shadow_radius: 20.0,
            shadow_y: 8.0,
            shadow_tint: 0.35,
            darkness: 1.0,
            tint: [0.0; 4],
            opacity: 1.0,
            iris: 0.0,
            glow: [0.0; 3],
            tilt: 0.0,
        }
    }

    /// The island's own glass, the pill, the master and its drops: the
    /// strongest bend, a clear rim and a lightly frosted, dimmed middle, so
    /// the clock reads as on glass and not through a window.
    pub fn lens() -> Self {
        GlassStyle {
            tint: [0.02, 0.025, 0.04, 0.22],
            blur: 6.0,
            rim_blur: 0.35,
            range: (0.03, 0.55),
            iris: 0.85,
            ..GlassStyle::liquid()
        }
    }

    /// Glass that carries words: the launcher, menus, notices. A frosted
    /// face dark enough for white text and lighter than a dark window under
    /// it, so it stands above that, and a clear rim that bends what is
    /// behind it. The rim ends before the words begin: under them it would
    /// draw what is behind out into streaks.
    pub fn panel() -> Self {
        GlassStyle {
            tint: [0.16, 0.17, 0.20, 0.45],
            blur: 18.0,
            rim_blur: 0.07,
            range: (0.05, 0.58),
            saturation: 1.45,
            refraction: 34.0,
            depth: 22.0,
            dispersion: 0.10,
            rim: 0.95,
            rim_width: 1.2,
            rim_base: 0.5,
            inner_glow: 0.12,
            iris: 0.4,
            ..GlassStyle::liquid()
        }
    }

    /// Glass behind an app: heavy frost so its text stays readable, a soft
    /// bend at the rim only, and no rim light or shadow, which the frame
    /// draws.
    pub fn window() -> Self {
        GlassStyle {
            refraction: 14.0,
            depth: 18.0,
            outer_refraction: 0.0,
            dispersion: 0.08,
            blur: 14.0,
            range: (0.06, 0.85),
            saturation: 1.5,
            // A hairline that catches the light, like the edge of a pane.
            rim: 0.7,
            rim_width: 1.0,
            rim_base: 0.6,
            iris: 0.5,
            dark_edge: 0.0,
            light_spill: 0.0,
            inner_glow: 0.04,
            inner_shadow: 0.0,
            shadow: 0.0,
            tint: [0.02, 0.025, 0.04, 0.24],
            ..GlassStyle::liquid()
        }
    }

    /// Part way from this glass to `to`, 0 being this one.
    pub fn mix(self, to: Self, t: f32) -> Self {
        let m = |a: f32, b: f32| a + (b - a) * t;
        GlassStyle {
            refraction: m(self.refraction, to.refraction),
            depth: m(self.depth, to.depth),
            outer_refraction: m(self.outer_refraction, to.outer_refraction),
            outer_depth: m(self.outer_depth, to.outer_depth),
            dispersion: m(self.dispersion, to.dispersion),
            blur: m(self.blur, to.blur),
            rim_blur: m(self.rim_blur, to.rim_blur),
            range: (m(self.range.0, to.range.0), m(self.range.1, to.range.1)),
            saturation: m(self.saturation, to.saturation),
            rim: m(self.rim, to.rim),
            rim_width: m(self.rim_width, to.rim_width),
            rim_base: m(self.rim_base, to.rim_base),
            dark_edge: m(self.dark_edge, to.dark_edge),
            light_spill: m(self.light_spill, to.light_spill),
            inner_glow: m(self.inner_glow, to.inner_glow),
            inner_shadow: m(self.inner_shadow, to.inner_shadow),
            shadow: m(self.shadow, to.shadow),
            shadow_radius: m(self.shadow_radius, to.shadow_radius),
            shadow_y: m(self.shadow_y, to.shadow_y),
            shadow_tint: m(self.shadow_tint, to.shadow_tint),
            darkness: m(self.darkness, to.darkness),
            tint: std::array::from_fn(|i| m(self.tint[i], to.tint[i])),
            opacity: m(self.opacity, to.opacity),
            iris: m(self.iris, to.iris),
            glow: to.glow,
            tilt: to.tilt,
        }
    }

    /// The plain theme, for [`Rung::Solid`].
    pub fn solid() -> Self {
        GlassStyle {
            tint: [0.09, 0.09, 0.12, 1.0],
            rim: 0.35,
            rim_width: 1.0,
            rim_base: 0.6,
            shadow: 0.24,
            shadow_radius: 20.0,
            shadow_y: 8.0,
            darkness: 1.0,
            ..GlassStyle::blur(0.0)
        }
    }

    /// The same for a piece `size` large: one much wider than tall lies over
    /// a line of words or a row's icon, and bends only its rim, or their
    /// tops and feet show again at its edges.
    pub fn over_words(self, [w, h]: [f32; 2]) -> Self {
        let long = (w / h.max(1.0) - 2.0).clamp(0.0, 1.0);
        let by = 1.0 - 0.72 * long;
        GlassStyle { refraction: self.refraction * by, depth: self.depth * by, ..self }
    }

    /// The same laid in a window, on its glass (a sidebar): the window's edge
    /// is the only bright one, so this one's is a quiet line, with no prism
    /// and no shadow.
    pub fn within(self) -> Self {
        GlassStyle { rim: self.rim * 0.3, iris: 0.0, dark_edge: 0.0, shadow: 0.0, ..self }
    }

    /// The same look on an output with this scale.
    pub fn scaled(self, by: f32) -> Self {
        GlassStyle {
            refraction: self.refraction * by,
            depth: self.depth * by,
            outer_refraction: self.outer_refraction * by,
            outer_depth: self.outer_depth * by,
            blur: self.blur * by,
            rim_width: self.rim_width * by,
            shadow_radius: self.shadow_radius * by,
            shadow_y: self.shadow_y * by,
            ..self
        }
    }

    /// Only blurs: no bend, light, shadow or tint. A starting point for other
    /// styles and the control in tests, never a theme.
    pub fn blur(radius: f32) -> Self {
        GlassStyle {
            refraction: 0.0,
            depth: 0.1,
            outer_refraction: 0.0,
            outer_depth: 0.1,
            dispersion: 0.0,
            blur: radius,
            rim_blur: 0.45,
            range: (0.0, 1.0),
            saturation: 1.0,
            rim: 0.0,
            rim_width: 0.8,
            rim_base: 0.0,
            dark_edge: 0.0,
            light_spill: 0.0,
            inner_glow: 0.0,
            inner_shadow: 0.0,
            shadow: 0.0,
            shadow_radius: 0.0,
            shadow_y: 0.0,
            shadow_tint: 0.0,
            darkness: 0.0,
            tint: [0.0; 4],
            opacity: 1.0,
            iris: 0.0,
            glow: [0.0; 3],
            tilt: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_piece_bends_only_its_rim() {
        let glass = GlassStyle { refraction: 14.0, depth: 9.0, ..GlassStyle::blur(0.0) };
        assert_eq!(glass.over_words([40.0, 40.0]).refraction, 14.0, "a round button");
        assert_eq!(glass.over_words([80.0, 40.0]).refraction, 14.0);
        let row = glass.over_words([216.0, 38.0]);
        // A sidebar's icon tile begins 6 px in.
        assert!(row.refraction < 6.0 && row.depth < 6.0, "{} {}", row.refraction, row.depth);
        assert!(row.refraction > 0.0, "still glass");
    }
}
