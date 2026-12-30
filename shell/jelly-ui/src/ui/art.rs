//! Pictures of files and folders ([`crate::art`]) as elements: drawn once at
//! the very pixels they are shown at, then kept.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
};

use gpui::{DevicePixels, ObjectFit, RenderImage, Size as Area, img};

use super::*;
use crate::art::{self, Kind, Peek, Rgb, SMALL};

/// What looks out of a folder: something of a colour; a page of text, by
/// where its lines begin and how long they are, in hundredths of its width;
/// or a picture, by its thumbnail (a PNG, JPEG or WebP).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Inside {
    Sheet(Rgb),
    Page(Rgb, Vec<[u8; 2]>),
    Picture(PathBuf),
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Of {
    File(Kind, Rgb),
    Folder { colour: Rgb, inside: Vec<Inside>, glyph: Option<&'static [u8]> },
}

type Key = (Of, i32);

/// The most bytes of pictures kept. A folder's is about 100 KB at a common
/// size, and 1 MB at the largest on a dense screen.
const KEPT: usize = 64 << 20;

/// What a picture `pixels` wide takes; the least of them something too, so
/// that small ones are not kept without end.
fn room(pixels: i32) -> usize {
    (pixels as usize * pixels as usize * 4).max(16 << 10)
}

#[derive(Default)]
struct Drawn {
    /// With when it was last asked for. `None`: being drawn.
    all: HashMap<Key, (Option<Arc<RenderImage>>, u64)>,
    now: u64,
}

thread_local! {
    static DRAWN: RefCell<Drawn> = RefCell::default();
}

/// Use for: every picture an app shows. It keeps to the box it is given (both
/// a width and a height), whatever its own shape: GPUI's own `img` stretches
/// its box to the picture's, so a tall one would spill over what is under it.
pub fn picture(source: impl Into<gpui::ImageSource>) -> gpui::Img {
    // So wide a shape never asks for more height than the box has.
    img(source).aspect_ratio(1e6)
}

/// Use for: a file, `size` wide, as a picture of its kind in `colour`; its
/// ending is written on it where the shape alone does not say what it is.
pub fn file_art(size: f32, kind: Kind, colour: Rgb, ending: &str) -> Div {
    let of = Of::File(kind, colour);
    let words = kind.words_at().filter(|_| {
        size >= 44.0 && !ending.is_empty() && ending.chars().count() <= 5 && ending.is_ascii()
    });
    let ink = if kind == Kind::Unknown { theme::on_white() } else { theme::pure_white() };
    let words = words.map(|[x, y]| {
        let tall = size * 0.14;
        div()
            .absolute()
            .left(px(size * (x - 0.5)))
            .top(px(size * y - tall / 2.0))
            .w(px(size))
            .h(px(tall))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px((size * 0.125).max(8.0)))
            .line_height(px(tall))
            .font_weight(FontWeight::BOLD)
            .text_color(ink)
            .child(ending.to_uppercase())
    });
    sketch(size, of).children(words)
}

/// Use for: a folder, `size` wide, in its `colour`, with the last three of
/// `inside` looking out of it (none: it is empty) and, for a place everyone
/// has, its glyph from [`icons`] on the front.
pub fn folder_art(
    size: f32,
    colour: Rgb,
    inside: Vec<Inside>,
    glyph: Option<&'static [u8]>,
) -> Div {
    sketch(size, Of::Folder { colour, inside, glyph })
}

fn sketch(size: f32, of: Of) -> Div {
    let source = move |window: &mut Window, cx: &mut App| {
        let pixels = (size * window.scale_factor()).round().max(1.0) as i32;
        drawn((of.clone(), pixels), size < SMALL, window, cx).map(Ok)
    };
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(picture(source).size(px(size)).object_fit(ObjectFit::Fill))
}

/// The picture for `key`. A file and an empty folder are drawn at once; a
/// folder with things in it, which takes reading and a blur, is drawn on a
/// thread, and looks empty until then.
fn drawn(key: Key, small: bool, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    let known = DRAWN.with_borrow_mut(|d| {
        d.now += 1;
        let now = d.now;
        d.all.get_mut(&key).map(|(picture, used)| {
            *used = now;
            picture.clone()
        })
    });
    let reads = match &key.0 {
        Of::Folder { inside, .. } => !inside.is_empty(),
        Of::File(..) => false,
    };
    match known {
        Some(Some(picture)) => return Some(picture),
        // It could not be drawn, and nothing simpler stands in for it.
        Some(None) if !reads => return None,
        Some(None) => return drawn((meanwhile(&key.0, key.1), key.1), small, window, cx),
        None if !reads => {
            let picture = draw(&key, small, &cx.svg_renderer());
            keep(key, picture.clone(), cx);
            return picture;
        }
        None => {}
    }
    keep(key.clone(), None, cx);
    let (renderer, view) = (cx.svg_renderer(), window.current_view());
    let (asked, asked_for) = (key.clone(), key.clone());
    let work = cx.background_executor().spawn(async move { draw(&asked, small, &renderer) });
    cx.spawn(async move |cx| {
        let picture = work.await;
        cx.update(|cx| {
            keep(key, picture, cx);
            cx.notify(view);
        })
    })
    .detach();
    drawn((meanwhile(&asked_for.0, asked_for.1), asked_for.1), small, window, cx)
}

