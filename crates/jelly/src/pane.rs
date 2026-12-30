//! Glass that the compositor draws itself: the list of keys and hints.

use jelly_core::{
    blob::{Blob, GlassShape},
    config::{Glass, GlassTint, Look, Tone},
    geom::Rect,
    stage::Fade,
};
use jelly_glass::{GlassElement, GlassStyle, Rung};
use smithay::{
    backend::renderer::element::Id,
    utils::{Logical, Point},
};

use crate::paint::{Shaders, fingerprint};

pub struct Pane {
    id: Id,
    blob: Blob,
    show: Fade,
    place: Rect,
    /// Flowing back into this, what it came out of, and gone once there.
    /// Its place stays where it was, so what it held fades as it shrinks.
    going: Option<Rect>,
}

/// What a piece of glass is for, which decides how it looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Material {
    /// The island's pill, the master and its drops: clear, strong bend.
    Lens,
    /// Carries words: launcher, menus, notices, keys. Frosted face, clear rim.
    Panel,
    /// Behind an app that asks for it: frosted, gentle bend.
    Window,
    /// On a control the shell moves, a thumb or a chosen pill: a small,
    /// clear lens whose bend fits it, so what it lies on shows, bent.
    Control,
}

/// All that decides how glass looks: the look, the tone, and the user's
/// knobs with the accent they may lean to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skin {
    pub look: Look,
    pub tone: Tone,
    pub glass: Glass,
    pub accent: [u8; 3],
}

impl Skin {
    /// Jelly's own glass, without the user's knobs.
    #[cfg(test)]
    pub fn plain(look: Look, tone: Tone) -> Skin {
        Skin { look, tone, glass: Glass::default(), accent: [0xf2, 0xa6, 0x5a] }
    }

    /// The same, as glass that bends whatever the look.
    pub fn liquid(self) -> Skin {
        Skin { look: Look::Liquid, ..self }
    }
}

/// How far a leaning tint goes from the material's own colour: enough to
/// see, never enough to colour the words.
const LEAN: f32 = 0.25;
/// A warm lean, like evening light through the glass.
const WARM: [f32; 3] = [1.0, 0.74, 0.5];
/// The least frost, as a part of the material's own, that words still read
/// through: dark words on light glass need more of it.
const FROST_FLOOR: (f32, f32) = (0.6, 0.75);

/// The user's knobs on Liquid glass: every material by the same multiples,
/// so a lens stays clearer than a panel. At the defaults it is `style`
/// exactly.
fn tuned(style: GlassStyle, glass: Glass, light: bool, accent: [u8; 3]) -> GlassStyle {
    // Clearer than designed goes down to the floor at the end of the
    // slider, so every step of it shows.
    let floor = if light { FROST_FLOOR.1 } else { FROST_FLOOR.0 };
    let frost = match glass.clarity {
        clarity if clarity <= 1.0 => 1.0 / clarity,
        clarity => 1.0 + (floor - 1.0) * (clarity - 1.0) / (Glass::CLARITY.1 - 1.0),
    };
    let mut tint = style.tint;
    // A little more tint with more frost, as frosted glass is whiter.
    tint[3] = (tint[3] * (1.0 + 0.2 * (frost - 1.0))).min(1.0);
    // The user's own strength of tint: 0.5 is as designed, 0 clear.
    tint[3] = (tint[3] * glass.milk * 2.0).min(1.0);
    let lean = match glass.tint {
        GlassTint::Neutral => None,
        GlassTint::Accent => Some(accent.map(|v| f32::from(v) / 255.0)),
        GlassTint::Warm => Some(WARM),
    };
    if let Some(lean) = lean {
        for (part, to) in tint.iter_mut().zip(lean) {
            *part += (to - *part) * LEAN;
        }
    }
    GlassStyle {
        blur: style.blur * frost,
        refraction: style.refraction * glass.bend,
        outer_refraction: style.outer_refraction * glass.bend,
        depth: style.depth * glass.bend,
        rim: style.rim * glass.shine,
        dispersion: style.dispersion * glass.shine,
        iris: (style.iris * glass.shine).min(1.0),
        tint,
        ..style
    }
}

