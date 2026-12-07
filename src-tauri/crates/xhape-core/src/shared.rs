//! A picture that stays in a GPU texture the screens can open, instead of being copied to memory.

use std::sync::Arc;

use crate::Yuv420;

/// A decoded NV12 or P010 picture still in the decoder's GPU texture, which a screen on the same
/// adapter opens through an operating system handle. The picture keeps the texture from being reused
/// while it lives; a screen that cannot open it reads [`SharedPicture::planes`] instead.
pub trait SharedPicture: std::fmt::Debug + Send + Sync {
    /// The operating system handle of the texture (a Windows NT handle), owned by the picture.
    fn handle(&self) -> isize;

    /// Tells textures apart, so a screen opens each one once: the same for every picture of one texture.
    fn key(&self) -> u64;

    /// The adapter the texture is on (a Windows LUID, high part first).
    fn adapter_luid(&self) -> u64;

    /// The whole texture: its width and height, which can exceed the picture's (decoders align
    /// them), and its array layers.
    fn texture_size(&self) -> (u32, u32, u32);

    /// The array layer the picture is in.
    fn array_layer(&self) -> u32;

    /// How the planes are laid out and read.
    fn format(&self) -> Yuv420;

    /// The picture copied to memory (see [`crate::yuv420_len`]), made on the first call, for what
    /// cannot open the texture; `None` when the copy fails.
    fn planes(&self) -> Option<Arc<[u8]>>;
}

/// Two shared pictures are equal when they are the same one.
impl PartialEq for dyn SharedPicture {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::addr_eq(self, other)
    }
}

impl Eq for dyn SharedPicture {}

/// Whether `XHAPE_D3D12_DECODE=1` asks for pictures to stay in D3D12 textures (Windows only; off by
/// default), read once. The decoder and the screens both follow it.
pub fn d3d12_decode_requested() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        cfg!(windows) && std::env::var_os("XHAPE_D3D12_DECODE").is_some_and(|value| value == "1")
    })
}
