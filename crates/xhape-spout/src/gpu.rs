//! The Direct3D 11 side: a device, the pictures it copies inside the GPU into textures a Direct3D 12
//! screen opens, and the ones it copies to memory.
//!
//! Spout has one texture for each sender, which is written again for every picture, so it is only
//! touched while its mutex is held: a picture is copied out of it (or into it) and kept elsewhere.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::{HANDLE, HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice,
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter,
    IDXGIDevice2, IDXGIFactory4, IDXGIResource1,
};
use windows::Win32::System::Threading::CreateEventA;
use windows::core::{Interface, PCWSTR};
use xhape_core::{SharedFormat, SharedPicture, SharedTarget};

use super::Owned;
use crate::locked;
use crate::protocol::Layout;

/// Most textures a received source keeps its pictures in: the screens hold on to the last few.
const MOST_PICTURES: usize = 12;
/// How long the GPU may take to copy a picture.
const COPY_MS: u32 = 1000;
/// How many textures a screen is drawn into in turn.
const TARGETS: usize = 3;

/// Tells the textures apart from each other and, by the high bit, from a decoder's.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1 << 63);

/// A device and what it is asked to do, by one thread at a time.
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: Mutex<ID3D11DeviceContext>,
    /// Set by the GPU when it reaches [`Self::finish`].
    reached: Owned,
    luid: u64,
}

// SAFETY: a device is free threaded, its context is only used under the mutex, and the event
// belongs to the process.
unsafe impl Send for Gpu {}
// SAFETY: as above.
unsafe impl Sync for Gpu {}

impl Gpu {
    /// A device on `adapter`, or on the system's first GPU, or drawn by software without one.
    pub fn new(adapter: Option<&IDXGIAdapter>) -> Option<Self> {
        let made = match adapter {
            Some(adapter) => create(Some(adapter)),
            None => create(None).or_else(|| {
                // SAFETY: the calls have no requirements.
                let software: IDXGIAdapter = unsafe {
                    let factory: IDXGIFactory4 = CreateDXGIFactory1().ok()?;
                    factory.EnumWarpAdapter().ok()?
                };
                create(Some(&software))
            }),
        };
        let (device, context) = made?;
        // SAFETY: the device is alive; the event has no name and is reset by who waits for it.
        let (luid, reached) = unsafe {
            let adapter = device.cast::<IDXGIDevice2>().ok()?.GetAdapter().ok()?;
            let luid = adapter.GetDesc().ok()?.AdapterLuid;
            (luid, CreateEventA(None, false, false, None).ok()?)
        };
        Some(Self {
            device,
            context: Mutex::new(context),
            reached: Owned(reached),
            luid: (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart),
        })
    }

    /// A device on the adapter that [`Self::luid`] says as `luid`.
    pub fn on(luid: u64) -> Option<Self> {
        let luid = LUID {
            LowPart: luid as u32,
            HighPart: (luid >> 32) as i32,
        };
        // SAFETY: the calls have no requirements.
        let adapter: IDXGIAdapter = unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory1().ok()?;
            factory.EnumAdapterByLuid(luid).ok()?
        };
        Self::new(Some(&adapter))
    }

    /// The adapter it is on, as [`SharedPicture::adapter_luid`] says it.
    pub fn luid(&self) -> u64 {
        self.luid
    }

    pub fn lost(&self) -> bool {
        // SAFETY: the device is alive.
        unsafe { self.device.GetDeviceRemovedReason() }.is_err()
    }

    /// Waits until the GPU did what it was asked through the context, which the caller holds; `false`
    /// when it did not in time, and the device is then not to be used again.
    fn finish(&self) -> bool {
        let Ok(device) = self.device.cast::<IDXGIDevice2>() else {
            return false;
        };
        // SAFETY: the event is open for as long as the device.
        unsafe { device.EnqueueSetEvent(self.reached.0) }.is_ok() && self.reached.wait(COPY_MS)
    }

    pub fn texture(&self, desc: &D3D11_TEXTURE2D_DESC) -> Option<ID3D11Texture2D> {
        let mut texture = None;
        // SAFETY: the description and the place for the answer outlive the call.
        unsafe {
            self.device
                .CreateTexture2D(desc, None, Some(&mut texture))
                .ok()?;
        }
        texture
    }
}

fn create(adapter: Option<&IDXGIAdapter>) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    let kind = match adapter {
        Some(_) => D3D_DRIVER_TYPE_UNKNOWN,
        None => D3D_DRIVER_TYPE_HARDWARE,
    };
    let (mut device, mut context) = (None, None);
    // SAFETY: the places for the answers outlive the call.
    unsafe {
        D3D11CreateDevice(
            adapter,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .ok()?;
    Some((device?, context?))
}

/// The description of a texture the GPU draws into and reads.
pub fn drawable(
    (width, height): (u32, u32),
    format: DXGI_FORMAT,
    shared: u32,
) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: shared,
    }
}