/// The glass for `material` in the skin's look and tone. Only Liquid bends
/// the light, and only Liquid takes the user's knobs. Light glass is bright
/// enough behind it for dark words.
pub fn style(skin: Skin, material: Material, scale: f32) -> GlassStyle {
    let Skin { look, tone, .. } = skin;
    let light = tone == Tone::Light;
    let style = match look {
        Look::Liquid => match material {
            Material::Lens if light => GlassStyle {
                tint: [0.95, 0.96, 0.98, 0.30],
                range: (0.62, 1.0),
                darkness: 0.0,
                shadow: 0.16,
                ..GlassStyle::lens()
            },
            Material::Panel if light => GlassStyle {
                // Under white, so that white cards show on it.
                tint: [0.87, 0.88, 0.90, 0.35],
                range: (0.68, 0.93),
                darkness: 0.0,
                shadow: 0.22,
                ..GlassStyle::panel()
            },
            Material::Window if light => GlassStyle {
                tint: [0.89, 0.90, 0.92, 0.30],
                // Not up to white: a pale wallpaper keeps its colour.
                range: (0.55, 0.88),
                darkness: 0.0,
                ..GlassStyle::window()
            },
            Material::Lens => GlassStyle::lens(),
            Material::Panel => GlassStyle::panel(),
            Material::Window => GlassStyle::window(),
            // Calm frosted glass at rest: no prism, a thin quiet rim.
            Material::Control => GlassStyle {
                refraction: 14.0,
                depth: 9.0,
                outer_refraction: 2.0,
                outer_depth: 2.0,
                dispersion: 0.08,
                // A control's glass lies over its own icon and words: it must never
                // blur them. Its frost is the window's glass under it.
                blur: 0.3,
                rim_blur: 0.0,
                // Everything behind it shows at its own brightness: a narrower range
                // dimmed whatever a toolbar lies over.
                range: (0.0, 1.0),
                saturation: 1.2,
                // Little light on it: a button is not a jewel.
                rim: 0.32,
                rim_width: 0.8,
                rim_base: 0.18,
                dark_edge: 0.14,
                light_spill: 0.05,
                inner_glow: 0.07,
                inner_shadow: 0.05,
                // Small: a wide shadow under every control is heavy to look
                // at and to draw.
                shadow: 0.14,
                shadow_radius: 8.0,
                shadow_y: 3.0,
                iris: 0.0,
                tint: [1.0, 1.0, 1.0, if light { 0.10 } else { 0.05 }],
                darkness: 0.0,
                ..GlassStyle::lens()
            },
        },
        Look::Solid | Look::Minimal => {
            let (tint, darkness) = if light {
                ([0.93, 0.94, 0.955, 1.0], 0.0)
            } else {
                ([0.055, 0.085, 0.105, 1.0], 1.0)
            };
            let shadow = if look == Look::Minimal { 0.0 } else { GlassStyle::solid().shadow };
            GlassStyle { tint, darkness, shadow, ..GlassStyle::solid() }
        }
    };
    let style = match look {
        Look::Liquid => tuned(style, skin.glass, light, skin.accent),
        Look::Solid | Look::Minimal => style,
    };
    style.scaled(scale)
}

/// Layout pixels to pixels of the output whose corner is `corner`.
pub fn on_output(shape: GlassShape, corner: Point<i32, Logical>, scale: f32) -> GlassShape {
    let [x, y] = shape.center;
    GlassShape {
        center: [(x - corner.x as f32) * scale, (y - corner.y as f32) * scale],
        half: shape.half.map(|h| h * scale),
        radius: shape.radius * scale,
        stretch: shape.stretch,
        wobble: shape.wobble * scale,
        fuse: shape.fuse * scale,
    }
}

impl Pane {
    pub fn new() -> Pane {
        let nothing = Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        Pane {
            id: Id::new(),
            blob: Blob::new(nothing, 0.0, 0.0),
            show: Fade::new(0.0, 0.0),
            place: nothing,
            going: None,
        }
    }

    /// Opens out of `from`, like a drop that splits off.
    pub fn start_from(&mut self, from: Rect, radius: f32, jelly: f32) {
        self.blob = Blob::new(from, radius, jelly);
        self.place = from;
        self.show = Fade::new(1.0, 1.0);
        self.going = None;
    }

    /// Flows back into `home` like a drop, and is gone once there. A new
    /// `home` on the way turns it there, from where it is.
    pub fn swallow(&mut self, home: Rect, radius: f32) {
        if self.shown() {
            self.blob.retarget(home, radius);
            self.going = Some(home);
        }
    }

