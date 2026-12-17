//! Throwaway. A pill and a launcher as layer surfaces in one GPUI process.
//!
//! island idle    pill and launcher on screen, nothing changes
//! island opens   opens and closes the launcher 20 times and times it
//! island keys    launcher open for 4 s; prints every key it and the pill get
//! island resize  launcher open, growing and shrinking every 300 ms

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    App, AsyncApp, Bounds, Context, FocusHandle, KeyDownEvent, Size, Task, Window, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, div, layer_shell::*, point, prelude::*, px, rgb, white,
};
use gpui_platform::application;

type Frames = Rc<RefCell<Vec<(Instant, Instant)>>>;

struct Island {
    launcher: bool,
    text: String,
    focus: FocusHandle,
    asked: Instant,
    drawn: bool,
    frames: Frames,
}

impl Render for Island {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.drawn {
            self.drawn = true;
            let (asked, rendered, frames) = (self.asked, Instant::now(), self.frames.clone());
            // Runs once the compositor asks for the frame after this one, so
            // this one is on screen.
            window.on_next_frame(move |_, _| {
                println!(
                    "first frame: rendered {:.1} ms, on screen {:.1} ms",
                    (rendered - asked).as_secs_f64() * 1e3,
                    asked.elapsed().as_secs_f64() * 1e3
                );
                frames.borrow_mut().push((asked, Instant::now()));
            });
        }
        let name = if self.launcher { "launcher" } else { "pill" };
        let body = div().size_full().flex().text_color(white()).track_focus(&self.focus).on_key_down(cx.listener(
            move |this, event: &KeyDownEvent, _, cx| {
                this.text.push_str(event.keystroke.key_char.as_deref().unwrap_or(""));
                println!("{name} text: {:?}", this.text);
                cx.notify();
            },
        ));
        if self.launcher {
            body.flex_col()
                .justify_between()
                .p_6()
                .child(div().text_size(px(26.)).child(format!("> {}", self.text)))
                .child(div().w(px(80.)).h(px(20.)).bg(rgb(0xff5533)))
        } else {
            body.items_center().justify_center().text_size(px(18.)).child("21:04")
        }
    }
}

fn open(cx: &mut App, launcher: bool, asked: Instant, frames: &Frames) -> Task<anyhow::Result<WindowHandle<Island>>> {
    let (w, h, top) = if launcher { (640., 420., 120.) } else { (360., 44., 10.) };
    let frames = frames.clone();
    cx.open_window(
        WindowOptions {
            titlebar: None,
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.), px(0.)),
                size: Size::new(px(w), px(h)),
            })),
            window_background: WindowBackgroundAppearance::Transparent,
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: if launcher { "jelly-launcher" } else { "jelly-pill" }.into(),
                layer: if launcher { Layer::Overlay } else { Layer::Top },
                anchor: Anchor::TOP,
                margin: Some((px(top), px(0.), px(0.), px(0.))),
                keyboard_interactivity: if launcher {
                    KeyboardInteractivity::Exclusive
                } else {
                    KeyboardInteractivity::None
                },
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            cx.new(|_| Island { launcher, text: String::new(), focus, asked, drawn: false, frames })
        },
    )
}

async fn sleep(cx: &AsyncApp, ms: u64) {
    cx.background_executor().timer(Duration::from_millis(ms)).await;
}

async fn opens(cx: &mut AsyncApp, frames: Frames) -> anyhow::Result<()> {
    frames.borrow_mut().clear();
    for _ in 0..20 {
        let window = cx.update(|cx| open(cx, true, Instant::now(), &frames)).await?;
        sleep(cx, 400).await;
        window.update(cx, |_, window, _| window.remove_window())?;
        sleep(cx, 150).await;
    }
    let mut times: Vec<f64> = frames.borrow().iter().map(|(a, b)| (*b - *a).as_secs_f64() * 1e3).collect();
    times.sort_by(f64::total_cmp);
    let n = times.len();
    println!("opens: {n}, p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms", times[n / 2], times[n * 95 / 100], times[n - 1]);
    Ok(())
}

async fn resize(cx: &mut AsyncApp, frames: Frames) -> anyhow::Result<()> {
    let window = cx.update(|cx| open(cx, true, Instant::now(), &frames)).await?;
    for step in 0..20 {
        sleep(cx, 300).await;
        let h = if step % 2 == 0 { 560. } else { 420. };
        window.update(cx, |_, window, _| window.resize(Size::new(px(640.), px(h))))?;
    }
    Ok(())
}

async fn run(cx: &mut AsyncApp, mode: String, frames: Frames) -> anyhow::Result<()> {
    sleep(cx, 1000).await;
    match mode.as_str() {
        "opens" => opens(cx, frames).await?,
        "resize" => resize(cx, frames).await?,
        "keys" => {
            let window = cx.update(|cx| open(cx, true, Instant::now(), &frames)).await?;
            sleep(cx, 4000).await;
            window.update(cx, |_, window, _| window.remove_window())?;
            println!("launcher closed");
            sleep(cx, 3000).await;
        }
        _ => {
            cx.update(|cx| open(cx, true, Instant::now(), &frames)).await?;
            sleep(cx, 14_000).await;
        }
    }
    let status = std::fs::read_to_string("/proc/self/status")?;
    status.lines().filter(|l| l.starts_with("VmRSS") || l.starts_with("RssAnon")).for_each(|l| println!("{l}"));
    cx.update(|cx| cx.quit());
    Ok(())
}

fn main() {
    let start = Instant::now();
    env_logger::init();
    let mode = std::env::args().nth(1).unwrap_or_default();
    application().run(move |cx: &mut App| {
        let frames = Frames::default();
        open(cx, false, start, &frames).detach_and_log_err(cx);
        cx.spawn(async move |cx| run(cx, mode, frames).await).detach_and_log_err(cx);
    });
}
