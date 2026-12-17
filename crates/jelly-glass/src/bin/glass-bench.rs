//! Times the glass on the panel's GPU at 2560x1440, without a window.
//!
//! cargo run --release -p jelly-glass --bin glass-bench -- [--png DIR] [--frames N] [--only launcher,drop]
//!
//! Every case runs flat out and paced at 165 Hz. Paced is what a desktop
//! does, and it lets the GPU clock down between frames.

use std::{
    cell::RefCell,
    error::Error,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use jelly_core::{
    blob::{Blob, GlassShape},
    geom::Rect,
};
use jelly_glass::{
    GlassElement, GlassPrograms, GlassStyle, Rung, headless_renderer, panel_render_node,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, ImportMem, Offscreen, Texture,
            damage::OutputDamageTracker,
            element::{Element, Id, RenderElement},
            gles::{
                GlesError, GlesFrame, GlesRenderer, GlesTexProgram, GlesTexture, Uniform,
                UniformName, UniformType,
                ffi::{self, Gles2},
            },
            utils::{CommitCounter, OpaqueRegions},
        },
    },
    render_elements,
    utils::{Buffer, Physical, Rectangle, Scale, Transform, user_data::UserDataMap},
};

type Res<T> = Result<T, Box<dyn Error>>;

const W: i32 = 2560;
const H: i32 = 1440;
const PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 165);
const WINDOW: (i32, i32) = (1268, 708);

/// GPU timestamps of one run, read back at the end so reading never stalls.
#[derive(Default)]
struct Clock {
    queries: RefCell<Vec<u32>>,
}

impl Clock {
    fn mark(&self, gl: &Gles2) {
        let mut query = 0;
        unsafe {
            gl.GenQueries(1, &mut query);
            gl.QueryCounterEXT(query, ffi::TIMESTAMP_EXT);
        }
        self.queries.borrow_mut().push(query);
    }

    /// All marks in nanoseconds.
    fn read(&self, gl: &Gles2) -> Vec<u64> {
        let queries = self.queries.take();
        let times = queries
            .iter()
            .map(|query| {
                let mut time = 0;
                unsafe { gl.GetQueryObjectui64vEXT(*query, ffi::QUERY_RESULT, &mut time) };
                time
            })
            .collect();
        unsafe { gl.DeleteQueries(queries.len() as i32, queries.as_ptr()) };
        times
    }
}

/// Glass that marks the clock around its capture and its drawing.
struct TimedGlass(GlassElement, Rc<Clock>);

impl Element for TimedGlass {
    fn id(&self) -> &Id {
        self.0.id()
    }
    fn current_commit(&self) -> CommitCounter {
        self.0.current_commit()
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        self.0.src()
    }
    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.0.geometry(scale)
    }
    fn is_framebuffer_effect(&self) -> bool {
        self.0.is_framebuffer_effect()
    }
}

impl RenderElement<GlesRenderer> for TimedGlass {
    fn capture_framebuffer(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        cache: &UserDataMap,
    ) -> Result<(), GlesError> {
        frame.with_context(|gl| self.1.mark(gl))?;
        self.0.capture_framebuffer(frame, src, dst, cache)
    }

    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        if !self.is_framebuffer_effect() {
            frame.with_context(|gl| self.1.mark(gl))?;
        }
        self.0.draw(frame, src, dst, damage, opaque, cache)?;
        frame.with_context(|gl| self.1.mark(gl))
    }
}

/// A window picture, scaled and with rounded corners.
struct Picture {
    id: Id,
    commit: usize,
    texture: GlesTexture,
    geometry: Rectangle<i32, Physical>,
    rounded: Option<GlesTexProgram>,
}

impl Element for Picture {
    fn id(&self) -> &Id {
        &self.id
    }
    fn current_commit(&self) -> CommitCounter {
        self.commit.into()
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        Rectangle::from_size(self.texture.size().to_f64())
    }
    fn geometry(&self, _: Scale<f64>) -> Rectangle<i32, Physical> {
        self.geometry
    }
    /// Everything between the rounded ends, so nothing is drawn behind it.
    fn opaque_regions(&self, _: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        let size = self.geometry.size;
        let inset = if self.rounded.is_some() { 10 } else { 0 };
        OpaqueRegions::from_slice(&[Rectangle::new(
            (inset, inset).into(),
            (size.w - inset * 2, size.h - inset * 2).into(),
        )])
    }
}

impl RenderElement<GlesRenderer> for Picture {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque: &[Rectangle<i32, Physical>],
        _: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let size = Uniform::new("size", [dst.size.w as f32, dst.size.h as f32]);
        let uniforms = if self.rounded.is_some() { vec![size] } else { vec![] };
        let normal = Transform::Normal;
        frame.render_texture_from_to(
            &self.texture,
            src,
            dst,
            damage,
            opaque,
            normal,
            1.0,
            self.rounded.as_ref(),
            &uniforms,
        )
    }
}

