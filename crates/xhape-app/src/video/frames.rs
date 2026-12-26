use super::output::{MonitorFrame, Scope, SharedVideoOutput, trace};
use crate::App;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// The pace of a monitor stream: one sixtieth of a second.
const FRAME_EVERY: Duration = Duration::from_micros(16_667);
/// How often a stream writes its timing summary to the log.
const REPORT_EVERY: Duration = Duration::from_secs(30);

/// One stream's timings over a window, written to the log as a single line.
struct StreamStats {
    since: Instant,
    frames: u32,
    bytes: usize,
    size: Option<(u16, u16)>,
    render: (Duration, Duration),
    ack: (Duration, Duration),
    trace: trace::MonitorTrace,
}

impl StreamStats {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            bytes: 0,
            size: None,
            render: (Duration::ZERO, Duration::ZERO),
            ack: (Duration::ZERO, Duration::ZERO),
            trace: Default::default(),
        }
    }

    /// Records one frame: its first four bytes and size, the render time and the
    /// send-to-acknowledgement time.
    fn add(&mut self, head: Option<[u8; 4]>, len: usize, render: Duration, ack: Duration) {
        self.frames += 1;
        self.bytes += len;
        if let Some([w0, w1, h0, h1]) = head {
            self.size = Some((u16::from_le_bytes([w0, w1]), u16::from_le_bytes([h0, h1])));
        }
        self.render = (self.render.0 + render, self.render.1.max(render));
        self.ack = (self.ack.0 + ack, self.ack.1.max(ack));
        let trace = trace::take();
        self.trace.lock_wait += trace.lock_wait;
        self.trace.readback += trace.readback;
        self.trace.cached += trace.cached;
        self.trace.gpu += trace.gpu;
        self.trace.cpu += trace.cpu;
        self.trace.shared += trace.shared;
        self.trace.copied += trace.copied;
    }

    /// The summary line, or `None` when no frame was sent.
    fn line(&self, name: &str, elapsed: Duration) -> Option<String> {
        if self.frames == 0 {
            return None;
        }
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let frames = f64::from(self.frames);
        let secs = elapsed.as_secs_f64().max(f64::EPSILON);
        let (width, height) = self.size.unwrap_or_default();
        Some(format!(
            "VJ monitor {name}: {:.1} fps over {:.0} s, frame {width}x{height} {} KB; \
             render avg {:.1} ms max {:.1} ms (lock wait avg {:.1} ms, gpu draw+readback avg {:.1} ms), \
             ipc+paint avg {:.1} ms max {:.1} ms; frames gpu {} cpu {} cached {}; \
             decoded pictures shared {}, copied {}",
            frames / secs,
            secs,
            self.bytes / self.frames as usize / 1000,
            ms(self.render.0) / frames,
            ms(self.render.1),
            ms(self.trace.lock_wait) / frames,
            ms(self.trace.readback) / frames,
            ms(self.ack.0) / frames,
            ms(self.ack.1),
            self.trace.gpu,
            self.trace.cpu,
            self.trace.cached,
            self.trace.shared,
            self.trace.copied,
        ))
    }

    /// Writes the line and starts a new window.
    fn report(&mut self, name: &str) {
        if let Some(line) = self.line(name, self.since.elapsed()) {
            log::info!("{line}");
        }
        *self = Self::new();
    }
}

/// What a stream sends the canvas: a picture, or none when it could not be drawn.
trait StreamFrame {
    fn empty() -> Self;
    /// The first four bytes (the size as two little-endian u16) and the length of the picture.
    fn head(&self) -> (Option<[u8; 4]>, usize);
}

impl StreamFrame for Vec<u8> {
    fn empty() -> Self {
        Vec::new()
    }

    fn head(&self) -> (Option<[u8; 4]>, usize) {
        (self.first_chunk::<4>().copied(), self.len())
    }
}

impl StreamFrame for MonitorFrame {
    fn empty() -> Self {
        Self::Pixels(Vec::new())
    }

    fn head(&self) -> (Option<[u8; 4]>, usize) {
        match self {
            Self::Pixels(pixels) => pixels.head(),
            Self::Texture(frame) => {
                let (w, h) = (frame.texture.width() as u16, frame.texture.height() as u16);
                let (w, h) = (w.to_le_bytes(), h.to_le_bytes());
                (Some([w[0], w[1], h[0], h[1]]), 0)
            }
        }
    }
}

