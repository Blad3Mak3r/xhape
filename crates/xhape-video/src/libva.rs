//! The libva that FFmpeg decodes on the GPU with on Linux. FFmpeg opens it at run time by name, and
//! ends the process when it is missing or lacks a function, so the right one has to be there first.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use libloading::Library;

const LIBRARY: &str = "libva.so.2";
const DRM: &str = "libva-drm.so.2";

/// Whether FFmpeg can use VA-API here. The system's libva is taken when it has all FFmpeg calls, as it
/// is the one its drivers are made for; otherwise the one Xhape carries, in `libva` beside FFmpeg.
pub(crate) fn ready() -> bool {
    static READY: LazyLock<bool> = LazyLock::new(|| {
        open(Path::new("")) || (beside_ffmpeg().is_some_and(|folder| open(&folder)) && complete())
    });
    *READY
}

/// Opens both libraries of `folder` (the system's when empty) and keeps them if they serve: FFmpeg
/// then gets them by their names.
fn open(folder: &Path) -> bool {
    // SAFETY: loading libva runs no code of its own.
    let load = |name| unsafe { Library::new(folder.join(name)) };
    let (Ok(library), Ok(drm)) = (load(LIBRARY), load(DRM)) else {
        return false;
    };
    if !has_all(&library) {
        return false;
    }
    std::mem::forget((library, drm));
    true
}

/// Whether the libva that its name now gives serves: another part of the process may keep an older one.
fn complete() -> bool {
    // SAFETY: as in `open`.
    unsafe { Library::new(LIBRARY) }.is_ok_and(|library| has_all(&library))
}

/// `vaMapBuffer2` is the newest function FFmpeg 9.1 calls (libva 2.21).
fn has_all(library: &Library) -> bool {
    // SAFETY: the symbol is only looked up.
    unsafe { library.get::<unsafe extern "C" fn()>(b"vaMapBuffer2\0") }.is_ok()
}

/// The `libva` folder beside the FFmpeg in use.
fn beside_ffmpeg() -> Option<PathBuf> {
    // SAFETY: a zeroed `Dl_info` is valid, and is filled in from the address of a function of FFmpeg.
    let info = unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        let address = ffmpeg_next::ffi::avutil_version as *const libc::c_void;
        (libc::dladdr(address, &mut info) != 0 && !info.dli_fname.is_null()).then_some(info)?
    };
    // SAFETY: `dli_fname` is the path of the loaded library, a C string that stays while it is loaded.
    let path = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) };
    Some(Path::new(path.to_str().ok()?).parent()?.join("libva"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_libva_that_ffmpeg_can_use_is_found_where_the_build_carries_one() {
        if beside_ffmpeg().is_some_and(|folder| folder.join(LIBRARY).exists()) {
            assert!(ready());
            assert!(complete());
        }
    }
}