const ROUNDED: &str = r#"#version 100
//_DEFINES_
precision highp float;
uniform sampler2D tex;
uniform float alpha;
uniform vec2 size;
varying vec2 v_coords;
void main() {
    vec2 q = abs(v_coords - 0.5) * size - size * 0.5 + 10.0;
    float d = length(max(q, 0.0)) - 10.0;
    gl_FragColor = texture2D(tex, v_coords) * alpha * clamp(0.5 - d, 0.0, 1.0);
}
"#;

render_elements! {
    Scene<=GlesRenderer>;
    Glass=TimedGlass,
    Picture=Picture,
}

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Pill,
    Launcher,
    Drop,
    /// A notification splitting off the pill.
    Toast,
    Overview,
    /// The same windows and no panel: what the rest of the frame costs.
    Nothing,
}

struct Bench {
    renderer: GlesRenderer,
    programs: Rc<GlassPrograms>,
    rounded: GlesTexProgram,
    wallpaper: GlesTexture,
    windows: Vec<GlesTexture>,
    ids: Vec<Id>,
    clock: Rc<Clock>,
    frames: usize,
    png: Option<PathBuf>,
}

/// Glass that keeps moving between two places, so it is always stretched or
/// wobbling, like during a morph.
struct Mover {
    blob: Blob,
    from: Rect,
    to: Rect,
    radius: f32,
}

impl Mover {
    fn new(from: Rect, to: Rect, radius: f32) -> Self {
        Mover { blob: Blob::new(from, radius, 1.0), from, to, radius }
    }

    fn shape(&mut self, frame: usize) -> GlassShape {
        if frame.is_multiple_of(80) {
            let target = if (frame / 80).is_multiple_of(2) { self.to } else { self.from };
            self.blob.retarget(target, self.radius);
        }
        self.blob.step(PERIOD.as_secs_f32());
        self.blob.shape()
    }
}

fn movers(case: Case) -> Vec<Mover> {
    let at = |x: f32, y: f32, w: f32, h: f32| Rect { x, y, w, h };
    match case {
        Case::Pill => {
            vec![Mover::new(at(1050.0, 10.0, 360.0, 44.0), at(1150.0, 10.0, 360.0, 44.0), 22.0)]
        }
        Case::Launcher => {
            vec![Mover::new(at(900.0, 480.0, 640.0, 420.0), at(1020.0, 540.0, 640.0, 420.0), 36.0)]
        }
        Case::Drop => vec![
            Mover::new(at(960.0, 500.0, 640.0, 420.0), at(960.0, 520.0, 640.0, 420.0), 36.0),
            Mover::new(at(1300.0, 560.0, 380.0, 90.0), at(1616.0, 560.0, 380.0, 90.0), 30.0),
        ],
        Case::Toast => vec![
            Mover::new(at(1100.0, 10.0, 360.0, 44.0), at(1090.0, 10.0, 360.0, 44.0), 22.0),
            Mover::new(at(1100.0, 12.0, 340.0, 60.0), at(1480.0, 10.0, 380.0, 90.0), 30.0),
        ],
        Case::Overview | Case::Nothing => vec![],
    }
}

impl Bench {
    fn picture(
        &self,
        id: usize,
        frame: usize,
        window: usize,
        rect: [f32; 4],
        rounded: bool,
    ) -> Scene {
        let [x, y, w, h] = rect.map(|v| v.round() as i32);
        Picture {
            id: self.ids[id].clone(),
            commit: frame,
            texture: self.windows[window % self.windows.len()].clone(),
            geometry: Rectangle::new((x, y).into(), (w, h).into()),
            rounded: rounded.then(|| self.rounded.clone()),
        }
        .into()
    }

