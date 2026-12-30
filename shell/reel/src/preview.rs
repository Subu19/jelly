//! The small picture of where the pointer is on the seek line: a demuxer and
//! a video decoder of its own (no player, so no sound and no threads), on one
//! worker that answers only the newest place asked for. It lives while the
//! pointer is on the line: dropped, the worker ends and the decoder closes.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, mpsc},
    time::{Duration, Instant},
};

use alhazen_core::{
    Source,
    backend::Registry,
    decode::DecodedFrame,
    demux::{self, StreamKind},
    output::OutputPrefs,
};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::RenderImage;

/// How wide the pictures are made.
pub const WIDE: u32 = 320;
/// The most pictures kept, the oldest going first.
const KEPT: usize = 32;
/// The most places a film is split into: a picture stands for its place.
const PLACES: u64 = 200;
/// How long one picture may take before it is given up.
const LIMIT: Duration = Duration::from_secs(2);

/// The place in a film `total` long that `at` falls in: places are a second
/// long at least, and no more than [`PLACES`] in all.
pub fn place(at: Duration, total: Option<Duration>) -> Duration {
    let step = total.map_or(1, |total| (total.as_secs() / PLACES).max(1));
    Duration::from_secs(at.as_secs() / step * step)
}

pub type Picture = Arc<RenderImage>;

/// The pictures of one film's places, while the pointer is on its seek line.
pub struct Preview {
    asks: mpsc::Sender<Duration>,
    kept: VecDeque<(Duration, Picture)>,
    /// The place last asked for.
    asked: Option<Duration>,
}

impl Preview {
    /// Starts the worker for `film`; its pictures come on the receiver.
    pub fn open(film: &Path) -> Option<(Preview, UnboundedReceiver<(Duration, Picture)>)> {
        let (asks, asked) = mpsc::channel();
        let (tell, told) = unbounded();
        let film = film.to_path_buf();
        // cost: one thread while the pointer is on the seek line, asleep on
        // its channel between places; it ends, and its decoder closes, when
        // the sender is dropped.
        std::thread::Builder::new()
            .name("reel-preview".into())
            .spawn(move || {
                run(film, asked, move |at, picture| tell.unbounded_send((at, picture)).is_ok())
            })
            .inspect_err(|error| log::warn!("reel: no preview: {error}"))
            .ok()?;
        Some((Preview { asks, kept: VecDeque::new(), asked: None }, told))
    }

    /// The picture of `place`, asking for it where it is not kept.
    pub fn at(&mut self, place: Duration) -> Option<Picture> {
        if let Some(picture) = self.get(place) {
            return Some(picture);
        }
        if self.asked != Some(place) {
            self.asked = Some(place);
            let _ = self.asks.send(place);
        }
        None
    }

    /// Keeps a picture that came; gives back one that no longer fits.
    pub fn keep(&mut self, at: Duration, picture: Picture) -> Option<Picture> {
        self.kept.push_back((at, picture));
        (self.kept.len() > KEPT).then(|| self.kept.pop_front()).flatten().map(|(_, old)| old)
    }

    /// The picture of `place`, if it is kept.
    pub fn get(&self, place: Duration) -> Option<Picture> {
        self.kept.iter().find(|(at, _)| *at == place).map(|(_, picture)| picture.clone())
    }

    /// The last picture that came, shown until the asked one does.
    pub fn last(&self) -> Option<Picture> {
        self.kept.back().map(|(_, picture)| picture.clone())
    }

    /// Every picture kept, to leave the GPU.
    pub fn pictures(self) -> impl Iterator<Item = Picture> {
        self.kept.into_iter().map(|(_, picture)| picture)
    }
}

/// The backends Reel plays with, found once: finding VA-API and NVDEC opens
/// the GPU.
fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(Registry::with_defaults)
}

