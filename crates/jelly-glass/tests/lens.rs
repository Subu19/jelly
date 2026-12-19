//! Draws the lens on the panel's GPU and measures the pixels.
//!
//! The backdrops are brightness ramps, so the color of an output pixel tells
//! exactly which backdrop pixel it shows. Blurring a ramp does not change it,
//! which is what separates glass that bends from glass that only blurs.

use std::{path::Path, rc::Rc};

use jelly_core::blob::GlassShape;
use jelly_glass::{
    GlassElement, GlassPrograms, GlassStyle, Rung, headless_renderer, panel_render_node,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            element::{
                Element, Id, Kind,
                solid::SolidColorRenderElement,
                texture::{TextureBuffer, TextureRenderElement},
            },
            gles::{GlesRenderer, GlesTexture, ffi},
            utils::CommitCounter,
        },
    },
    render_elements,
    utils::{Physical, Rectangle, Size, Transform},
};

render_elements! {
    Scene<=GlesRenderer>;
    Texture=TextureRenderElement<GlesTexture>,
    Glass=GlassElement,
    Solid=SolidColorRenderElement,
}

const W: i32 = 800;
const H: i32 = 600;
const RUNGS: [Rung; 3] = [Rung::Full, Rung::Reduced, Rung::SingleSample];

fn rig() -> Option<(GlesRenderer, Rc<GlassPrograms>)> {
    let Some(node) = panel_render_node(Path::new("/sys")) else {
        eprintln!("skipped: no GPU with a panel");
        return None;
    };
    let mut renderer = headless_renderer(&node).expect("renderer on the panel's GPU");
    let programs = Rc::new(GlassPrograms::new(&mut renderer).expect("shaders"));
    Some((renderer, programs))
}

/// Bends without changing any color, so ramps stay readable.
fn bare() -> GlassStyle {
    GlassStyle {
        refraction: 24.0,
        depth: 18.0,
        outer_refraction: 4.0,
        outer_depth: 4.0,
        ..GlassStyle::blur(0.0)
    }
}

fn panel() -> GlassShape {
    GlassShape {
        center: [400.0, 300.0],
        half: [320.0, 210.0],
        radius: 36.0,
        stretch: [0.0; 2],
        wobble: 0.0,
        fuse: 0.0,
    }
}

fn glass(
    p: &Rc<GlassPrograms>,
    shapes: &[GlassShape],
    fuse: f32,
    style: GlassStyle,
    rung: Rung,
) -> GlassElement {
    GlassElement::new(
        p.clone(),
        Id::new(),
        CommitCounter::default(),
        shapes.to_vec(),
        fuse,
        style,
        rung,
    )
}

fn backdrop(
    r: &mut GlesRenderer,
    color: impl Fn(i32, i32) -> [u8; 3],
) -> TextureBuffer<GlesTexture> {
    let data: Vec<u8> = (0..H)
        .flat_map(|y| (0..W).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let [r, g, b] = color(x, y);
            [r, g, b, 255]
        })
        .collect();
    let opaque = Some(vec![Rectangle::from_size((W, H).into())]);
    TextureBuffer::from_memory(
        r,
        &data,
        Fourcc::Abgr8888,
        (W, H),
        false,
        1,
        Transform::Normal,
        opaque,
    )
    .unwrap()
}

fn place(buffer: &TextureBuffer<GlesTexture>) -> Scene {
    TextureRenderElement::from_texture_buffer(
        (0.0, 0.0),
        buffer,
        None,
        None,
        None,
        Kind::Unspecified,
    )
    .into()
}

fn solid(id: &Id, rect: [i32; 4], commit: usize, color: [f32; 4]) -> Scene {
    let geo = Rectangle::new((rect[0], rect[1]).into(), (rect[2], rect[3]).into());
    SolidColorRenderElement::new(id.clone(), geo, commit, color, Kind::Unspecified).into()
}

struct Image {
    w: i32,
    h: i32,
    data: Vec<u8>,
}

impl Image {
    fn at(&self, x: i32, y: i32) -> [i32; 3] {
        let i = ((y * self.w + x) * 4) as usize;
        [self.data[i] as i32, self.data[i + 1] as i32, self.data[i + 2] as i32]
    }

