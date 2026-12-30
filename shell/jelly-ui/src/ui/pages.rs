//! What a window has open, as tabs; and work under way, as a capsule.

use super::*;

type Wrap = Rc<dyn Fn(usize, Stateful<Div>) -> Stateful<Div>>;

/// Use for: the folders or pages a window has open, by name, across its
/// whole width, each with a way to close it. The same capsule and the same
/// glass pill as [`tabs`], which are for a few fixed ways of seeing.
pub fn page_tabs(
    id: impl Into<ElementId>,
    names: impl IntoIterator<Item = impl Into<SharedString>>,
    chosen: usize,
) -> PageTabs {
    let names = names.into_iter().map(Into::into).collect();
    PageTabs { id: id.into(), names, chosen, change: None, close: None, wrap: None }
}

#[derive(IntoElement)]
pub struct PageTabs {
    id: ElementId,
    names: Vec<SharedString>,
    chosen: usize,
    change: Option<Handler<usize>>,
    close: Option<Handler<usize>>,
    wrap: Option<Wrap>,
}

impl PageTabs {
    /// Told the one clicked.
    pub fn on_change(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(f));
        self
    }

    /// Told the one to close: by its cross, or a middle click on it.
    pub fn on_close(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.close = Some(Rc::new(f));
        self
    }

    /// What else each tab takes, such as something dropped on it.
    pub fn each(mut self, f: impl Fn(usize, Stateful<Div>) -> Stateful<Div> + 'static) -> Self {
        self.wrap = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for PageTabs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        /// How wide the pill's spring thinks a tab is: the row shares its
        /// real width out, so only shares of this are drawn.
        const PART: f32 = 160.0;
        const PAD: f32 = 4.0;
        let height = theme::CONTROL - 2.0 * PAD;
        let n = self.names.len().max(1);
        let chosen = self.chosen.min(n - 1);
        let share = 1.0 / n as f32;
        let rest = [PART, height];
        let lifted = [PART + 8.0, height * 1.2];
        let target = chosen as f32 * PART;
        let f = thumb(part(&self.id, "pill"), target, feel::HOME, false, rest, lifted, window, cx);
        let g = rests_as_glass(glassy(&self.id, afloat(&f, false), window, cx), window);
        let (dx, dy) = ((f.size[0] - rest[0]) / 2.0, (f.size[1] - rest[1]) / 2.0);
        let pill = div()
            .absolute()
            .left(px(-dx))
            .right(px(-dx))
            .top(px(-dy))
            .bottom(px(-dy))
            .rounded_full();
        let shadows = theme::pill_shadows();
        let pill = turning(pill, g, 0.9, theme::pill_moving(), shadows, [0.0; 2], window);
        let pill = div()
            .absolute()
            .top(px(0.0))
            .left(relative((f.at / PART).clamp(0.0, (n - 1) as f32) * share))
            .w(relative(share))
            .h(px(height))
            .child(pill);
        let mut tabs = div().relative().flex_1().min_w_0().flex().child(pill);
        for (at, name) in self.names.into_iter().enumerate() {
            let here = at == chosen;
            let key = |what| {
                let at = SharedString::from(at.to_string());
                ElementId::NamedChild(Arc::new(part(&self.id, what)), at)
            };
            let group = SharedString::from(format!("{}-{at}", self.id));
            let words = if here { mix(theme::on_white(), ink(), g) } else { theme::unchosen() };
            let tab = div()
                .id(key("tab"))
                .group(group.clone())
                .relative()
                .flex_1()
                .flex_basis(px(0.0))
                .min_w_0()
                .h(px(height))
                .rounded_full()
                .text_color(words)
                .role(Role::Tab)
                .aria_label(name.clone())
                .aria_selected(here);
            let tab = match (here, self.change.clone()) {
                (false, Some(change)) => jelly(tab, Look::Bare, None)
                    .cursor_pointer()
                    .on_click(move |_, window, cx| change(&at, window, cx)),
                _ => tab,
            };
            let close = self.close.clone().map(|close| {
                let cross = close.clone();
                let button = Button::icon(key("close"), icons::CLOSE, "Close tab")
                    .size(Size::Small)
                    .on_glass()
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        cross(&at, window, cx)
                    });
                // The one in use shows its cross; another under the pointer.
                let place = div().absolute().top_0().bottom_0().right(sp(S2)).flex().items_center();
                match here {
                    true => place.child(button),
                    false => {
                        place.invisible().group_hover(group, |place| place.visible()).child(button)
                    }
                }
            });
            let tab = match self.close.clone() {
                Some(close) => tab.on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                    cx.stop_propagation();
                    close(&at, window, cx)
                }),
                None => tab,
            };
            // The same room at both ends, so the name is in the middle and
            // stays there when the cross comes.
            let face = div()
                .relative()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .px(px(theme::SMALL + S1))
                .text_size(tx(LABEL))
                .font_weight(FontWeight::MEDIUM)
                .child(div().min_w_0().truncate().child(name));
            let tab = tab.child(face).children(close);
            tabs = tabs.child(match &self.wrap {
                Some(wrap) => wrap(at, tab),
                None => tab,
            });
        }
        let bar = div().id(self.id).relative().flex_1().min_w_0().flex();
        glass(bar.h(px(theme::CONTROL)).p(px(PAD)).rounded_full().role(Role::TabList).child(tabs))
    }
}