    fn scene(&self, case: Case, rung: Rung, frame: usize, movers: &mut [Mover]) -> Vec<Scene> {
        let mut scene = Vec::new();
        let t = frame as f32 / 165.0;
        if case == Case::Overview {
            // Zooming in and out, so every pixel changes every frame.
            let zoom = 0.46 + 0.03 * (t * 2.0).sin();
            let (sw, sh) = (W as f32 * zoom, H as f32 * zoom);
            for window in 0..16 {
                let (space, tile) = (window / 4, window % 4);
                let x = W as f32 * (0.25 + 0.5 * (space % 2) as f32) - sw * 0.5;
                let y = H as f32 * (0.25 + 0.5 * (space / 2) as f32) - sh * 0.5;
                let (tw, th) = (WINDOW.0 as f32 * zoom, WINDOW.1 as f32 * zoom);
                let gap = 8.0 * zoom;
                let (col, row) = ((tile % 2) as f32, (tile / 2) as f32);
                let rect = [x + gap + col * (tw + gap), y + gap + row * (th + gap), tw, th];
                scene.push(self.picture(window, frame, window, rect, true));
            }
        } else {
            if case != Case::Nothing {
                let shapes = movers.iter_mut().map(|m| m.shape(frame)).collect();
                let (id, commit) = (self.ids[0].clone(), CommitCounter::from(frame));
                let style =
                    if rung == Rung::Solid { GlassStyle::solid() } else { GlassStyle::liquid() };
                let glass =
                    GlassElement::new(self.programs.clone(), id, commit, shapes, 40.0, style, rung);
                scene.push(TimedGlass(glass, self.clock.clone()).into());
            }
            for window in 0..2 {
                let x = 8.0 + window as f32 * 1276.0 + 30.0 * (t * 1.5).sin();
                let rect = [x, 60.0, WINDOW.0 as f32, WINDOW.1 as f32];
                scene.push(self.picture(1 + window, frame, window, rect, true));
            }
        }
        let wallpaper = Picture {
            id: self.ids[16].clone(),
            commit: 0,
            texture: self.wallpaper.clone(),
            geometry: Rectangle::from_size((W, H).into()),
            rounded: None,
        };
        scene.push(wallpaper.into());
        scene
    }

