//! A whole app. Copy this folder, rename it, run it:
//! `cargo run -p jelly-ui --example hello`. The guide is docs/apps.md.

use jelly_ui::prelude::*;

struct Hello {
    on: bool,
    level: f32,
}

impl Render for Hello {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let greet = if self.on { "Hello" } else { "Good night" };
        let switch = ui::switch("on", self.on).name("Awake").on_toggle(cx.listener(
            |hello, on: &bool, _, cx| {
                hello.on = *on;
                cx.notify();
            },
        ));
        let level = ui::slider("level", self.level).name("Level").on_change(cx.listener(
            |hello, level: &f32, _, cx| {
                hello.level = *level;
                cx.notify();
            },
        ));
        div().size_full().flex().flex_col().p(sp(S4)).gap(sp(S4)).child(div().child(greet)).child(
            List::new([
                Row::new("awake", "Awake").explain("Says good night when it is off").end(switch),
                Row::new("level", "Level").end(div().w(px(200.0)).child(level)),
            ]),
        )
    }
}

fn main() {
    App::new("org.example.Hello")
        .size(560.0, 320.0)
        .window("Hello", |_, _| Hello { on: true, level: 0.5 })
        .run();
}
