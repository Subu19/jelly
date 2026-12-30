//! Everything on a monitor, from front to back.

use jelly_core::blob::GlassShape;
use jelly_core::{
    config::{Look, Tone},
    desktop::{EDGE, OutputId, Role},
    dwindle::WindowId,
    geom::Rect,
    ipc::{PANEL, SHOT},
    stage::{Home, Shown},
};
use jelly_glass::{GlassStyle, Rung};
use smithay::{
    backend::renderer::{
        element::{
            Element, Id, Kind,
            memory::MemoryRenderBufferRenderElement,
            solid::SolidColorRenderElement,
            surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            utils::{CropRenderElement, RescaleRenderElement},
        },
        gles::GlesRenderer,
        utils::CommitCounter,
    },
    desktop::{LayerSurface, PopupManager, Window, layer_map_for_output},
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, Logical, Physical, Point, Rectangle, Scale, Size},
    wayland::{compositor::with_states, shell::wlr_layer::Layer},
};
use tracing::warn;

use crate::{
    blur,
    label::{Label, Labels},
    paint::{Fitted, FrameLook, MarkLook, Scene, Shaders, Still},
    pane::{Material, Skin, glass, on_output, style},
    parts::{PillParts, Spot},
    popover::Popover,
    regions,
    state::{Jelly, KeyList, Lens, area},
};

const STRIP: [f32; 4] = [0.075, 0.120, 0.145, 1.0];
const URGENT: [f32; 4] = [0.98, 0.32, 0.40, 1.0];
const TEXT: [u8; 3] = [236, 240, 238];
const QUIET: [u8; 3] = [160, 178, 180];
/// The same on light glass: dark words, at least 4.5 : 1.
const LIGHT_TEXT: [u8; 3] = [27, 30, 36];
const LIGHT_QUIET: [u8; 3] = [79, 85, 96];
/// The list of keys: size of the text and height of a row.
const KEY_TEXT: f32 = 15.0;
const KEY_ROW: i32 = 28;

/// The island's pill while it is drawn: where it hangs, its glass from the
/// middle of its top edge, and what it holds.
struct Pill {
    surface: WlSurface,
    place: Rect,
    glass: Rect,
    parts: PillParts,
}

/// A window that is closed but still fades out.
pub struct Ghost {
    pub id: WindowId,
    pub title: String,
    pub size: Size<i32, Logical>,
    pub parts: Vec<Still>,
    pub strip: Id,
    pub halo: Id,
}

/// Where Panel glass goes among the pictures of `surface`'s tree, which lie
/// front to back: right under its own, over every subsurface stacked below
/// it (a film under a window's controls, `wl_subsurface.place_below`). With
/// no picture of its own, behind them all.
fn under(parts: &[WaylandSurfaceRenderElement<GlesRenderer>], surface: &WlSurface) -> usize {
    let own = Id::from_wayland_resource(surface);
    parts.iter().position(|part| *part.id() == own).map_or(parts.len(), |at| at + 1)
}

pub fn title_of(window: &Window) -> String {
    let (app, title) = crate::ipc::names(window);
    if title.is_empty() { app } else { title }
}

/// One monitor while its scene is put together.
struct Painter<'a> {
    renderer: &'a mut GlesRenderer,
    shaders: &'a Shaders,
    labels: &'a mut Labels,
    scene: Vec<Scene>,
    corner: Point<i32, Logical>,
    size: Size<i32, Logical>,
    scale: f64,
    /// The shell's open panel, and what it showed as drawn here.
    keep: Option<LayerSurface>,
    kept: Option<(Point<i32, Physical>, Vec<Still>)>,
    pill: Option<Pill>,
    /// A fullscreen window covers all behind it, which is then not drawn:
    /// the display can show its picture with no work of ours.
    alone: bool,
    /// How much the glass of this output may cost.
    rung: Rung,
    /// The look of glass on controls: none where the look does not bend light.
    bends: Option<Skin>,
    /// Where the pointer is on the desktop.
    pointer: Option<Point<f64, Logical>>,
}

