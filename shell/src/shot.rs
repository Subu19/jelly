//! Jelly's screenshot tool: the screen freezes, you choose a part, draw on
//! it under a glass toolbar, and copy or save it.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    Bounds, Context, Entity, FocusHandle, Hsla, Image, ImageFormat, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, PathBuilder, SharedString,
    Subscription, Window, canvas, div, fill, point, prelude::*, px, rgb, size,
};
use jelly_core::{geom::Rect, ipc::Request, spring::Tuning};

use crate::{
    link::Requests,
    theme::{CAPTION, CONTROL, ICON, S2, SMALL, icon, icons, ink, rule, tx},
    ui,
};

/// The glass toolbar, centred near the bottom of the screen.
/// The toolbar's parts, and from them its size: 8 px round the end buttons
/// at both ends, as above and below them.
const TOOL: f32 = CONTROL;
const DOT: f32 = SMALL;
const BETWEEN: f32 = 2.0;
const EDGE: f32 = S2;
/// A rule between groups, with its room on both sides.
const RULE: f32 = 1.0 + 2.0 * S2;
pub const TOOLS_SIZE: (f32, f32) = (
    // 7 tools, 5 colours, undo and redo, save and close; 3 rules; 19 in a row.
    11.0 * TOOL + 5.0 * DOT + 3.0 * RULE + 18.0 * BETWEEN + 2.0 * EDGE,
    TOOL + 2.0 * EDGE,
);
pub const TOOLS_BELOW: f32 = 28.0;
/// The ink colours to draw with.
use crate::theme::shot::{self as looks, COLOURS as COLORS};
const OPENS: Duration = Duration::from_millis(240);
const CLOSES: Duration = Duration::from_millis(260);
/// Pixelated blocks, in logical pixels.
const BLOCK: f32 = 12.0;

/// A point on the frozen screen, in its logical pixels.
pub type Spot = [f32; 2];

/// What a press on the frozen screen takes hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grab {
    /// One of the four corners, clockwise from the top left.
    Corner(usize),
    Inside,
    Outside,
}

/// How near a corner a press must be to take it.
const REACH: f32 = 12.0;
/// The smallest part, wide and high; a smaller span is a click.
const SMALLEST: f32 = 4.0;

/// The part between two corners, whichever way the drag went.
pub fn spanned(a: Spot, b: Spot) -> Rect {
    let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
    Rect { x, y, w: (a[0] - b[0]).abs(), h: (a[1] - b[1]).abs() }
}

fn corners(part: Rect) -> [Spot; 4] {
    let (l, t, r, b) = (part.x, part.y, part.x + part.w, part.y + part.h);
    [[l, t], [r, t], [r, b], [l, b]]
}

pub fn grab(part: Rect, at: Spot) -> Grab {
    let near = |c: &Spot| (c[0] - at[0]).abs() <= REACH && (c[1] - at[1]).abs() <= REACH;
    if let Some(corner) = corners(part).iter().position(near) {
        return Grab::Corner(corner);
    }
    let inside =
        (part.x..=part.x + part.w).contains(&at[0]) && (part.y..=part.y + part.h).contains(&at[1]);
    if inside { Grab::Inside } else { Grab::Outside }
}

/// The part with one corner dragged to `at`; the opposite one stays. Never
/// smaller than `SMALLEST`: too near, the corner stays on the side it came
/// from, which is on the screen.
pub fn resized(part: Rect, corner: usize, at: Spot) -> Rect {
    let (fixed, was) = (corners(part)[(corner + 2) % 4], corners(part)[corner]);
    let keep = |i: usize| match at[i] - fixed[i] {
        d if d.abs() < SMALLEST => fixed[i] + SMALLEST.copysign(was[i] - fixed[i]),
        _ => at[i],
    };
    spanned(fixed, [keep(0), keep(1)])
}

/// The part moved by `by`, kept on a screen of `screen` size.
pub fn moved(part: Rect, by: Spot, screen: Spot) -> Rect {
    let x = (part.x + by[0]).clamp(0.0, (screen[0] - part.w).max(0.0));
    let y = (part.y + by[1]).clamp(0.0, (screen[1] - part.h).max(0.0));
    Rect { x, y, ..part }
}

