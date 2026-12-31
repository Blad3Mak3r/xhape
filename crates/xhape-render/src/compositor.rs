//! The composition drawn once for every screen that shows it: windows, screens sent to other
//! programs and the recording. The screens of one adapter share a device ([`Compositor`]), on which
//! one more screen, with no target of its own, draws each frame of the show the first time it is
//! asked for; the others draw that texture through their own quads and masks.
//!
//! The composition is drawn in the textures of the frame before, so whoever shows it holds the lock
//! from asking for it until its own passes are submitted: the queue then keeps the order. Nothing
//! waits for a display meanwhile (a window has its surface texture before it takes the lock).

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use crate::{Errors, GpuMemory, RenderError, Screen, SharedGpu};

/// Which frame of the show a draw is of (see [`Screen::show_frame`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameId {
    /// The state of the project it was made from: frames of two are never taken for one another.
    pub show: u64,
    /// Counts the frames made; a later one is higher.
    pub count: u64,
}

/// The device of the screens of one adapter, and the composition they show.
pub(crate) struct Compositor {
    pub(crate) gpu: SharedGpu,
    composer: Mutex<Composer>,
}

pub(crate) struct Composer {
    screen: Screen,
    /// The frame in its textures, and the size of its composition.
    drawn: Option<(FrameId, (u32, u32))>,
}

/// What the devices that screens share hold, all together (see [`crate::GpuMemory`]).
pub fn shared_memory() -> GpuMemory {
    // Taken out first: reporting a device takes its time, and an opening screen waits for the list.
    let open: Vec<_> = OPEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter_map(Weak::upgrade)
        .collect();
    open.iter()
        .filter_map(|compositor| compositor.gpu.memory())
        .fold(GpuMemory::default(), |all, one| GpuMemory {
            reserved: all.reserved + one.reserved,
            used: all.used + one.used,
        })
}

pub(crate) type Lock<'a> = MutexGuard<'a, Composer>;

/// The compositors in use; each lives as long as a screen of it.
static OPEN: Mutex<Vec<Weak<Compositor>>> = Mutex::new(Vec::new());

/// Whether the screens on `backend` share a device, those with a window when `windowed`.
///
/// Windows do only on DX12, where wgpu waits for a display holding nothing of the device. On
/// Vulkan a driver may wait inside the present, which holds the queue, and one display would pace
/// the others; OpenGL has one context, locked for each call.
pub(crate) fn shares(backend: wgpu::Backend, windowed: bool) -> bool {
    match backend {
        wgpu::Backend::Dx12 => true,
        wgpu::Backend::Gl => false,
        _ => !windowed,
    }
}

/// The instance of a screen that may share. A surface can only be asked about to an adapter of its
/// own instance (wgpu panics with another's), so on Windows, where windows share, there is one.
pub(crate) fn instance() -> wgpu::Instance {
    static WINDOWS: OnceLock<wgpu::Instance> = OnceLock::new();
    if cfg!(windows) {
        WINDOWS.get_or_init(crate::new_instance).clone()
    } else {
        crate::new_instance()
    }
}

/// The instance of a screen that draws on `window`.
pub(crate) fn instance_for(window: &Arc<dyn crate::Window>) -> wgpu::Instance {
    crate::gl_instance(window).unwrap_or_else(instance)
}

impl Compositor {
    /// The one in use on `adapter` that can draw on `surface`, or a new one, whose errors go to
    /// `errors`. One whose device was lost, or whose drawing panicked halfway, is not used again.
    pub(crate) fn open(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        surface: Option<&wgpu::Surface<'static>>,
        errors: Errors,
    ) -> Result<Arc<Self>, RenderError> {
        let info = adapter.get_info();
        // Held while a device is made, so that screens that start together share it.
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        open.retain(|compositor| compositor.strong_count() > 0);
        let found = open.iter().filter_map(Weak::upgrade).find(|compositor| {
            let gpu = &compositor.gpu;
            !gpu.lost.load(std::sync::atomic::Ordering::Relaxed)
                && !compositor.composer.is_poisoned()
                && gpu.adapter.get_info() == info
                && surface.is_none_or(|surface| gpu.adapter.is_surface_supported(surface))
        });
        if let Some(found) = found {
            return Ok(found);
        }
        let gpu = SharedGpu::on(instance, adapter, crate::memory::BLOCKS, errors)?;
        let compositor = Arc::new(Self {
            composer: Mutex::new(Composer {
                screen: Screen::on_gpu(&gpu)?,
                drawn: None,
            }),
            gpu,
        });
        open.push(Arc::downgrade(&compositor));
        Ok(compositor)
    }

    pub(crate) fn lock(&self) -> Lock<'_> {
        self.composer.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Composer {
    /// The screen with the frame `id` of a composition of `size`, or a later one of the same show;
    /// `draw` draws it when there is none.
    pub(crate) fn show(
        &mut self,
        id: FrameId,
        size: (u32, u32),
        draw: impl FnOnce(&mut Screen),
    ) -> &mut Screen {
        let there = self.drawn.is_some_and(|(drawn, of)| {
            of == size && drawn.show == id.show && drawn.count >= id.count
        });
        if !there {
            draw(&mut self.screen);
            self.drawn = Some((id, size));
        }
        &mut self.screen
    }
}

#[cfg(test)]
pub(crate) mod tests;