impl Painter<'_> {
    fn point(&self, at: Point<f64, Logical>) -> Point<i32, Physical> {
        (at - self.corner.to_f64()).to_physical_precise_round(self.scale)
    }

    fn rect(&self, rect: Rect) -> Rectangle<f64, Physical> {
        let loc = Point::<f64, Logical>::from((rect.x.into(), rect.y.into()));
        let size = Size::<f64, Logical>::from((rect.w.into(), rect.h.into()));
        Rectangle::new(loc - self.corner.to_f64(), size).to_physical(self.scale)
    }

    fn surfaces(
        &mut self,
        surface: &WlSurface,
        at: Point<i32, Physical>,
        alpha: f32,
    ) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
        let kind = Kind::ScanoutCandidate;
        render_elements_from_surface_tree(self.renderer, surface, at, self.scale, alpha, kind)
    }

    /// What a popover on its way shows, each part as much as it is there.
    fn faces(&mut self, popover: &Popover) {
        let Some((origin, stills)) = &popover.last else { return };
        for (rect, shown) in popover.faces().filter(|(_, shown)| *shown > 0.004) {
            let to = self.rect(rect);
            let from = Rectangle::new(to.loc - origin.to_f64(), to.size);
            let pieces = stills.iter().filter_map(|still| still.piece(from, to, to, shown));
            self.scene.extend(pieces.map(Scene::from));
        }
    }

    fn popups(&mut self, root: &WlSurface, at: Point<i32, Logical>) {
        for (popup, offset) in PopupManager::popups_for_surface(root) {
            let at = self.point((at + offset - popup.geometry().loc).to_f64());
            let parts = self.surfaces(popup.wl_surface(), at, 1.0);
            self.scene.extend(parts.into_iter().map(Scene::from));
        }
    }

    /// The glass on the controls of a surface whose corner is at `from` on the
    /// desktop, drawn `by` its size. Control glass goes in front of the
    /// surface's picture, which is not in the scene yet; Panel glass is given
    /// back, to go behind it.
    fn lenses<'l>(
        &mut self,
        lenses: impl DoubleEndedIterator<Item = &'l Lens>,
        from: [f32; 2],
        by: Scale<f64>,
        alpha: f32,
        // On the window's own glass, not over a film under it.
        within: bool,
        skip: impl Fn(Rect) -> bool,
    ) -> Vec<Scene> {
        let mut behind = Vec::new();
        let Some(skin) = self.bends else { return behind };
        let (sx, sy) = (by.x as f32, by.y as f32);
        // The later lies on the earlier: a chosen pill's on its capsule's.
        // The scene is front to back.
        for lens in lenses.rev() {
            let [x, y, w, h] = lens.rect;
            let rect = Rect { x: from[0] + x * sx, y: from[1] + y * sy, w: w * sx, h: h * sy };
            if skip(rect) {
                continue;
            }
            let capsule = rect.w.min(rect.h) / 2.0;
            let radius = lens.radius.map_or(capsule, |r| (r * sx.min(sy)).min(capsule));
            // Held by a hand, a second drop follows it, fused on.
            let pull = [lens.pull[0] * sx, lens.pull[1] * sy];
            let shapes: Vec<_> = jelly_core::blob::pulled(backdrop_shape(rect, radius), pull)
                .into_iter()
                .map(|shape| on_output(shape, self.corner, self.scale as f32))
                .collect();
            let material = if lens.panel { Material::Panel } else { Material::Control };
            let look = style(skin, material, self.scale as f32);
            let look = match lens.panel {
                true if within => look.within(),
                true => look,
                false => look.over_words([lens.rect[2], lens.rect[3]]),
            };
            let opacity = alpha * lens.shown;
            // Opacity leaves the shadow: fade it too.
            let shadow = look.shadow * opacity;
            // Lit where the pointer is, kept on the glass.
            let glow = self.pointer.filter(|_| lens.glow > 0.0).map_or([0.0; 3], |at| {
                let (at, box_) = (self.point(at).to_f64(), self.rect(rect));
                let x = at.x.clamp(box_.loc.x, box_.loc.x + box_.size.w);
                let y = at.y.clamp(box_.loc.y, box_.loc.y + box_.size.h);
                [x as f32, y as f32, lens.glow]
            });
            let look = GlassStyle { opacity, shadow, glow, tilt: lens.tilt, ..look };
            let neck = shapes.iter().map(|s| s.fuse).fold(0.0, f32::max);
            let element = glass(self.shaders, lens.id.clone(), shapes, neck, look, self.rung);
            match lens.panel {
                true => behind.push(element.into()),
                false => self.scene.push(element.into()),
            }
        }
        behind
    }

    fn layers(&mut self, output: &Output, kind: Layer, alpha: impl Fn(&LayerSurface) -> f32) {
        // The screenshot tool's frozen screen lies under the glass instead.
        self.layers_where(output, kind, |l| !l.namespace().starts_with(SHOT), alpha);
    }

    fn layers_where(
        &mut self,
        output: &Output,
        kind: Layer,
        keep: impl Fn(&LayerSurface) -> bool,
        alpha: impl Fn(&LayerSurface) -> f32,
    ) {
        let map = layer_map_for_output(output);
        for layer in map.layers_on(kind).rev().filter(|l| keep(l)) {
            let Some(place) = map.layer_geometry(layer) else { continue };
            let at = self.corner + place.loc;
            self.popups(layer.wl_surface(), at);
            let mut at = self.point(at.to_f64());
            // The pill's picture hangs from the middle of its place.
            let pill = self.pill.as_ref().filter(|pill| pill.surface == *layer.wl_surface());
            let hangs = pill.and_then(|pill| {
                Some((crate::parts::width(layer.wl_surface())? as f32, pill.place))
            });
            if let Some((wide, place)) = hangs {
                let x = f64::from(place.center()[0] - wide / 2.0);
                at = self.point(Point::from((x, f64::from(place.y))));
            }
            let parts = self.surfaces(layer.wl_surface(), at, alpha(layer));
            if let (Some((wide, place)), Some(pill)) = (hangs, &mut self.pill) {
                let still = |part| Still::of_surface(part, at, self.scale);
                let stills = parts.iter().filter_map(still).collect();
                let top = [place.center()[0], place.y].map(f64::from);
                let top = Point::<f64, Logical>::from((top[0], top[1]));
                let top = (top - self.corner.to_f64()).to_physical(self.scale);
                let spot = Spot { top: [top.x, top.y], scale: self.scale };
                let pieces = pill.parts.pieces(stills, wide, pill.glass, spot, alpha(layer));
                if let Some(pieces) = pieces {
                    self.scene.extend(pieces.into_iter().map(Scene::from));
                    continue;
                }
            }
            if self.keep.as_ref() == Some(layer) {
                let still = |part| Still::of_surface(part, at, self.scale);
                self.kept = Some((at, parts.iter().filter_map(still).collect()));
            }
            // The glass on its controls, as on a window's.
            let mut behind = Vec::new();
            if hangs.is_none() && self.bends.is_some() {
                let size = [place.size.w, place.size.h].map(|v| v as f32);
                let mut lenses =
                    regions::on_surface(layer.wl_surface(), [0.0, 0.0, size[0], size[1]]);
                // Some are only a place, for a menu to come out of.
                lenses.retain(|lens| lens.shown > 0.0);
                let from = self.corner + place.loc;
                let from = [from.x as f32, from.y as f32];
                behind =
                    self.lenses(lenses.iter(), from, Scale::from(1.0), alpha(layer), true, |_| {
                        false
                    });
            }
            let mut parts = parts;
            let lower = parts.split_off(under(&parts, layer.wl_surface()));
            self.scene.extend(parts.into_iter().map(Scene::from));
            self.scene.append(&mut behind);
            self.scene.extend(lower.into_iter().map(Scene::from));
        }
    }

    /// Draws a line of text with its left end in the middle of `at`.
    fn text(
        &mut self,
        text: &str,
        px: f32,
        color: [u8; 3],
        at: (f32, f32),
        width: i32,
        alpha: f32,
    ) {
        if let Some(Label { picture, size, pixels }) =
            self.labels.get(text, px, color, width, self.scale)
        {
            let part = Some(Rectangle::from_size(pixels));
            let at = Point::<f64, Logical>::from((
                at.0.into(),
                f64::from(at.1) - f64::from(size.h) / 2.0,
            ));
            let at = self.point(at).to_f64();
            let (renderer, alpha) = (&mut *self.renderer, Some(alpha));
            let element = MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                at,
                &picture,
                alpha,
                part,
                Some(size),
                Kind::Unspecified,
            );
            self.scene.extend(element.ok().map(Scene::from));
        }
    }

    fn width(&mut self, text: &str, px: f32) -> i32 {
        self.labels.get(text, px, TEXT, self.size.w, self.scale).map_or(0, |label| label.size.w)
    }

    fn frame(&mut self, id: &Id, rect: Rect, radius: f32, look: FrameLook) {
        let (rect, scale) = (self.rect(rect), self.scale as f32);
        let look =
            FrameLook { edge_width: look.edge_width * scale, reach: look.reach * scale, ..look };
        self.scene.push(self.shaders.frame(id.clone(), rect, radius * scale, look).into());
    }

    /// Stretches a part of a window by `by` from the corner of where the
    /// window is, and cuts it to `crop`.
    fn fitted<E: smithay::backend::renderer::element::Element>(
        &self,
        part: E,
        clip: Rectangle<f64, Physical>,
        crop: Rectangle<f64, Physical>,
        by: Scale<f64>,
    ) -> Option<Fitted<E>> {
        let part = RescaleRenderElement::from_element(part, clip.loc.to_i32_round(), by);
        CropRenderElement::from_element(part, self.scale, crop.to_i32_round())
    }
}

