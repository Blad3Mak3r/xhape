//! The monitors of the VJ screen: one stream of frames for each monitor panel the dock shows, and what is done with
//! each frame.
//!
//! The backend draws the pictures. When the GPU device is shared with the UI (see `xhape_app::video::share_gpu`) a
//! frame is a texture of it, shown with `Image::try_from` and never copied through the CPU; the texture is one of two
//! the backend alternates, so a frame is always another image than the one shown. When it is not shared, or the UI
//! cannot import a texture, a frame is packed RGBA pixels (the CPU path). A frame is answered once it is shown, so
//! the backend renders about one ahead and never a queue of them. A monitor whose panel is moved keeps its stream
//! (it is the panel's id that names it); one that is hidden, or set to show something else, stops.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Weak as ArcWeak};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, Model, Rgba8Pixel, SharedPixelBuffer, Weak};
use xhape_app::App;
use xhape_app::video::{FrameSource, MonitorFrame};
use xhape_app::vj_view::layout::Source;

use crate::{DockData, VjWindow, Words};

static NEXT_STREAM: AtomicU32 = AtomicU32::new(1);

/// The monitors of a window.
pub struct Monitors {
    app: Arc<App>,
    window: Weak<VjWindow>,
    /// Whether frames may be textures: the device is shared and the UI has not failed to import one.
    textured: Arc<AtomicBool>,
    /// The output is open, so the monitors may draw.
    ready: bool,
    /// The running streams, by the id of the monitor panel.
    streams: HashMap<String, (Source, Stream)>,
}

/// A stream of frames, stopped when it is dropped.
pub(crate) struct Stream {
    app: Arc<App>,
    id: u32,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.app.vj_frames_stop(self.id);
    }
}

/// What a frame is shown as: the path a monitor draws by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    /// A texture of the shared device.
    Texture,
    /// RGBA pixels from the CPU.
    Pixels,
}

/// The path the monitors take: the textures need the device shared with the compositor and a UI that has not failed to
/// import one; otherwise the pixels.
pub fn path(device_shared: bool, import_failed: bool) -> Path {
    if device_shared && !import_failed {
        Path::Texture
    } else {
        Path::Pixels
    }
}

fn frame_source(source: &Source) -> FrameSource {
    match source {
        Source::Composition => FrameSource::Composition,
        Source::Preview(clip) => FrameSource::Preview(clip.clone()),
        Source::Layer(id) => FrameSource::Layer(id.clone()),
        Source::Group(id) => FrameSource::Group(id.clone()),
        Source::Screen(id) => FrameSource::Screen(id.clone()),
    }
}

impl Monitors {
    pub fn new(app: Arc<App>, window: &VjWindow) -> Self {
        let textured = Arc::new(AtomicBool::new(
            path(xhape_app::video::gpu_shared(), false) == Path::Texture,
        ));
        Self {
            app,
            window: window.as_weak(),
            textured,
            ready: false,
            streams: HashMap::new(),
        }
    }

    /// Whether frames come as textures now.
    pub fn textured(&self) -> bool {
        self.textured.load(Ordering::Relaxed)
    }

    /// The output is open: the monitors may start.
    pub fn start(&mut self) {
        self.ready = true;
    }

