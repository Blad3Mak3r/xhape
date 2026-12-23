//! The part of the NDI 6 C interface Xhape calls, loaded at run time from the runtime the user
//! installed: the build needs no SDK, and Xhape carries none of it.
//!
//! The layouts and names follow the SDK's `Processing.NDI.*.h` headers, which are under the MIT
//! licence: Copyright (C) 2023-2026 Vizrt NDI AB. Permission is hereby granted, free of charge, to
//! any person obtaining a copy of this software and associated documentation files (the
//! "Software"), to deal in the Software without restriction, including without limitation the
//! rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the
//! Software, and to permit persons to whom the Software is furnished to do so, subject to the
//! following conditions: the above copyright notice and this permission notice shall be included
//! in all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS",
//! WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
//! OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN
//! ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE
//! OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

use std::ffi::{c_char, c_int, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;

use libloading::Library;

/// An instance of the finder, a receiver or a sender.
pub type Instance = *mut c_void;

const fn four_cc(code: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*code)
}

pub const RGBA: u32 = four_cc(b"RGBA");
pub const RGBX: u32 = four_cc(b"RGBX");

pub const FRAME_VIDEO: c_int = 1;
pub const FRAME_ERROR: c_int = 4;
pub const PROGRESSIVE: c_int = 1;
pub const COLOR_RGBX_RGBA: c_int = 2;
pub const BANDWIDTH_HIGHEST: c_int = 100;
/// The sender makes the timecodes, which keeps its sound and pictures together.
pub const SYNTHESIZE: i64 = i64::MAX;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    pub name: *const c_char,
    pub url: *const c_char,
}

#[repr(C)]
pub struct VideoFrame {
    pub width: c_int,
    pub height: c_int,
    pub four_cc: u32,
    pub rate_n: c_int,
    pub rate_d: c_int,
    pub aspect: f32,
    pub format: c_int,
    pub timecode: i64,
    pub data: *mut u8,
    pub stride: c_int,
    pub metadata: *const c_char,
    pub timestamp: i64,
}

#[repr(C)]
pub struct AudioFrame {
    pub rate: c_int,
    pub channels: c_int,
    pub samples: c_int,
    pub timecode: i64,
    /// Planar: every sample of the first channel, then the next one's.
    pub data: *mut f32,
    pub channel_stride: c_int,
    pub metadata: *const c_char,
    pub timestamp: i64,
}

#[repr(C)]
pub struct MetadataFrame {
    pub length: c_int,
    pub timecode: i64,
    pub data: *mut c_char,
}

#[repr(C)]
#[derive(Default)]
pub struct Tally {
    pub on_program: bool,
    pub on_preview: bool,
}

#[repr(C)]
pub struct FindCreate {
    pub show_local: bool,
    pub groups: *const c_char,
    pub extra_ips: *const c_char,
}

#[repr(C)]
pub struct RecvCreate {
    pub source: Source,
    pub color_format: c_int,
    pub bandwidth: c_int,
    pub allow_fields: bool,
    pub name: *const c_char,
}

#[repr(C)]
pub struct SendCreate {
    pub name: *const c_char,
    pub groups: *const c_char,
    pub clock_video: bool,
    pub clock_audio: bool,
}

/// Declares [`Api`]: a field for each function, read from the library by its name.
macro_rules! api {
    ($($field:ident = $symbol:literal: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        pub struct Api {
            $(pub $field: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            /// Keeps the functions above loaded.
            _library: Library,
        }

        impl Api {
            /// # Safety
            /// `library` must be the NDI runtime, whose functions have the signatures below.
            unsafe fn read(library: Library) -> Result<Self, libloading::Error> {
                Ok(Self {
                    // SAFETY: the caller's promise.
                    $($field: *unsafe { library.get($symbol) }?,)*
                    _library: library,
                })
            }
        }
    };
}

api! {
    initialize = b"NDIlib_initialize\0": fn() -> bool;
    version = b"NDIlib_version\0": fn() -> *const c_char;
    find_create = b"NDIlib_find_create_v2\0": fn(*const FindCreate) -> Instance;
    find_destroy = b"NDIlib_find_destroy\0": fn(Instance);
    find_sources = b"NDIlib_find_get_current_sources\0": fn(Instance, *mut u32) -> *const Source;
    recv_create = b"NDIlib_recv_create_v3\0": fn(*const RecvCreate) -> Instance;
    recv_destroy = b"NDIlib_recv_destroy\0": fn(Instance);
    recv_capture = b"NDIlib_recv_capture_v2\0": fn(Instance, *mut VideoFrame, *mut AudioFrame, *mut MetadataFrame, u32) -> c_int;
    recv_free_video = b"NDIlib_recv_free_video_v2\0": fn(Instance, *const VideoFrame);
    recv_set_tally = b"NDIlib_recv_set_tally\0": fn(Instance, *const Tally) -> bool;
    recv_connections = b"NDIlib_recv_get_no_connections\0": fn(Instance) -> c_int;
    send_create = b"NDIlib_send_create\0": fn(*const SendCreate) -> Instance;
    send_destroy = b"NDIlib_send_destroy\0": fn(Instance);
    send_video = b"NDIlib_send_send_video_v2\0": fn(Instance, *const VideoFrame);
    send_audio = b"NDIlib_send_send_audio_v2\0": fn(Instance, *const AudioFrame);
    send_tally = b"NDIlib_send_get_tally\0": fn(Instance, *mut Tally, u32) -> bool;
    send_connections = b"NDIlib_send_get_no_connections\0": fn(Instance, u32) -> c_int;
    send_add_metadata = b"NDIlib_send_add_connection_metadata\0": fn(Instance, *const MetadataFrame);
}

/// Where the runtime may be. Windows' installer names its folder in the environment; a bare name is
/// left out there, because Windows would also look for it in the current folder.
fn candidates() -> Vec<PathBuf> {
    let file = if cfg!(target_os = "windows") {
        "Processing.NDI.Lib.x64.dll"
    } else if cfg!(target_os = "macos") {
        "libndi.dylib"
    } else {
        "libndi.so.6"
    };
    let mut paths: Vec<PathBuf> = ["NDI_RUNTIME_DIR_V6", "NDI_RUNTIME_DIR_V5"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|dir| PathBuf::from(dir).join(file))
        .filter(|path| path.is_absolute())
        .collect();
    if !cfg!(target_os = "windows") {
        paths.push(PathBuf::from("/usr/local/lib").join(file));
        paths.push(file.into());
    }
    if cfg!(target_os = "linux") {
        paths.push("libndi.so.5".into());
    }
    paths
}

/// The runtime, loaded the first time it is asked for; `None` when this computer has none. It is
/// looked for once: one installed later is found when Xhape starts again.
pub fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        candidates().into_iter().find_map(|path| {
            // SAFETY: the library at the runtime's own name and place is NDI's, whose exported
            // functions keep these signatures through versions 5 and 6.
            let api = unsafe { Api::read(Library::new(path).ok()?) }.ok()?;
            // SAFETY: called once, before any other function. It refuses an old CPU.
            unsafe { (api.initialize)() }.then_some(api)
        })
    })
    .as_ref()
}