/// What stands in for a folder being drawn: itself as it was before its
/// pictures were read, so that it does not blink as they come, or empty.
fn meanwhile(of: &Of, pixels: i32) -> Of {
    let Of::Folder { colour, inside, glyph } = of else { return of.clone() };
    let sheet = |i: &Inside| match i {
        Inside::Picture(_) => Inside::Sheet(theme::SLATE),
        other => other.clone(),
    };
    let before = inside.iter().map(sheet).collect();
    let before = Of::Folder { colour: *colour, inside: before, glyph: *glyph };
    let key = (before, pixels);
    let drawn = DRAWN.with_borrow(|d| matches!(d.all.get(&key), Some((Some(_), _))));
    match drawn {
        true => key.0,
        false => Of::Folder { colour: *colour, inside: Vec::new(), glyph: *glyph },
    }
}

fn keep(key: Key, picture: Option<Arc<RenderImage>>, cx: &mut App) {
    let gone = DRAWN.with_borrow_mut(|d| {
        let now = d.now;
        d.all.insert(key, (picture, now));
        if d.all.keys().map(|(_, pixels)| room(*pixels)).sum::<usize>() <= KEPT {
            return Vec::new();
        }
        // The half asked for longest ago; those being drawn stay.
        let mut ages: Vec<u64> = d.all.values().map(|(_, used)| *used).collect();
        ages.sort_unstable();
        let old = ages[ages.len() / 2];
        let mut gone = Vec::new();
        d.all.retain(|_, (picture, used)| {
            let stays = *used > old || picture.is_none();
            if !stays {
                gone.extend(picture.take());
            }
            stays
        });
        gone
    });
    for picture in gone {
        cx.drop_image(picture, None);
    }
}

fn draw((of, pixels): &Key, small: bool, by: &gpui::SvgRenderer) -> Option<Arc<RenderImage>> {
    let words = match of {
        Of::File(kind, colour) => art::file(*kind, *colour, small),
        Of::Folder { colour, inside, glyph } => {
            let peeks: Vec<Peek> = inside.iter().map(peek).collect();
            match glyph {
                Some(glyph) => art::place(*colour, &peeks, shape_of(glyph), small),
                None => art::folder(*colour, &peeks, small),
            }
        }
    };
    let size = Area::new(DevicePixels(*pixels), DevicePixels(*pixels));
    let parsed = by.parse_svg(words.as_bytes());
    match parsed.and_then(|svg| by.render_parsed(&svg, gpui::SvgSize::ExactSize(size))) {
        Ok(picture) => Some(picture),
        Err(error) => {
            log::warn!("cannot draw a picture of a file: {error}");
            None
        }
    }
}

fn peek(of: &Inside) -> Peek {
    let read = |path: &Path| art::data(&std::fs::read(path).ok()?);
    match of {
        Inside::Sheet(colour) => Peek::Sheet(*colour),
        Inside::Page(colour, lines) => {
            let part = |line: &[u8; 2]| line.map(|part| f32::from(part) / 100.0);
            Peek::Page(*colour, lines.iter().map(part).collect())
        }
        Inside::Picture(path) => match read(path) {
            Some(data) => Peek::Picture(data, theme::SLATE),
            None => Peek::Sheet(theme::LEAF),
        },
    }
}

/// The path inside one of [`icons`]' pictures.
fn shape_of(glyph: &'static [u8]) -> &'static str {
    let words = std::str::from_utf8(glyph).unwrap_or_default();
    let from = words.find("<path").unwrap_or(0);
    words[from..].trim_end_matches("</svg>")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every picture, large and small, is SVG the renderer takes.
    #[test]
    fn every_picture_can_be_drawn() {
        let by = gpui::SvgRenderer::new(Arc::new(()));
        for small in [false, true] {
            for kind in Kind::ALL {
                let key = (Of::File(kind, theme::SKY), 48);
                assert!(draw(&key, small, &by).is_some(), "{kind:?}");
            }
            for glyph in [None, Some(icons::FOLDER)] {
                let inside = vec![
                    Inside::Sheet(theme::ROSE),
                    Inside::Page(theme::SKY, vec![[0, 40], [0, 0], [8, 92]]),
                    Inside::Picture("/none".into()),
                ];
                let key = (Of::Folder { colour: theme::SKY, inside, glyph }, 96);
                let picture = draw(&key, small, &by).expect("a folder");
                assert_eq!(picture.size(0).width, DevicePixels(96));
            }
        }
    }
}