    fn max_difference(&self, other: impl Fn(i32, i32) -> [i32; 3]) -> i32 {
        (0..self.h)
            .flat_map(|y| (0..self.w).map(move |x| (x, y)))
            .map(|(x, y)| {
                let (a, b) = (self.at(x, y), other(x, y));
                (0..3).map(|c| (a[c] - b[c]).abs()).max().unwrap()
            })
            .max()
            .unwrap()
    }
}

/// An output that remembers its damage, like a real one.
struct Output {
    size: Size<i32, Physical>,
    texture: GlesTexture,
    tracker: OutputDamageTracker,
}

impl Output {
    /// `w` and `h` are the size of the framebuffer, before `transform`.
    fn new(r: &mut GlesRenderer, w: i32, h: i32, transform: Transform) -> Self {
        let texture = r.create_buffer(Fourcc::Abgr8888, (w, h).into()).unwrap();
        Output {
            size: (w, h).into(),
            texture,
            tracker: OutputDamageTracker::new((w, h), 1.0, transform),
        }
    }

    /// Draws `elements`, topmost first. Returns whether anything was drawn.
    fn draw(&mut self, r: &mut GlesRenderer, age: usize, elements: &[Scene]) -> bool {
        let mut target = r.bind(&mut self.texture).unwrap();
        let result = self
            .tracker
            .render_output(r, &mut target, age, elements, [0.0, 0.0, 0.0, 1.0])
            .unwrap();
        result.damage.is_some()
    }

    fn read(&mut self, r: &mut GlesRenderer) -> Image {
        let target = r.bind(&mut self.texture).unwrap();
        let size = (self.size.w, self.size.h).into();
        let map =
            r.copy_framebuffer(&target, Rectangle::from_size(size), Fourcc::Abgr8888).unwrap();
        Image { w: self.size.w, h: self.size.h, data: r.map_texture(&map).unwrap().to_vec() }
    }
}

fn render(r: &mut GlesRenderer, elements: &[Scene]) -> Image {
    let mut out = Output::new(r, W, H, Transform::Normal);
    out.draw(r, 0, elements);
    out.read(r)
}

/// Brightness grows by 2 per pixel to the right, and is 100 at `zero`.
fn ramp(zero: i32) -> impl Fn(i32, i32) -> [u8; 3] {
    move |x, _| [(100 + (x - zero) * 2).clamp(0, 255) as u8; 3]
}

/// How far to the right of `x` the backdrop shown at `x` really is.
fn shifts(image: &Image, zero: i32, x: i32) -> [f32; 3] {
    image.at(x, H / 2).map(|v| (v - 100) as f32 / 2.0 - (x - zero) as f32)
}

/// True when the backdrop is pulled inwards near the left outline and still
/// in place at the center.
fn bends(r: &mut GlesRenderer, p: &Rc<GlassPrograms>, style: GlassStyle, rung: Rung) -> bool {
    let rim = (panel().center[0] - panel().half[0]) as i32;
    let edge = backdrop(r, ramp(rim));
    let image = render(r, &[glass(p, &[panel()], 0.0, style, rung).into(), place(&edge)]);
    let at_rim: Vec<f32> = (1..=8).map(|d| shifts(&image, rim, rim + d)[1]).collect();

    let middle = backdrop(r, ramp(W / 2));
    let image = render(r, &[glass(p, &[panel()], 0.0, style, rung).into(), place(&middle)]);
    let at_center = shifts(&image, W / 2, W / 2)[1];

    println!("{rung:?}: rim {at_rim:?}, center {at_center}");
    at_rim.iter().all(|s| *s >= 3.0) && at_center.abs() < 1.0
}

#[test]
fn every_rung_bends() {
    let Some((mut r, p)) = rig() else { return };
    for rung in RUNGS {
        assert!(bends(&mut r, &p, bare(), rung), "{rung:?} does not bend");
        assert!(
            !bends(&mut r, &p, GlassStyle::blur(12.0), rung),
            "the check mistakes blur for a bend"
        );
    }
}

