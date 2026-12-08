//! The two monitors of the VJ screen (composition and preview): their frame streams and what is done with each frame.
//!
//! The backend draws the pictures. When the GPU device is shared with the UI (see `xhape_app::video::share_gpu`) a
//! frame is a texture of it, shown with `Image::try_from` and never copied through the CPU; the texture is one of two
//! the backend alternates, so a frame is always another image than the one shown. When it is not shared, or the UI
//! cannot import a texture, a frame is packed RGBA pixels (the CPU path). A frame is answered once it is shown, so
//! the backend renders about one ahead and never a queue of them.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Weak as ArcWeak};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, Weak};
use xhape_app::App;
use xhape_app::video::{FrameSource, MonitorFrame};

use crate::{VjWindow, Words};

static NEXT_STREAM: AtomicU32 = AtomicU32::new(1);

/// The monitors of a window.
pub struct Monitors {
    app: Arc<App>,
    window: Weak<VjWindow>,
    /// Whether frames may be textures: the device is shared and the UI has not failed to import one.
    textured: Arc<AtomicBool>,
    composition: Option<Stream>,
    preview: Option<(String, Stream)>,
}

/// A stream of frames, stopped when it is dropped.
struct Stream {
    app: Arc<App>,
    id: u32,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.app.vj_frames_stop(self.id);
    }
}

#[derive(Clone, Copy)]
enum Which {
    Composition,
    Preview,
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

impl Monitors {
    pub fn new(app: Arc<App>, window: &VjWindow) -> Self {
        let textured = Arc::new(AtomicBool::new(
            path(xhape_app::video::gpu_shared(), false) == Path::Texture,
        ));
        Self {
            app,
            window: window.as_weak(),
            textured,
            composition: None,
            preview: None,
        }
    }

    /// Whether frames come as textures now.
    pub fn textured(&self) -> bool {
        self.textured.load(Ordering::Relaxed)
    }

    /// Starts the composition monitor, if it is not running.
    pub fn start(&mut self) {
        if self.composition.is_none() {
            self.composition = self.watch(FrameSource::Composition, Which::Composition);
        }
    }

    /// The preview monitor follows `clip`: it starts for a clip, changes with it and stops without one.
    pub fn preview(&mut self, clip: Option<&str>) {
        if self.composition.is_none() {
            return;
        }
        if self.preview.as_ref().map(|(id, _)| id.as_str()) == clip {
            return;
        }
        self.preview = None;
        match clip {
            Some(clip) => {
                let stream = self.watch(FrameSource::Preview(clip.to_owned()), Which::Preview);
                self.preview = stream.map(|stream| (clip.to_owned(), stream));
            }
            None => {
                if let Some(window) = self.window.upgrade() {
                    window.set_preview_image(Image::default());
                    window.set_preview_fps("".into());
                }
            }
        }
    }

    /// Stops both monitors.
    pub fn stop(&mut self) {
        self.composition = None;
        self.preview = None;
    }

    fn watch(&self, source: FrameSource, which: Which) -> Option<Stream> {
        let id = NEXT_STREAM.fetch_add(1, Ordering::Relaxed);
        let mut rate = Rate::new();
        let window = self.window.clone();
        let textured = Arc::clone(&self.textured);
        // Not the app itself: the stream thread must not keep the app alive.
        let app = Arc::downgrade(&self.app);
        let sent = Arc::clone(&self.textured);
        let started = self
            .app
            .vj_monitor_watch(id, source, textured, move |frame| {
                let fps = rate.frame();
                let (window, app, textured) = (window.clone(), app.clone(), Arc::clone(&sent));
                slint::invoke_from_event_loop(move || {
                    show(&window, &app, id, which, frame, fps, &textured)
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
    which: Which,
    frame: MonitorFrame,
    fps: Option<u32>,
    textured: &AtomicBool,
) {
    if let Some(window) = window.upgrade() {
        let image = match frame {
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
        };
        if let Some(image) = image {
            match which {
                Which::Composition => window.set_composition_image(image),
                Which::Preview => window.set_preview_image(image),
            }
        }
        if let Some(fps) = fps {
            let text = window
                .global::<Words>()
                .invoke_label1("vj.monitor.fps".into(), fps.to_string().into());
            match which {
                Which::Composition => window.set_composition_fps(text),
                Which::Preview => window.set_preview_fps(text),
            }
        }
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