/// The two back ends of an arrow's head at `to`.
pub fn arrow_head(from: Spot, to: Spot, size: f32) -> [Spot; 2] {
    let angle = (to[1] - from[1]).atan2(to[0] - from[0]);
    let side = |turn: f32| {
        let a = angle + std::f32::consts::PI - turn;
        [to[0] + a.cos() * size, to[1] + a.sin() * size]
    };
    [side(0.45), side(-0.45)]
}

/// The part cut in blocks of `block` logical pixels, each the average of
/// the picture under it. `pixels` is RGBA, `size` in device pixels, and
/// `scale` device pixels per logical one.
pub fn blocks(
    pixels: &[u8],
    size: (u32, u32),
    scale: f32,
    part: Rect,
    block: f32,
) -> Vec<(Rect, [u8; 3])> {
    let mut out = Vec::new();
    let (w, h) = (size.0 as usize, size.1 as usize);
    let mut y = part.y;
    while y < part.y + part.h {
        let bh = block.min(part.y + part.h - y);
        let mut x = part.x;
        while x < part.x + part.w {
            let bw = block.min(part.x + part.w - x);
            let device = |v: f32, most: usize| ((v * scale) as usize).min(most);
            let (x0, x1) = (device(x, w), device(x + bw, w));
            let (y0, y1) = (device(y, h), device(y + bh, h));
            let (mut sum, mut n) = ([0u64; 3], 0u64);
            // ponytail: every pixel of the block; sample a grid if big blocks get slow.
            for py in y0..y1 {
                for px in x0..x1 {
                    let at = (py * w + px) * 4;
                    if let Some(rgb) = pixels.get(at..at + 3) {
                        (0..3).for_each(|i| sum[i] += u64::from(rgb[i]));
                        n += 1;
                    }
                }
            }
            if n > 0 {
                out.push((Rect { x, y, w: bw, h: bh }, sum.map(|v| (v / n) as u8)));
            }
            x += block;
        }
        y += block;
    }
    out
}

/// The part in whole logical pixels, as Jelly takes it: x, y, w, h.
pub fn whole(part: Rect) -> [i32; 4] {
    let (x, y) = (part.x.round() as i32, part.y.round() as i32);
    let (r, b) = ((part.x + part.w).round() as i32, (part.y + part.h).round() as i32);
    [x, y, r - x, b - y]
}

// The picture and what is drawn on it

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// Choose, move and resize the part.
    Choose,
    Pen,
    Arrow,
    Box,
    Marker,
    Text,
    Pixels,
}

const TOOLS: [(Tool, &[u8], &str); 7] = [
    (Tool::Choose, icons::CROP, "v"),
    (Tool::Pen, icons::PEN, "p"),
    (Tool::Arrow, icons::ARROW, "a"),
    (Tool::Box, icons::BOX, "r"),
    (Tool::Marker, icons::MARKER, "m"),
    (Tool::Text, icons::TEXT, "t"),
    (Tool::Pixels, icons::PIXELS, "x"),
];

#[derive(Clone)]
enum Mark {
    Line { points: Vec<Spot>, color: Hsla, wide: bool },
    Arrow { from: Spot, to: Spot, color: Hsla },
    Box { from: Spot, to: Spot, color: Hsla },
    Text { at: Spot, text: String, color: Hsla },
    Pixels(Vec<(Rect, [u8; 3])>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    /// A new part from this corner.
    Span(Spot),
    /// A corner of the part as it was.
    Corner(usize, Rect),
    /// The part as it was, from where it was taken.
    Move(Spot, Rect),
    Draw(Spot),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Open,
    /// Only the picture and the drawing show, for Jelly to take.
    Taking,
    /// Fading away; with a flash when it was taken.
    Closing {
        since: Instant,
        taken: bool,
    },
    Gone,
}

pub struct Shot {
    picture: Arc<Image>,
    pixels: Vec<u8>,
    size: (u32, u32),
    screen: Spot,
    part: Option<Rect>,
    tool: Tool,
    color: Hsla,
    marks: Vec<Mark>,
    undone: Vec<Mark>,
    drag: Option<Drag>,
    /// The pixelated part while it is dragged out.
    blocking: Option<Rect>,
    typing: Option<usize>,
    /// The monitor it is open on, which may have lost the focus since.
    monitor: String,
    pub phase: Phase,
    /// When the part was let go: its handles pop out.
    chosen: Instant,
    requests: Requests,
}

/// The frozen screen: the file, and its pixels to pixelate from.
pub struct Frozen {
    file: Vec<u8>,
    pixels: Vec<u8>,
    size: (u32, u32),
}

pub fn load(path: &Path) -> Option<Frozen> {
    let file = std::fs::read(path).ok()?;
    // Pictures of the screen stay in memory only.
    let _ = std::fs::remove_file(path);
    let mut reader = png::Decoder::new(std::io::Cursor::new(&file)).read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    Some(Frozen { file, pixels, size: (info.width, info.height) })
}

/// Overshoots a little before it settles, like the glass.
fn pop(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.7 * t.powi(3) + 1.7 * t.powi(2)
}

fn share(since: Instant, of: Duration) -> f32 {
    since.elapsed().as_secs_f32() / of.as_secs_f32()
}

impl Shot {
    pub fn new(frozen: Frozen, screen: Spot, monitor: String, requests: Requests) -> Self {
        let now = Instant::now();
        Shot {
            picture: Arc::new(Image::from_bytes(ImageFormat::Png, frozen.file)),
            pixels: frozen.pixels,
            size: frozen.size,
            screen,
            part: None,
            tool: Tool::Choose,
            color: rgb(COLORS[0]).into(),
            marks: Vec::new(),
            undone: Vec::new(),
            drag: None,
            blocking: None,
            typing: None,
            monitor,
            phase: Phase::Open,
            chosen: now,
            requests,
        }
    }