    fn run(&mut self, name: &str, case: Case, rung: Rung, paced: bool) -> Res<()> {
        let mut texture: GlesTexture =
            self.renderer.create_buffer(Fourcc::Abgr8888, (W, H).into())?;
        let mut tracker = OutputDamageTracker::new((W, H), 1.0, Transform::Normal);
        let mut movers = movers(case);
        let mut cpu = Vec::new();
        let mut next = Instant::now();
        for frame in 0..self.frames {
            if paced {
                next += PERIOD;
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
            let start = Instant::now();
            let scene = self.scene(case, rung, frame, &mut movers);
            let clock = self.clock.clone();
            self.renderer.with_context(|gl| clock.mark(gl))?;
            let mut target = self.renderer.bind(&mut texture)?;
            let age = usize::from(frame > 0);
            let result = tracker.render_output(
                &mut self.renderer,
                &mut target,
                age,
                &scene,
                [0.0, 0.0, 0.0, 1.0],
            )?;
            let sync = result.sync.clone();
            self.renderer.with_context(|gl| unsafe {
                clock.mark(gl);
                gl.Flush();
            })?;
            cpu.push(start.elapsed().as_secs_f64() * 1e3);
            let _ = sync.wait();
            if let Some(dir) = self.png.as_ref().filter(|_| !paced && [18, 79].contains(&frame)) {
                let map = self.renderer.copy_framebuffer(
                    &target,
                    Rectangle::from_size((W, H).into()),
                    Fourcc::Abgr8888,
                )?;
                let path = dir.join(format!("{}-{frame:03}.png", name.replace(' ', "-")));
                write_png(&path, self.renderer.map_texture(&map)?)?;
            }
        }
        let clock = self.clock.clone();
        let marks = self.renderer.with_context(|gl| clock.read(gl))?;
        // Frame start, glass start, glass end, frame end; two marks without glass.
        let per_frame = marks.len() / self.frames;
        // The first frames fill caches and allocate.
        let warm = marks.chunks_exact(per_frame).skip(20);
        let ms = |from: u64, to: u64| to.saturating_sub(from) as f64 / 1e6;
        let whole = warm.clone().map(|m| ms(m[0], m[per_frame - 1])).collect();
        let glass = if per_frame == 4 { warm.map(|m| ms(m[1], m[2])).collect() } else { vec![] };
        let pace = if paced { "165 Hz" } else { "flat out" };
        println!(
            "| {name} | {pace} | {} | {} | {} |",
            percentiles(glass),
            percentiles(whole),
            percentiles(cpu)
        );
        Ok(())
    }
}

fn percentiles(mut times: Vec<f64>) -> String {
    if times.is_empty() {
        return "-".into();
    }
    times.sort_by(f64::total_cmp);
    let at = |p: f64| times[((times.len() - 1) as f64 * p) as usize];
    format!("{:.2} / {:.2} / {:.2}", at(0.5), at(0.95), at(0.99))
}

fn write_png(path: &Path, rgba: &[u8]) -> Res<()> {
    let mut encoder = png::Encoder::new(std::fs::File::create(path)?, W as u32, H as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(())
}

fn pixels(w: i32, h: i32, color: impl Fn(i32, i32) -> [f32; 3]) -> Vec<u8> {
    let at = |i: i32| color(i % w, i / w).map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
    (0..w * h).map(at).flat_map(|[r, g, b]| [r, g, b, 255]).collect()
}

fn wallpaper() -> Vec<u8> {
    pixels(W, H, |x, y| {
        let (u, v) = (x as f32 / W as f32, y as f32 / H as f32);
        let wave = (u * 5.0 + (v * 4.0).sin() * 1.3).sin() * 0.5 + 0.5;
        let fold = ((u - v) * 7.0 + wave * 3.0).sin() * 0.5 + 0.5;
        [0.12 + 0.85 * wave * fold, 0.10 + 0.45 * fold, 0.35 + 0.6 * (1.0 - wave)]
    })
}

/// A window with a title bar and lines of made-up words.
fn window(seed: i32) -> Vec<u8> {
    let light = seed % 2 == 1;
    let (paper, ink) = if light { (0.95, 0.15) } else { (0.10, 0.82) };
    pixels(WINDOW.0, WINDOW.1, |x, y| {
        let (line, col) = (y / 24, x / 9);
        let hash = |a: i32, b: i32| {
            (a.wrapping_mul(7919) ^ b.wrapping_mul(104_729) ^ seed.wrapping_mul(31)) & 0xff
        };
        let word = hash(line, col / 6) > 70 && col % 6 < 2 + hash(col / 6, line) % 4;
        let text =
            word && (24..1200).contains(&x) && y % 24 > 7 && y % 24 < 19 && x % 9 < 6 && line > 1;
        let accent = hash(line, 3) % 5 == 0;
        match (y < 32, text) {
            (true, _) => [paper * 0.9 + 0.03, paper * 0.9 + 0.04, paper * 0.9 + 0.08],
            (_, true) if accent => [0.95, 0.45, 0.25],
            (_, true) => [ink; 3],
            _ => [paper, paper, paper + 0.03],
        }
    })
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().collect();
    let value =
        |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let png = value("--png").map(PathBuf::from);
    if let Some(dir) = &png {
        std::fs::create_dir_all(dir)?;
    }
    let frames = value("--frames").map_or(Ok(2000), |n| n.parse::<usize>())?.max(100);

    let only = value("--only");
    let wanted =
        |case: &str| only.as_ref().is_none_or(|list| list.split(',').any(|name| name == case));

    let node = panel_render_node(Path::new("/sys")).ok_or("no GPU found")?;
    let mut renderer = headless_renderer(&node)?;
    let (name, timer) = renderer.with_context(|gl| unsafe {
        let text = |what| {
            std::ffi::CStr::from_ptr(gl.GetString(what).cast()).to_string_lossy().into_owned()
        };
        (text(ffi::RENDERER), text(ffi::EXTENSIONS).contains("GL_EXT_disjoint_timer_query"))
    })?;
    if !timer {
        return Err("this GPU has no timer queries".into());
    }
    println!("{name} ({}), {W}x{H}, {frames} frames per case\n", node.display());
    println!("Milliseconds, p50 / p95 / p99. Glass is capture, blur and lens.\n");
    println!("| case | pace | glass GPU | frame GPU | frame CPU |\n|---|---|---|---|---|");

    let programs = Rc::new(GlassPrograms::new(&mut renderer)?);
    let rounded = renderer
        .compile_custom_texture_shader(ROUNDED, &[UniformName::new("size", UniformType::_2f)])?;
    let wallpaper = renderer.import_memory(&wallpaper(), Fourcc::Abgr8888, (W, H).into(), false)?;
    let windows = (0..16)
        .map(|seed| renderer.import_memory(&window(seed), Fourcc::Abgr8888, WINDOW.into(), false))
        .collect::<Result<_, _>>()?;
    let ids = (0..17).map(|_| Id::new()).collect();
    let clock = Rc::new(Clock::default());
    let mut bench =
        Bench { renderer, programs, rounded, wallpaper, windows, ids, clock, frames, png };

    let rungs = [
        ("full", Rung::Full),
        ("reduced", Rung::Reduced),
        ("single", Rung::SingleSample),
        ("solid", Rung::Solid),
    ];
    for (case_name, case) in [
        ("pill", Case::Pill),
        ("launcher", Case::Launcher),
        ("drop", Case::Drop),
        ("toast", Case::Toast),
    ] {
        for (rung_name, rung) in rungs {
            if !wanted(case_name) {
                continue;
            }
            for paced in [false, true] {
                bench.run(&format!("{case_name} {rung_name}"), case, rung, paced)?;
            }
        }
    }
    for (name, case) in [("overview", Case::Overview), ("nothing", Case::Nothing)] {
        for paced in [false, true] {
            if wanted(name) {
                bench.run(name, case, Rung::Full, paced)?;
            }
        }
    }
    Ok(())
}