    /// Gone at once: something else goes on from its glass.
    pub fn vanish(&mut self) {
        self.going = None;
        self.show = Fade::new(0.0, 0.0);
    }

    /// Opens at `place`, moves there, or goes away.
    pub fn set(&mut self, place: Option<Rect>, radius: f32, jelly: f32) {
        if let Some(place) = place {
            if self.show.get() == 0.0 {
                // Swells from a drop in its middle.
                let ([x, y], w, h) = (place.center(), place.w * 0.55, place.h * 0.4);
                let drop = Rect { x: x - w / 2.0, y: y - h / 2.0, w, h };
                self.blob = Blob::new(drop, radius.min(h / 2.0), jelly);
            }
            self.blob.retarget(place, radius);
            self.place = place;
        }
        self.show.target = f32::from(u8::from(place.is_some()));
        self.going = None;
    }

    pub fn step(&mut self, dt: f32) -> bool {
        if self.show.target == 0.0 && self.show.get() == 0.0 {
            return false;
        }
        let moving = self.blob.step(dt) | self.show.step(dt);
        if self.going.is_some() && !moving {
            self.vanish();
        }
        moving
    }

    pub fn settle(&mut self) {
        self.blob.settle();
        if self.going.is_some() {
            self.vanish();
        }
        self.show.snap();
    }

    /// Something is pulled out of it toward `toward`: it stretches that way.
    pub fn tug(&mut self, toward: [f32; 2]) {
        self.blob.tug(toward);
    }

    /// Something tore off it: it wobbles.
    pub fn jolt(&mut self) {
        self.blob.jolt();
    }

    /// True if it changed.
    pub fn press(&mut self, down: bool) -> bool {
        self.blob.press(down)
    }

    pub fn shown(&self) -> bool {
        self.show.get() > 0.004
    }

    /// Asked to show, wherever its glass still is on the way.
    pub fn wanted(&self) -> bool {
        self.show.target > 0.0
    }

    pub fn place(&self) -> Rect {
        self.place
    }

    /// Text shows while the glass is large enough to hold it, and comes as
    /// the glass grows to it.
    pub fn text(&self) -> f32 {
        let GlassShape { center: [x, y], half: [w, h], .. } = self.blob.shape();
        // How much of its place the glass covers, on the barer side.
        let p = self.place;
        let cover = |lo: f32, hi: f32, from: f32, size: f32| {
            ((hi.min(from + size) - lo.max(from)) / size).max(0.0)
        };
        let fits = cover(x - w, x + w, p.x, p.w).min(cover(y - h, y + h, p.y, p.h));
        let t = ((fits - 0.8) / 0.18).clamp(0.0, 1.0);
        self.show.get() * t * t * (3.0 - 2.0 * t)
    }

    pub fn shape(&self) -> GlassShape {
        self.blob.shape()
    }

    pub fn opacity(&self) -> f32 {
        self.show.get()
    }

    /// Like [`Pane::glass`], in a color, always with one sample: it is small.
    /// Its glass in `material`, in `tint` if not the material's own, and
    /// only `shown` of it (0 to 1).
    #[allow(clippy::too_many_arguments)]
    pub fn glass_as(
        &self,
        shaders: &Shaders,
        look: Skin,
        corner: Point<i32, Logical>,
        scale: f32,
        material: Material,
        tint: Option<[f32; 4]>,
        shown: f32,
    ) -> Option<GlassElement> {
        if !self.shown() {
            return None;
        }
        let shape = on_output(self.blob.shape(), corner, scale);
        let style = style(look, material, scale);
        let style = GlassStyle {
            opacity: self.show.get() * shown,
            tint: tint.unwrap_or(style.tint),
            ..style
        };
        Some(glass(shaders, self.id.clone(), vec![shape], 0.0, style, Rung::Full))
    }

    pub fn glass(
        &self,
        shaders: &Shaders,
        look: Skin,
        rung: Rung,
        corner: Point<i32, Logical>,
        scale: f32,
    ) -> Option<GlassElement> {
        if !self.shown() {
            return None;
        }
        let shape = on_output(self.blob.shape(), corner, scale);
        let style = GlassStyle { opacity: self.show.get(), ..style(look, Material::Panel, scale) };
        Some(glass(shaders, self.id.clone(), vec![shape], 0.0, style, rung))
    }
}