    fn whole_screen(&self) -> Rect {
        Rect { x: 0.0, y: 0.0, w: self.screen[0], h: self.screen[1] }
    }

    fn add(&mut self, mark: Mark) {
        self.marks.push(mark);
        self.undone.clear();
    }

    // Not while a drag goes on: it draws into the last mark, which must stay
    // the one it started, with the tool it started with.

    fn undo(&mut self) {
        if self.drag.is_none() {
            self.typing = None;
            self.undone.extend(self.marks.pop());
        }
    }

    fn redo(&mut self) {
        if self.drag.is_none() {
            self.marks.extend(self.undone.pop());
        }
    }

    /// A tool by its letter, or an ink by its number, 1 to 5.
    fn choose(&mut self, key: &str) {
        if self.drag.is_some() {
            return;
        }
        if let Some((tool, ..)) = TOOLS.iter().find(|(_, _, k)| *k == key) {
            self.tool = *tool;
        }
        let digit = key.parse::<usize>().ok().filter(|d| (1..=COLORS.len()).contains(d));
        if let Some(digit) = digit {
            self.color = rgb(COLORS[digit - 1]).into();
        }
    }

    fn press(&mut self, at: Spot) {
        self.typing = None;
        let Some(part) = self.part else {
            self.drag = Some(Drag::Span(at));
            return;
        };
        let grabbed = grab(part, at);
        self.drag = Some(match (grabbed, self.tool) {
            (Grab::Corner(corner), _) => Drag::Corner(corner, part),
            (Grab::Inside, Tool::Choose) => Drag::Move(at, part),
            (Grab::Outside, Tool::Choose) => {
                self.part = None;
                Drag::Span(at)
            }
            (_, Tool::Text) => {
                self.add(Mark::Text { at, text: String::new(), color: self.color });
                self.typing = Some(self.marks.len() - 1);
                return self.drag = None;
            }
            (_, tool) => {
                let color = self.color;
                match tool {
                    Tool::Pen | Tool::Marker => {
                        let wide = tool == Tool::Marker;
                        self.add(Mark::Line { points: vec![at], color, wide });
                    }
                    Tool::Arrow => self.add(Mark::Arrow { from: at, to: at, color }),
                    Tool::Box => self.add(Mark::Box { from: at, to: at, color }),
                    _ => {}
                }
                Drag::Draw(at)
            }
        });
    }

    fn drag_to(&mut self, at: Spot) {
        match self.drag {
            Some(Drag::Span(from)) => self.part = Some(spanned(from, at)),
            Some(Drag::Corner(corner, was)) => self.part = Some(resized(was, corner, at)),
            Some(Drag::Move(from, was)) => {
                let by = [at[0] - from[0], at[1] - from[1]];
                self.part = Some(moved(was, by, self.screen));
            }
            Some(Drag::Draw(from)) if self.tool == Tool::Pixels => {
                self.blocking = Some(spanned(from, at));
            }
            Some(Drag::Draw(_)) => match self.marks.last_mut() {
                Some(Mark::Line { points, .. }) => {
                    let last = points.last().copied().unwrap_or(at);
                    if (last[0] - at[0]).hypot(last[1] - at[1]) > 1.5 {
                        points.push(at);
                    }
                }
                Some(Mark::Arrow { to, .. } | Mark::Box { to, .. }) => *to = at,
                _ => {}
            },
            None => {}
        }
    }

