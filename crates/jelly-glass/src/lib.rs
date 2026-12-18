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

pub use element::{GlassElement, on_framebuffer};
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
        }
    }
}