/// `[r, g, b]` as the shaders take it.
fn paint([r, g, b]: [u8; 3], alpha: f32) -> [f32; 4] {
    let part = |v: u8| f32::from(v) / 255.0;
    [part(r), part(g), part(b), alpha]
}

impl Jelly {
    /// The look and tone the glass is drawn in.
    fn skin(&self) -> Skin {
        let c = &self.config;
        Skin { look: c.look, tone: c.tone, glass: c.glass, accent: c.accent }
    }

    /// Words on glass that follows the tone: the main ones, and the quiet.
    fn ink(&self) -> ([u8; 3], [u8; 3]) {
        match self.config.tone {
            Tone::Dark => (TEXT, QUIET),
            Tone::Light => (LIGHT_TEXT, LIGHT_QUIET),
        }
    }

    /// How much work glass on a monitor may take right now.
    pub fn rung(&self, id: OutputId) -> Rung {
        let moving = self.screens.iter().any(|screen| screen.id == id && screen.shifting);
        match self.config.look {
            Look::Solid | Look::Minimal => Rung::Solid,
            // Full and Reduced look alike, so the change is not seen. At rest
            // a slow GPU stays reduced over what keeps drawing (a video).
            // Never SingleSample: it shows, and saves next to nothing.
            Look::Liquid if moving || self.perf.is_slow() => Rung::Reduced,
            Look::Liquid => Rung::Full,
        }
    }

    /// Everything on a monitor, front to back. [`Jelly::under`] has the same
    /// order.
    pub fn scene(&mut self, renderer: &mut GlesRenderer, at: usize, cursor: bool) -> Vec<Scene> {
        let Some(shaders) = self.shaders.clone() else { return Vec::new() };
        // A swipe that moved since: refreshed once, for whatever draws first
        // (a frame, a screenshot, a share), however often the touchpad said.
        if std::mem::take(&mut self.swiped) {
            self.refresh();
        }
        let mut labels = std::mem::take(&mut self.labels);
        let screen = &self.screens[at];
        let (id, output) = (screen.id, screen.output.clone());
        let place = screen.area();
        let map = layer_map_for_output(&output);
        let keep = map.layers().find(|l| l.namespace() == PANEL && self.is_shell(l)).cloned();
        drop(map);
        let mut p = Painter {
            alone: false,
            rung: self.rung(id),
            bends: Some(self.skin()).filter(|skin| skin.look == Look::Liquid),
            pointer: self.seat.get_pointer().map(|at| at.current_location()),
            keep,
            kept: None,
            pill: None,
            renderer,
            shaders: &shaders,
            labels: &mut labels,
            scene: Vec::new(),
            corner: place.loc,
            size: place.size,
            scale: output.current_scale().fractional_scale(),
        };
        // Over everything, even the lock: settings being tried must be
        // answerable on whichever monitor still shows something.
        if let Some(prompt) = self.trial_prompt() {
            self.add_prompt(&mut p, id, &prompt);
        }
        if self.lock.is_some() {
            self.add_lock(&mut p, &output, id);
            let scene = p.scene;
            self.labels = labels;
            return scene;
        }
        if cursor {
            self.add_cursor(&mut p);
        }
        if let (Some(picking), Some(part)) = (&self.picking, self.picked()) {
            let look = FrameLook {
                fill: [1.0, 1.0, 1.0, 0.07],
                edge: paint(self.config.accent, 1.0),
                edge_width: 1.5,
                alpha: 1.0,
                ..FrameLook::default()
            };
            let (x, y) = (part.x as f32, part.y as f32);
            let part = Rect { x, y, w: part.w.max(1) as f32, h: part.h.max(1) as f32 };
            p.frame(&picking.id.clone(), part, 2.0, look);
        }
        // The screenshot tool shows the frozen screen with the bar in it:
        // the live bar would be drawn twice.
        let shooting =
            layer_map_for_output(&output).layers().any(|layer| layer.namespace().starts_with(SHOT));
        let current = self.desktop.current_output() == Some(id);
        // Hints and key lists are in the frozen picture already.
        if current && !shooting {
            self.add_panes(&mut p, id);
        }
        let hides = self.hides_panels(id) || shooting;
        // What the pill holds is drawn from its parts while they travel. Not
        // while the glass is the master's in the middle: the pill's place
        // then only has a notice, in a glass of its own.
        p.pill = self.pill_on(id).and_then(|(surface, place)| {
            let island = self.islands.get_mut(&id).filter(|island| !island.low())?;
            let mut parts = std::mem::take(&mut island.parts);
            parts.keep(p.renderer);
            Some(Pill { surface, place, glass: island.glass_on(place), parts })
        });
        // The knobs of a panel lie on it, in front of what it draws.
        if let Some(island) = self.islands.get(&id).filter(|_| !hides) {
            let (look, scale) = (self.skin(), p.scale as f32);
            let knobs = island.knobs(p.shaders, look, p.corner, scale, true);
            p.scene.extend(knobs.into_iter().map(Scene::from));
        }
        p.layers(&output, Layer::Overlay, |layer| self.island_text(id, layer));
        if !hides {
            p.layers(&output, Layer::Top, |layer| self.island_text(id, layer));
        }
        if let Some(Pill { parts, .. }) = p.pill.take()
            && let Some(island) = self.islands.get_mut(&id)
        {
            island.parts = parts;
        }
        let (look, rung, scale) = (self.skin(), self.rung(id), p.scale as f32);
        let shown = self.stage.picture(&self.desktop, id);
        // A window growing out of the island on the bar, or going back, is
        // in front of the island's glass, which is its glass meanwhile.
        // In the overview the cards draw it, once.
        let up = self.islands.get(&id).is_some_and(|island| !island.low())
            && self.stage.overview_shown() == 0.0;
        let in_front = |s: &&jelly_core::stage::Shown| up && s.sprout.is_some();
        for s in shown.iter().filter(in_front) {
            self.add_window(&mut p, s);
        }
        if let Some(island) = self.islands.get_mut(&id) {
            // A closed panel's content fades on its shrinking glass.
            if p.kept.is_some() {
                island.ghost = p.kept.take();
            }
            p.scene.extend(island.ghost().into_iter().map(Scene::from));
            let accent = self.config.accent;
            if !hides {
                let knobs = island.knobs(p.shaders, look, p.corner, scale, false);
                p.scene.extend(knobs.into_iter().map(Scene::from));
            }
            let lens = island.lens(p.shaders, look, accent, p.corner, scale, hides);
            p.scene.extend(lens.map(Scene::from));
            let glass = island.glass(p.shaders, look, rung, p.corner, scale, hides);
            p.scene.extend(glass.map(Scene::from));
        }
        // The frozen screen of the screenshot tool: over the windows, under
        // the glass of its toolbar, which bends it.
        let shot = |l: &LayerSurface| l.namespace().starts_with(SHOT);
        p.layers_where(&output, Layer::Overlay, shot, |_| 1.0);
        self.visible.retain(|(on, _)| *on != id);
        self.visible.extend(shown.iter().filter(|s| s.content > 0.0).map(|s| (id, s.window)));
        if self.stage.overview_shown() < 0.5 {
            let here = self.placements.iter().rev().filter(|p| p.output == id && p.drawn_in_full());
            let roots = here.filter_map(|place| {
                let win = self.win(place.window)?;
                Some((win.surface().clone(), area(place.rect).loc))
            });
            for (root, at) in roots.collect::<Vec<_>>() {
                self.add_popups(&mut p, id, &root, at);
            }
            self.add_gone_popovers(&mut p, id);
        }
        let over = self.stage.overview_shown();
        let held = self.stage.held();
        if over > 0.0
            && let Some(s) = shown.iter().find(|s| Some(s.window) == held)
        {
            self.add_window(&mut p, s);
        }
        let behind = |s: &&jelly_core::stage::Shown| !in_front(s);
        for s in shown.iter().rev().filter(|s| s.home == Home::Deck).filter(behind) {
            self.add_window(&mut p, s);
        }
        self.add_dim(&mut p, &output, id);
        if over > 0.0 {
            self.add_cells(&mut p, id, &shown);
        } else {
            for s in shown.iter().rev().filter(|s| s.home != Home::Deck).filter(behind) {
                self.add_window(&mut p, s);
            }
        }
        self.unlit.retain(|(on, ..)| *on != id);
        self.unlit.push((id, hides, p.alone));
        if p.alone {
            let scene = p.scene;
            self.labels = labels;
            return scene;
        }
        p.layers(&output, Layer::Bottom, |layer| self.island_text(id, layer));
        if let Some(island) = self.islands.get(&id) {
            let glass =
                island.low_glass(p.shaders, look, rung, self.config.accent, p.corner, scale);
            p.scene.extend(glass.map(Scene::from));
        }
        p.layers(&output, Layer::Background, |_| 1.0);
        self.add_wall(&mut p, &output, id, over);
        let scene = p.scene;
        self.labels = labels;
        scene
    }

