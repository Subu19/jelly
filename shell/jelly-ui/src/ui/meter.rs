//! Pictures of numbers: big values, meters, progress.

use super::*;

/// Use for: a number that is the point of a card, "84 %" or "62 %":
/// [`DISPLAY`] (38) in tiles, [`theme::HUGE`] (64) in a dial. Tabular, so
/// it does not shake as it counts.
pub(super) fn big_value(
    text: impl Into<SharedString>,
    unit: impl Into<SharedString>,
    size: f32,
) -> Div {
    let size = theme::text_size(size);
    div()
        .flex()
        .items_baseline()
        .gap(px(size * 0.04))
        .font_features(tabular())
        .text_color(ink())
        .child(
            div()
                .text_size(px(size))
                .font_weight(FontWeight::MEDIUM)
                .line_height(px(size * 1.1))
                .child(text.into()),
        )
        .child(div().text_size(px(size * 0.5)).font_weight(FontWeight::MEDIUM).child(unit.into()))
}

/// Use for: music playing, beside what plays: bars that dance, one per
/// band, low to high, centred. Never a level the user sets; see [`meter`].
pub(super) fn music_meter(levels: [f32; 8], colour: Hsla, tall: f32) -> Div {
    let mut row = div().flex().items_center().gap(px(tall / 9.0)).h(px(tall));
    for level in levels {
        let height = (tall * (0.18 + 0.82 * level)).max(2.0);
        row = row.child(div().w(px(tall / 6.0)).h(px(height)).rounded(px(tall / 12.0)).bg(colour));
    }
    row
}

/// Use for: a live level, the microphone's: bars that rise and fall,
/// quiet bands as dots. In [`theme::live`] green, never decoration.
pub(super) fn meter(levels: &[f32], colour: Hsla, tall: f32) -> Div {
    let mut bars = div().flex().items_end().gap(px(4.0)).h(px(tall));
    for &level in levels {
        let level = level.clamp(0.0, 1.0);
        bars = bars.child(if level < 0.08 {
            div().size(px(6.0)).mb(px(0.0)).rounded_full().bg(theme::faint())
        } else {
            div().w(px(6.0)).h(px((tall * level).max(8.0))).rounded_full().bg(colour)
        });
    }
    bars
}

thread_local! {
    /// When each window's turning ring next moves, so one wake-up is due.
    pub(super) static TURNS: std::cell::RefCell<std::collections::HashMap<u64, Instant>> =
        std::cell::RefCell::default();
}

/// How often a ring whose end is not known moves on: a slow tick, not
/// every frame, for a few seconds of looking or waiting for a password.
pub(super) const TURN: std::time::Duration = std::time::Duration::from_millis(125);

/// Use for: work under way, as an icon: a ring `size` across that fills
/// clockwise from the top to `done` (0 to 1) in `colour`, or, while how far
/// is not known, a short arc that turns. Only a turning ring wakes its
/// window, eight times a second and only while it is drawn.
pub(super) fn progress_ring(done: Option<f32>, size: f32, colour: Hsla) -> impl IntoElement {
    let stroke = (size / 8.0).max(2.0);
    let ring = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let c = bounds.center();
            let r = f32::from(bounds.size.width) / 2.0 - stroke / 2.0;
            let at = |turn: f32| {
                let a = (turn * 360.0 - 90.0).to_radians();
                point(c.x + px(r * a.cos()), c.y + px(r * a.sin()))
            };
            let arc = |from: f32, to: f32| {
                let mut path = PathBuilder::stroke(px(stroke));
                path.move_to(at(from));
                let steps = ((to - from) * 48.0).ceil().max(1.0) as usize;
                for step in 1..=steps {
                    path.line_to(at(from + (to - from) * step as f32 / steps as f32));
                }
                path.build().ok()
            };
            let dot = |window: &mut Window, turn: f32| {
                let p = at(turn);
                let d = px(stroke);
                let bounds = Bounds::new(point(p.x - d / 2.0, p.y - d / 2.0), gpui::size(d, d));
                window.paint_quad(gpui::fill(bounds, colour).corner_radii(d / 2.0));
            };
            if let Some(path) = arc(0.0, 1.0) {
                window.paint_path(path, well());
            }
            let still = std::env::var_os("JELLY_TEST").is_some();
            let (from, to) = match done {
                Some(done) => (0.0, done.clamp(0.0, 1.0)),
                None => {
                    let now = Instant::now();
                    let ticks = now.duration_since(*EPOCH).as_millis() / TURN.as_millis();
                    let from = if still { 0.0 } else { (ticks % 16) as f32 / 16.0 };
                    // Locked or dark: drawn again when seen, not turned meanwhile.
                    if !still && !theme::unseen() {
                        turn_again(window, cx, now + TURN);
                    }
                    (from, from + 0.3)
                }
            };
            if to > from {
                if let Some(path) = arc(from, to) {
                    window.paint_path(path, colour);
                }
                dot(window, from);
                dot(window, to);
            }
        },
    );
    div().flex_none().size(px(size)).child(ring.size_full())
}

pub(super) static EPOCH: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

/// One wake-up per window for the ring's next tick, not one per paint.
pub(super) fn turn_again(window: &mut Window, cx: &mut App, due: Instant) {
    let id = window.window_handle().window_id().as_u64();
    let now = Instant::now();
    let new = TURNS.with_borrow_mut(|turns| {
        forget_closed(turns);
        let pending = turns.get(&id).is_some_and(|at| *at > now && *at <= due);
        (!pending).then(|| turns.insert(id, due))
    });
    if new.is_some() {
        window
            .spawn(cx, async move |cx| {
                // Only while a ring of unknown progress is drawn: seconds.
                // cost: 8 wake-ups a second, for looking or the password.
                cx.background_executor().timer(due - now).await;
                cx.update(|window, _| window.refresh()).ok();
            })
            .detach();
    }
}