fn run(film: PathBuf, asked: mpsc::Receiver<Duration>, tell: impl Fn(Duration, Picture) -> bool) {
    let mut open = None;
    while let Ok(mut at) = asked.recv() {
        // The newest place wins.
        while let Ok(newer) = asked.try_recv() {
            at = newer;
        }
        if open.is_none() {
            open = match Film::open(&film) {
                Ok(film) => Some(film),
                Err(error) => return log::debug!("reel: no preview of this film: {error}"),
            };
        }
        let Some(film) = open.as_mut() else { return };
        match film.picture(at) {
            Ok(picture) => {
                if !tell(at, picture) {
                    return;
                }
            }
            Err(error) => log::debug!("reel: no preview at {at:?}: {error}"),
        }
    }
}

struct Film {
    demuxer: Box<dyn demux::Demuxer>,
    decoder: Box<dyn alhazen_core::decode::VideoDecoder>,
    stream: u32,
}

impl Film {
    fn open(path: &Path) -> Result<Film, String> {
        let err = |e: alhazen_core::Error| e.to_string();
        let file = Source::File(path.to_path_buf());
        let mut source = file.open().map_err(err)?;
        let format = demux::probe(source.as_mut()).map_err(err)?.ok_or("not a film")?;
        let demuxer = registry().open_demuxer(&file, format, source, None).map_err(err)?;
        let stream = demuxer.streams().iter().find(|s| s.kind == StreamKind::Video).cloned();
        let stream = stream.ok_or("no picture in it")?;
        let prefs = OutputPrefs::default();
        let decoder = registry().open_video_decoder(&stream, 2, prefs, None).map_err(err)?;
        Ok(Film { demuxer, decoder, stream: stream.id })
    }

    /// The frame at the key picture at or before `at`, small.
    fn picture(&mut self, at: Duration) -> Result<Picture, String> {
        let err = |e: alhazen_core::Error| e.to_string();
        let until = Instant::now() + LIMIT;
        self.demuxer.seek(at).map_err(err)?;
        self.decoder.flush();
        let frame = loop {
            if Instant::now() > until {
                return Err("too slow".into());
            }
            match self.demuxer.next_packet().map_err(err)? {
                Some(packet) if packet.stream == self.stream => {
                    self.decoder.send_packet(&packet).map_err(err)?;
                    if let Some(frame) = self.decoder.receive_frame().map_err(err)? {
                        break frame;
                    }
                }
                Some(_) => {}
                None => {
                    self.decoder.send_eof();
                    break self.decoder.receive_frame().map_err(err)?.ok_or("no frame")?;
                }
            }
        };
        small(frame)
    }
}

/// A decoded frame, small and blue first as GPUI keeps pictures.
fn small(frame: DecodedFrame) -> Result<Picture, String> {
    let (width, height, bgra) = match frame {
        DecodedFrame::Yuv(yuv) => {
            let mut bgra = Vec::new();
            alhazen_core::convert::frame_to_bgra(&yuv, &mut bgra).map_err(|e| e.to_string())?;
            (yuv.width, yuv.height, bgra)
        }
        DecodedFrame::Bgra { width, height, bgra, .. } => (width, height, bgra.to_vec()),
        _ => return Err("a frame kind not asked for".into()),
    };
    // The channels' order is the same going out as coming in.
    let picture = image::RgbaImage::from_raw(width, height, bgra).ok_or("a wrong size")?;
    let tall = (u64::from(height) * u64::from(WIDE) / u64::from(width.max(1))).max(1) as u32;
    let picture = image::imageops::thumbnail(&picture, WIDE, tall);
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_film_is_split_into_no_more_than_two_hundred_places() {
        let s = Duration::from_secs;
        assert_eq!(place(Duration::from_millis(5900), Some(s(60))), s(5), "a second each");
        assert_eq!(place(s(100), Some(s(7200))), s(72), "36 s each in two hours");
        assert_eq!(place(s(3), None), s(3));
    }
}
