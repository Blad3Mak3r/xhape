//! The model, run by ONNX Runtime on the graphics card (its WebGPU provider: Direct3D 12 on Windows,
//! Vulkan on Linux). Both libraries come with Xhape and are loaded the first time a clip cuts
//! someone out.

use std::ffi::{CStr, CString, OsStr};
use std::path::{Path, PathBuf};
use std::ptr::{self, null, null_mut};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use libloading::Library;
use ort_sys::{
    ONNXTensorElementDataType as Kind, OrtApi, OrtApiBase, OrtEnv, OrtEpDevice, OrtIoBinding,
    OrtSession, OrtStatusPtr, OrtValue, os_char,
};

/// ONNX Runtime sends usage data to Microsoft unless this says otherwise.
const NO_TELEMETRY: &str = "ORT_DISABLE_TELEMETRY";
const MODEL: &[u8] = include_bytes!("../model/person.onnx");
/// The interface of ONNX Runtime 1.24, the oldest one the WebGPU provider takes.
const API: u32 = 24;
#[cfg(windows)]
const LIBRARIES: [&str; 2] = ["onnxruntime.dll", "onnxruntime_providers_webgpu.dll"];
#[cfg(not(windows))]
const LIBRARIES: [&str; 2] = ["libonnxruntime.so", "libonnxruntime_providers_webgpu.so"];

/// Held while a model is made, run or released: all of them share what the provider keeps of the
/// graphics card, and two at once end the process.
fn card() -> MutexGuard<'static, ()> {
    static CARD: Mutex<()> = Mutex::new(());
    CARD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many channels the picture and each of the model's four memories of the last picture have.
const CHANNELS: [i64; 5] = [3, 16, 20, 40, 64];
const INPUTS: [&CStr; 5] = [c"src", c"r1i", c"r2i", c"r3i", c"r4i"];
const OUTPUTS: [&CStr; 5] = [c"pha", c"r1o", c"r2o", c"r3o", c"r4o"];

/// Turns ONNX Runtime's telemetry off for this process. Call it first in `main`, before there are
/// other threads: without it nobody is cut out.
pub fn turn_telemetry_off() {
    #[cfg(windows)]
    {
        unsafe extern "C" {
            fn _putenv_s(name: *const std::ffi::c_char, value: *const std::ffi::c_char) -> i32;
        }
        // The C runtime keeps a copy of the environment, which `set_var` leaves as it was.
        // SAFETY: two nul-terminated strings.
        unsafe { _putenv_s(c"ORT_DISABLE_TELEMETRY".as_ptr(), c"1".as_ptr()) };
    }
    #[cfg(not(windows))]
    // SAFETY: the caller has no other threads yet.
    unsafe {
        std::env::set_var(NO_TELEMETRY, "1");
    }
}

/// Where the two libraries are: `XHAPE_CUTOUT_DIR`, else the `cutout` folder beside the program, or of its
/// `../lib/xhape` when it is installed on Linux.
fn folder() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok();
    let beside = beside.as_deref().and_then(Path::parent);
    [
        std::env::var_os("XHAPE_CUTOUT_DIR").map(PathBuf::from),
        beside.map(|dir| dir.join("cutout")),
        beside.map(|dir| dir.join("../lib/xhape/cutout")),
    ]
    .into_iter()
    .flatten()
    .find(|dir| LIBRARIES.iter().all(|file| dir.join(file).is_file()))
}

/// ONNX Runtime, open for the rest of the process.
struct Runtime {
    api: &'static OrtApi,
    env: *mut OrtEnv,
    device: *const OrtEpDevice,
}

// SAFETY: ONNX Runtime's environment and devices may be used from any thread, and none of them changes.
unsafe impl Send for Runtime {}
// SAFETY: as above.
unsafe impl Sync for Runtime {}

/// Calls a function of ONNX Runtime that answers a status, and returns its message when it fails.
macro_rules! ort {
    ($api:expr, $call:ident($($arg:expr),* $(,)?)) => {
        // SAFETY: every pointer given comes from ONNX Runtime or from memory that outlives the call.
        check($api, unsafe { ($api.$call)($($arg),*) })?
    };
}

