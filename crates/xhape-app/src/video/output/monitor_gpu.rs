use super::*;
use xhape_render::{Captured, Item, Post, SharedGpu};

/// The device the front end renders its own windows with, when it shares it: the monitors then
/// draw into textures of it that the front end shows with no copy through the CPU.
static SHARED: OnceLock<SharedGpu> = OnceLock::new();

/// Hands the monitors the GPU device the front end renders with. Call it once, before the first
/// monitor is drawn; it is ignored the second time.
pub fn share_gpu(gpu: SharedGpu) {
    let _ = SHARED.set(gpu);
}

/// What the device shared with the front end holds.
pub(super) fn shared_gpu_memory() -> Option<xhape_render::GpuMemory> {
    SHARED.get()?.memory()
}

/// Whether the monitors can draw into textures of the front end's device.
pub fn gpu_shared() -> bool {
    SHARED.get().is_some_and(SharedGpu::can_share_pictures)
}

pub(crate) fn shared_picture_gpu() -> Option<&'static SharedGpu> {
    SHARED.get().filter(|gpu| gpu.can_share_pictures())
}

/// A monitor's picture drawn into a texture of the shared device: the front end imports it as an
/// image, and it is not written to again until the front end has had its turn (see [`Ring`]).
#[derive(Clone)]
pub struct MonitorTexture {
    pub texture: xhape_render::wgpu::Texture,
}

/// What a monitor's frame is made of.
pub enum MonitorFrame {
    /// A texture of the shared device, drawn by the GPU.
    Texture(MonitorTexture),
    /// The width and height as two little-endian u16 and the RGBA pixels (empty for no picture).
    Pixels(Vec<u8>),
}

impl MonitorFrame {
    /// The packed pixels of a frame that is not a texture.
    pub(crate) fn pixels(self) -> Vec<u8> {
        match self {
            Self::Pixels(pixels) => pixels,
            Self::Texture(_) => Vec::new(),
        }
    }
}

/// The textures of one monitor, used in turn: a frame is drawn into the one the front end is not
/// showing. The front end answers each frame before the next is asked for, so two are enough.
struct Ring {
    textures: [xhape_render::wgpu::Texture; 2],
    next: usize,
}

impl Ring {
    fn new(gpu: &SharedGpu, size: (u32, u32)) -> Self {
        Self {
            textures: [
                xhape_render::monitor_texture(&gpu.device, size),
                xhape_render::monitor_texture(&gpu.device, size),
            ],
            next: 0,
        }
    }

    fn is(&self, (width, height): (u32, u32)) -> bool {
        self.textures[0].width() == width && self.textures[0].height() == height
    }

    /// The texture to draw the next frame into.
    fn take(&mut self) -> &xhape_render::wgpu::Texture {
        let at = self.next;
        self.next = 1 - self.next;
        &self.textures[at]
    }
}

/// How long the first readback of a screen may take: it includes making the shaders and pipelines.
const FIRST_READBACK: Duration = Duration::from_secs(5);
/// How long any later readback may take before the GPU is given up for a while.
const READBACK: Duration = Duration::from_secs(1);
/// How long the CPU draws after the first fallback before the GPU is tried again.
const RETRY_AFTER: Duration = Duration::from_secs(10);
/// The longest the CPU draws before the GPU is tried again; each fallback in a row doubles the wait.
const RETRY_MAX: Duration = Duration::from_secs(300);

/// When a monitor that fell back to the CPU may try the GPU again.
#[derive(Default)]
struct Cooldown {
    /// The failures since the GPU last worked.
    failures: u32,
    until: Option<Instant>,
}

impl Cooldown {
    /// The GPU failed at `now`: wait [`RETRY_AFTER`], doubled for each failure before, at most
    /// [`RETRY_MAX`].
    fn fail(&mut self, now: Instant) {
        let wait = RETRY_AFTER
            .saturating_mul(1u32.checked_shl(self.failures).unwrap_or(u32::MAX))
            .min(RETRY_MAX);
        self.until = Some(now + wait);
        self.failures = self.failures.saturating_add(1);
    }

    /// Whether the GPU is not waiting out a failure at `now`.
    fn ready(&self, now: Instant) -> bool {
        self.until.is_none_or(|until| now >= until)
    }