#[test]
fn red_bends_more_than_blue() {
    let Some((mut r, p)) = rig() else { return };
    let rim = 80;
    let edge = backdrop(&mut r, ramp(rim));
    let style = GlassStyle { dispersion: 0.2, ..bare() };
    let image =
        render(&mut r, &[glass(&p, &[panel()], 0.0, style, Rung::Full).into(), place(&edge)]);
    for depth in 2..6 {
        let [red, green, blue] = shifts(&image, rim, rim + depth);
        assert!(red > green && green > blue, "at depth {depth}: {red} {green} {blue}");
    }
}

#[test]
fn drops_fuse() {
    let Some((mut r, p)) = rig() else { return };
    let drop =
        |x: f32| GlassShape { center: [x, 300.0], half: [60.0, 45.0], radius: 20.0, ..panel() };
    let shapes = [drop(335.0), drop(465.0)];
    let black = backdrop(&mut r, |_, _| [0; 3]);
    let red = GlassStyle { tint: [1.0, 0.0, 0.0, 1.0], ..bare() };
    let between = |r: &mut GlesRenderer, fuse| {
        render(r, &[glass(&p, &shapes, fuse, red, Rung::Full).into(), place(&black)]).at(400, 300)
            [0]
    };
    assert!(between(&mut r, 24.0) > 100, "close drops stay apart");
    assert_eq!(between(&mut r, 0.0), 0, "drops join without fuse");
}

#[test]
fn each_drop_has_its_own_neck() {
    let Some((mut r, p)) = rig() else { return };
    let drop = |x: f32, fuse: f32| GlassShape {
        center: [x, 300.0],
        half: [60.0, 45.0],
        radius: 20.0,
        fuse,
        ..panel()
    };
    let black = backdrop(&mut r, |_, _| [0; 3]);
    let red = GlassStyle { tint: [1.0, 0.0, 0.0, 1.0], ..bare() };
    let between = |r: &mut GlesRenderer, shapes: &[GlassShape]| {
        render(r, &[glass(&p, shapes, 0.0, red, Rung::Full).into(), place(&black)]).at(400, 300)[0]
    };
    assert!(between(&mut r, &[drop(335.0, 0.0), drop(465.0, 24.0)]) > 100, "a wide neck joins");
    assert_eq!(between(&mut r, &[drop(335.0, 0.0), drop(465.0, 0.0)]), 0, "none stays apart");
}

#[test]
fn the_rim_can_shine_like_a_prism() {
    let Some((mut r, p)) = rig() else { return };
    let gray = backdrop(&mut r, |_, _| [60; 3]);
    let rim = |iris: f32, r: &mut GlesRenderer| {
        let style = GlassStyle { rim: 1.0, rim_width: 1.5, rim_base: 1.0, iris, ..bare() };
        let image =
            render(r, &[glass(&p, &[panel()], 0.0, style, Rung::Full).into(), place(&gray)]);
        // The most colour on the outline, all the way round.
        let chroma = |[r, g, b]: [i32; 3]| r.max(g).max(b) - r.min(g).min(b);
        [(400, 91), (400, 509), (81, 300), (719, 300)]
            .map(|(x, y)| chroma(image.at(x, y)))
            .into_iter()
            .max()
            .unwrap()
    };
    assert!(rim(0.0, &mut r) < 8, "a plain rim is neutral");
    assert!(rim(1.0, &mut r) > 30, "a prism rim has colour");
}

#[test]
fn clean_at_screen_edge() {
    let Some((mut r, p)) = rig() else { return };
    let gray = backdrop(&mut r, |_, _| [128; 3]);
    let corner = GlassShape { center: [0.0; 2], half: [150.0, 120.0], radius: 36.0, ..panel() };
    for rung in RUNGS {
        for blur in [0.0, 12.0] {
            let style = GlassStyle { blur, dispersion: 0.2, ..bare() };
            let image =
                render(&mut r, &[glass(&p, &[corner], 0.0, style, rung).into(), place(&gray)]);
            let off = image.max_difference(|_, _| [128; 3]);
            assert!(off <= 2, "{rung:?} with blur {blur} is off by {off}");
        }
    }
}