fn check(api: &OrtApi, status: OrtStatusPtr) -> Result<(), String> {
    if status.0.is_null() {
        return Ok(());
    }
    // SAFETY: a status that is not null has a message, and is released once.
    unsafe {
        let message = CStr::from_ptr((api.GetErrorMessage)(status.0));
        let message = message.to_string_lossy().into_owned();
        (api.ReleaseStatus)(status.0);
        Err(message)
    }
}

/// The runtime, opened on the first call; what went wrong when it cannot be.
fn runtime() -> Result<&'static Runtime, String> {
    static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(Runtime::open)
        .as_ref()
        .map_err(Clone::clone)
}

impl Runtime {
    fn open() -> Result<Self, String> {
        if std::env::var_os(NO_TELEMETRY).as_deref() != Some(OsStr::new("1")) {
            return Err("ONNX Runtime's telemetry is not off".into());
        }
        let dir = folder().ok_or("the cut-out libraries are not installed")?;
        // By its whole path: Windows has an `onnxruntime.dll` of its own.
        let api = load(&dir.join(LIBRARIES[0])).map_err(|e| e.to_string())?;
        // SAFETY: the library answered this table for the version asked, or null.
        let api = unsafe { api.as_ref() }.ok_or("ONNX Runtime is too old")?;
        let mut env = null_mut();
        let level = ort_sys::OrtLoggingLevel::ORT_LOGGING_LEVEL_FATAL;
        ort!(api, CreateEnv(level, c"xhape".as_ptr(), &mut env));
        ort!(api, DisableTelemetryEvents(env));
        let provider = os_path(&dir.join(LIBRARIES[1]));
        ort!(
            api,
            RegisterExecutionProviderLibrary(env, c"webgpu".as_ptr(), provider.as_ptr())
        );
        let (mut devices, mut count) = (null(), 0);
        ort!(api, GetEpDevices(env, &mut devices, &mut count));
        let devices = if count == 0 {
            &[]
        } else {
            // SAFETY: ONNX Runtime answered `count` devices, which live as long as `env`.
            unsafe { std::slice::from_raw_parts(devices, count) }
        };
        let device = devices
            .iter()
            .copied()
            // SAFETY: a device of the list, whose name is nul-terminated.
            .filter(|&d| unsafe { CStr::from_ptr((api.EpDevice_EpName)(d)) } == c"WebGpuExecutionProvider")
            // SAFETY: as above.
            .min_by_key(|&d| unsafe { rank((api.HardwareDevice_VendorId)((api.EpDevice_Device)(d))) })
            .ok_or("no graphics card can run it")?;
        Ok(Self { api, env, device })
    }
}

/// NVIDIA first, then AMD, then what is likely the graphics inside the processor.
fn rank(vendor: u32) -> u8 {
    match vendor {
        0x10de => 0,
        0x1002 => 1,
        _ => 2,
    }
}

/// Opens ONNX Runtime at `path` for good and answers its functions, null when it is too old.
fn load(path: &Path) -> Result<*const OrtApi, libloading::Error> {
    // SAFETY: a library Xhape ships, whose entry point has this signature.
    unsafe {
        #[cfg(windows)]
        let library: Library = {
            use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library as Windows};
            // Its own folder is searched for what it needs.
            Windows::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH)?.into()
        };
        #[cfg(not(windows))]
        let library = Library::new(path)?;
        let base: unsafe extern "system" fn() -> *const OrtApiBase =
            *library.get(b"OrtGetApiBase\0")?;
        let api = ((*base()).GetApi)(API);
        std::mem::forget(library);
        Ok(api)
    }
}

/// `path` as ONNX Runtime takes one, nul-terminated.
fn os_path(path: &Path) -> Vec<os_char> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str().encode_wide().chain([0]).collect()
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes = path.as_os_str().as_bytes().iter().chain(&[0]);
        bytes.map(|&b| b as os_char).collect()
    }
}