    /// A window's popups. Those of the shell's own windows have glass
    /// behind them, and what is on them comes once the glass holds it.
    fn add_popups(
        &mut self,
        p: &mut Painter,
        id: OutputId,
        root: &WlSurface,
        at: Point<i32, Logical>,
    ) {
        let (look, rung, scale) = (self.skin(), self.rung(id), p.scale as f32);
        for (popup, offset) in PopupManager::popups_for_surface(root) {
            let surface = popup.wl_surface();
            let known = self.popovers.iter_mut().find(|o| o.surface == *surface && !o.gone);
            let parts =
                p.surfaces(surface, p.point((at + offset - popup.geometry().loc).to_f64()), 1.0);
            let Some(known) = known else {
                p.scene.extend(parts.into_iter().map(Scene::from));
                continue;
            };
            let origin = p.point((at + offset).to_f64());
            let still = |part| Still::of_surface(part, origin, p.scale);
            known.last = Some((origin, parts.iter().filter_map(still).collect()));
            match known.faces().all(|(_, shown)| shown >= 1.0) {
                true => p.scene.extend(parts.into_iter().map(Scene::from)),
                false => p.faces(known),
            }
            let glass = known.glass(p.shaders, look, rung, p.corner, scale);
            p.scene.extend(glass.map(Scene::from));
        }
    }

    /// Popovers whose popup is gone: what they showed fades on their glass
    /// as it goes back into what opened them.
    fn add_gone_popovers(&mut self, p: &mut Painter, id: OutputId) {
        let (look, rung, scale) = (self.skin(), self.rung(id), p.scale as f32);
        for gone in self.popovers.iter().filter(|o| o.gone && o.output == id) {
            p.faces(gone);
            let glass = gone.glass(p.shaders, look, rung, p.corner, scale);
            p.scene.extend(glass.map(Scene::from));
        }
    }