#[derive(Default)]
pub struct FrameStreams(Arc<Mutex<HashMap<u32, SyncSender<()>>>>);

/// The subject of a monitor, before it is converted to a small RGBA frame.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "camelCase")]
pub enum FrameSource {
    Composition,
    Mapping,
    Layer(String),
    Group(String),
    Preview(String),
    Screen(String),
    /// The composition with the test cards of this screen over it.
    Input(String),
    /// The LEDs of the slices of this screen, clear around them.
    Leds(String),
}

impl FrameSource {
    /// The monitor's frame: a texture of the shared device when `textured` and the subject is one
    /// the GPU draws into one, else the packed pixels.
    fn frame(&self, app: &App, textured: bool) -> std::result::Result<MonitorFrame, String> {
        let output = app.video_output();
        match self {
            Self::Composition => Ok(output
                .composition_frame(app, textured)?
                .unwrap_or(MonitorFrame::Pixels(Vec::new()))),
            Self::Layer(id) => output.scoped_frame(app, &Scope::Layer(id.clone()), textured),
            Self::Group(id) => output.scoped_frame(app, &Scope::Group(id.clone()), textured),
            Self::Preview(clip) => output.preview_frame(app, Some(clip), textured),
            Self::Mapping | Self::Screen(_) | Self::Input(_) | Self::Leds(_) => {
                self.picture(app).map(MonitorFrame::Pixels)
            }
        }
    }

    fn picture(&self, app: &App) -> std::result::Result<Vec<u8>, String> {
        let output = app.video_output();
        match self {
            Self::Composition => Ok(output.composition(app)?.unwrap_or_default()),
            Self::Mapping => Ok(output.mapping_composition(app)?.unwrap_or_default()),
            Self::Layer(id) => output.scoped(app, &Scope::Layer(id.clone())),
            Self::Group(id) => output.scoped(app, &Scope::Group(id.clone())),
            Self::Preview(clip) => output.preview(app, Some(clip)),
            Self::Screen(id) => output.screen_frame(app, id),
            Self::Input(id) => output.input_frame(app, id),
            Self::Leds(id) => Ok(super::pixels::leds(app, id)),
        }
    }
}

impl App {
    /// Sends one binary picture at a time to `send`, with the canvas acknowledging each (see
    /// [`Self::vj_frames_ready`]) before it renders again, until [`Self::vj_frames_stop`] or `send`
    /// answers `false`. The stream is named by `id`.
    pub fn vj_frames_watch(
        self: &Arc<Self>,
        id: u32,
        source: FrameSource,
        send: impl FnMut(Vec<u8>) -> bool + Send + 'static,
    ) -> std::result::Result<(), String> {
        self.frames_stream(
            id,
            format!("{source:?}"),
            move |app| source.picture(app),
            send,
        )
    }

    /// [`Self::vj_frames_watch`] for a front end that shares the GPU device (see
    /// [`share_gpu`](super::share_gpu)): while `textured` holds, the frames of the subjects the
    /// GPU draws are textures of that device, drawn with no copy through the CPU, and the others
    /// are packed pixels. A front end that cannot import a texture clears `textured` and the next
    /// frames are pixels. The textures are used in turn, so answer each frame with
    /// [`Self::vj_frames_ready`] once it is shown.
    pub fn vj_monitor_watch(
        self: &Arc<Self>,
        id: u32,
        source: FrameSource,
        textured: Arc<AtomicBool>,
        send: impl FnMut(MonitorFrame) -> bool + Send + 'static,
    ) -> std::result::Result<(), String> {
        let name = format!("{source:?}");
        self.frames_stream(
            id,
            name,
            move |app| source.frame(app, textured.load(Ordering::Relaxed)),
            send,
        )
    }