    /// Makes the streams what `wanted` says: each monitor panel by its id, with what it draws (`None` for nothing).
    /// A stream that is not wanted, or whose source changed, stops and its picture is cleared; a new one starts.
    pub fn sync(&mut self, wanted: &[(String, Option<Source>)]) {
        if !self.ready {
            return;
        }
        let gone: Vec<String> = self
            .streams
            .iter()
            .filter(|(id, (source, _))| {
                !wanted
                    .iter()
                    .any(|(want, now)| want == *id && now.as_ref() == Some(source))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            self.streams.remove(&id);
            self.clear(&id);
        }
        for (id, source) in wanted {
            let Some(source) = source else {
                self.clear(id);
                continue;
            };
            if !self.streams.contains_key(id)
                && let Some(stream) = self.watch(source, id)
            {
                self.streams.insert(id.clone(), (source.clone(), stream));
            }
        }
    }

    /// Stops every monitor.
    pub fn stop(&mut self) {
        self.streams.clear();
    }

    /// Takes the picture and the rate out of the monitor `id`.
    fn clear(&self, id: &str) {
        if let Some(window) = self.window.upgrade() {
            update(&window, id, |view| {
                if view.picture.size().width == 0 && view.fps.is_empty() {
                    return false;
                }
                view.picture = Image::default();
                view.fps = "".into();
                true
            });
        }
    }

    fn watch(&self, source: &Source, panel: &str) -> Option<Stream> {
        let id = NEXT_STREAM.fetch_add(1, Ordering::Relaxed);
        let mut rate = Rate::new();
        let window = self.window.clone();
        let textured = Arc::clone(&self.textured);
        // Not the app itself: the stream thread must not keep the app alive.
        let app = Arc::downgrade(&self.app);
        let sent = Arc::clone(&self.textured);
        let panel = panel.to_owned();
        let started = self
            .app
            .vj_monitor_watch(id, frame_source(source), textured, move |frame| {
                let fps = rate.frame();
                let (window, app, textured, panel) = (
                    window.clone(),
                    app.clone(),
                    Arc::clone(&sent),
                    panel.clone(),
                );
                slint::invoke_from_event_loop(move || {
                    show(&window, &app, id, &panel, frame, fps, &textured)
                })
                .is_ok()
            });
        match started {
            Ok(()) => Some(Stream {
                app: Arc::clone(&self.app),
                id,
            }),
            Err(error) => {
                log::warn!("a VJ monitor did not start: {error}");
                None
            }
        }
    }
}

/// Follows the frames of `source` outside the dock: each one is given to `shown` on the UI thread, which has drawn it
/// once it returns. `textured` says whether frames may be textures, as for a monitor.
pub(crate) fn follow(
    app: &Arc<App>,
    source: FrameSource,
    textured: &Arc<AtomicBool>,
    shown: impl Fn(Image) + Send + Sync + 'static,
) -> Option<Stream> {
    let id = NEXT_STREAM.fetch_add(1, Ordering::Relaxed);
    let (weak, sent, shown) = (Arc::downgrade(app), Arc::clone(textured), Arc::new(shown));
    let started = app.vj_monitor_watch(id, source, Arc::clone(textured), move |frame| {
        let (weak, sent, shown) = (weak.clone(), Arc::clone(&sent), Arc::clone(&shown));
        slint::invoke_from_event_loop(move || {
            if let Some(image) = frame_image(frame, &sent) {
                shown(image);
            }
            if let Some(app) = weak.upgrade() {
                app.vj_frames_ready(id);
            }
        })
        .is_ok()
    });
    match started {
        Ok(()) => Some(Stream {
            app: Arc::clone(app),
            id,
        }),
        Err(error) => {
            log::warn!("a picture did not start: {error}");
            None
        }
    }
}

/// The picture of a frame; a texture the UI cannot import turns the stream to pixels, and this frame is lost.
fn frame_image(frame: MonitorFrame, textured: &AtomicBool) -> Option<Image> {
    match frame {
        MonitorFrame::Texture(frame) => match Image::try_from(frame.texture) {
            Ok(image) => Some(image),
            Err(error) => {
                // From here on the backend sends pixels.
                if textured.swap(false, Ordering::Relaxed) {
                    log::warn!("a monitor texture cannot be shown, using the CPU: {error}");
                }
                None
            }
        },
        MonitorFrame::Pixels(pixels) => Some(pixels_image(&pixels)),
    }
}

/// Changes the row of the monitor `id`, once, if `change` says it did.
fn update(window: &VjWindow, id: &str, change: impl FnOnce(&mut crate::MonitorView) -> bool) {
    let model = window.global::<DockData>().get_monitors();
    for at in 0..model.row_count() {
        if let Some(mut view) = model.row_data(at)
            && view.id == id
        {
            if change(&mut view) {
                model.set_row_data(at, view);
            }
            return;
        }
    }
}

/// Counts frames and says how many there were each second.
struct Rate {
    since: Instant,
    frames: u32,
}

impl Rate {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
        }
    }

    /// Counts one frame; the frames of the last second once it has passed.
    fn frame(&mut self) -> Option<u32> {
        self.frames += 1;
        let elapsed = self.since.elapsed();
        (elapsed >= Duration::from_secs(1)).then(|| {
            let fps = (f64::from(self.frames) / elapsed.as_secs_f64()).round() as u32;
            *self = Self::new();
            fps
        })
    }
}

/// Puts a frame in its monitor, on the UI thread, and answers it so that the next is drawn.
fn show(
    window: &Weak<VjWindow>,
    app: &ArcWeak<App>,
    id: u32,
    panel: &str,
    frame: MonitorFrame,
    fps: Option<u32>,
    textured: &AtomicBool,
) {
    if let Some(window) = window.upgrade() {
        let image = frame_image(frame, textured);
        let fps = fps.map(|fps| {
            window
                .global::<Words>()
                .invoke_label1("vj.monitor.fps".into(), fps.to_string().into())
        });
        // The picture and the rate are one write of the row.
        update(&window, panel, |view| {
            if image.is_none() && fps.is_none() {
                return false;
            }
            if let Some(image) = image {
                view.picture = image;
            }
            if let Some(fps) = fps {
                view.fps = fps;
            }
            true
        });
    }
    if let Some(app) = app.upgrade() {
        app.vj_frames_ready(id);
    }
}

/// The picture of packed pixels (the width and height as two little-endian u16, then RGBA); empty for none.
fn pixels_image(pixels: &[u8]) -> Image {
    let Some((head, rgba)) = pixels.split_first_chunk::<4>() else {
        return Image::default();
    };
    let width = u32::from(u16::from_le_bytes([head[0], head[1]]));
    let height = u32::from(u16::from_le_bytes([head[2], head[3]]));
    if width == 0 || height == 0 || rgba.len() != (width * height * 4) as usize {
        return Image::default();
    }
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        rgba, width, height,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textures_need_a_shared_device_and_an_import_that_works() {
        assert_eq!(path(true, false), Path::Texture);
        assert_eq!(path(false, false), Path::Pixels);
        assert_eq!(path(true, true), Path::Pixels);
        assert_eq!(path(false, true), Path::Pixels);
    }

    #[test]
    fn pixels_make_a_picture_of_their_size_and_a_wrong_one_makes_none() {
        let mut pixels = vec![2, 0, 1, 0];
        pixels.extend_from_slice(&[255; 8]);
        let image = pixels_image(&pixels);
        assert_eq!((image.size().width, image.size().height), (2, 1));
        assert_eq!(pixels_image(&pixels[..9]).size().width, 0);
        assert_eq!(pixels_image(&[]).size().width, 0);
    }

    #[test]
    fn the_rate_is_given_once_a_second() {
        let mut rate = Rate::new();
        assert_eq!(rate.frame(), None);
        rate.since -= Duration::from_secs(2);
        rate.frames = 119;
        assert_eq!(rate.frame(), Some(60));
        assert_eq!(rate.frame(), None);
    }
}