/// A texture a Direct3D 12 device opens by its handle.
struct Slot {
    texture: ID3D11Texture2D,
    handle: Owned,
    key: u64,
}

// SAFETY: a texture is free threaded, and the handle belongs to the process.
unsafe impl Send for Slot {}
// SAFETY: as above.
unsafe impl Sync for Slot {}

impl Slot {
    /// The format is an sRGB one, as what is drawn from it or into it is read as such: another device
    /// cannot see a texture as a format that is not its own.
    fn new(gpu: &Gpu, size: (u32, u32), format: DXGI_FORMAT) -> Option<Self> {
        let shared = (D3D11_RESOURCE_MISC_SHARED | D3D11_RESOURCE_MISC_SHARED_NTHANDLE).0 as u32;
        let texture = gpu.texture(&drawable(size, format, shared))?;
        // SAFETY: the texture is alive; the handle has no name and is closed with the slot.
        let handle = unsafe {
            texture.cast::<IDXGIResource1>().ok()?.CreateSharedHandle(
                None,
                (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
                PCWSTR::null(),
            )
        };
        Some(Self {
            texture,
            handle: Owned(handle.ok()?),
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
        })
    }
}

/// Where the pictures of a received texture go: one of another size or format has its own.
pub struct Reader {
    gpu: Arc<Gpu>,
    size: (u32, u32),
    layout: Layout,
    /// What a picture is read to memory through.
    staging: ID3D11Texture2D,
    /// The last picture was also wanted in memory, by a screen that cannot open it.
    wanted: AtomicBool,
}

// SAFETY: the texture is only used with the context of its device locked.
unsafe impl Send for Reader {}
// SAFETY: as above.
unsafe impl Sync for Reader {}

impl Reader {
    /// For the pictures of a texture of `desc`; `None` when its format is not received.
    pub fn new(gpu: Arc<Gpu>, desc: &D3D11_TEXTURE2D_DESC) -> Option<Self> {
        let staging = gpu.texture(&D3D11_TEXTURE2D_DESC {
            MipLevels: 1,
            ArraySize: 1,
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..*desc
        })?;
        Some(Self {
            size: (desc.Width, desc.Height),
            layout: Layout::of(desc.Format.0)?,
            staging,
            wanted: AtomicBool::new(false),
            gpu,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn alpha(&self) -> bool {
        self.layout.alpha()
    }

    /// Reads `texture` as packed RGBA, copying it through `guarded`. `Ok(None)` when that did not let
    /// it be copied, `Err` when the GPU is lost.
    pub fn read(
        &self,
        texture: &ID3D11Texture2D,
        guarded: impl FnOnce(&dyn Fn()) -> bool,
    ) -> Result<Option<Vec<u8>>, ()> {
        let context = locked(&self.gpu.context);
        // SAFETY: both textures are of the same device and size, and of formats that copy.
        let copied = guarded(&|| unsafe {
            context.CopyResource(&self.staging, texture);
            context.Flush();
        });
        if !copied {
            return Ok(None);
        }
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: a staging texture that is not mapped; `mapped` has room for the answer.
        unsafe { context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
            .map_err(|_| ())?;
        let mut rgba = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            // SAFETY: the map has `height` rows, `RowPitch` bytes apart, of `width` pixels.
            let row = unsafe {
                std::slice::from_raw_parts(
                    mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize),
                    width * self.layout.pixel_bytes(),
                )
            };
            self.layout.unpack(row, &mut rgba);
        }
        // SAFETY: mapped above.
        unsafe { context.Unmap(&self.staging, 0) };
        Ok(Some(rgba))
    }
}

/// The textures the pictures of a source stay in, each used again when nobody shows it.
pub struct Pool {
    reader: Arc<Reader>,
    format: (SharedFormat, DXGI_FORMAT),
    slots: Vec<Arc<Slot>>,
}

/// What came of copying a picture inside the GPU.
pub enum Kept {
    Picture(Arc<dyn SharedPicture>),
    /// Its sender did not let go of it in time.
    Held,
    /// Every texture is being shown, or no more can be made: the picture is to be read to memory.
    Full,
    Lost,
}

impl Pool {
    /// `None` for pictures a screen cannot take as they are.
    pub fn new(reader: Arc<Reader>) -> Option<Self> {
        let format = match reader.layout {
            Layout::Rgba8 => (SharedFormat::Rgba, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB),
            Layout::Bgra8 => (SharedFormat::Bgra, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB),
            _ => return None,
        };
        Some(Self {
            reader,
            format,
            slots: Vec::new(),
        })
    }

    /// Copies `texture` into a free one, through `guarded`.
    pub fn keep(
        &mut self,
        texture: &ID3D11Texture2D,
        guarded: impl FnOnce(&dyn Fn()) -> bool,
    ) -> Kept {
        let gpu = &self.reader.gpu;
        let Some(slot) = free(&mut self.slots, MOST_PICTURES, || {
            Slot::new(gpu, self.reader.size, self.format.1)
        }) else {
            return Kept::Full;
        };
        let context = locked(&gpu.context);
        // SAFETY: both textures are of the same device and size, and of formats that copy.
        let copied = guarded(&|| unsafe {
            context.CopyResource(&slot.texture, texture);
            context.Flush();
        });
        if !copied {
            return Kept::Held;
        }
        if !gpu.finish() {
            return Kept::Lost;
        }
        drop(context);
        let picture = Picture {
            slot,
            reader: Arc::clone(&self.reader),
            format: self.format.0,
            memory: OnceLock::new(),
        };
        // Where a screen cannot open them, they are read here rather than while it draws.
        if self.reader.wanted.swap(false, Ordering::Relaxed) {
            picture.memory();
        }
        Kept::Picture(Arc::new(picture))
    }
}

/// A slot nobody holds, made when there are fewer than `most`.
fn free(
    slots: &mut Vec<Arc<Slot>>,
    most: usize,
    make: impl FnOnce() -> Option<Slot>,
) -> Option<Arc<Slot>> {
    if let Some(slot) = slots.iter_mut().find_map(|slot| {
        Arc::get_mut(slot)?;
        Some(Arc::clone(slot))
    }) {
        return Some(slot);
    }
    if slots.len() >= most {
        return None;
    }
    slots.push(Arc::new(make()?));
    slots.last().cloned()
}

/// A picture received, in a texture that is not written again while it lives.
struct Picture {
    slot: Arc<Slot>,
    reader: Arc<Reader>,
    format: SharedFormat,
    memory: OnceLock<Option<Arc<[u8]>>>,
}

impl Picture {
    fn memory(&self) -> Option<Arc<[u8]>> {
        let read = || {
            let copy = |copy: &dyn Fn()| {
                copy();
                true
            };
            let rgba = self.reader.read(&self.slot.texture, copy);
            rgba.ok().flatten().map(Arc::from)
        };
        self.memory.get_or_init(read).clone()
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture")
            .field("key", &self.slot.key)
            .finish()
    }
}

impl SharedPicture for Picture {
    fn handle(&self) -> isize {
        self.slot.handle.0.0 as isize
    }

    fn key(&self) -> u64 {
        self.slot.key
    }

    fn adapter_luid(&self) -> u64 {
        self.reader.gpu.luid
    }

    fn texture_size(&self) -> (u32, u32, u32) {
        (self.reader.size.0, self.reader.size.1, 1)
    }

    fn array_layer(&self) -> u32 {
        0
    }

    fn format(&self) -> SharedFormat {
        self.format
    }

    fn planes(&self) -> Option<Arc<[u8]>> {
        self.reader.wanted.store(true, Ordering::Relaxed);
        self.memory()
    }
}

/// The textures a screen is drawn into in turn, to be shared.
pub struct Targets {
    size: (u32, u32),
    slots: Vec<Arc<Slot>>,
}

impl Targets {
    pub fn new(size: (u32, u32)) -> Self {
        Self {
            size,
            slots: Vec::new(),
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Whether a texture could be made: then having none to give is only a matter of time.
    pub fn work(&self) -> bool {
        !self.slots.is_empty()
    }

    /// One that nothing is drawing into or reading.
    pub fn next(&mut self, gpu: &Gpu) -> Option<SharedTarget> {
        let size = self.size;
        let slot = free(&mut self.slots, TARGETS, || {
            Slot::new(gpu, size, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB)
        })?;
        Some(SharedTarget {
            handle: slot.handle.0.0 as isize,
            key: slot.key,
            adapter_luid: gpu.luid,
            size,
            hold: slot,
        })
    }

    /// Copies `target`, once drawn, into `texture`, through `guarded`; whether it is there.
    pub fn copy(
        &self,
        gpu: &Gpu,
        target: &SharedTarget,
        texture: &ID3D11Texture2D,
        guarded: impl FnOnce(&dyn Fn()) -> bool,
    ) -> bool {
        // One of another size, or of a lost device, is of a texture let go since.
        let Some(slot) = self.slots.iter().find(|slot| slot.key == target.key) else {
            return false;
        };
        let context = locked(&gpu.context);
        // SAFETY: both textures are of the same device and size, and of formats that copy.
        guarded(&|| unsafe {
            context.CopyResource(texture, &slot.texture);
            context.Flush();
        }) && gpu.finish()
    }
}

/// The handle another program gave, of 32 bits whatever the program.
pub fn legacy(handle: u32) -> HANDLE {
    HANDLE(handle as usize as *mut c_void)
}
