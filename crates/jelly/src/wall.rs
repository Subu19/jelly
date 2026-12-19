//! The wallpaper: our own, or a picture from the config.

use std::{collections::HashMap, path::PathBuf};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Frame, ImportMem, Offscreen, Renderer,
            gles::{GlesPixelProgram, GlesRenderer, GlesTexture},
        },
    },
    reexports::calloop::channel::{Event, Sender, channel},
    utils::{Physical, Rectangle, Size, Transform},
};
use tracing::warn;

use crate::state::Jelly;

type Res<T> = Result<T, Box<dyn std::error::Error>>;
type Pixels = Size<i32, Physical>;

struct Loaded {
    path: PathBuf,
    size: Pixels,
    pixels: Vec<u8>,
}

#[derive(Default)]
pub struct Wall {
    path: Option<PathBuf>,
    textures: HashMap<(i32, i32), GlesTexture>,
    /// Sizes that are being loaded, or could not be.
    asked: Vec<Pixels>,
    sender: Option<Sender<Loaded>>,
    loaded: Vec<Loaded>,
    /// Goes up with every new picture, so the screen is drawn again.
    pub version: usize,
}

impl Wall {
    pub fn set_path(&mut self, path: Option<PathBuf>) {
        if self.path != path {
            let version = self.version + 1;
            *self = Wall { path, sender: self.sender.take(), version, ..Wall::default() };
        }
    }

    /// The wallpaper at this size. Pictures take a moment to load; ours is
    /// there until then.
    pub fn get(
        &mut self,
        renderer: &mut GlesRenderer,
        program: &GlesPixelProgram,
        size: Pixels,
    ) -> Res<GlesTexture> {
        for loaded in std::mem::take(&mut self.loaded) {
            if Some(&loaded.path) == self.path.as_ref() {
                let Loaded { size, pixels, .. } = loaded;
                let buffer = (size.w, size.h).into();
                let texture = renderer.import_memory(&pixels, Fourcc::Abgr8888, buffer, false)?;
                self.textures.insert((size.w, size.h), texture);
                self.version += 1;
            }
        }
        if let (Some(path), Some(sender)) = (&self.path, &self.sender)
            && !self.asked.contains(&size)
        {
            self.asked.push(size);
            let (path, sender) = (path.clone(), sender.clone());
            std::thread::spawn(move || match load(&path, size) {
                Ok(pixels) => drop(sender.send(Loaded { path, size, pixels })),
                Err(error) => warn!("cannot show {}: {error}", path.display()),
            });
        }
        if let Some(texture) = self.textures.get(&(size.w, size.h)) {
            return Ok(texture.clone());
        }
        let texture = paint(renderer, program, size)?;
        self.textures.insert((size.w, size.h), texture.clone());
        Ok(texture)
    }

    /// Drops the textures of sizes no monitor has any more.
    pub fn keep_only(&mut self, sizes: &[Pixels]) {
        self.textures.retain(|(w, h), _| sizes.contains(&(*w, *h).into()));
        self.asked.retain(|size| sizes.contains(size));
    }
}

/// Fills `size` with the middle of the picture.
fn load(path: &PathBuf, size: Pixels) -> Res<Vec<u8>> {
    let picture = image::ImageReader::open(path)?.with_guessed_format()?.decode()?;
    let (w, h) = (size.w as u32, size.h as u32);
    Ok(picture.resize_to_fill(w, h, image::imageops::FilterType::Triangle).into_rgba8().into_raw())
}

fn paint(
    renderer: &mut GlesRenderer,
    program: &GlesPixelProgram,
    size: Pixels,
) -> Res<GlesTexture> {
    let buffer = (size.w, size.h).into();
    let mut texture: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, buffer)?;
    {
        let mut target = renderer.bind(&mut texture)?;
        let mut frame = renderer.render(&mut target, size, Transform::Normal)?;
        let src = Rectangle::from_size(buffer.to_f64());
        let whole = Rectangle::from_size(size);
        frame.render_pixel_shader_to(program, src, whole, buffer, None, 1.0, &[])?;
        let _ = frame.finish()?;
    }
    Ok(texture)
}

pub fn start(jelly: &mut Jelly) -> Res<()> {
    let (sender, loaded) = channel();
    jelly.wall.sender = Some(sender);
    let added = jelly.handle.insert_source(loaded, |event, _, jelly| {
        if let Event::Msg(loaded) = event {
            jelly.wall.loaded.push(loaded);
            jelly.queue_redraw();
        }
    });
    added.map_err(|error| error.error)?;
    Ok(())
}
