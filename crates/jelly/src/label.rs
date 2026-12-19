//! Short texts as pictures: window titles and key hints.

use std::{collections::HashMap, thread::JoinHandle};

use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache};
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    utils::{Logical, Size, Transform},
};

const MAX_CACHED: usize = 128;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    /// In hundredths of a pixel.
    px: u32,
    color: [u8; 3],
    max_width: i32,
}

#[derive(Clone)]
pub struct Label {
    pub picture: MemoryRenderBuffer,
    /// On screen.
    pub size: Size<i32, Logical>,
    /// Of the picture.
    pub pixels: Size<f64, Logical>,
}

#[derive(Default)]
pub struct Labels {
    /// Finding the fonts takes a moment, so it starts early, on the side.
    loading: Option<JoinHandle<FontSystem>>,
    fonts: Option<FontSystem>,
    glyphs: Option<SwashCache>,
    cached: HashMap<Key, Label>,
}

impl Labels {
    /// `ready` is called on the loading thread once the fonts are found, so
    /// the screens can draw the labels left out until then.
    pub fn new(ready: impl FnOnce() + Send + 'static) -> Labels {
        let loading = std::thread::spawn(move || {
            let fonts = FontSystem::new();
            ready();
            fonts
        });
        Labels { loading: Some(loading), ..Labels::default() }
    }

    /// Draws one line of text, cut off at `max_width`. Sizes are in logical
    /// pixels. Returns `None` if nothing would show.
    pub fn get(
        &mut self,
        text: &str,
        px: f32,
        color: [u8; 3],
        max_width: i32,
        scale: f64,
    ) -> Option<Label> {
        let scale = scale as f32;
        // Titles come from apps and can be anything.
        let text: String = text.chars().filter(|c| !c.is_control()).take(300).collect();
        let key = Key { text, px: (px * scale * 100.0) as u32, color, max_width };
        if let Some(label) = self.cached.get(&key) {
            return Some(label.clone());
        }
        // Never waits for the fonts on the loop: no label until they are found.
        if self.loading.as_ref().is_some_and(|loading| loading.is_finished()) {
            self.fonts = self.loading.take().and_then(|loading| loading.join().ok());
        }
        let fonts = self.fonts.as_mut()?;
        let size = px * scale;
        let height = (size * 1.4).ceil();
        let mut buffer = Buffer::new(fonts, Metrics::new(size, height));
        buffer.set_size(None, Some(height));
        let attrs = Attrs::new().family(Family::SansSerif);
        buffer.set_text(&key.text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(fonts, false);
        let line = buffer.layout_runs().next()?;
        let width = line.line_w.ceil().min(max_width as f32 * scale);
        let (w, h) = (width as i32, height as i32);
        if w < 1 || h < 1 {
            return None;
        }
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let ink = Color::rgb(color[0], color[1], color[2]);
        buffer.draw(
            fonts,
            self.glyphs.get_or_insert_with(SwashCache::new),
            ink,
            |x, y, gw, gh, color| {
                for (x, y) in
                    (y..y + gh as i32).flat_map(|y| (x..x + gw as i32).map(move |x| (x, y)))
                {
                    if x < 0 || y < 0 || x >= w || y >= h {
                        continue;
                    }
                    let at = ((y * w + x) * 4) as usize;
                    let [r, g, b, a] = color.as_rgba().map(u32::from);
                    for (pixel, value) in pixels[at..at + 4].iter_mut().zip([r, g, b, 255]) {
                        let over = value * a / 255 + u32::from(*pixel) * (255 - a) / 255;
                        *pixel = over.min(255) as u8;
                    }
                }
            },
        );
        let picture = MemoryRenderBuffer::from_slice(
            &pixels,
            Fourcc::Abgr8888,
            (w, h),
            1,
            Transform::Normal,
            None,
        );
        let logical = |v: i32| (v as f32 / scale).round() as i32;
        let size = Size::from((logical(w).max(1), logical(h).max(1)));
        let label = Label { picture, size, pixels: Size::from((f64::from(w), f64::from(h))) };
        if self.cached.len() >= MAX_CACHED {
            self.cached.clear();
        }
        self.cached.insert(key, label.clone());
        Some(label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_fit_and_are_reused() {
        let mut labels = Labels::new(|| {});
        while labels.loading.as_ref().is_some_and(|l| !l.is_finished()) {
            // cost: a test, waiting for the fonts once.
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut get = |text: &str, max| labels.get(text, 13.0, [255; 3], max, 1.0);
        assert!(get("", 100).is_none());
        assert!(get("\n\t", 100).is_none());
        let Some(Label { size: short, .. }) = get("ab", 500) else {
            return eprintln!("skipped: no fonts");
        };
        let Label { size: long, .. } = get(&"long title ".repeat(1000), 500).unwrap();
        assert!(short.w < 40 && long.w == 500, "{short:?} {long:?}");
        for n in 0..200 {
            get(&format!("title {n}"), 500).unwrap();
        }
        assert!(labels.cached.len() <= MAX_CACHED);
    }
}