/// A value of ONNX Runtime over `data`, which must stay where it is until the value is released.
fn over<T>(
    api: &OrtApi,
    data: &mut [T],
    shape: &[i64; 4],
    kind: Kind,
) -> Result<*mut OrtValue, String> {
    let (mut memory, mut value) = (null_mut(), null_mut());
    let (own, usual) = (
        ort_sys::OrtAllocatorType::OrtDeviceAllocator,
        ort_sys::OrtMemType::OrtMemTypeDefault,
    );
    ort!(api, CreateCpuMemoryInfo(own, usual, &mut memory));
    let (bytes, data) = (size_of_val(data), data.as_mut_ptr().cast());
    // SAFETY: `data` has room for `shape`, and the value keeps a copy of `memory`.
    unsafe {
        let made = (api.CreateTensorWithDataAsOrtValue)(
            memory,
            data,
            bytes,
            shape.as_ptr(),
            4,
            kind,
            &mut value,
        );
        (api.ReleaseMemoryInfo)(memory);
        check(api, made)?;
    }
    Ok(value)
}

/// The model ready for pictures of one size, with its memory of the last ones.
pub struct Model {
    runtime: &'static Runtime,
    session: *mut OrtSession,
    binding: *mut OrtIoBinding,
    /// The picture and the mask in memory, over `picture` and `mask`.
    near: [*mut OrtValue; 2],
    /// What the model reads and writes, on the graphics card.
    inputs: [*mut OrtValue; 5],
    outputs: [*mut OrtValue; 5],
    /// Red, then green, then blue, 0 to 1. Boxed: `near` points into it.
    pub picture: Box<[f32]>,
    /// How much of each pixel of `picture` is a person, 0 to 1, once it has [`Self::run`].
    pub mask: Box<[f32]>,
    pub size: (u32, u32),
}

// SAFETY: only one thread at a time has the model, and ONNX Runtime does not mind which.
unsafe impl Send for Model {}

impl Model {
    pub fn new(size: (u32, u32)) -> Result<Self, String> {
        let runtime = runtime()?;
        let pixels = size.0 as usize * size.1 as usize;
        // Built in place, so that a step that fails releases what the ones before it made.
        let mut model = Self {
            runtime,
            session: null_mut(),
            binding: null_mut(),
            near: [null_mut(); 2],
            inputs: [null_mut(); 5],
            outputs: [null_mut(); 5],
            picture: vec![0.0; pixels * 3].into(),
            mask: vec![0.0; pixels].into(),
            size,
        };
        let opened = {
            let _card = card();
            model.open()
        };
        // Released with the card free: `drop` takes it.
        opened.map(|()| model)
    }

    fn open(&mut self) -> Result<(), String> {
        let &Runtime { api, env, device } = self.runtime;
        let mut options = null_mut();
        ort!(api, CreateSessionOptions(&mut options));
        let made = self.session(options);
        // SAFETY: made above and used no more.
        unsafe { (api.ReleaseSessionOptions)(options) };
        made?;
        ort!(api, CreateIoBinding(self.session, &mut self.binding));

        let shapes = shapes(self.size);
        let mask_shape = [1, 1, shapes[0][2], shapes[0][3]];
        let float = Kind::ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT;
        let half = Kind::ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT16;
        self.near[0] = over(api, &mut self.picture, &shapes[0], float)?;
        self.near[1] = over(api, &mut self.mask, &mask_shape, float)?;

        // SAFETY: the device the session was made for; its memory lives as long as `env`.
        let gpu = unsafe {
            (api.EpDevice_MemoryInfo)(
                device,
                ort_sys::OrtDeviceMemoryType::OrtDeviceMemoryType_DEFAULT,
            )
        };
        let mut allocator = null_mut();
        ort!(api, GetSharedAllocator(env, gpu, &mut allocator));
        if allocator.is_null() {
            return Err("the graphics card gives no memory".into());
        }
        // The steps are recorded once and played for each picture, which needs the same buffers every time.
        for at in 0..5 {
            let kind = if at == 0 { float } else { half };
            let out = if at == 0 { &mask_shape } else { &shapes[at] };
            let (input, output) = (&mut self.inputs[at], &mut self.outputs[at]);
            ort!(
                api,
                CreateTensorAsOrtValue(allocator, shapes[at].as_ptr(), 4, kind, input)
            );
            ort!(
                api,
                CreateTensorAsOrtValue(allocator, out.as_ptr(), 4, kind, output)
            );
            ort!(api, BindInput(self.binding, INPUTS[at].as_ptr(), *input));
            ort!(api, BindOutput(self.binding, OUTPUTS[at].as_ptr(), *output));
            if at > 0 {
                // It remembers nothing yet.
                self.clear(&shapes[at], self.inputs[at])?;
            }
        }
        Ok(())
    }