    fn let_go(&mut self, at: Spot) {
        match self.drag.take() {
            Some(Drag::Span(from)) => {
                let part = spanned(from, at);
                // A click: the whole screen.
                let part =
                    if part.w < SMALLEST || part.h < SMALLEST { self.whole_screen() } else { part };
                self.part = Some(part);
                self.chosen = Instant::now();
            }
            Some(Drag::Corner(..) | Drag::Move(..)) => self.chosen = Instant::now(),
            Some(Drag::Draw(from)) if self.tool == Tool::Pixels => {
                self.blocking = None;
                let part = spanned(from, at);
                let scale = self.size.0 as f32 / self.screen[0];
                let blocks = blocks(&self.pixels, self.size, scale, part, BLOCK);
                if !blocks.is_empty() {
                    self.add(Mark::Pixels(blocks));
                }
            }
            _ => {}
        }
    }

    fn type_in(&mut self, event: &KeyDownEvent) -> bool {
        let Some(Mark::Text { text, .. }) = self.typing.and_then(|at| self.marks.get_mut(at))
        else {
            return false;
        };
        match event.keystroke.key.as_str() {
            "escape" | "enter" => self.typing = None,
            "backspace" => {
                text.pop();
            }
            _ => match event.keystroke.key_char.as_deref() {
                Some(typed) if !event.keystroke.modifiers.control => text.push_str(typed),
                _ => return false,
            },
        }
        true
    }

    /// Hands the part, as it shows now, to Jelly, which says how it went.
    fn take(&mut self, cx: &mut Context<Self>) {
        if self.phase != Phase::Open {
            return;
        }
        let part = self.part.unwrap_or(self.whole_screen());
        (self.part, self.typing, self.phase) = (Some(part), None, Phase::Taking);
        (self.drag, self.blocking) = (None, None);
        cx.notify();
        cx.spawn(async move |shot, cx| {
            // A frame or two for the toolbar and handles to be gone.
            // cost: one wake per screenshot.
            cx.background_executor().timer(Duration::from_millis(90)).await;
            let sent = shot.update(cx, |shot, _| {
                // Esc in the meantime: nothing is taken.
                if shot.phase != Phase::Taking {
                    return false;
                }
                let monitor = shot.monitor.clone();
                shot.requests.send(Request::ScreenshotPart { monitor, part: whole(part) });
                true
            });
            if !matches!(sent, Ok(true)) {
                return;
            }
            // Should Jelly never answer, the frozen screen must not stay up
            // holding the keys.
            // cost: one wake per screenshot: a deadline.
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = shot.update(cx, |shot, cx| shot.taken(false, cx));
        })
        .detach();
    }

    /// Jelly took the part, or could not: it flashes away, or just fades.
    pub fn taken(&mut self, ok: bool, cx: &mut Context<Self>) {
        if self.phase == Phase::Taking {
            self.close(ok, cx);
        }
    }

