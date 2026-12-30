//! What is known of a session that ended without closing: a panic of the UI, a crash inside FFmpeg or a graphics
//! driver, or a computer that was turned off.
//!
//! Each session holds a file locked while it runs and deletes it on the way out. One that is there and not locked is of
//! a session that was interrupted. A crash handler writes in it which library the fault was in, which is all that can be
//! done safely in a process that is broken.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use crash_handler::{CrashContext, CrashEventResult, CrashHandler};

use super::logger;

const PREFIX: &str = "session-";
/// Most frames of the stack written; the library that failed is near the top.
const FRAMES: usize = 48;

struct Session {
    file: File,
    path: PathBuf,
}

static SESSION: OnceLock<Session> = OnceLock::new();
static LAST: Mutex<Option<Crash>> = Mutex::new(None);

/// What failed, as far as the stack tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Culprit {
    /// The graphics driver, by its library.
    Driver(String),
    /// A library of FFmpeg, by its name.
    Ffmpeg(String),
    /// Xhape or a library it uses.
    Xhape,
    /// Nothing was written: it was killed, or the computer was turned off.
    Unknown,
}

/// How the last session that was interrupted ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crash {
    pub culprit: Culprit,
    /// What was written of it, the version first.
    pub text: String,
}

/// Looks for a session that was interrupted, and starts watching this one.
pub(super) fn start(dir: &Path) {
    let interrupted = interrupted(dir);
    if let Some(crash) = &interrupted {
        log::warn!(
            "the last session was interrupted: {}",
            crash.text.replace('\n', "; ")
        );
    }
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = interrupted;
    if let Err(err) = watch(dir) {
        log::warn!("a crash of this session will not be noticed: {err}");
    }
}