    /// The GPU delivered a picture: forget the failures; `true` when it had failed before.
    fn worked(&mut self) -> bool {
        let retried = self.failures > 0;
        *self = Self::default();
        retried
    }
}

/// The editor submits a small render and uses the latest completed readback without waiting.
/// A snapshot waits for its own full-resolution readback.
/// A GPU that fails or is too slow falls back to the CPU for a while (see [`Cooldown`]).
#[derive(Default)]
pub(super) struct MonitorGpu {
    screen: Option<Screen>,
    cooldown: Cooldown,
    /// Whether this screen has delivered a picture; the first readback is allowed longer.
    warmed: bool,
    /// A picture this screen could not open from the decoder's texture was logged.
    refusal_noted: bool,
    tag: u64,
    pending: Vec<(u64, String)>,
    ready: HashMap<String, Captured>,
    progress: Option<Instant>,
    /// The textures drawn into, by what the monitor shows.
    rings: HashMap<String, Ring>,
}

impl MonitorGpu {
    /// Drop old replies when the grid changes, while retaining textures and feedback history.
    pub(super) fn invalidate(&mut self) {
        self.pending.clear();
        self.ready.clear();
        self.progress = None;
    }

    pub(super) fn forget_history(&mut self) {
        if let Some(screen) = &mut self.screen {
            screen.forget_capture_history();
        }
    }