#[test]
fn leaves_gl_state_clean() {
    let Some((mut r, p)) = rig() else { return };
    let scene = backdrop(&mut r, |x, y| [(x / 4) as u8, (y / 4) as u8, 90]);
    let small = GlassShape { center: [200.0, 150.0], half: [80.0, 50.0], radius: 20.0, ..panel() };
    let el = glass(&p, &[small], 0.0, GlassStyle::liquid(), Rung::Full);
    let covered = el.padded_bounds();
    let above = || solid(&Id::new(), [420, 320, 300, 200], 0, [0.2, 0.1, 0.0, 0.5]);

    let with = render(&mut r, &[above(), el.into(), place(&scene)]);
    let without = render(&mut r, &[above(), place(&scene)]);
    let off = with.max_difference(|x, y| {
        if covered.contains((x, y)) { with.at(x, y) } else { without.at(x, y) }
    });
    assert_eq!(off, 0);
    assert_ne!(with.at(200, 150), without.at(200, 150), "no glass was drawn");
}

#[test]
fn idle_costs_nothing() {
    let Some((mut r, p)) = rig() else { return };
    let scene = backdrop(&mut r, ramp(80));
    let (id, below) = (Id::new(), Id::new());
    let frame = |commit: usize| {
        let style = GlassStyle::liquid();
        let commit = CommitCounter::from(commit);
        let el =
            GlassElement::new(p.clone(), id.clone(), commit, vec![panel()], 0.0, style, Rung::Full);
        [el.into(), solid(&below, [300, 200, 50, 50], 0, [1.0; 4]), place(&scene)]
    };
    let mut out = Output::new(&mut r, W, H, Transform::Normal);
    assert!(out.draw(&mut r, 0, &frame(0)));
    assert!(!out.draw(&mut r, 1, &frame(0)), "an unchanged frame was drawn again");
    assert!(out.draw(&mut r, 1, &frame(1)), "moving glass was not redrawn");
}

#[test]
fn changing_the_rung_looks_like_a_fresh_start() {
    let Some((mut r, p)) = rig() else { return };
    let scene =
        backdrop(
            &mut r,
            |x, y| if (x / 8 + y / 8) % 2 == 0 { [240, 60, 30] } else { [10, 40, 200] },
        );
    let id = Id::new();
    // The caller keeps the same commit throughout.
    let frame = |rung| {
        let (commit, style) = (CommitCounter::default(), GlassStyle::liquid());
        [
            GlassElement::new(p.clone(), id.clone(), commit, vec![panel()], 0.0, style, rung)
                .into(),
            place(&scene),
        ]
    };
    for (from, to) in [
        (Rung::SingleSample, Rung::Full),
        (Rung::SingleSample, Rung::Reduced),
        (Rung::Solid, Rung::Full),
    ] {
        let mut out = Output::new(&mut r, W, H, Transform::Normal);
        out.draw(&mut r, 0, &frame(from));
        out.draw(&mut r, 1, &frame(to));
        let (switched, fresh) = (out.read(&mut r), render(&mut r, &frame(to)));
        assert_eq!(switched.max_difference(|x, y| fresh.at(x, y)), 0, "{from:?} to {to:?}");
    }
}

#[test]
fn follows_what_moves_behind_it() {
    let Some((mut r, p)) = rig() else { return };
    let black = backdrop(&mut r, |_, _| [0; 3]);
    let (id, below) = (Id::new(), Id::new());
    let frame = |x: i32| {
        let style = bare();
        let el = GlassElement::new(
            p.clone(),
            id.clone(),
            CommitCounter::default(),
            vec![panel()],
            0.0,
            style,
            Rung::Full,
        );
        [el.into(), solid(&below, [x, 250, 60, 60], x as usize, [1.0; 4]), place(&black)]
    };
    let mut out = Output::new(&mut r, W, H, Transform::Normal);
    out.draw(&mut r, 0, &frame(200));
    out.draw(&mut r, 1, &frame(500));
    let image = out.read(&mut r);
    assert!(image.at(230, 280)[0] < 5, "the old position still shows");
    assert!(image.at(530, 280)[0] > 250, "the new position does not show");
}