    fn add_window(&mut self, p: &mut Painter, s: &Shown) {
        if p.alone || s.above.is_some_and(|line| line <= s.rect.y) {
            return;
        }
        let minimal = self.config.look == Look::Minimal;
        let (strip, halo, title, size, urgent);
        let found = self.windows.iter().position(|win| win.id == s.window);
        let ghost = self.ghosts.iter().position(|ghost| ghost.id == s.window);
        if let Some(win) = found.map(|at| &self.windows[at]) {
            (strip, halo, urgent) = (win.strip.clone(), win.halo.clone(), win.urgent);
            let named = s.content < 1.0 || s.above.is_some();
            title = if named { title_of(&win.window) } else { String::new() };
            size = win.natural_size((s.size.0 as i32, s.size.1 as i32).into());
        } else if let Some(ghost) = ghost.map(|at| &self.ghosts[at]) {
            (strip, halo, urgent) = (ghost.strip.clone(), ghost.halo.clone(), false);
            (title, size) = (ghost.title.clone(), ghost.size);
        } else {
            return;
        }
        let clip = p.rect(s.rect);
        let radius = s.radius * p.scale as f32;
        let frosted = self.config.look == Look::Liquid;
        let skin = self.skin().liquid();
        // A card behind shows only above the one in front, and a little
        // under it so its round corners stay hidden.
        let shows = s.above.map_or(s.rect, |line| Rect {
            h: (line - s.rect.y + s.radius).min(s.rect.h),
            ..s.rect
        });
        let crop = p.rect(shows);
        let card = matches!(s.role, Role::DeckCard | Role::DeckEdge { .. });

        let label = s.alpha * (1.0 - s.content);
        if label > 0.004 {
            let middle = s.rect.y + s.rect.h.min(28.0) / 2.0;
            p.text(&title, 13.0, QUIET, (s.rect.x + 14.0, middle), s.rect.w as i32 - 28, label);
            let look = FrameLook { fill: STRIP, alpha: label, ..FrameLook::default() };
            p.frame(&strip, s.rect, s.radius.min(s.rect.h / 2.0), look);
        }
        let strip = shows.h - s.radius;
        if s.above.is_some() && strip >= 14.0 {
            // Which card it is, on the part that shows, fading in as that
            // part opens up.
            let middle = s.rect.y + strip.min(EDGE as f32) / 2.0;
            let width = s.rect.w as i32 - 28;
            let alpha = s.alpha * 0.9 * ((strip - 14.0) / 14.0).min(1.0);
            p.text(&title, 13.0, TEXT, (s.rect.x + 14.0, middle), width, alpha);
        }
        // Growing out of the island, the glass is there before what is on it.
        let body = s.alpha * s.content;
        let alpha = body * s.sprout.unwrap_or(1.0);
        if body > 0.004 {
            let mut by = Scale::from((
                f64::from(s.rect.w) / f64::from(size.w.max(1)),
                f64::from(s.rect.h) / f64::from(size.h.max(1)),
            ));
            if card || s.sprout.is_some() {
                // Never squashed: a card that was a tile still has its shape,
                // and words never stretch with the glass they sit on.
                by.y = by.x;
            }
            let origin: Point<i32, Physical> = clip.loc.to_i32_round();
            if let Some(win) = found.map(|at| &mut self.windows[at]) {
                // Windows without focus sit back in a little shade, cards
                // the more the further down they are. Not in the overview,
                // where all are small pictures.
                let shade = match s.above {
                    Some(line) => 0.12 * ((line - s.rect.y) / EDGE as f32).min(3.0) * alpha,
                    // The card in front: its shade goes on from that of the
                    // one it passed.
                    None if s.zoom < 1.0 || card => 0.0,
                    None => 0.16 * (1.0 - s.focus) * alpha,
                };
                if shade > 0.004 && s.role != Role::Fullscreen {
                    let veil = FrameLook {
                        fill: [0.0, 0.0, 0.0, 1.0],
                        alpha: shade,
                        ..FrameLook::default()
                    };
                    p.frame(&win.veil, shows, s.radius, veil);
                }
                let inset = win.window.geometry().loc.to_physical_precise_round(p.scale);
                let parts = p.surfaces(win.surface(), origin - inset, alpha);
                let still = |part| Still::of_surface(part, origin, p.scale);
                win.last = parts.iter().filter_map(still).collect();
                // Alone on the screen it can go to the display directly.
                let geometry = win.window.geometry().loc;
                // Only the shell's windows have them, and seldom: no name
                // is looked up while none move.
                let lenses = match self.lenses.is_empty() {
                    true => None,
                    false => self.lenses.get(&crate::ipc::names(&win.window).0),
                };
                let placed = match frosted {
                    true => regions::lenses(&win.window),
                    false => Vec::new(),
                };
                // Some are only a place, for a menu to come out of.
                let placed: Vec<_> = placed.into_iter().filter(|lens| lens.shown > 0.0).collect();
                let direct = alone(s, radius, by, size, p.size, geometry)
                    && lenses.is_none()
                    && placed.is_empty();
                p.alone |= direct && s.at_rest && alpha >= 1.0;
                // Live lenses on the shell's controls, in front of what it
                // drew: they bend the track and what shows through it.
                // Control glass lies over what the shell drew; a Panel behind
                // it, so its words stay sharp, but over any subsurface below
                // the window's own. The scene is front to back.
                let mut behind = Vec::new();
                let glass_at = under(&parts, win.surface());
                if s.above.is_none() {
                    let from = [
                        s.rect.x - geometry.x as f32 * by.x as f32,
                        s.rect.y - geometry.y as f32 * by.y as f32,
                    ];
                    // A menu pouring out of it has it in its own glass.
                    let poured =
                        |rect| self.popovers.iter().any(|pop| pop.stands_for(win.id, rect));
                    let lenses = lenses.into_iter().flatten().chain(&placed);
                    behind = p.lenses(lenses, from, by, alpha, glass_at == parts.len(), poured);
                }
                for (at, part) in parts.into_iter().enumerate() {
                    if at == glass_at {
                        p.scene.append(&mut behind);
                    }
                    if direct {
                        p.scene.push(Scene::Surface(part));
                    } else if let Some(part) = p.fitted(part, clip, crop, by) {
                        p.scene.push(p.shaders.round(part, clip, radius, s.zoom).into());
                    }
                }
                p.scene.append(&mut behind);
                // A see-through app that asks for it gets frosted glass behind.
                // A card always does: the cards behind it must not show
                // through a see-through terminal.
                // Growing out of the island, its glass is the island's own,
                // drawn with it, goo and all.
                let sprout = s.sprout.is_some();
                let wants = !sprout
                    && (card
                        || frosted
                            && s.role != Role::Fullscreen
                            && blur::wants_glass(win.surface()));
                if wants {
                    // The same glass moving as at rest: swapping it shows.
                    let real = frosted;
                    let thick = if card { 0.9 } else { 0.55 };
                    let ids = (&win.backdrop, &win.haze);
                    body_glass(p, skin, ids, shows, s.radius, body, real, thick);
                }
            } else if let Some(ghost) = ghost.map(|at| &self.ghosts[at]) {
                for part in &ghost.parts {
                    if let Some(part) = p.fitted(part.at(origin, alpha), clip, crop, by) {
                        p.scene.push(p.shaders.round(part, clip, radius, s.zoom).into());
                    }
                }
                // Going back into the island, its glass is the island's.
            }
        }
        if s.role == Role::Fullscreen && s.at_rest {
            return;
        }
        let floats = !matches!(s.role, Role::Tile | Role::StackEdge { .. });
        // A card behind lies close on the one in front.
        let (lift, reach) = if s.above.is_some() { (0.25, 12.0) } else { (0.55, 40.0) };
        // Focus shows as lift, not as a line: the focused window casts a
        // deeper shadow and its hairline is a touch brighter.
        let line = if minimal { 0.06 + 0.10 * s.focus } else { 0.10 + 0.08 * s.focus };
        let edge = if urgent { URGENT } else { [1.0, 1.0, 1.0, line] };
        let lift = if floats { lift } else { 0.22 + 0.30 * s.focus };
        // On a pale desktop the same shade reads as soot.
        let lift = if skin.tone == Tone::Light { 0.45 * lift } else { lift };
        let look = FrameLook {
            fill: [0.0; 4],
            edge,
            edge_width: s.zoom.max(0.5),
            shadow: if minimal { 0.0 } else { lift },
            reach: if minimal {
                0.0
            } else if floats {
                reach
            } else {
                16.0 + 18.0 * s.focus
            } * s.zoom,
            // Out of the island or going back, its glass is the island's
            // and has its own edge and shadow: a second one round it would
            // lie across the two as they merge.
            alpha: s.alpha * s.sprout.unwrap_or(1.0),
        };
        p.frame(&halo, shows, s.radius.min(s.rect.h / 2.0), look);
    }

