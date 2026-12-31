//! A picture that stays in a GPU texture the screens can open, instead of being copied to memory.

use std::sync::Arc;

use crate::Yuv420;

/// How the pixels of a [`SharedPicture`] are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedFormat {
    /// NV12 or P010 planes, as a decoder leaves them.
    Yuv(Yuv420),
    /// 8-bit sRGB colours with their alpha, in a texture of an sRGB format.
    Rgba,
    Bgra,
}

/// A plane of a picture in a DMA-BUF (Linux), which a screen opens as a texture of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaPlane {
    /// The file descriptor of its memory, owned by the picture.
    pub fd: i32,
    /// How the GPU lays the pixels out, as `drm_fourcc.h` numbers it.
    pub modifier: u64,
    /// Where it starts and how far apart its rows are, in bytes.
    pub offset: u64,
    pub pitch: u64,
}

/// A texture another device draws into, opened through its operating system handle: what a
/// [`SharedPicture`] is to read, this is to write.
#[derive(Clone)]
pub struct SharedTarget {
    /// The handle, the key and the adapter, as those of a [`SharedPicture`].
    pub handle: isize,
    pub key: u64,
    pub adapter_luid: u64,
    /// Its width and height; its pixels are [`SharedFormat::Bgra`].
    pub size: (u32, u32),
    /// Keeps the texture open, and from being drawn into again, while it lives.
    pub hold: Arc<dyn std::any::Any + Send + Sync>,
}

/// A picture still in a GPU texture, a decoder's or one another program shares, which a screen on
/// the same adapter opens through an operating system handle. The picture keeps the texture from being reused
/// while it lives; a screen that cannot open it reads [`SharedPicture::planes`] instead.
pub trait SharedPicture: std::fmt::Debug + Send + Sync {
    /// The operating system handle of the texture (a Windows NT handle, or a file descriptor), owned by the picture.
    fn handle(&self) -> isize;

    /// Tells textures apart, so a screen opens each one once: the same for every picture of one texture.
    fn key(&self) -> u64;

    /// The adapter the texture is on (a Windows LUID, high part first); 0 on Linux, where it is not told.
    fn adapter_luid(&self) -> u64;

    /// The whole texture: its width and height, which can exceed the picture's (decoders align
    /// them), and its array layers.
    fn texture_size(&self) -> (u32, u32, u32);

    /// The array layer the picture is in.
    fn array_layer(&self) -> u32;

    /// How the planes are laid out and read.
    fn format(&self) -> SharedFormat;

    /// The luma and the chroma, when they are in DMA-BUFs.
    fn dma_planes(&self) -> Option<[DmaPlane; 2]> {
        None
    }

    /// The picture copied to memory, made on the first call, for what cannot open the texture: its
    /// planes (see [`crate::yuv420_len`]) or packed RGBA. `None` when the copy fails.
    fn planes(&self) -> Option<Arc<[u8]>>;

    /// The picture of `width * height` pixels as packed RGBA, black when it cannot be copied.
    fn rgba_into(&self, width: u32, height: u32, out: &mut Vec<u8>) {
        match (self.planes(), self.format()) {
            (Some(planes), SharedFormat::Yuv(format)) => {
                crate::yuv420_to_rgba_into(&planes, width, height, format, out);
            }
            (Some(rgba), _) => {
                out.clear();
                out.extend_from_slice(&rgba);
            }
            (None, _) => {
                out.clear();
                out.resize(width as usize * height as usize * 4, 0);
            }
        }
    }
}

/// Two shared pictures are equal when they are the same one.
impl PartialEq for dyn SharedPicture {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::addr_eq(self, other)
    }
}

impl Eq for dyn SharedPicture {}

/// The adapter the screens draw on; 0 until one that opens textures of others is made.
static SCREENS_ADAPTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Tells what makes [`SharedPicture`]s that a screen draws on the adapter `luid` (a Windows LUID, or the
/// major and the minor number of a Linux render node, major first).
pub fn set_screens_adapter(luid: u64) {
    SCREENS_ADAPTER.store(luid, std::sync::atomic::Ordering::Relaxed);
}

/// The adapter the screens draw on, where a [`SharedPicture`] is best made.
pub fn screens_adapter() -> Option<u64> {
    let luid = SCREENS_ADAPTER.load(std::sync::atomic::Ordering::Relaxed);
    (luid != 0).then_some(luid)
}

/// Whether the pictures of a VA-API decoder stay in the GPU as DMA-BUFs instead of being copied to memory (Linux
/// only), read once. Off unless `XHAPE_DMABUF_DECODE=1`, until it is measured on more GPUs. The decoder and the
/// screens both follow it.
pub fn dmabuf_decode_requested() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        cfg!(target_os = "linux") && std::env::var("XHAPE_DMABUF_DECODE").as_deref() == Ok("1")
    })
}

static D3D12_PREFERENCE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Sets what the saved preference says about keeping pictures in D3D12 textures. Call it at
/// startup, before the first [`d3d12_decode_requested`]; a later call changes nothing.
pub fn set_d3d12_decode_preference(on: bool) {
    let _ = D3D12_PREFERENCE.set(on);
}

/// Whether pictures stay in D3D12 textures instead of being copied to memory (Windows only), read
/// once. `XHAPE_D3D12_DECODE=1` or `=0` wins; otherwise the saved preference, which is on by
/// default. The decoder and the screens both follow it.
pub fn d3d12_decode_requested() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        cfg!(windows)
            && match std::env::var("XHAPE_D3D12_DECODE").as_deref() {
                Ok("1") => true,
                Ok("0") => false,
                _ => D3D12_PREFERENCE.get().copied().unwrap_or(true),
            }
    })
}