    pub fn close(&mut self, taken: bool, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Closing { .. } | Phase::Gone) {
            return;
        }
        self.phase = Phase::Closing { since: Instant::now(), taken };
        cx.notify();
        cx.spawn(async move |shot, cx| {
            // cost: one wake, as the tool closes.
            cx.background_executor().timer(CLOSES).await;
            let _ = shot.update(cx, |shot, cx| {
                shot.phase = Phase::Gone;
                // Some 33 MB at 4K: not kept until the next screenshot.
                shot.pixels = Vec::new();
                shot.picture.clone().remove_asset(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.type_in(event) {
            return cx.notify();
        }
        let keys = &event.keystroke;
        let control = keys.modifiers.control;
        match keys.key.as_str() {
            "escape" => self.close(false, cx),
            "enter" => self.take(cx),
            "c" | "s" if control => self.take(cx),
            "z" if control && keys.modifiers.shift => self.redo(),
            "z" if control => self.undo(),
            "y" if control => self.redo(),
            key if !control => self.choose(key),
            _ => {}
        }
        cx.notify();
    }
}

// The frozen screen

pub struct ShotView {
    shot: Entity<Shot>,
    focus: FocusHandle,
    _watch: Subscription,
}

impl ShotView {
    pub fn new(shot: Entity<Shot>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let watch = cx.observe_in(&shot, window, |_, shot, window, cx| {
            if shot.read(cx).phase == Phase::Gone {
                return window.remove_window();
            }
            cx.notify();
        });
        ShotView { shot, focus, _watch: watch }
    }
}

fn spot(at: gpui::Point<gpui::Pixels>) -> Spot {
    [f32::from(at.x), f32::from(at.y)]
}

fn paint_marks(marks: &[Mark], window: &mut Window) {
    let at = |s: Spot| point(px(s[0]), px(s[1]));
    for mark in marks {
        match mark {
            Mark::Line { points, color, wide } => {
                let (width, color) =
                    if *wide { (18.0, looks::marker(*color)) } else { (4.0, *color) };
                let last = points[points.len() - 1];
                let mut line = PathBuilder::stroke(px(width));
                line.move_to(at(points[0]));
                for p in &points[1..] {
                    line.line_to(at(*p));
                }
                // A dot for a single click.
                if points.len() == 1 {
                    line.line_to(at([last[0] + 0.5, last[1] + 0.5]));
                }
                if let Ok(path) = line.build() {
                    window.paint_path(path, color);
                }
            }
            Mark::Arrow { from, to, color } => {
                if (to[0] - from[0]).hypot(to[1] - from[1]) < 2.0 {
                    continue;
                }
                let [a, b] = arrow_head(*from, *to, 22.0);
                let back = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                let mut line = PathBuilder::stroke(px(4.0));
                line.move_to(at(*from));
                line.line_to(at(back));
                let mut head = PathBuilder::fill();
                head.move_to(at(*to));
                head.line_to(at(a));
                head.line_to(at(b));
                head.close();
                for path in [line.build(), head.build()].into_iter().flatten() {
                    window.paint_path(path, *color);
                }
            }
            Mark::Box { from, to, color } => {
                let r = spanned(*from, *to);
                let mut edge = PathBuilder::stroke(px(4.0));
                edge.move_to(at([r.x, r.y]));
                edge.line_to(at([r.x + r.w, r.y]));
                edge.line_to(at([r.x + r.w, r.y + r.h]));
                edge.line_to(at([r.x, r.y + r.h]));
                edge.close();
                if let Ok(path) = edge.build() {
                    window.paint_path(path, *color);
                }
            }
            Mark::Pixels(blocks) => {
                for (r, [red, green, blue]) in blocks {
                    let color = rgb(u32::from_be_bytes([0, *red, *green, *blue]));
                    let bounds = Bounds::new(at([r.x, r.y]), size(px(r.w), px(r.h)));
                    window.paint_quad(fill(bounds, color));
                }
            }
            Mark::Text { .. } => {}
        }
    }
}

impl Render for ShotView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shot = self.shot.read(cx);
        let [w, h] = shot.screen;
        // Fades in and out on a spring: at the user's motion speed, and at
        // once with reduced motion.
        let phase = shot.phase;
        let target = match phase {
            Phase::Closing { .. } | Phase::Gone => 0.0,
            _ => 1.0,
        };
        let shown =
            crate::ui::follow_from("shot-shown", 0.0, target, Tuning::SNAP, window, cx).value;
        let shown = shown.clamp(0.0, 1.0);
        let flash = match phase {
            Phase::Closing { taken: true, .. } => shown * 0.55,
            _ => 0.0,
        };
        let shot = self.shot.read(cx);
        let chrome = shot.phase == Phase::Open;
        if share(shot.chosen, OPENS) < 1.0 && !jelly_core::spring::reduced() {
            window.request_animation_frame();
        }
        let shade = looks::shade(shown);
        let block = |x: f32, y: f32, bw: f32, bh: f32| {
            div().absolute().left(px(x)).top(px(y)).w(px(bw.max(0.0))).h(px(bh.max(0.0)))
        };
        let mut root = div()
            .font_family(crate::theme::font())
            .id("shot")
            .relative()
            .size_full()
            .overflow_hidden()
            .cursor_crosshair()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.shot.update(cx, |shot, cx| shot.key(event, cx));
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let at = spot(event.position);
                    this.shot.update(cx, |shot, cx| {
                        if shot.phase == Phase::Open {
                            shot.press(at);
                            cx.notify();
                        }
                    });
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let at = spot(event.position);
                this.shot.update(cx, |shot, cx| {
                    if shot.drag.is_some() {
                        shot.drag_to(at);
                        cx.notify();
                    }
                });
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    let at = spot(event.position);
                    this.shot.update(cx, |shot, cx| {
                        shot.let_go(at);
                        cx.notify();
                    });
                }),
            )
            .child(
                ui::picture(shot.picture.clone())
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(w))
                    .h(px(h))
                    .object_fit(ObjectFit::Fill),
            );
        // Dark around the part, which stays bright.
        if shot.phase != Phase::Taking {
            match shot.part {
                Some(r) => {
                    root = root
                        .child(block(0.0, 0.0, w, r.y).bg(shade))
                        .child(block(0.0, r.y + r.h, w, h - r.y - r.h).bg(shade))
                        .child(block(0.0, r.y, r.x, r.h).bg(shade))
                        .child(block(r.x + r.w, r.y, w - r.x - r.w, r.h).bg(shade));
                }
                None => root = root.child(block(0.0, 0.0, w, h).bg(shade)),
            }
        }
        let marks = shot.marks.clone();
        root = root.child(
            canvas(|_, _, _| {}, move |_, (), window, _| paint_marks(&marks, window))
                .absolute()
                .size_full(),
        );
        for (at, mark) in shot.marks.iter().enumerate() {
            if let Mark::Text { at: [x, y], text, color } = mark {
                let typing = shot.typing == Some(at) && chrome;
                let mut label = div()
                    .absolute()
                    .left(px(*x))
                    .top(px(*y - 16.0))
                    // one-off: words drawn on the picture, not the tool's own.
                    .text_size(px(26.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(*color)
                    .flex()
                    .items_center()
                    .child(SharedString::from(text.clone()));
                if typing {
                    let caret = crate::ui::caret(text, 30.0, *color);
                    label = label.child(caret).border_b_2().border_color(looks::underline(*color));
                }
                root = root.child(label);
            }
        }
        if let Some(r) = shot.blocking.filter(|_| chrome) {
            root =
                root.child(block(r.x, r.y, r.w, r.h).border_2().border_color(looks::block_edge()));
        }
        if let Some(r) = shot.part.filter(|_| chrome) {
            let edge = looks::edge(shown);
            root = root.child(
                block(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0).border_1().border_color(edge),
            );
            // The handles pop out of the corners once it is let go.
            let still = shot.drag.is_some() || jelly_core::spring::reduced();
            let grown = if still { 1.0 } else { pop(share(shot.chosen, OPENS)) };
            let d = 11.0 * grown.max(0.0);
            for [cx_, cy] in
                [[r.x, r.y], [r.x + r.w, r.y], [r.x + r.w, r.y + r.h], [r.x, r.y + r.h]]
            {
                root = root.child(
                    block(cx_ - d / 2.0, cy - d / 2.0, d, d)
                        .rounded_full()
                        .bg(looks::handle(shown))
                        .shadow_md(),
                );
            }
            // Its size, above it.
            let label = format!("{} × {}", r.w.round() as i32, r.h.round() as i32);
            let top = if r.y > 34.0 { r.y - 30.0 } else { r.y + 8.0 };
            root = root.child(
                div()
                    .absolute()
                    .left(px(r.x))
                    .top(px(top))
                    .px(px(9.0))
                    .py(px(3.0))
                    .rounded_full()
                    .bg(looks::size_fill(shown))
                    .text_size(tx(CAPTION))
                    .text_color(crate::theme::on_dark().opacity(shown))
                    .child(label),
            );
        } else if chrome && shot.drag.is_none() {
            root = root.child(
                div().absolute().size_full().flex().items_center().justify_center().child(
                    div()
                        .px(px(18.0))
                        .py(px(9.0))
                        .rounded_full()
                        .bg(looks::hint_fill(shown))
                        // one-off: the hint over the whole screen.
                        .text_size(px(14.0))
                        .text_color(crate::theme::on_dark().opacity(shown))
                        .child("Drag to choose  ·  Enter takes the whole screen  ·  Esc leaves"),
                ),
            );
        }
        if let Some(r) = shot.part.filter(|_| flash > 0.0) {
            root =
                root.child(block(r.x, r.y, r.w, r.h).bg(crate::theme::pure_white().opacity(flash)));
        }
        root
    }
}

// The glass toolbar

pub struct ToolsView {
    shot: Entity<Shot>,
    _watch: Subscription,
}

impl ToolsView {
    pub fn new(shot: Entity<Shot>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // It leaves before the picture is taken.
        let watch = cx.observe_in(&shot, window, |_, shot, window, cx| {
            if shot.read(cx).phase != Phase::Open {
                return window.remove_window();
            }
            cx.notify();
        });
        ToolsView { shot, _watch: watch }
    }