    /// The workspaces as small pictures, side by side.
    fn add_cells(&mut self, p: &mut Painter, id: OutputId, shown: &[Shown]) {
        let over = self.stage.overview_shown();
        let active = self.desktop.active_workspace(id);
        let mut cells = self.stage.cells(&self.desktop, id);
        // The one that grows or shrinks covers the others.
        cells.sort_by_key(|(number, _)| active != Some(*number));
        let corner = self.config.corners;
        let (held, drop) = (self.stage.held(), self.drop_cell());
        for (number, _) in cells {
            let Some(view) = self.stage.view_of(id, number) else { continue };
            let zoom = view.w / p.size.w as f32;
            let name = if number == 10 { "10".into() } else { number.to_string() };
            let chosen = drop.map_or(active == Some(number), |drop| drop == (id, number));
            let ink = if chosen { self.config.accent } else { QUIET };
            let width = p.width(&name, 15.0) as f32;
            let at = (view.x + (view.w - width) / 2.0, view.y + view.h + 22.0);
            p.text(&name, 15.0, ink, at, 60, over);
            for s in shown.iter().rev().filter(|s| s.home == Home::Workspace(number)) {
                if Some(s.window) == held {
                    continue;
                }
                self.add_window(p, s);
            }
            let ids = self.cell_ids.entry((id, number)).or_insert_with(|| [Id::new(), Id::new()]);
            let [back, halo] = ids.clone();
            let clip = p.rect(view);
            let radius = corner * 1.4 * zoom.max(0.4);
            if let Some(wall) = self.wall_texture(p, back, clip) {
                let by = Scale::from(1.0);
                if let Some(wall) = p.fitted(wall, clip, clip, by) {
                    let round = radius * p.scale as f32 * over;
                    p.scene.push(p.shaders.round(wall, clip, round, zoom).into());
                }
            }
            let (faint, accent) = ([1.0, 1.0, 1.0, 0.16], paint(self.config.accent, 1.0));
            let look = FrameLook {
                edge: if chosen { accent } else { faint },
                edge_width: if chosen { 3.0 } else { 1.0 },
                shadow: 0.5,
                reach: 44.0,
                alpha: over,
                ..FrameLook::default()
            };
            p.frame(&halo, view, radius, look);
        }
    }

    fn wall_texture(
        &mut self,
        p: &mut Painter,
        id: Id,
        place: Rectangle<f64, Physical>,
    ) -> Option<Still> {
        let size: Size<i32, Physical> = p.size.to_f64().to_physical(p.scale).to_i32_round();
        match self.wall.get(p.renderer, &p.shaders.wall, size) {
            Ok(texture) => {
                Some(Still::new(id, texture, place, true).fill().version(self.wall.version))
            }
            Err(error) => {
                warn!("no wallpaper: {error}");
                None
            }
        }
    }

    /// The question while monitor settings are tried, on a dark band across
    /// the middle. Plain, so it shows whatever glass can do right now.
    fn add_prompt(&mut self, p: &mut Painter, id: OutputId, text: &str) {
        let (w, h) = (p.size.w as f32, p.size.h as f32);
        let width = (p.width(text, KEY_TEXT) as f32).min(w - 48.0);
        let x = p.corner.x as f32 + (w - width) / 2.0;
        let y = p.corner.y as f32 + h / 2.0;
        p.text(text, KEY_TEXT, TEXT, (x, y), width as i32, 1.0);
        let band = Rect { x: x - 24.0, y: y - 26.0, w: width + 48.0, h: 52.0 };
        let band = p.rect(band).to_i32_round();
        // Workspaces are numbered from 1 and the deck has the last key.
        let [back, _] =
            self.cell_ids.entry((id, u8::MAX - 1)).or_insert_with(|| [Id::new(), Id::new()]);
        let version = CommitCounter::from(text.len());
        let dark = [0.02, 0.03, 0.05, 0.92];
        p.scene.push(
            SolidColorRenderElement::new(back.clone(), band, version, dark, Kind::Unspecified)
                .into(),
        );
    }

    /// Shade over everything under the deck, so it reads as a layer above.
    fn add_dim(&mut self, p: &mut Painter, output: &Output, id: OutputId) {
        let shown = self.stage.deck_shown(id);
        let Some(mode) = output.current_mode().filter(|_| shown > 0.0) else { return };
        // Workspaces are numbered from 1, so this key is free for the deck.
        let [dim, _] = self.cell_ids.entry((id, u8::MAX)).or_insert_with(|| [Id::new(), Id::new()]);
        let whole = Rectangle::from_size(output.current_transform().transform_size(mode.size));
        let version = CommitCounter::from((shown * 1000.0) as usize);
        let dark = [0.0, 0.0, 0.0, 0.25 * shown];
        let dim =
            SolidColorRenderElement::new(dim.clone(), whole, version, dark, Kind::Unspecified);
        p.scene.push(dim.into());
    }

    fn add_wall(&mut self, p: &mut Painter, output: &Output, id: OutputId, over: f32) {
        let ids = self.cell_ids.entry((id, 0)).or_insert_with(|| [Id::new(), Id::new()]);
        let [back, shade] = ids.clone();
        let Some(mode) = output.current_mode() else { return };
        let size = output.current_transform().transform_size(mode.size);
        if over > 0.0 {
            let dark = [0.0, 0.0, 0.0, 0.62 * over];
            let version = CommitCounter::from((over * 1000.0) as usize);
            let whole = Rectangle::from_size(size);
            let kind = Kind::Unspecified;
            p.scene.push(SolidColorRenderElement::new(shade, whole, version, dark, kind).into());
        }
        let whole = Rectangle::from_size(size.to_f64());
        let wall = self.wall_texture(p, back, whole);
        p.scene.extend(wall.map(Scene::from));
    }