    fn session(&mut self, options: *mut ort_sys::OrtSessionOptions) -> Result<(), String> {
        let &Runtime { api, env, device } = self.runtime;
        for (level, shape) in shapes(self.size).iter().enumerate() {
            for (name, side) in [("h", shape[2]), ("w", shape[3])] {
                let name = CString::new(format!("{name}{level}")).map_err(|e| e.to_string())?;
                ort!(
                    api,
                    AddFreeDimensionOverrideByName(options, name.as_ptr(), side)
                );
            }
        }
        let (keys, values) = ([c"enableGraphCapture".as_ptr()], [c"1".as_ptr()]);
        ort!(
            api,
            SessionOptionsAppendExecutionProvider_V2(
                options,
                env,
                &device,
                1,
                keys.as_ptr(),
                values.as_ptr(),
                1
            )
        );
        let model = MODEL.as_ptr().cast();
        ort!(
            api,
            CreateSessionFromArray(env, model, MODEL.len(), options, &mut self.session)
        );
        Ok(())
    }

    /// Fills `value`, half floats of `shape` on the graphics card, with zeros.
    fn clear(&self, shape: &[i64; 4], value: *mut OrtValue) -> Result<(), String> {
        let api = self.runtime.api;
        let mut zeros = vec![0u16; shape.iter().product::<i64>() as usize];
        let half = Kind::ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT16;
        let near = over(api, &mut zeros, shape, half)?;
        let copied = self.copy(&[near], &[value]);
        // SAFETY: made above and used no more.
        unsafe { (api.ReleaseValue)(near) };
        copied
    }

    fn copy(&self, from: &[*mut OrtValue], to: &[*mut OrtValue]) -> Result<(), String> {
        let &Runtime { api, env, .. } = self.runtime;
        ort!(
            api,
            CopyTensors(
                env,
                from.as_ptr().cast(),
                to.as_ptr().cast_mut().cast(),
                null_mut(),
                from.len()
            )
        );
        Ok(())
    }

    /// Finds the people of `picture`, given the pictures before it, and leaves them in `mask`.
    pub fn run(&mut self) -> Result<(), String> {
        let _card = card();
        let api = self.runtime.api;
        self.copy(&self.near[..1], &self.inputs[..1])?;
        ort!(api, RunWithBinding(self.session, ptr::null(), self.binding));
        self.copy(&self.outputs[1..], &self.inputs[1..])?;
        self.copy(&self.outputs[..1], &self.near[1..])
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        let _card = card();
        let api = self.runtime.api;
        // SAFETY: each was made by ONNX Runtime or is null, which it ignores, and is released once.
        unsafe {
            (api.ReleaseIoBinding)(self.binding);
            for value in self.near.into_iter().chain(self.inputs).chain(self.outputs) {
                (api.ReleaseValue)(value);
            }
            (api.ReleaseSession)(self.session);
        }
    }
}

/// The shapes of the picture, of `size`, and of the four memories, each half the one before.
fn shapes(size: (u32, u32)) -> [[i64; 4]; 5] {
    let (mut width, mut height) = (i64::from(size.0), i64::from(size.1));
    CHANNELS.map(|channels| {
        let shape = [1, channels, height, width];
        (width, height) = ((width + 1) / 2, (height + 1) / 2);
        shape
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_memory_is_half_the_one_before() {
        let shapes = shapes((512, 288));
        assert_eq!(shapes[0], [1, 3, 288, 512]);
        assert_eq!(shapes[1], [1, 16, 144, 256]);
        assert_eq!(shapes[4], [1, 64, 18, 32]);
    }
}