/// How the last session was interrupted, until it is dismissed.
pub fn last() -> Option<Crash> {
    LAST.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Forgets the session that was interrupted. The log keeps what was known of it.
pub fn dismiss() {
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// This session closes as it should.
pub fn ended() {
    if let Some(session) = SESSION.get() {
        let _ = fs::remove_file(&session.path);
    }
}

/// Writes down the panic that is about to end the app.
pub fn note_panic(info: &std::panic::PanicHookInfo<'_>) {
    if let Some(session) = SESSION.get() {
        let _ = writeln!(&session.file, "{info}");
    }
}

fn watch(dir: &Path) -> io::Result<()> {
    let name = format!(
        "{PREFIX}{}-{}.txt",
        std::process::id(),
        logger::now_millis()
    );
    let path = dir.join(name);
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.try_lock()?;
    writeln!(
        file,
        "Xhape {} on {} {}, started {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        logger::now()
    )?;
    if SESSION.set(Session { file, path }).is_err() {
        return Err(io::Error::other("this session is already watched"));
    }
    // The first walk loads the unwinder, which a broken process could not.
    stack(&mut [0; FRAMES]);
    // SAFETY: the handler only walks the stack and writes to a file already open; it takes no memory and no lock.
    let handler = CrashHandler::attach(unsafe { crash_handler::make_crash_event(record) })
        .map_err(io::Error::other)?;
    // For as long as the process lives: dropping it takes it off.
    std::mem::forget(handler);
    Ok(())
}

/// Runs in the thread that failed. The cause goes first, in case walking the stack fails too.
fn record(context: &CrashContext) -> CrashEventResult {
    if let Some(Session { file, .. }) = SESSION.get() {
        let (code, address) = fault(context);
        let _ = writeln!(&*file, "fault {code:#x}");
        write_frame(file, address);
        let mut frames = [0; FRAMES];
        let count = stack(&mut frames);
        let frames = &frames[..count];
        // The handler itself is above the fault.
        let from = frames
            .iter()
            .position(|frame| *frame == address)
            .map_or(0, |at| at + 1);
        for frame in &frames[from..] {
            write_frame(file, *frame);
        }
    }
    // The system goes on as it would have: its own report, or a core dump.
    CrashEventResult::Handled(false)
}

fn write_frame(mut file: &File, address: usize) {
    let mut name = [0; 96];
    if let Some((len, offset)) = module(address, &mut name) {
        let name = std::str::from_utf8(&name[..len]).unwrap_or("?");
        let _ = writeln!(file, "at {name}+{offset:#x}");
    }
}

/// The signal, and the address of the instruction that raised it.
#[cfg(target_os = "linux")]
fn fault(context: &CrashContext) -> (u32, usize) {
    #[cfg(target_arch = "x86_64")]
    let address = context.context.uc_mcontext.gregs[libc::REG_RIP as usize] as usize;
    #[cfg(not(target_arch = "x86_64"))]
    let address = 0;
    (context.siginfo.ssi_signo, address)
}

/// The exception, and the address of the instruction that raised it.
#[cfg(windows)]
fn fault(context: &CrashContext) -> (u32, usize) {
    use windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS;

    let pointers = context.exception_pointers.cast::<EXCEPTION_POINTERS>();
    // SAFETY: the pointers are the ones the system or the handler gave for this exception, valid while it is handled.
    let address = unsafe {
        pointers
            .as_ref()
            .and_then(|pointers| pointers.ExceptionRecord.as_ref())
            .map_or(0, |record| record.ExceptionAddress as usize)
    };
    (context.exception_code as u32, address)
}

/// Fills `frames` with the return addresses of this thread, and says how many there are.
#[cfg(target_os = "linux")]
fn stack(frames: &mut [usize; FRAMES]) -> usize {
    // SAFETY: the buffer holds `FRAMES` pointers.
    let count = unsafe { libc::backtrace(frames.as_mut_ptr().cast(), FRAMES as libc::c_int) };
    usize::try_from(count).unwrap_or(0)
}

/// Fills `frames` with the return addresses of this thread, and says how many there are.
#[cfg(windows)]
fn stack(frames: &mut [usize; FRAMES]) -> usize {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;

    // SAFETY: the buffer holds `FRAMES` pointers, and the hash is optional.
    let count = unsafe {
        RtlCaptureStackBackTrace(
            0,
            FRAMES as u32,
            frames.as_mut_ptr().cast(),
            std::ptr::null_mut(),
        )
    };
    usize::from(count)
}

/// Writes in `name` the file name of the library that holds `address`; answers its length and the offset in it. Never
/// the folder, which can have the name of the user in it.
#[cfg(target_os = "linux")]
fn module(address: usize, name: &mut [u8; 96]) -> Option<(usize, usize)> {
    // SAFETY: `info` is written by `dladdr`, and its name lives as long as the library is loaded.
    unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        if libc::dladdr(address as *const libc::c_void, &mut info) == 0 || info.dli_fname.is_null()
        {
            return None;
        }
        let path = std::ffi::CStr::from_ptr(info.dli_fname).to_bytes();
        let file = path.rsplit(|b| *b == b'/').next().unwrap_or(path);
        let len = file.len().min(name.len());
        name[..len].copy_from_slice(&file[..len]);
        Some((len, address - info.dli_fbase as usize))
    }
}

/// Writes in `name` the file name of the library that holds `address`; answers its length and the offset in it. Never
/// the folder, which can have the name of the user in it.
#[cfg(windows)]
fn module(address: usize, name: &mut [u8; 96]) -> Option<(usize, usize)> {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };

    let mut handle = std::ptr::null_mut();
    let mut path = [0_u16; 512];
    // SAFETY: with these flags the second argument is an address, and the library is not held. The buffer is as long as
    // it says.
    let len = unsafe {
        let flags =
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(flags, address as *const u16, &mut handle) == 0 {
            return None;
        }
        GetModuleFileNameW(handle, path.as_mut_ptr(), path.len() as u32) as usize
    };
    let path = &path[..len];
    let file = path.rsplit(|c| *c == u16::from(b'\\')).next()?;
    let len = file.len().min(name.len());
    for (to, from) in name.iter_mut().zip(file) {
        *to = u8::try_from(*from)
            .ok()
            .filter(u8::is_ascii)
            .unwrap_or(b'?');
    }
    Some((len, address - handle as usize))
}

/// The newest session of `dir` that was interrupted. The files of all of them are deleted: they are told of once.
fn interrupted(dir: &Path) -> Option<Crash> {
    let mut newest = None;
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with(PREFIX) {
            continue;
        }
        let Ok(mut file) = OpenOptions::new().read(true).write(true).open(entry.path()) else {
            continue;
        };
        // Another Xhape that is running holds its own.
        if file.try_lock().is_err() {
            continue;
        }
        let mut bytes = Vec::new();
        let _ = file.read_to_end(&mut bytes);
        let at = file.metadata().and_then(|meta| meta.modified()).ok();
        if newest.as_ref().is_none_or(|(newest, _)| at > *newest) {
            newest = Some((at, String::from_utf8_lossy(&bytes).trim().to_owned()));
        }
        drop(file);
        let _ = fs::remove_file(entry.path());
    }
    let (_, text) = newest?;
    let culprit = culprit(&text);
    Some(Crash { culprit, text })
}