    /// All there is to see while it is locked.
    fn add_lock(&mut self, p: &mut Painter, output: &Output, id: OutputId) {
        self.visible.retain(|(on, _)| *on != id);
        // Dark whatever the tone: its words sit on the darkened wallpaper.
        let (look, rung) = (Skin { tone: Tone::Dark, ..self.skin() }, self.rung(id));
        if self.desktop.current_output() == Some(id)
            && let Some(lock) = &self.lock
        {
            let (w, h) = (p.size.w as f32, p.size.h as f32);
            let (left, top) = (p.corner.x as f32, p.corner.y as f32);
            let middle = |p: &mut Painter, text: &str, px, color, y, alpha| {
                let x = left + (w - p.width(text, px) as f32) / 2.0;
                p.text(text, px, color, (x, y), w as i32, alpha);
            };
            let (time, date) = crate::lock::clock();
            middle(p, &time, (h * 0.15).round(), TEXT, top + h * 0.34, 1.0);
            middle(p, &date, 22.0, QUIET, top + h * 0.45, 1.0);
            let place = lock.pane.place();
            let y = place.y + place.h / 2.0;
            match lock.letters() {
                _ if lock.checking() => {}
                0 => middle(p, "type your password", 16.0, QUIET, y, 1.0),
                count => {
                    let dots = "\u{2022}".repeat(count.min(20));
                    middle(p, &dots, 30.0, self.config.accent, y, 1.0);
                }
            }
            let caps = self.keyboard.modifier_state().caps_lock;
            let says = if caps { "Caps Lock is on" } else { &lock.says };
            middle(p, says, 15.0, TEXT, place.y + place.h + 30.0, 1.0);
            let glass = lock.pane.glass(p.shaders, look, rung, p.corner, p.scale as f32);
            p.scene.extend(glass.map(Scene::from));
        }
        self.add_wall(p, output, id, 0.5);
    }

    /// The list of keys and the line of hints. They say where they want to be
    /// in [`Jelly::place_panes`].
    fn add_panes(&mut self, p: &mut Painter, id: OutputId) {
        let (look, rung) = (self.skin(), self.rung(id));
        let (text, quiet) = self.ink();
        if self.keys_pane.shown() {
            let (list, place) = self.key_list_place();
            let alpha = self.keys_pane.text();
            for (row, (keys, what)) in list.iter().enumerate() {
                let y = place.y + 20.0 + (row as f32 + 0.5) * KEY_ROW as f32;
                p.text(keys, KEY_TEXT, text, (place.x + 32.0, y), 220, alpha);
                p.text(what, KEY_TEXT, quiet, (place.x + 256.0, y), 380, alpha);
            }
            let glass = self.keys_pane.glass(p.shaders, look, rung, p.corner, p.scale as f32);
            p.scene.extend(glass.map(Scene::from));
        }
        if self.hint_pane.shown() {
            let place = self.hint_pane.place();
            let at = (place.x + 24.0, place.y + place.h / 2.0);
            let alpha = self.hint_pane.text();
            p.text(&self.hint, KEY_TEXT, text, at, place.w as i32, alpha);
            let glass = self.hint_pane.glass(p.shaders, look, rung, p.corner, p.scale as f32);
            p.scene.extend(glass.map(Scene::from));
        }
    }