    /// A tool, `across` wide and high. It acts on the press, not the click.
    fn button(
        &self,
        id: &'static str,
        name: impl Into<SharedString>,
        across: f32,
        on: bool,
        face: impl IntoElement,
        act: impl Fn(&mut Shot, &mut Context<Shot>) + 'static,
    ) -> gpui::Div {
        let shot = self.shot.clone();
        // The one on is filled; any is a drop of jelly under the pointer.
        let fill = if on { looks::tool_on() } else { gpui::transparent_black() };
        let content = div().size(px(across)).flex().items_center().justify_center();
        // one-off: a tool on the glass toolbar, with no tooltip.
        let button = ui::Pressable::bare(id, name).child(content.child(face));
        // one-off: the press is heard round it, so the pointer is shown there too.
        div().flex_none().rounded_full().bg(fill).cursor_pointer().child(button).on_mouse_down(
            MouseButton::Left,
            move |_, _, cx| {
                shot.update(cx, |shot, cx| {
                    act(shot, cx);
                    cx.notify();
                });
                cx.stop_propagation();
            },
        )
    }
}

impl Render for ToolsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tool, color) = {
            let shot = self.shot.read(cx);
            (shot.tool, shot.color)
        };
        // one-off: a hairline between groups.
        let gap = || div().w(px(1.0)).h(px(22.0)).mx(px((RULE - 1.0) / 2.0)).bg(rule());
        // The end buttons EDGE from the capsule all round, as from its top:
        // fixed sizes, as the window's own is worked out from them.
        let row = div().size_full().font_family(crate::theme::font()).flex().items_center();
        let mut row = row.justify_center().gap(px(BETWEEN)).px(px(EDGE));
        for (id, (each, data, _)) in ["v", "p", "a", "r", "m", "t", "x"].into_iter().zip(TOOLS) {
            let (name, face) = (format!("{each:?}"), icon(data, ICON, ink()));
            let pick = move |shot: &mut Shot, _: &mut Context<Shot>| shot.tool = each;
            row = row.child(self.button(id, name, TOOL, tool == each, face, pick));
        }
        row = row.child(gap());
        for (at, (id, each)) in ["c0", "c1", "c2", "c3", "c4"].into_iter().zip(COLORS).enumerate() {
            let each: Hsla = rgb(each).into();
            let chosen = color == each;
            let grown = if chosen { 18.0 } else { 13.0 };
            let mut spot = div().size(px(grown)).rounded_full().bg(each);
            if chosen {
                spot = spot.border_2().border_color(looks::dot_ring());
            }
            let name = format!("Colour {}", at + 1);
            let pick = move |shot: &mut Shot, _: &mut Context<Shot>| shot.color = each;
            row = row.child(self.button(id, name, DOT, false, spot, pick));
        }
        let glyph = |data| icon(data, 18.0, ink());
        row = row.child(gap());
        let undo = |s: &mut Shot, _: &mut Context<Shot>| s.undo();
        row = row.child(self.button("undo", "Undo", TOOL, false, glyph(icons::UNDO), undo));
        let redo = |s: &mut Shot, _: &mut Context<Shot>| s.redo();
        row = row.child(self.button("redo", "Redo", TOOL, false, glyph(icons::REDO), redo));
        row = row.child(gap());
        let save = |s: &mut Shot, cx: &mut Context<Shot>| s.take(cx);
        row = row.child(self.button("save", "Save", TOOL, false, glyph(icons::SAVE), save));
        let close = |s: &mut Shot, cx: &mut Context<Shot>| s.close(false, cx);
        row.child(self.button("close", "Close", TOOL, false, glyph(icons::CLOSE), close))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 100.0, y: 100.0, w: 200.0, h: 100.0 };

    #[test]
    fn a_drag_chooses_a_part_whichever_way_it_goes() {
        assert_eq!(spanned([300.0, 200.0], [100.0, 100.0]), AREA);
        assert_eq!(spanned([100.0, 200.0], [300.0, 100.0]), AREA);
    }

    #[test]
    fn corners_are_grabbed_near_them_and_the_inside_moves_it() {
        assert_eq!(grab(AREA, [104.0, 96.0]), Grab::Corner(0));
        assert_eq!(grab(AREA, [298.0, 103.0]), Grab::Corner(1));
        assert_eq!(grab(AREA, [301.0, 199.0]), Grab::Corner(2));
        assert_eq!(grab(AREA, [99.0, 202.0]), Grab::Corner(3));
        assert_eq!(grab(AREA, [200.0, 150.0]), Grab::Inside);
        assert_eq!(grab(AREA, [20.0, 20.0]), Grab::Outside);
    }

    #[test]
    fn a_dragged_corner_resizes_and_may_cross_over() {
        let bigger = resized(AREA, 2, [350.0, 260.0]);
        assert_eq!(bigger, Rect { x: 100.0, y: 100.0, w: 250.0, h: 160.0 });
        // Past the other side, it turns over instead of going negative.
        let over = resized(AREA, 0, [400.0, 300.0]);
        assert_eq!(over, Rect { x: 300.0, y: 200.0, w: 100.0, h: 100.0 });
    }

    #[test]
    fn a_corner_dragged_onto_its_opposite_keeps_a_small_part() {
        // The top left onto the bottom right: 4 by 4, where it came from.
        let tiny = resized(AREA, 0, [300.0, 200.0]);
        assert_eq!(tiny, Rect { x: 296.0, y: 196.0, w: 4.0, h: 4.0 });
        // Nearly there from the other side, along one edge only.
        let thin = resized(AREA, 2, [101.0, 260.0]);
        assert_eq!(thin, Rect { x: 100.0, y: 100.0, w: 4.0, h: 160.0 });
    }

    #[test]
    fn keys_wait_while_a_mark_is_drawn() {
        let frozen = Frozen { file: Vec::new(), pixels: Vec::new(), size: (800, 600) };
        let mut shot = Shot::new(frozen, [800.0, 600.0], "test".into(), Requests::nowhere());
        (shot.part, shot.tool) = (Some(AREA), Tool::Box);
        shot.press([150.0, 120.0]);
        shot.let_go([150.0, 120.0]);
        shot.press([200.0, 150.0]);
        // Undo, redo, another tool and ink in the middle of the drag.
        shot.undo();
        shot.redo();
        shot.choose("x");
        shot.choose("3");
        shot.drag_to([250.0, 180.0]);
        shot.let_go([250.0, 180.0]);
        assert_eq!(
            (shot.marks.len(), shot.tool, shot.color),
            (2, Tool::Box, rgb(COLORS[0]).into())
        );
        let Mark::Box { from, to, .. } = &shot.marks[1] else { panic!() };
        assert_eq!((*from, *to), ([200.0, 150.0], [250.0, 180.0]), "the drag drew its own mark");
        // Afterwards they work again.
        shot.undo();
        assert_eq!(shot.marks.len(), 1);
    }

    #[test]
    fn a_moved_part_stays_on_the_screen() {
        let screen = [1000.0, 600.0];
        assert_eq!(moved(AREA, [50.0, 20.0], screen), Rect { x: 150.0, y: 120.0, ..AREA });
        assert_eq!(moved(AREA, [-500.0, 900.0], screen), Rect { x: 0.0, y: 500.0, ..AREA });
    }

    #[test]
    fn an_arrow_head_points_back_along_the_line() {
        let [a, b] = arrow_head([0.0, 0.0], [100.0, 0.0], 20.0);
        assert!(a[0] < 100.0 && b[0] < 100.0, "behind the tip");
        assert!((a[1] + b[1]).abs() < 0.01 && a[1].abs() > 5.0, "one each side");
    }

    #[test]
    fn pixelating_averages_each_block() {
        // A 4×2 picture: the left half black, the right half white.
        let mut pixels = Vec::new();
        for _ in 0..2 {
            pixels.extend([0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255]);
        }
        let part = Rect { x: 0.0, y: 0.0, w: 4.0, h: 2.0 };
        let blocks = blocks(&pixels, (4, 2), 1.0, part, 2.0);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].1, [0, 0, 0]);
        assert_eq!(blocks[1].1, [255, 255, 255]);
        assert_eq!(blocks[1].0, Rect { x: 2.0, y: 0.0, w: 2.0, h: 2.0 });
    }

    #[test]
    fn the_part_goes_out_in_whole_pixels() {
        let part = Rect { x: 10.4, y: 20.6, w: 99.5, h: 50.2 };
        assert_eq!(whole(part), [10, 21, 100, 50]);
    }
}