/// Use for: a job under way (a copy, a delete, a download): a capsule that
/// floats, how far it is as a ring, what it is and how it goes in two short
/// lines, and what can be done with it. Always as wide, so that it holds
/// still while its words change.
#[derive(IntoElement)]
pub struct Working {
    done: Option<f32>,
    paused: bool,
    title: SharedString,
    detail: SharedString,
    narrow: bool,
    buttons: Vec<AnyElement>,
}

impl Working {
    /// `done` from 0 to 1, or `None` where it cannot be known: never a guess.
    pub fn new(done: Option<f32>, title: impl Into<SharedString>) -> Working {
        let title = title.into();
        Working { done, paused: false, title, detail: "".into(), narrow: false, buttons: vec![] }
    }

    /// How it goes: how much, how long yet.
    pub fn detail(mut self, words: impl Into<SharedString>) -> Self {
        self.detail = words.into();
        self
    }

    pub fn paused(mut self, on: bool) -> Self {
        self.paused = on;
        self
    }

    /// In a narrow window.
    pub fn narrow(mut self, on: bool) -> Self {
        self.narrow = on;
        self
    }

    /// A glyph to press at its end: Pause, Stop.
    pub fn button(mut self, button: Button) -> Self {
        self.buttons.push(button.size(Size::Small).on_glass().into_any_element());
        self
    }
}

impl RenderOnce for Working {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let colour = if self.paused { quiet() } else { theme::accent() };
        // Paused before it was counted: nothing turns.
        let done = self.done.or(self.paused.then_some(0.0));
        let line =
            |words: SharedString, tall: f32| div().truncate().line_height(px(tall)).child(words);
        let words = div()
            .flex_1()
            .min_w_0()
            .child(line(self.title, 18.0).text_size(tx(LABEL)).text_color(ink()))
            .when(!self.detail.is_empty(), |words| {
                let detail = line(self.detail, 14.0).font_features(tabular());
                words.child(detail.text_size(tx(CAPTION)).text_color(quiet()))
            });
        let capsule = div()
            .id("working")
            .relative()
            .flex_none()
            .h(px(theme::CONTROL))
            .w(px(if self.narrow { 220.0 } else { 320.0 }))
            .flex()
            .items_center()
            .gap(sp(S2))
            .pl(px(10.0))
            .pr(px(14.0));
        float(capsule, None, Material::Control, window)
            .child(progress_ring(done, 20.0, colour))
            .child(words)
            .child(div().flex_none().flex().gap(sp(S3)).children(self.buttons))
    }
}
