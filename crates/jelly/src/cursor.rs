//! Pointer images from the system's cursor theme.

use std::collections::HashMap;

use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    input::pointer::CursorIcon,
    utils::{Logical, Point, Transform},
};
use xcursor::{CursorTheme, parser::parse_xcursor};

pub type CursorImage = (MemoryRenderBuffer, Point<i32, Logical>);

pub struct Cursors {
    theme: CursorTheme,
    size: u32,
    loaded: HashMap<CursorIcon, CursorImage>,
}

impl Cursors {
    pub fn new() -> Cursors {
        let theme = std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".into());
        let size = std::env::var("XCURSOR_SIZE").ok().and_then(|size| size.parse().ok());
        Cursors {
            theme: CursorTheme::load(&theme),
            size: size.unwrap_or(24),
            loaded: HashMap::new(),
        }
    }

    // ponytail: shows the first picture of moving cursors, animate them if
    // anyone misses it.
    pub fn get(&mut self, icon: CursorIcon) -> CursorImage {
        if let Some(image) = self.loaded.get(&icon) {
            return image.clone();
        }
        let names = std::iter::once(icon.name()).chain(icon.alt_names().iter().copied());
        let image = names
            .chain(["default", "left_ptr"])
            .find_map(|name| self.load(name))
            .unwrap_or_else(fallback);
        self.loaded.insert(icon, image.clone());
        image
    }

    fn load(&self, name: &str) -> Option<CursorImage> {
        let images = parse_xcursor(&std::fs::read(self.theme.load_icon(name)?).ok()?)?;
        let image = images.iter().min_by_key(|image| image.size.abs_diff(self.size))?;
        let size = (image.width as i32, image.height as i32);
        // The parser swaps the bytes for us: these are R, G, B, A in memory.
        let pixels = &image.pixels_rgba;
        let hotspot = (image.xhot as i32, image.yhot as i32);
        Some((buffer(pixels, size), hotspot.into()))
    }
}

fn buffer(pixels: &[u8], size: (i32, i32)) -> MemoryRenderBuffer {
    MemoryRenderBuffer::from_slice(pixels, Fourcc::Abgr8888, size, 1, Transform::Normal, None)
}

/// A plain arrow for systems without any cursor theme.
fn fallback() -> CursorImage {
    const SIZE: i32 = 16;
    let mut pixels = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let edge = x == 0 || y == SIZE - 1 || x == y || x == y - 1;
            let color = match (x <= y, edge) {
                (false, _) => [0; 4],
                (true, true) => [0, 0, 0, 255],
                (true, false) => [255; 4],
            };
            pixels.extend(color);
        }
    }
    (buffer(&pixels, (SIZE, SIZE)), (0, 0).into())
}