    pub(super) fn draw(
        &mut self,
        key: &str,
        items: &[Item<'_>],
        size: (u32, u32),
        post: &Post,
        wait: bool,
    ) -> Option<Vec<u8>> {
        if !self.cooldown.ready(Instant::now()) {
            return None;
        }
        self.open_screen()?;
        let screen = self.screen.as_mut()?;
        self.tag += 1;
        self.pending.push((self.tag, key.to_owned()));
        let reading = Instant::now();
        let mut frames = screen.capture(items, size, post, self.tag);
        if wait {
            frames.extend(screen.capture_finish());
        }
        super::trace::read_back(reading.elapsed());
        let stats = screen.take_stats();
        super::trace::shared(stats.shared, stats.shared_fallbacks);
        if let Some(reason) = stats.shared_refusal
            && !std::mem::replace(&mut self.refusal_noted, true)
        {
            log::warn!(
                "VJ monitor: a D3D12 picture could not be opened by this screen and was copied to memory: {reason}"
            );
        }
        for frame in frames {
            if let Some((_, scope)) = self.pending.iter().find(|(tag, _)| *tag == frame.tag)
                && self
                    .ready
                    .get(scope)
                    .is_none_or(|previous| previous.tag < frame.tag)
            {
                self.ready.insert(scope.clone(), frame);
                self.progress = Some(Instant::now());
                self.warmed = true;
            }
        }
        self.pending.retain(|(tag, _)| screen.capture_pending(*tag));
        let progress = self.progress.get_or_insert_with(Instant::now);
        let error = screen
            .errors()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(error) = error {
            self.fallback(error);
            return None;
        }
        let allowed = if self.warmed {
            READBACK
        } else {
            FIRST_READBACK
        };
        if progress.elapsed() >= allowed {
            self.fallback("GPU readback timed out");
            return None;
        }
        let frame = self.ready.get(key)?;
        let picture = ((frame.width, frame.height) == size && (!wait || frame.tag == self.tag))
            .then(|| pack_picture(size, &frame.rgba))?;
        if self.cooldown.worked() {
            log::info!("VJ monitor: the GPU works again");
        }
        static ANNOUNCED: std::sync::Once = std::sync::Once::new();
        ANNOUNCED.call_once(|| log::info!("VJ monitor: drawing on the GPU"));
        Some(picture)
    }

    /// Makes the screen when there is none, and makes it again when its device was lost; `None`
    /// when it cannot be had (the monitor then draws on the CPU for a while).
    fn open_screen(&mut self) -> Option<()> {
        if let Some(screen) = &mut self.screen
            && screen.device_lost()
        {
            // A screen on the shared device cannot make a device of its own: its textures would
            // not be the front end's.
            if SHARED.get().is_some() || screen.recover().is_err() {
                self.screen = None;
            }
        }
        if self.screen.is_none() {
            let creating = Instant::now();
            match SHARED.get().map_or_else(Screen::offscreen, Screen::on_gpu) {
                Ok(screen) => {
                    let adapter = screen.adapter();
                    log::info!(
                        "VJ monitor: GPU ready in {} ms on {} ({}){}",
                        creating.elapsed().as_millis(),
                        adapter.backend,
                        adapter.name,
                        super::window::compiler_note(&adapter.backend)
                    );
                    self.screen = Some(screen);
                }
                Err(error) => {
                    self.fallback(error);
                    return None;
                }
            }
        }
        Some(())
    }

    /// Draws `items` into the next texture of the monitor `key`, `size` pixels, on the shared
    /// device and without waiting for the GPU. `None` when the device is not shared or the GPU
    /// failed, so the caller draws the picture on the CPU.
    pub(super) fn draw_texture(
        &mut self,
        key: &str,
        items: &[Item<'_>],
        size: (u32, u32),
        post: &Post,
    ) -> Option<MonitorTexture> {
        let gpu = SHARED.get().filter(|gpu| gpu.can_share_pictures())?;
        if !self.cooldown.ready(Instant::now()) {
            return None;
        }
        self.open_screen()?;
        let ring = match self.rings.get_mut(key) {
            Some(ring) if ring.is(size) => ring,
            _ => self
                .rings
                .entry(key.to_owned())
                .insert_entry(Ring::new(gpu, size))
                .into_mut(),
        };
        let texture = ring.take().clone();
        let screen = self.screen.as_mut()?;
        let drawing = Instant::now();
        let drawn = screen.render_to(items, size, post, &texture);
        super::trace::read_back(drawing.elapsed());
        let stats = screen.take_stats();
        super::trace::shared(stats.shared, stats.shared_fallbacks);
        let error = screen
            .errors()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(error) = error {
            self.fallback(error);
            return None;
        }
        if !drawn {
            return None;
        }
        if self.cooldown.worked() {
            log::info!("VJ monitor: the GPU works again");
        }
        static ANNOUNCED: std::sync::Once = std::sync::Once::new();
        ANNOUNCED.call_once(|| log::info!("VJ monitor: drawing into shared textures"));
        Some(MonitorTexture { texture })
    }

    fn fallback(&mut self, error: impl std::fmt::Display) {
        log::warn!("VJ monitor: falling back to CPU: {error}");
        let mut cooldown = std::mem::take(&mut self.cooldown);
        cooldown.fail(Instant::now());
        *self = Self {
            cooldown,
            ..Self::default()
        };
    }
}

pub(super) fn pack_picture((width, height): (u32, u32), rgba: &[u8]) -> Vec<u8> {
    let mut picture = Vec::with_capacity(4 + rgba.len());
    picture.extend_from_slice(&(width as u16).to_le_bytes());
    picture.extend_from_slice(&(height as u16).to_le_bytes());
    picture.extend_from_slice(rgba);
    picture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_shared_device_a_monitor_draws_no_texture_and_the_caller_falls_back_to_pixels() {
        assert!(!gpu_shared());
        let mut gpu = MonitorGpu::default();
        assert!(
            gpu.draw_texture("", &[], (480, 270), &Post::default())
                .is_none()
        );
        assert!(MonitorFrame::Pixels(vec![1, 2]).pixels() == [1, 2]);
    }

    #[test]
    fn a_failed_gpu_is_tried_again_after_a_growing_wait() {
        let start = Instant::now();
        let mut cooldown = Cooldown::default();
        assert!(cooldown.ready(start));
        cooldown.fail(start);
        assert!(!cooldown.ready(start + RETRY_AFTER - Duration::from_millis(1)));
        assert!(cooldown.ready(start + RETRY_AFTER));
        cooldown.fail(start);
        assert!(!cooldown.ready(start + RETRY_AFTER));
        assert!(cooldown.ready(start + RETRY_AFTER * 2));
        for _ in 0..40 {
            cooldown.fail(start);
        }
        assert!(cooldown.ready(start + RETRY_MAX));
        assert!(!cooldown.ready(start + RETRY_MAX - Duration::from_millis(1)));
    }

    #[test]
    fn a_gpu_that_works_forgets_its_failures() {
        let start = Instant::now();
        let mut cooldown = Cooldown::default();
        assert!(!cooldown.worked());
        cooldown.fail(start);
        assert!(cooldown.worked());
        assert!(cooldown.ready(start));
        assert!(!cooldown.worked());
    }
}
