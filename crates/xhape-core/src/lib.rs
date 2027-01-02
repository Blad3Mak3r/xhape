//! The types every other crate counts with: frame rates, timecode and the sample clock. No I/O,
//! no devices, no project format, so anything can depend on it.

mod bc1;
mod bc3;
mod bc7;
mod clock;
pub mod patience;
pub mod people;
pub mod shapes;
mod shared;
pub mod strokes;
mod timecode;
mod ycocg;
mod yuv;

pub use bc1::{bc1_len, bc1_to_rgba, bc1_to_rgba_into};
pub use bc3::{bc3_len, bc3_to_rgba, bc3_to_rgba_into};
pub use bc7::{bc7_len, bc7_to_rgba, bc7_to_rgba_into};
pub use clock::Clock;
pub use shared::{
    SharedFormat, SharedPicture, SharedTarget, d3d12_decode_requested, independent_devices,
    screens_adapter, set_d3d12_decode_preference, set_independent_devices, set_screens_adapter,
};
pub use timecode::{FrameRate, Timecode, TimecodeError};
pub use ycocg::{bc4_len, ycocg_len, ycocg_to_rgba_into};
pub use yuv::{
    YuvFormat, YuvMatrix, YuvRange, unpacked, yuv_len, yuv_to_rgba, yuv_to_rgba_into, zeroed,
};

/// The sample rate the output stream runs at, and so the rate everything is decoded to.
pub const ENGINE_RATE: u32 = 48_000;