/// Who failed: the library of FFmpeg or of a graphics driver nearest to the fault, if there is one.
fn culprit(text: &str) -> Culprit {
    // The first line only says what was started.
    let mut lines = text.lines().skip(1).peekable();
    match lines.peek() {
        None => return Culprit::Unknown,
        Some(first) if !first.starts_with("fault ") => return Culprit::Xhape,
        Some(_) => {}
    }
    lines
        .filter_map(|line| line.strip_prefix("at ")?.rsplit_once('+'))
        .find_map(|(module, _)| {
            let name = module.to_ascii_lowercase();
            let name = name.strip_prefix("lib").unwrap_or(&name);
            let is = |prefixes: &[&str]| prefixes.iter().any(|prefix| name.starts_with(prefix));
            if is(FFMPEG) {
                Some(Culprit::Ffmpeg(module.to_owned()))
            } else if is(DRIVERS) {
                Some(Culprit::Driver(module.to_owned()))
            } else {
                None
            }
        })
        .unwrap_or(Culprit::Xhape)
}

/// How the libraries of FFmpeg start, without `lib`.
const FFMPEG: &[&str] = &[
    "avcodec",
    "avformat",
    "avutil",
    "avfilter",
    "avdevice",
    "swscale",
    "swresample",
];

/// How the libraries of the drivers of NVIDIA, AMD, Intel and Mesa start, without `lib`.
#[cfg(windows)]
const DRIVERS: &[&str] = &["nv", "amd", "ati", "ig"];
/// How the libraries of the drivers of NVIDIA, AMD, Intel and Mesa start, without `lib`.
#[cfg(not(windows))]
const DRIVERS: &[&str] = &[
    "nvidia",
    "nvcuvid",
    "cuda",
    "glx_nvidia",
    "egl_nvidia",
    "glx_mesa",
    "egl_mesa",
    "vulkan_",
    "gallium",
    "ihd_drv",
    "i965_drv",
    "radeonsi_drv",
    "nouveau_drv",
    "amdvlk",
    "amdgpu",
];

#[cfg(test)]
mod tests {
    use super::*;

    const FAIL: &str = "XHAPE_TEST_CRASH";

    #[test]
    fn the_culprit_should_be_the_first_known_library_of_the_stack() {
        let of = |lines: &str| culprit(&format!("Xhape 1.0.0\n{lines}"));
        assert_eq!(of(""), Culprit::Unknown);
        assert_eq!(of("panicked at src/x.rs:1:1:\nat avcodec"), Culprit::Xhape);
        assert_eq!(
            of("fault 0xb\nat xhape+0x1\nat libc.so.6+0x2"),
            Culprit::Xhape
        );
        assert_eq!(
            of("fault 0xb\nat libc.so.6+0x1\nat libavcodec.so.62+0x2\nat xhape+0x3"),
            Culprit::Ffmpeg("libavcodec.so.62".into())
        );
        let driver = if cfg!(windows) {
            "nvwgf2umx.dll"
        } else {
            "libvulkan_radeon.so"
        };
        assert_eq!(
            of(&format!(
                "fault 0xb\nat {driver}+0x1\nat avcodec-62.dll+0x2"
            )),
            Culprit::Driver(driver.into())
        );
    }

    /// Not a test of its own: the process that the next one starts to see it crash.
    #[test]
    fn crash_probe() {
        let Some(dir) = std::env::var_os(FAIL) else {
            return;
        };
        watch(Path::new(&dir)).unwrap();
        // SAFETY: none: it reads an address that is not there, to fail inside FFmpeg.
        unsafe { ffmpeg_next::ffi::av_dict_count(16 as *const _) };
        unreachable!("FFmpeg should have crashed");
    }

    #[test]
    fn a_crash_inside_ffmpeg_should_be_told_at_the_next_start() {
        let dir = tempfile::TempDir::new().unwrap();
        let probe = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "diagnostics::crash::tests::crash_probe"])
            .env(FAIL, dir.path())
            .output()
            .unwrap();
        assert!(!probe.status.success());

        let crash = interrupted(dir.path()).expect("the session was interrupted");
        assert!(
            matches!(&crash.culprit, Culprit::Ffmpeg(name) if name.contains("avutil")),
            "{crash:?}"
        );
        assert!(crash.text.starts_with("Xhape "), "{crash:?}");
        assert!(
            crash.text.lines().count() > 4,
            "it has the stack: {crash:?}"
        );
        assert_eq!(interrupted(dir.path()), None, "told once");
    }

    #[test]
    fn a_session_that_is_running_should_not_be_taken_for_interrupted() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("session-1-1.txt");
        let running = File::create(&path).unwrap();
        running.lock().unwrap();
        assert_eq!(interrupted(dir.path()), None);
        // Closing it is not enough: a program another test starts may hold a copy of the file for a moment.
        running.unlock().unwrap();
        drop(running);
        let crash = interrupted(dir.path()).unwrap();
        assert_eq!(crash.culprit, Culprit::Unknown);
    }
}