    fn key_list_place(&self) -> (Vec<(String, &'static str)>, Rect) {
        let list = self.config.key_list();
        let current = self.desktop.current_output();
        let screen = self.screens.iter().find(|s| Some(s.id) == current);
        let on = screen.map(|s| s.area()).unwrap_or_default();
        let (w, h) = (660.0, list.len() as f32 * KEY_ROW as f32 + 40.0);
        let x = on.loc.x as f32 + (on.size.w as f32 - w) / 2.0;
        let y = on.loc.y as f32 + (on.size.h as f32 - h) / 2.0;
        (list, Rect { x: x.round(), y: y.round(), w, h })
    }

    /// Opens, moves and closes the panes to match what is going on.
    pub fn place_panes(&mut self) {
        let jelly = self.config.wobble();
        let (password, still) = (self.lock_place(), !self.animates());
        if let Some(lock) = &mut self.lock {
            lock.pane.set(password, 28.0, jelly);
            if still {
                lock.pane.settle();
            }
        }
        let keys = (self.key_list != KeyList::Hidden).then(|| self.key_list_place().1);
        self.keys_pane.set(keys, jelly_core::theme::PANEL_RADIUS, jelly);
        let hint = self.hint_text();
        let current = self.desktop.current_output();
        let screen = self.screens.iter().find(|s| Some(s.id) == current);
        let place = hint.zip(screen).map(|(hint, screen)| {
            let (on, scale) = (screen.area(), screen.output.current_scale().fractional_scale());
            let label = self.labels.get(&hint, KEY_TEXT, TEXT, on.size.w - 64, scale);
            let (w, h) = (label.map_or(0, |label| label.size.w) as f32 + 48.0, 44.0);
            self.hint = hint;
            let x = on.loc.x as f32 + (on.size.w as f32 - w) / 2.0;
            let y = (on.loc.y + on.size.h) as f32 - h - 20.0;
            Rect { x: x.round(), y, w, h }
        });
        self.hint_pane.set(place, 22.0, jelly);
        if !self.animates() {
            self.keys_pane.settle();
            self.hint_pane.settle();
        }
    }

    /// How to work a mode the user is in, where that is not plain.
    fn hint_text(&self) -> Option<String> {
        if self.picking.is_some() {
            return Some(
                "drag  a part      Enter  this window      Space  everything      Esc  back".into(),
            );
        }
        if self.resizing {
            return Some("Resizing:   arrows or J K L ;      Enter  done".into());
        }
        // No reminders of shortcuts: only how to work a mode and leave it.
        None
    }

    fn add_cursor(&mut self, p: &mut Painter) {
        if matches!(&self.cursor, CursorImageStatus::Surface(surface) if !surface.alive()) {
            self.cursor = CursorImageStatus::default_named();
        }
        self.drag_icon = self.drag_icon.take().filter(|icon| icon.alive());
        let (at, scale) = (self.pointer.current_location() - p.corner.to_f64(), p.scale);
        let tree = |renderer: &mut GlesRenderer, surface: &WlSurface, at: Point<f64, Logical>| {
            let at: Point<i32, Physical> = at.to_physical_precise_round(scale);
            render_elements_from_surface_tree(renderer, surface, at, scale, 1.0, Kind::Cursor)
        };
        let hotspot = self.pointer.current_location();
        let screen = self.screen_at(hotspot).filter(|screen| screen.area().loc == p.corner);
        let here = screen.map(|screen| screen.id);
        match self.cursor.clone() {
            CursorImageStatus::Hidden => {}
            // Jelly's own pointer, for every named cursor: a drop of glass
            // with its tip on the hotspot, in the accent over a link.
            CursorImageStatus::Named(_) if self.droplet_shown() => {
                // Only on the monitor the pointer is on.
                if let Some(id) = here {
                    let size = self.cursors.size() as f32 / 24.0;
                    let unit = p.scale as f32 * size * crate::cursor::UNIT;
                    let hotspot = [hotspot.x as f32, hotspot.y as f32];
                    let drop = self.cursors.droplet.shape(hotspot, size);
                    let accent = paint(self.config.accent, 1.0);
                    // The tone's own ink, ringed in its opposite.
                    let fill = paint(self.ink().0, 0.97);
                    let edge = match self.config.tone {
                        Tone::Dark => [0.0, 0.0, 0.0, 0.55],
                        Tone::Light => [1.0, 1.0, 1.0, 0.85],
                    };
                    let (shape, motion, from_angle) = (drop.shape, drop.motion, drop.from_angle);
                    let round = drop.round;
                    let look = MarkLook { shape, motion, fill, edge, accent, from_angle, round };
                    let at: Point<f64, Physical> = at.to_physical(scale);
                    let mark = self.cursors.droplet.id.clone();
                    p.scene.push(p.shaders.mark(mark, at, unit, look).into());
                    let lens = style(self.skin(), Material::Control, p.scale as f32);
                    let accent = paint(self.config.accent, lens.tint[3].max(0.5));
                    let tint: [f32; 4] = std::array::from_fn(|at| {
                        let from = lens.tint[at];
                        from + (accent[at] - from) * drop.accent
                    });
                    let on = |shape| on_output(shape, p.corner, p.scale as f32);
                    let shapes: Vec<_> = drop.lens.into_iter().map(on).collect();
                    // Solid and Minimal glass is opaque: never hide what is aimed at.
                    let tint = [tint[0], tint[1], tint[2], tint[3].min(0.45)];
                    let style = GlassStyle { tint, ..lens };
                    let (rung, glass_id) = (self.rung(id), self.cursors.droplet.glass.clone());
                    // A dragged icon hangs from the hotspot: the lens stays off it.
                    if self.drag_icon.is_none() && !shapes.is_empty() {
                        let fuse = p.scale as f32;
                        p.scene.push(glass(p.shaders, glass_id, shapes, fuse, style, rung).into());
                    }
                }
            }
            CursorImageStatus::Named(icon) => {
                let (image, hotspot) = self.cursors.get(icon);
                let at: Point<f64, Physical> = (at - hotspot.to_f64()).to_physical(scale);
                let cursor = MemoryRenderBufferRenderElement::from_buffer(
                    p.renderer,
                    at,
                    &image,
                    None,
                    None,
                    None,
                    Kind::Cursor,
                );
                p.scene.extend(cursor.ok().map(Scene::from));
            }
            CursorImageStatus::Surface(surface) => {
                let hotspot = with_states(&surface, |states| {
                    let data = states.data_map.get::<CursorImageSurfaceData>();
                    data.map(|data| data.lock().unwrap().hotspot).unwrap_or_default()
                });
                let cursor = tree(p.renderer, &surface, at - hotspot.to_f64());
                p.scene.extend(cursor);
            }
        }
        if let Some(icon) = self.drag_icon.clone() {
            let icon = tree(p.renderer, &icon, at);
            p.scene.extend(icon);
        }
    }
}

/// Whether a window is drawn as it is, over the whole screen: then the
/// display can read its picture itself, if nothing lies over it.
fn alone(
    s: &Shown,
    radius: f32,
    by: Scale<f64>,
    size: Size<i32, Logical>,
    screen: Size<i32, Logical>,
    inset: Point<i32, Logical>,
) -> bool {
    s.role == Role::Fullscreen
        && radius == 0.0
        && by == Scale::from(1.0)
        && size == screen
        && inset == Point::default()
}

/// The glass behind a window's body, or, for a card that asked for none,
/// plain smoke, which is near free.
#[allow(clippy::too_many_arguments)]
fn body_glass(
    p: &mut Painter,
    skin: Skin,
    (backdrop, haze): (&Id, &Id),
    shows: Rect,
    radius: f32,
    alpha: f32,
    real: bool,
    thick: f32,
) {
    if !real {
        let fill = match skin.tone {
            Tone::Dark => [0.06, 0.065, 0.075, 1.0],
            Tone::Light => [0.93, 0.94, 0.955, 1.0],
        };
        let haze_look = FrameLook { fill, alpha: thick * alpha, ..FrameLook::default() };
        return p.frame(haze, shows, radius, haze_look);
    }
    let shape = on_output(backdrop_shape(shows, radius), p.corner, p.scale as f32);
    let style = style(skin, Material::Window, p.scale as f32);
    let style = GlassStyle { opacity: alpha, ..style };
    // The rung the island's glass has as it hands a grown window over.
    let glass = glass(p.shaders, backdrop.clone(), vec![shape], 0.0, style, Rung::Reduced);
    p.scene.push(glass.into());
}

fn backdrop_shape(rect: Rect, radius: f32) -> GlassShape {
    let (w, h) = (rect.w / 2.0, rect.h / 2.0);
    GlassShape {
        center: [rect.x + w, rect.y + h],
        half: [w, h],
        radius,
        stretch: [0.0; 2],
        wobble: 0.0,
        fuse: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(role: Role) -> Shown {
        Shown {
            window: WindowId(1),
            home: Home::Workspace(1),
            role,
            rect: Rect { x: 0.0, y: 0.0, w: 2048.0, h: 1152.0 },
            zoom: 1.0,
            radius: 0.0,
            size: (2048.0, 1152.0),
            alpha: 1.0,
            content: 1.0,
            above: None,
            focus: 1.0,
            at_rest: true,
            sprout: None,
        }
    }

    #[test]
    fn only_a_plain_fullscreen_window_that_fits_goes_alone() {
        let screen = Size::from((2048, 1152));
        let (one, none) = (Scale::from(1.0), Point::default());
        let full = shown(Role::Fullscreen);
        assert!(alone(&full, 0.0, one, screen, screen, none));
        assert!(!alone(&shown(Role::Tile), 0.0, one, screen, screen, none));
        assert!(!alone(&full, 12.0, one, screen, screen, none), "round corners");
        assert!(!alone(&full, 0.0, Scale::from(0.5), screen, screen, none), "scaled");
        let small = Size::from((1920, 1080));
        assert!(!alone(&full, 0.0, one, small, screen, none), "smaller than the screen");
        assert!(!alone(&full, 0.0, one, screen, screen, Point::from((0, 30))), "a shadow inset");
    }
}