/// Use for: a number that is the point of a card: "84 %".
#[derive(IntoElement)]
pub struct BigValue {
    text: SharedString,
    unit: SharedString,
    huge: bool,
}

impl BigValue {
    pub fn new(text: impl Into<SharedString>, unit: impl Into<SharedString>) -> BigValue {
        BigValue { text: text.into(), unit: unit.into(), huge: false }
    }

    /// Alone in the middle of a dial or a page.
    pub fn huge(mut self) -> Self {
        self.huge = true;
        self
    }
}

impl RenderOnce for BigValue {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        big_value(self.text, self.unit, if self.huge { theme::HUGE } else { DISPLAY })
    }
}

enum Bars {
    Level(Vec<f32>),
    Music([f32; 8], Hsla),
}

/// Use for: sound as it is now: the microphone's level ([`Meter::level`]),
/// or music beside what plays ([`Meter::music`]). Never one the user sets.
#[derive(IntoElement)]
pub struct Meter {
    bars: Bars,
    size: Size,
    stands: Option<Beat>,
}

/// Where music's bars stand for a picture in the pill, smaller than any
/// control.
#[derive(Clone, Copy, PartialEq)]
pub enum Beat {
    /// Among the pill's glyphs at rest: 16.
    Glyph,
    /// Filling the round drop beside the pill: 18.
    Drop,
    /// Where a cover would be, or beside a track: 20.
    Art,
}

impl Beat {
    fn tall(self) -> f32 {
        match self {
            Beat::Glyph => 16.0,
            Beat::Drop => 18.0,
            Beat::Art => 20.0,
        }
    }

    /// Across, the eight bars of [`Meter::music`] standing so.
    pub fn width(self) -> f32 {
        8.0 * (self.tall() / 6.0) + 7.0 * (self.tall() / 9.0)
    }
}

impl Meter {
    /// Each band 0 to 1.
    pub fn level(levels: &[f32]) -> Meter {
        Meter { bars: Bars::Level(levels.to_vec()), size: Size::Regular, stands: None }
    }

    pub fn music(levels: [f32; 8], colour: Hsla) -> Meter {
        Meter { bars: Bars::Music(levels, colour), size: Size::Small, stands: None }
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    /// In the pill, at that size.
    pub fn beat(mut self, stands: Beat) -> Self {
        self.stands = Some(stands);
        self
    }
}

impl RenderOnce for Meter {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let tall = match self.stands {
            Some(beat) => beat.tall(),
            None => self.size.tall(),
        };
        match self.bars {
            Bars::Level(levels) => meter(&levels, theme::live(), tall),
            Bars::Music(levels, colour) => music_meter(levels, colour, tall),
        }
    }
}

/// What a [`Progress::bar`] is filled with.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Fill {
    #[default]
    Accent,
    /// Held: the work waits.
    Paused,
    /// Urgent: a critical notice's.
    Alarm,
    /// A level, not work: brightness, volume.
    Ink,
}

/// Use for: work under way, 0 to 1; `None` while how far is not known.
#[derive(IntoElement)]
pub struct Progress {
    done: Option<f32>,
    ring: bool,
    size: Size,
    glyph: bool,
    fill: Fill,
    on_glass: bool,
    thin: bool,
}

impl Progress {
    /// As an icon, beside words.
    pub fn ring(done: Option<f32>) -> Progress {
        Progress {
            done,
            ring: true,
            size: Size::Small,
            glyph: false,
            fill: Fill::Accent,
            on_glass: false,
            thin: false,
        }
    }

    /// As wide as its room, under words.
    pub fn bar(done: f32) -> Progress {
        Progress { ring: false, ..Progress::ring(Some(done)) }
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    /// A ring as small as the bar's glyphs: 15.
    pub fn glyph(mut self) -> Self {
        self.glyph = true;
        self
    }

    pub fn fill(mut self, fill: Fill) -> Self {
        self.fill = fill;
        self
    }

    /// A bar that lies on glass (the pill, a capsule): a track that shows
    /// there.
    pub fn on_glass(mut self) -> Self {
        self.on_glass = true;
        self
    }

    /// 3 px, under a notice's words.
    pub fn thin(mut self) -> Self {
        self.thin = true;
        self
    }
}

impl RenderOnce for Progress {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        if self.ring {
            let tall = if self.glyph { 15.0 } else { self.size.tall() };
            return progress_ring(self.done, tall, theme::accent()).into_any_element();
        }
        let done = self.done.unwrap_or(0.0).clamp(0.0, 1.0);
        let colour = match self.fill {
            Fill::Accent => theme::accent(),
            Fill::Paused => quiet(),
            Fill::Alarm => theme::alarm(),
            Fill::Ink => ink(),
        };
        let fill = div().h_full().w(relative(done)).rounded_full().bg(colour);
        div()
            .id("progress")
            .w_full()
            .h(px(if self.thin { 3.0 } else { S1 }))
            .rounded_full()
            .overflow_hidden()
            .bg(if self.on_glass { theme::faint() } else { well() })
            .role(Role::ProgressIndicator)
            .aria_numeric_value(f64::from(done))
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(1.0)
            .child(fill)
            .into_any_element()
    }
}