#[test]
fn same_glass_on_turned_outputs() {
    let Some((mut r, p)) = rig() else { return };
    // Different along both axes, so a mirrored backdrop cannot pass.
    let scene =
        backdrop(&mut r, |x, y| [(x / 4) as u8, (y / 3) as u8, if x + y < 500 { 200 } else { 60 }]);
    let el =
        || [glass(&p, &[panel()], 0.0, GlassStyle::liquid(), Rung::Full).into(), place(&scene)];
    let upright = render(&mut r, &el());

    let mut flipped = Output::new(&mut r, W, H, Transform::Flipped180);
    flipped.draw(&mut r, 0, &el());
    let flipped = flipped.read(&mut r);
    let off = flipped.max_difference(|x, y| upright.at(x, H - 1 - y));
    assert!(off <= 3, "flipped output is off by {off}");

    let mut turned = Output::new(&mut r, H, W, Transform::_90);
    turned.draw(&mut r, 0, &el());
    let turned = turned.read(&mut r);
    let one_way = turned.max_difference(|x, y| upright.at(y, H - 1 - x));
    let other_way = turned.max_difference(|x, y| upright.at(W - 1 - y, x));
    assert!(one_way.min(other_way) <= 3, "turned output is off by {one_way} or {other_way}");
}

#[test]
fn bounds_hold_everything_drawn() {
    let Some((mut r, p)) = rig() else { return };
    let white = backdrop(&mut r, |_, _| [255; 3]);
    let moving = GlassShape { half: [120.0, 60.0], stretch: [0.12, -0.12], wobble: 8.0, ..panel() };
    let el = glass(&p, &[moving], 24.0, GlassStyle::liquid(), Rung::Full);
    let bounds = el.padded_bounds();
    let image = render(&mut r, &[el.into(), place(&white)]);
    let (x0, x1) = (bounds.loc.x + 1, bounds.loc.x + bounds.size.w - 2);
    let (y0, y1) = (bounds.loc.y + 1, bounds.loc.y + bounds.size.h - 2);
    let border = (x0..=x1)
        .flat_map(|x| [(x, y0), (x, y1)])
        .chain((y0..=y1).flat_map(|y| [(x0, y), (x1, y)]));
    for (x, y) in border {
        assert!(image.at(x, y)[0] >= 250, "cut off at {x}, {y}: {:?}", image.at(x, y));
    }
}

#[test]
fn white_words_read_on_glass_over_a_white_wallpaper() {
    let Some((mut r, p)) = rig() else { return };
    let face = |r: &mut GlesRenderer, shade: u8| {
        let scene = backdrop(r, |_, _| [shade; 3]);
        let el = glass(&p, &[panel()], 0.0, GlassStyle::liquid(), Rung::Full);
        render(r, &[el.into(), place(&scene)]).at(400, 300)
    };
    let (white, grey, dark) = (face(&mut r, 255), face(&mut r, 140), face(&mut r, 40));
    // Dim enough under white words, and still lighter over a lighter wall.
    assert!(white.iter().all(|v| *v <= 120), "too bright for white words: {white:?}");
    assert!(dark[1] < grey[1] && grey[1] < white[1], "{dark:?} {grey:?} {white:?}");
}

#[test]
fn a_panel_bends_a_sharp_line_at_its_rim() {
    let Some((mut r, p)) = rig() else { return };
    let rim = (panel().center[0] - panel().half[0]) as i32;
    let white = backdrop(&mut r, |_, _| [255; 3]);
    // How much darker a black line `line` pixels inside the rim makes each
    // pixel just inside it, so the rim's own light cancels out.
    let seen = |r: &mut GlesRenderer, style: GlassStyle, line: i32| {
        let lined =
            backdrop(r, |x, _| if (0..4).contains(&(x - rim - line)) { [0; 3] } else { [255; 3] });
        let mut at = |scene: &TextureBuffer<GlesTexture>| {
            let el = glass(&p, &[panel()], 0.0, style, Rung::Full);
            render(r, &[el.into(), place(scene)])
        };
        let (with, without) = (at(&lined), at(&white));
        (1..40)
            .map(|d| without.at(rim + d, H / 2)[1] - with.at(rim + d, H / 2)[1])
            .collect::<Vec<_>>()
    };
    // Where the bend stretches a line the widest depends on its shape: try
    // lines across the bevel and keep the one that shows the most.
    let lines = (8..40).step_by(2).map(|line| (line, seen(&mut r, GlassStyle::panel(), line)));
    let (line, clear) = lines.max_by_key(|(_, shown)| *shown.iter().max().unwrap()).unwrap();
    let frosted = seen(&mut r, GlassStyle { rim_blur: 1.0, ..GlassStyle::panel() }, line);
    println!("line at {line}\nclear rim {clear:?}\nfrosted rim {frosted:?}");
    let (at, darkest) =
        clear.iter().zip(1..).map(|(v, d)| (d, *v)).max_by_key(|(_, v)| *v).unwrap();
    assert!(at + 4 < line, "the line at {line} is not pulled towards the rim: shows at {at}");
    let frost = *frosted.iter().max().unwrap();
    assert!(darkest > 30 && darkest > frost * 2, "the line is smeared: {darkest} vs {frost}");

    // The face stays dark enough for white words.
    let el = glass(&p, &[panel()], 0.0, GlassStyle::panel(), Rung::Full);
    let face = render(&mut r, &[el.into(), place(&white)]).at(400, 300);
    assert!(face.iter().all(|v| *v <= 120), "too bright for white words: {face:?}");
}

