//! What a window's draws cost, kept as plain counters the app crate reads and logs: this crate
//! never logs. The CPU times are taken with `Instant` on the drawing thread; the GPU time of a
//! frame comes from timestamp queries where the adapter has them, read a frame or more later
//! and never waited for.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

/// Why a screen could not open a decoder's texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportRefusal {
    /// The screen is not on DX12.
    NotDx12,
    /// The screen is not on Vulkan, or its driver does not open DMA-BUFs.
    NoDmaBuf,
    /// The driver does not read the layout of the DMA-BUF.
    OtherLayout,
    /// The driver refused the DMA-BUF.
    DmaBufRefused,
    /// The screen's adapter is not the texture's.
    OtherAdapter,
    /// The adapter lacks the texture format (NV12, or P010 with 16-bit normalised textures).
    MissingFormat,
    /// Opening the shared handle failed with this HRESULT.
    OpenFailed(i32),
}

impl std::fmt::Display for ImportRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotDx12 => f.write_str("the screen is not on DX12"),
            Self::NoDmaBuf => f.write_str("the screen's driver does not open DMA-BUFs"),
            Self::OtherLayout => f.write_str("the screen's GPU does not read the decoder's layout"),
            Self::DmaBufRefused => f.write_str("the screen's driver refused the DMA-BUF"),
            Self::OtherAdapter => {
                f.write_str("the screen's adapter is not the texture's (LUID mismatch)")
            }
            Self::MissingFormat => {
                f.write_str("the adapter lacks the NV12/P010 texture format feature")
            }
            Self::OpenFailed(code) => {
                write!(f, "opening the shared handle failed (HRESULT {code:#010x})")
            }
        }
    }
}

/// What [`crate::Screen::draw`] did since [`crate::Screen::take_stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawStats {
    /// Frames presented.
    pub frames: u32,
    /// Frames that drew at least one picture: one composition each.
    pub compositions: u32,
    /// Waiting for the display's next surface texture (the frame pacing, not work).
    pub acquire: Duration,
    /// Staging the frame: the uploads (included in `upload`), vertices and passes' inputs.
    pub stage: Duration,
    /// Putting the pictures in their textures, converting YUV ones.
    pub upload: Duration,
    /// Pictures written to a texture (not those already there).
    pub uploads: u32,
    /// Bytes handed to the GPU by those uploads.
    pub upload_bytes: u64,
    /// Pictures a GPU pass converted from YUV planes.
    pub yuv: u32,
    /// Pictures a GPU pass read straight from the decoder's texture, with no copy to memory.
    pub shared: u32,
    /// Pictures that stayed in the decoder's texture but this screen could not open, so they were
    /// copied to memory: another adapter or backend.
    pub shared_fallbacks: u32,
    /// Why the first of those could not be opened.
    pub shared_refusal: Option<ImportRefusal>,
    /// Recording the composition and presenting passes.
    pub encode: Duration,
    /// Finishing the encoder and submitting it.
    pub submit: Duration,
    /// Calls to `Queue::submit` (the frame's, and one for each YUV conversion).
    pub submits: u32,
    /// Handing the frame to the display.
    pub present: Duration,
    /// Draws that got no surface texture because the display did not give one in time.
    pub timeouts: u32,
    /// Draws that got none because the window is not on show (hidden, minimised, covered).
    pub occluded: u32,
    /// Draws that got none because the surface no longer fitted the window (it was configured again),
    /// or was invalid.
    pub outdated: u32,
    /// Draws that found the surface lost.
    pub lost: u32,
}

impl DrawStats {
    /// Adds what `other` counted.
    pub fn add(&mut self, other: &Self) {
        self.frames += other.frames;
        self.compositions += other.compositions;
        self.acquire += other.acquire;
        self.stage += other.stage;
        self.upload += other.upload;
        self.uploads += other.uploads;
        self.upload_bytes += other.upload_bytes;
        self.yuv += other.yuv;
        self.shared += other.shared;
        self.shared_fallbacks += other.shared_fallbacks;
        self.shared_refusal = self.shared_refusal.or(other.shared_refusal);
        self.encode += other.encode;
        self.submit += other.submit;
        self.submits += other.submits;
        self.present += other.present;
        self.timeouts += other.timeouts;
        self.occluded += other.occluded;
        self.outdated += other.outdated;
        self.lost += other.lost;
    }
}

const IDLE: u8 = 0;
const PENDING: u8 = 1;
const MAPPED: u8 = 2;
const FAILED: u8 = 3;

/// Times the whole frame's encoder on the GPU with two timestamps. One measurement is in flight
/// at a time: a frame that finds the last one unread is not timed.
pub(crate) struct GpuTimer {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    read: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// Nanoseconds a timestamp tick lasts.
    period: f32,
    /// Whether the frame being encoded is timed.
    active: bool,
}

impl GpuTimer {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("frame time"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(
                "frame time resolved",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            read: buffer(
                "frame time read",
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            state: Arc::new(AtomicU8::new(IDLE)),
            period: queue.get_timestamp_period(),
            active: false,
        }
    }

    /// The finished measurement, if the GPU has answered; never waits.
    pub(crate) fn harvest(&mut self, device: &wgpu::Device) -> Option<Duration> {
        if self.state.load(Ordering::Acquire) == PENDING {
            // Mapping finishes inside a poll, which is not allowed to wait here.
            let _ = device.poll(wgpu::PollType::Poll);
        }
        match self.state.load(Ordering::Acquire) {
            MAPPED => {
                let ticks = {
                    let view = self.read.slice(..).get_mapped_range().ok()?;
                    let tick = |at: usize| {
                        let mut bytes = [0; 8];
                        bytes.copy_from_slice(&view[at..at + 8]);
                        u64::from_ne_bytes(bytes)
                    };
                    tick(8).wrapping_sub(tick(0))
                };
                self.read.unmap();
                self.state.store(IDLE, Ordering::Release);
                Some(Duration::from_nanos(
                    (ticks as f64 * f64::from(self.period)) as u64,
                ))
            }
            FAILED => {
                self.state.store(IDLE, Ordering::Release);
                None
            }
            _ => None,
        }
    }

    /// Starts timing this frame's encoder, unless the last measurement is still out.
    pub(crate) fn begin(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.active = self.state.load(Ordering::Acquire) == IDLE;
        if self.active {
            encoder.write_timestamp(&self.queries, 0);
        }
    }

    /// Ends the timing, with the copy the CPU reads.
    pub(crate) fn end(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if self.active {
            encoder.write_timestamp(&self.queries, 1);
            encoder.resolve_query_set(&self.queries, 0..2, &self.resolved, 0);
            encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.read, 0, 16);
        }
    }

    /// Asks for the result once the encoder is submitted.
    pub(crate) fn submitted(&mut self) {
        if std::mem::take(&mut self.active) {
            self.state.store(PENDING, Ordering::Release);
            let state = Arc::clone(&self.state);
            self.read
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    state.store(
                        if result.is_ok() { MAPPED } else { FAILED },
                        Ordering::Release,
                    );
                });
        }
    }
}