    fn frames_stream<F: StreamFrame + Send + 'static>(
        self: &Arc<Self>,
        id: u32,
        name: String,
        mut make: impl FnMut(&App) -> std::result::Result<F, String> + Send + 'static,
        mut send: impl FnMut(F) -> bool + Send + 'static,
    ) -> std::result::Result<(), String> {
        let app = Arc::clone(self);
        let streams = Arc::clone(&self.frame_streams.0);
        let (ready, canvas) = sync_channel(1);
        streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, ready);
        let active = Arc::clone(&streams);
        let worker_app = Arc::clone(&app);
        let worker = thread::Builder::new()
            .name("xhape-vj-monitor".into())
            .spawn(move || {
                let mut failed = false;
                let mut stats = StreamStats::new();
                while active
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .contains_key(&id)
                {
                    let started = Instant::now();
                    let bytes = match make(&worker_app) {
                        Ok(bytes) => {
                            if std::mem::take(&mut failed) {
                                log::info!("VJ monitor {name}: frame rendering recovered");
                            }
                            bytes
                        }
                        Err(error) => {
                            if !failed {
                                log::warn!("VJ monitor {name}: frame rendering failed: {error}");
                                failed = true;
                            }
                            F::empty()
                        }
                    };
                    let rendered = started.elapsed();
                    let sent = Instant::now();
                    let (head, len) = bytes.head();
                    // However long the window takes (it can stall for seconds while it opens): the stream is
                    // only over when it is stopped, which drops the other end.
                    if !send(bytes) || canvas.recv().is_err() {
                        break;
                    }
                    stats.add(head, len, rendered, sent.elapsed());
                    if stats.since.elapsed() >= REPORT_EVERY {
                        stats.report(&name);
                    }
                    thread::sleep(FRAME_EVERY.saturating_sub(started.elapsed()));
                }
                stats.report(&name);
                finish(&active, worker_app.video_output(), id);
            });
        if let Err(error) = worker {
            finish(&streams, app.video_output(), id);
            return Err(error.to_string());
        }
        Ok(())
    }

    /// The canvas has drawn the last picture of the stream `id` and wants the next.
    pub fn vj_frames_ready(&self, id: u32) {
        if let Some(stream) = self
            .frame_streams
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
        {
            let _ = stream.try_send(());
        }
    }

    pub fn vj_frames_stop(&self, id: u32) {
        self.frame_streams
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
}

fn finish(streams: &Mutex<HashMap<u32, SyncSender<()>>>, output: &SharedVideoOutput, id: u32) {
    let mut streams = streams.lock().unwrap_or_else(PoisonError::into_inner);
    streams.remove(&id);
    if streams.is_empty() {
        output.release_monitor_gpu();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::TryRecvError;

    #[test]
    fn stats_should_format_averages_and_maxima() {
        let mut stats = StreamStats::new();
        let ms = Duration::from_millis;
        let head = Some([0xE0, 0x01, 0x0E, 0x01]);
        stats.add(head, 518_400, ms(2), ms(4));
        stats.add(head, 518_400, ms(6), ms(8));
        let line = stats.line("Composition", Duration::from_secs(1)).unwrap();
        assert_eq!(
            line,
            "VJ monitor Composition: 2.0 fps over 1 s, frame 480x270 518 KB; \
             render avg 4.0 ms max 6.0 ms (lock wait avg 0.0 ms, gpu draw+readback avg 0.0 ms), \
             ipc+paint avg 6.0 ms max 8.0 ms; frames gpu 0 cpu 0 cached 0; \
             decoded pictures shared 0, copied 0"
        );
        assert!(
            StreamStats::new()
                .line("x", Duration::from_secs(1))
                .is_none()
        );
    }

    #[test]
    fn ending_a_stream_should_disconnect_its_credit_receiver() {
        let streams = FrameStreams::default();
        let (ready, canvas) = sync_channel(1);
        streams.0.lock().unwrap().insert(7, ready);
        let output = SharedVideoOutput::default();
        finish(&streams.0, &output, 7);
        assert_eq!(canvas.try_recv(), Err(TryRecvError::Disconnected));
        assert!(streams.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_stream_should_go_on_after_a_window_that_was_slow_to_show_a_frame() {
        let (_dir, app) = crate::testing::vj_app();
        let (sent, frames) = std::sync::mpsc::channel();
        app.frames_stream(
            7,
            "slow".into(),
            |_| Ok(Vec::new()),
            move |_| sent.send(()).is_ok(),
        )
        .unwrap();
        let wait = Duration::from_secs(20);
        frames.recv_timeout(wait).unwrap();
        thread::sleep(Duration::from_millis(2500));
        app.vj_frames_ready(7);
        frames.recv_timeout(wait).unwrap();
        // Stopping ends the thread, though its last frame was never answered.
        app.vj_frames_stop(7);
        assert_eq!(
            frames.recv_timeout(wait),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }
}