#[test]
fn solid_moves_like_glass_without_looking_behind() {
    let Some((mut r, p)) = rig() else { return };
    let scene = backdrop(&mut r, |x, _| if x % 16 < 8 { [255; 3] } else { [0; 3] });
    let shape = GlassShape { stretch: [0.12, 0.0], ..panel() };
    let style = GlassStyle { rim: 0.0, shadow: 0.0, ..GlassStyle::solid() };
    let el = glass(&p, &[shape], 0.0, style, Rung::Solid);
    assert!(!el.is_framebuffer_effect(), "solid must not capture");
    let image = render(&mut r, &[el.into(), place(&scene)]);
    let color = image.at(400, 300);
    // Flat over the stripes, and as wide as the stretch makes it.
    for x in [60, 200, 333, 740] {
        assert_eq!(image.at(x, 300), color, "at {x}");
    }
    assert_eq!(image.at(400, 100), [255, 255, 255].map(|v| if 400 % 16 < 8 { v } else { 0 }));
}

#[test]
fn panel_gpu_wins() {
    use std::fs;
    let root = std::env::temp_dir().join(format!("jelly-sysfs-{}", std::process::id()));
    let card = |card: &str, node: &str, boot: &str, output: &str, status: &str| {
        let dir = root.join("class/drm").join(card);
        fs::create_dir_all(dir.join("device/drm").join(node)).unwrap();
        fs::write(dir.join("device/boot_vga"), boot).unwrap();
        let output = root.join("class/drm").join(format!("{card}-{output}"));
        fs::create_dir_all(&output).unwrap();
        fs::write(output.join("status"), status).unwrap();
    };
    card("card0", "renderD128", "1\n", "HDMI-A-1", "connected\n");
    card("card1", "renderD129", "0\n", "eDP-1", "connected\n");
    let with_panel = panel_render_node(&root);
    fs::write(root.join("class/drm/card1-eDP-1/status"), "disconnected\n").unwrap();
    let without_panel = panel_render_node(&root);
    fs::remove_dir_all(&root).unwrap();

    assert_eq!(with_panel.as_deref(), Some(Path::new("/dev/dri/renderD129")));
    assert_eq!(
        without_panel.as_deref(),
        Some(Path::new("/dev/dri/renderD128")),
        "falls back to the boot GPU"
    );
    assert_eq!(panel_render_node(&root), None);
}

#[test]
fn waiting_is_not_gpu_time() {
    let Some((mut r, _)) = rig() else { return };
    let Some(mut timer) = jelly_glass::GpuTimer::new(&mut r) else { return };
    let draw = |r: &mut GlesRenderer| {
        r.with_context(|gl| unsafe {
            gl.Clear(ffi::COLOR_BUFFER_BIT);
            gl.Flush();
        })
        .unwrap();
    };
    let mut frame = || {
        timer.begin(&mut r);
        draw(&mut r);
        timer.end(&mut r)
    };
    // Several on their way, so that nobody asks for the last one.
    let mut times: Vec<_> = (0..5).flat_map(|_| frame()).collect();
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        times.extend(frame());
    }
    assert!(times.len() >= 5);
    assert!(times.iter().all(|time| time.as_millis() < 50), "{times:?}");
}