/// Glass that counts as changed whenever it would look different.
pub fn glass(
    shaders: &Shaders,
    id: Id,
    shapes: Vec<GlassShape>,
    fuse: f32,
    style: GlassStyle,
    rung: Rung,
) -> GlassElement {
    let numbers = |s: &GlassShape| {
        let GlassShape { center: [x, y], half: [w, h], radius, stretch: [a, b], wobble, fuse } = *s;
        [x, y, w, h, radius, a, b, wobble, fuse]
    };
    let tint = style.tint;
    let values = shapes.iter().flat_map(numbers).chain(tint);
    // The look eases between materials, so the glass changes in place.
    let look = [style.blur, style.rim_blur, style.refraction, style.iris, style.darkness];
    // The user's knobs move these too.
    let look = look.into_iter().chain([style.rim, style.dispersion, style.depth]);
    let look = look.into_iter().chain([style.range.0, style.range.1, style.tilt]);
    let look = look.chain(style.glow);
    let commit = fingerprint(values.chain([fuse, style.opacity, style.shadow]).chain(look));
    GlassElement::new(shaders.glass.clone(), id, commit, shapes, fuse, style, rung)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PILL: Rect = Rect { x: 1100.0, y: 8.0, w: 360.0, h: 44.0 };
    const LAUNCHER: Rect = Rect { x: 960.0, y: 8.0, w: 640.0, h: 420.0 };

    fn opened(at: Rect) -> Pane {
        let mut pane = Pane::new();
        pane.set(Some(at), 22.0, 1.0);
        pane.settle();
        pane
    }

    #[test]
    fn light_glass_is_bright_behind_dark_words_and_dark_glass_is_unchanged() {
        for material in [Material::Lens, Material::Panel, Material::Window] {
            let light = style(Skin::plain(Look::Liquid, Tone::Light), material, 1.0);
            assert_eq!(light.darkness, 0.0);
            assert!(light.range.0 >= 0.5, "{material:?}");
        }
        let dark = Skin::plain(Look::Liquid, Tone::Dark);
        assert_eq!(style(dark, Material::Panel, 1.0), GlassStyle::panel());
        assert_eq!(style(dark, Material::Lens, 1.0), GlassStyle::lens());
        let solid = style(Skin::plain(Look::Solid, Tone::Light), Material::Panel, 1.0);
        assert!(solid.tint[0] > 0.9 && solid.darkness == 0.0);
    }

    #[test]
    fn a_pane_within_a_window_has_no_bright_edge_of_its_own() {
        for tone in [Tone::Dark, Tone::Light] {
            let panel = style(Skin::plain(Look::Liquid, tone), Material::Panel, 1.0);
            let within = panel.within();
            assert!(within.rim < panel.rim / 2.0 && within.iris == 0.0 && within.shadow == 0.0);
            assert_eq!((within.tint, within.range), (panel.tint, panel.range), "the same face");
        }
    }

    const MATERIALS: [Material; 4] =
        [Material::Lens, Material::Panel, Material::Window, Material::Control];

    #[test]
    fn jellys_own_knobs_leave_every_material_exactly_as_designed() {
        for tone in [Tone::Dark, Tone::Light] {
            for material in MATERIALS {
                let own = style(Skin::plain(Look::Liquid, tone), material, 1.0);
                let accent = Skin { accent: [1, 2, 3], ..Skin::plain(Look::Liquid, tone) };
                assert_eq!(style(accent, material, 1.0), own, "{material:?} {tone:?}");
                assert_eq!(tuned(own, Glass::default(), tone == Tone::Light, [9; 3]), own);
            }
        }
    }

    #[test]
    fn the_knobs_move_every_material_together_within_their_floors() {
        let skin = |tone, glass| Skin { glass, ..Skin::plain(Look::Liquid, tone) };
        let clear = Glass { clarity: Glass::CLARITY.1, ..Glass::default() };
        let flat = Glass { bend: Glass::BEND.0, ..Glass::default() };
        for (tone, floor) in [(Tone::Dark, FROST_FLOOR.0), (Tone::Light, FROST_FLOOR.1)] {
            for material in MATERIALS {
                let own = style(skin(tone, Glass::default()), material, 1.0);
                let cleared = style(skin(tone, clear), material, 1.0);
                let kept = cleared.blur / own.blur;
                assert!((kept - floor).abs() < 1e-4, "{material:?} {tone:?} keeps its frost");
                assert!(cleared.tint[3] <= own.tint[3]);
                let flattened = style(skin(tone, flat), material, 1.0);
                assert_eq!(flattened.refraction, own.refraction * Glass::BEND.0);
                assert!(flattened.refraction > 0.0, "flat still bends a little: it is glass");
            }
        }
        // The lens stays clearer than the panel at any clarity.
        for clarity in [Glass::CLARITY.0, 1.0, Glass::CLARITY.1] {
            let glass = Glass { clarity, ..Glass::default() };
            let at = |material| style(skin(Tone::Dark, glass), material, 1.0).blur;
            assert!(at(Material::Lens) < at(Material::Panel), "{clarity}");
        }
        // Solid and Minimal are not glass: the knobs leave them.
        let frosted = Glass {
            clarity: 0.5,
            bend: 1.5,
            shine: 0.0,
            tint: GlassTint::Warm,
            ..Glass::default()
        };
        for look in [Look::Solid, Look::Minimal] {
            let own = style(Skin::plain(look, Tone::Dark), Material::Panel, 1.0);
            assert_eq!(
                style(
                    Skin { glass: frosted, ..Skin::plain(look, Tone::Dark) },
                    Material::Panel,
                    1.0
                ),
                own
            );
        }
    }

    #[test]
    fn milk_sets_the_strength_of_every_materials_tint() {
        for material in MATERIALS {
            let at = |milk| {
                let glass = Glass { milk, ..Glass::default() };
                style(Skin { glass, ..Skin::plain(Look::Liquid, Tone::Dark) }, material, 1.0).tint
                    [3]
            };
            assert_eq!(at(0.0), 0.0, "{material:?} clear");
            assert!(at(1.0) >= at(0.5), "{material:?} milky");
            assert_eq!(
                at(0.5),
                style(Skin::plain(Look::Liquid, Tone::Dark), material, 1.0).tint[3]
            );
        }
    }

    #[test]
    fn a_tint_leans_a_little_to_the_accent_or_warm() {
        let skin = |tint| Skin {
            glass: Glass { tint, ..Glass::default() },
            accent: [255, 0, 0],
            ..Skin::plain(Look::Liquid, Tone::Light)
        };
        let own = style(skin(GlassTint::Neutral), Material::Panel, 1.0).tint;
        let red = style(skin(GlassTint::Accent), Material::Panel, 1.0).tint;
        assert_eq!(red[0], own[0] + (1.0 - own[0]) * LEAN);
        assert_eq!(red[1], own[1] + (0.0 - own[1]) * LEAN);
        assert_eq!(red[3], own[3], "as strong as before");
        assert!(red[1] > 0.65, "light glass stays light behind dark words");
        let warm = style(skin(GlassTint::Warm), Material::Panel, 1.0).tint;
        assert!(warm[0] > warm[2]);
    }

    #[test]
    fn text_stays_while_the_glass_can_hold_it() {
        let mut pane = opened(LAUNCHER);
        pane.set(Some(PILL), 22.0, 1.0);
        while pane.step(1.0 / 165.0) {
            assert!(pane.text() > 0.99, "the pill's text went: {}", pane.text());
        }
        assert_eq!(pane.text(), 1.0);
    }

    #[test]
    fn text_comes_as_the_glass_grows_to_it() {
        let mut pane = opened(PILL);
        let wide = Rect { x: 1000.0, w: 560.0, ..PILL };
        pane.set(Some(wide), 22.0, 1.0);
        pane.step(1.0 / 165.0);
        assert!(pane.text() < 0.1, "too narrow for it yet: {}", pane.text());
        let mut last = 0.0;
        while pane.step(1.0 / 165.0) {
            assert!(pane.text() >= last - 0.01, "it only comes: {last} {}", pane.text());
            last = pane.text();
        }
        assert_eq!(pane.text(), 1.0);
    }

    #[test]
    fn text_waits_for_the_glass_to_arrive() {
        let mut pane = opened(LAUNCHER);
        let away = Rect { x: LAUNCHER.x + 800.0, ..LAUNCHER };
        pane.set(Some(away), 22.0, 1.0);
        pane.step(1.0 / 165.0);
        assert!(pane.text() < 0.1, "the glass is far from it: {}", pane.text());
        while pane.step(1.0 / 165.0) {}
        assert_eq!(pane.text(), 1.0);
    }

    #[test]
    fn a_swallowed_pane_flows_home_then_goes() {
        let mut pane = opened(LAUNCHER);
        pane.swallow(PILL, 22.0);
        for _ in 0..10 {
            pane.step(1.0 / 165.0);
        }
        assert!(pane.shown(), "it flows back, it does not fade");
        assert!(pane.opacity() > 0.99);
        let mut time = 0.0;
        while pane.step(1.0 / 165.0) {
            time += 1.0 / 165.0;
            assert!(time < 1.5, "never got home");
        }
        assert!(!pane.shown(), "gone once home");
        let [x, y] = pane.shape().center;
        assert!((x - PILL.center()[0]).abs() < 8.0 && (y - PILL.center()[1]).abs() < 8.0);
    }

    #[test]
    fn a_swallowed_pane_turns_to_a_new_home_on_the_way() {
        let mut pane = opened(LAUNCHER);
        let middle = Rect { x: 1155.0, y: 595.0, w: 250.0, h: 250.0 };
        pane.swallow(middle, 125.0);
        for _ in 0..20 {
            pane.step(1.0 / 165.0);
        }
        pane.swallow(PILL, 22.0);
        while pane.step(1.0 / 165.0) {}
        let [x, y] = pane.shape().center;
        assert!((x - PILL.center()[0]).abs() < 8.0 && (y - PILL.center()[1]).abs() < 8.0);
    }

    /// The island down as the master swells into a panel that came out of
    /// it; the panel flows back into it, is opened again on the way and
    /// closed again. The island is never handed over: it only stays, and the
    /// panel only ever starts from it and goes back to where it is.
    #[test]
    fn a_panel_comes_out_of_the_master_and_goes_back_into_it() {
        use jelly_core::centre::Centre;
        const MIDDLE: Rect = Rect { x: 1155.0, y: 595.0, w: 250.0, h: 250.0 };
        const HOME: Rect = Rect { x: 1220.0, y: 6.0, w: 120.0, h: 34.0 };
        let launcher = Rect { x: 960.0, y: 420.0, w: 640.0, h: 600.0 };
        let ms = 0.001;
        let (mut centre, mut body) = (Centre::new(), Pane::new());
        body.start_from(HOME, HOME.h / 2.0, 1.0);
        body.set(Some(MIDDLE), MIDDLE.w / 2.0, 1.0);
        centre.set(Some(MIDDLE), HOME);
        for _ in 0..3000 {
            let travels = body.step(ms);
            centre.step(ms, travels);
        }
        let mut panel = Pane::new();
        let numbers = |s: GlassShape| [s.center[0], s.center[1], s.half[0], s.half[1], s.radius];
        let mut last = panel.shape();
        let mut text = 1f32;
        for frame in 0..6000 {
            match frame {
                0 => {
                    let b = body.shape();
                    let ([x, y], [w, h]) = (b.center, b.half);
                    let from = Rect { x: x - w, y: y - h, w: 2.0 * w, h: 2.0 * h };
                    panel.start_from(from, b.radius, 1.0);
                    assert_eq!(panel.shape().center, b.center, "born where the island is");
                    panel.set(Some(launcher), 26.0, 1.0);
                }
                // Closed, opened again on its way back, closed again.
                600 | 1500 => panel.swallow(MIDDLE, 125.0),
                800 => panel.set(Some(launcher), 26.0, 1.0),
                _ => {}
            }
            panel.step(ms);
            centre.cover(panel.shown());
            let travels = body.step(ms);
            centre.step(ms, travels);
            if centre.held() {
                assert!(centre.text(body.shape()) <= text, "the clock only fades while covered");
            }
            text = centre.text(body.shape());
            if frame > 0 && panel.shown() {
                let now = panel.shape();
                for (a, b) in numbers(last).into_iter().zip(numbers(now)) {
                    assert!((a - b).abs() < 6.0, "frame {frame}: {:?} to {:?}", last, now);
                }
            }
            last = panel.shape();
        }
        assert!(!panel.shown(), "gone back into the island");
        assert_eq!(body.shape().center, MIDDLE.center(), "which never moved");
        assert!(centre.text(body.shape()) > 0.99, "the clock is back");
        assert!(centre.shapes(body.shape()).len() > 1, "the drops are back");
    }
}
