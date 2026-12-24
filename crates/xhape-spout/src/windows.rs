//! Spout on Windows: named shared memory, and Direct3D 11 textures opened by a shared handle.

use std::ffi::CString;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX, D3D11_TEXTURE2D_DESC,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE as HIGH_PERFORMANCE, IDXGIAdapter,
    IDXGIFactory6, IDXGIKeyedMutex, IDXGIResource,
};
use windows::Win32::System::Memory::{
    CreateFileMappingA, FILE_MAP_ALL_ACCESS, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS,
    MapViewOfFile, OpenFileMappingA, PAGE_READWRITE, UnmapViewOfFile, VirtualQuery,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueA};
use windows::Win32::System::Threading::{
    CreateMutexA, CreateSemaphoreA, ReleaseMutex, ReleaseSemaphore, WaitForSingleObject,
};
use windows::core::{Interface, PCSTR, s};
use xhape_core::SharedTarget;

use crate::protocol::{INFO_LEN, Info, NAME_LEN, names, own_name, shown, to_bgrx, write_names};
use crate::{Frame, Target, locked};
use gpu::{Gpu, Kept, Pool, Reader, Targets};

#[path = "gpu.rs"]
mod gpu;

const LIST: &str = "SpoutSenderNames";
const ACTIVE: &str = "ActiveSenderName";
/// How long to wait for another program to let go of what it holds, as Spout itself does.
const PATIENCE_MS: u32 = 67;
/// How long before a sender that is not there is looked for again.
const RETRY: Duration = Duration::from_millis(250);
/// How long between two looks at a sender that counts its pictures, and at one that does not.
const LOOK: Duration = Duration::from_millis(2);
const LOOK_UNCOUNTED: Duration = Duration::from_millis(16);

/// A handle closed when it is dropped.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Owned {
    /// Waits for the object; whether it was got. A program that died holding a mutex leaves it.
    fn wait(&self, ms: u32) -> bool {
        // SAFETY: the handle is open.
        let waited = unsafe { WaitForSingleObject(self.0, ms) };
        waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED
    }

    /// Runs `work` holding this mutex; `None` when another program did not let go of it in time.
    fn holding<T>(&self, work: impl FnOnce() -> T) -> Option<T> {
        self.wait(PATIENCE_MS).then(|| {
            let result = work();
            // SAFETY: this thread holds the mutex.
            let _ = unsafe { ReleaseMutex(self.0) };
            result
        })
    }
}

/// `name` and what follows it, as the name of a system object.
fn object(name: &[u8], after: &str) -> Option<CString> {
    CString::new([name, after.as_bytes()].concat()).ok()
}

fn text(name: &CString) -> PCSTR {
    PCSTR(name.as_ptr().cast())
}

fn mutex(name: &[u8], after: &str) -> Option<Owned> {
    let name = object(name, after)?;
    // SAFETY: the name is nul-terminated and outlives the call.
    unsafe { CreateMutexA(None, false, text(&name)) }
        .ok()
        .map(Owned)
}

/// The semaphore whose count is that of the pictures of the sender `name`, plus one.
fn semaphore(name: &[u8]) -> Option<Owned> {
    let name = object(name, "_Count_Semaphore")?;
    // SAFETY: the name is nul-terminated and outlives the call.
    unsafe { CreateSemaphoreA(None, 1, i32::MAX, text(&name)) }
        .ok()
        .map(Owned)
}

/// A piece of named shared memory and the mutex that guards it.
struct Shared {
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
    guard: Owned,
    _map: Owned,
}

impl Shared {
    /// Opens the memory called `name`, made with `len` bytes when there is none.
    fn create(name: &[u8], len: usize) -> Option<Self> {
        let object = object(name, "")?;
        // SAFETY: the name is nul-terminated and outlives the call.
        let map = unsafe {
            CreateFileMappingA(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                len as u32,
                text(&object),
            )
        };
        Self::view(name, Owned(map.ok()?))
    }

    /// Opens the memory called `name`, if there is one.
    fn open(name: &[u8]) -> Option<Self> {
        let object = object(name, "")?;
        // SAFETY: the name is nul-terminated and outlives the call.
        let map = unsafe { OpenFileMappingA(FILE_MAP_ALL_ACCESS.0, false, text(&object)) };
        Self::view(name, Owned(map.ok()?))
    }

    fn view(name: &[u8], map: Owned) -> Option<Self> {
        let guard = mutex(name, "_mutex")?;
        // SAFETY: the map is open; it is all seen, and unmapped when this is dropped.
        let view = unsafe { MapViewOfFile(map.0, FILE_MAP_ALL_ACCESS, 0, 0, 0) };
        if view.Value.is_null() {
            return None;
        }
        let mut region = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: the view is mapped, and `region` has room for the answer.
        unsafe {
            VirtualQuery(
                Some(view.Value),
                &mut region,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        Some(Self {
            view,
            // Another program made it, with a size of its own.
            len: region.RegionSize,
            guard,
            _map: map,
        })
    }

    /// Copies the memory out.
    fn read(&self) -> Option<Vec<u8>> {
        self.guard.holding(|| self.bytes())
    }

    /// Changes the memory with nobody else looking.
    fn change<T>(&self, change: impl FnOnce(&mut [u8]) -> T) -> Option<T> {
        self.guard.holding(|| {
            let mut bytes = self.bytes();
            let result = change(&mut bytes);
            // SAFETY: the view is mapped for `len` bytes, and its mutex is held.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.view.Value.cast(), self.len)
            };
            result
        })
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0; self.len];
        // SAFETY: the view is mapped for `len` bytes, and its mutex is held.
        unsafe {
            std::ptr::copy_nonoverlapping(self.view.Value.cast(), bytes.as_mut_ptr(), self.len);
        }
        bytes
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: the view is ours and is unmapped once.
        let _ = unsafe { UnmapViewOfFile(self.view) };
    }
}

/// The names in the list whose sender is alive: a program that died leaves its own behind.
fn alive() -> Vec<Vec<u8>> {
    let list = Shared::open(LIST.as_bytes()).and_then(|list| list.read());
    names(&list.unwrap_or_default())
        .into_iter()
        .filter(|name| Shared::open(name).is_some())
        .collect()
}

pub fn sources() -> Vec<String> {
    alive().iter().map(|name| shown(name)).collect()
}

/// Tells the programs that follow the active sender that it is `name`; the answer keeps it told.
fn activate(name: &[u8]) -> Option<Shared> {
    let active = Shared::create(ACTIVE.as_bytes(), NAME_LEN)?;
    active.change(|bytes| write_names(&mut bytes[..NAME_LEN], &[name.to_vec()]))?;
    Some(active)
}

/// The texture of another program, opened, and where its pictures are copied to.
struct Opened {
    info: Info,
    texture: ID3D11Texture2D,
    keyed: Option<IDXGIKeyedMutex>,
    reader: Arc<Reader>,
    /// Keeps the pictures inside the GPU, where the screens may open them.
    pool: Option<Pool>,
    access: Option<Owned>,
    counter: Option<Owned>,
    /// The count of pictures at the last one read.
    counted: i32,
}

impl Opened {
    fn new(name: &[u8], info: Info) -> Option<Self> {
        let open = |gpu: Gpu| {
            let mut texture = None::<ID3D11Texture2D>;
            // SAFETY: a handle that is not one of a texture is answered with an error.
            unsafe {
                gpu.device
                    .OpenSharedResource(gpu::legacy(info.handle), &mut texture)
            }
            .ok()?;
            Some((gpu, texture?))
        };
        // A texture opens only on the GPU it was made on. The first one tried is the one the screens
        // choose, which is where a picture need not leave the GPU.
        // SAFETY: the calls have no requirements.
        let on_any = || unsafe {
            let factory: IDXGIFactory6 = CreateDXGIFactory1().ok()?;
            let nth = |at| {
                factory
                    .EnumAdapterByGpuPreference(at, HIGH_PERFORMANCE)
                    .ok()
            };
            (0..)
                .map_while(nth)
                .find_map(|adapter: IDXGIAdapter| Gpu::new(Some(&adapter)).and_then(open))
        };
        let (gpu, texture) = on_any().or_else(|| Gpu::new(None).and_then(open))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the texture is alive and `desc` has room for the answer.
        unsafe { texture.GetDesc(&mut desc) };
        let reader = Arc::new(Reader::new(Arc::new(gpu), &desc)?);
        let keyed = if desc.MiscFlags & D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0 as u32 != 0 {
            texture.cast().ok()
        } else {
            None
        };
        Some(Self {
            info,
            texture,
            keyed,
            pool: xhape_core::d3d12_decode_requested()
                .then(|| Pool::new(Arc::clone(&reader)))
                .flatten(),
            reader,
            access: mutex(name, "_SpoutAccessMutex"),
            counter: semaphore(name),
            counted: -1,
        })
    }

    /// Whether there is a picture not read yet. A sender that does not count them always has one.
    fn new_picture(&mut self) -> bool {
        let Some(counter) = &self.counter else {
            return true;
        };
        let mut count = 0;
        // SAFETY: the semaphore is open; what was taken from it is given back.
        if !counter.wait(0) || unsafe { ReleaseSemaphore(counter.0, 1, Some(&mut count)) }.is_err()
        {
            return false;
        }
        std::mem::replace(&mut self.counted, count) != count || count == 0
    }

    /// Whether [`Self::new_picture`] can tell one picture from the next.
    fn counts(&self) -> bool {
        self.counter.is_some() && self.counted > 0
    }

    /// Runs `copy` while its sender leaves the texture alone; whether it did.
    fn guarded(&self, copy: &dyn Fn()) -> bool {
        if let Some(keyed) = &self.keyed {
            // SAFETY: it is released by the same thread, right after. A timeout is a success
            // code other than 0, so it is told apart by asking the vtable's own answer.
            let held = unsafe {
                (Interface::vtable(keyed).AcquireSync)(Interface::as_raw(keyed), 0, PATIENCE_MS)
            };
            if held.0 != 0 {
                return false;
            }
            copy();
            // SAFETY: held since just above.
            let _ = unsafe { keyed.ReleaseSync(0) };
            true
        } else if let Some(access) = &self.access {
            access.holding(copy).is_some()
        } else {
            copy();
            true
        }
    }

    /// The picture, as the one number `index`: inside the GPU, or read to memory. `Ok(None)` when its
    /// sender did not let go of it, `Err` when the GPU is lost.
    fn picture(&mut self, index: u64) -> Result<Option<Frame>, ()> {
        let (width, height) = self.reader.size();
        let frame = |rgba: Vec<u8>, shared| Frame {
            index,
            width,
            height,
            rgba: rgba.into(),
            shared,
            alpha: self.reader.alpha(),
        };
        if let Some(mut pool) = self.pool.take() {
            let kept = pool.keep(&self.texture, |copy| self.guarded(copy));
            self.pool = Some(pool);
            match kept {
                Kept::Picture(shared) => return Ok(Some(frame(Vec::new(), Some(shared)))),
                Kept::Held => return Ok(None),
                Kept::Lost => return Err(()),
                Kept::Full => {}
            }
        }
        let read = self.reader.read(&self.texture, |copy| self.guarded(copy))?;
        Ok(read.map(|rgba| frame(rgba, None)))
    }
}

pub fn receive(name: String, stopped: mpsc::Receiver<()>, latest: Arc<Mutex<Option<Frame>>>) {
    // No thread is the same as a sender that is not there: it shows nothing.
    let _ = thread::Builder::new()
        .name("xhape-spout-receive".into())
        .spawn(move || {
            let mut wait = Duration::ZERO;
            let mut index = 0;
            let (mut found, mut opened) = (None::<Vec<u8>>, None::<Opened>);
            while matches!(stopped.recv_timeout(wait), Err(RecvTimeoutError::Timeout)) {
                wait = RETRY;
                if found.is_none() {
                    found = alive().into_iter().find(|raw| shown(raw) == name);
                }
                let Some(raw) = &found else {
                    continue;
                };
                // The description goes away with its sender, so it is never held open here.
                let Some(shared) = Shared::open(raw) else {
                    (found, opened) = (None, None);
                    continue;
                };
                let info = shared.read().and_then(|bytes| Info::read(&bytes));
                drop(shared);
                let Some(info) = info else {
                    continue;
                };
                if opened.as_ref().is_none_or(|opened| opened.info != info) {
                    opened = Opened::new(raw, info);
                }
                let Some(open) = &mut opened else {
                    continue;
                };
                let new = open.new_picture();
                wait = if open.counts() { LOOK } else { LOOK_UNCOUNTED };
                if !new {
                    continue;
                }
                match open.picture(index + 1) {
                    Ok(Some(frame)) => {
                        index += 1;
                        *locked(&latest) = Some(frame);
                    }
                    // Its picture is still to be read.
                    Ok(None) => open.counted = -1,
                    Err(()) => opened = None,
                }
            }
        });
}

/// What the other programs find: the name in the list, the description, and what guards the texture.
struct Published {
    name: Vec<u8>,
    list: Shared,
    info: Shared,
    access: Owned,
    counter: Owned,
    _active: Option<Shared>,
}

impl Published {
    /// Puts `name` in the list, or the first of `name_1`, `name_2`… that is free.
    fn new(name: &str) -> Option<Self> {
        let list = Shared::create(LIST.as_bytes(), most_senders() * NAME_LEN)?;
        let (name, info) = list.change(|bytes| {
            let mut listed = names(bytes);
            listed.retain(|other| Shared::open(other).is_some());
            if (listed.len() + 1) * NAME_LEN > bytes.len() {
                return None;
            }
            let name = std::iter::once(name.to_owned())
                .chain((1..).map(|at| format!("{name}_{at}")))
                .map(String::into_bytes)
                .find(|name| !listed.contains(name))?;
            let info = Shared::create(&name, INFO_LEN)?;
            listed.push(name.clone());
            write_names(bytes, &listed);
            Some((name, info))
        })??;
        let access = mutex(&name, "_SpoutAccessMutex")?;
        Some(Self {
            counter: semaphore(&name)?,
            access,
            list,
            info,
            _active: activate(&name),
            name,
        })
    }
}

impl Published {
    /// Tells the other programs that there is one more picture.
    fn count(&self) {
        // One is taken and two are given: one more, without ever holding the count.
        if self.counter.wait(0) {
            // SAFETY: the semaphore is open.
            let _ = unsafe { ReleaseSemaphore(self.counter.0, 2, None) };
        }
    }
}

impl Drop for Published {
    fn drop(&mut self) {
        let next = self.list.change(|bytes| {
            let mut listed = names(bytes);
            listed.retain(|other| *other != self.name);
            write_names(bytes, &listed);
            listed.into_iter().next()
        });
        let active = Shared::open(ACTIVE.as_bytes()).and_then(|active| active.read());
        if let Some(Some(next)) = next
            && active.is_some_and(|active| names(&active[..NAME_LEN]).contains(&self.name))
        {
            activate(&next);
        }
    }
}

/// How many senders the list has room for, which the user can change in Spout's own settings.
fn most_senders() -> usize {
    let (mut most, mut len) = (0u32, size_of::<u32>() as u32);
    // SAFETY: the names are nul-terminated and the value has room for the four bytes asked for.
    let read = unsafe {
        RegGetValueA(
            HKEY_CURRENT_USER,
            s!("Software\\Leading Edge\\Spout"),
            s!("MaxSenders"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut most).cast()),
            Some(&mut len),
        )
    };
    if read.is_ok() && (1..=4096).contains(&most) {
        most as usize
    } else {
        64
    }
}

pub struct Sender {
    name: String,
    /// The adapter asked for; without one, the system's first GPU.
    adapter: Option<u64>,
    gpu: Gpu,
    texture: Option<((u32, u32), ID3D11Texture2D)>,
    published: Option<Published>,
    /// The textures a screen is drawn into, once it is shared inside the GPU.
    targets: Option<Targets>,
    pixels: Vec<u8>,
}

// SAFETY: the handles and the view belong to the process, not to a thread; a mutex is given back
// before the call that took it ends; and the textures are used by one thread at a time, as
// `&mut self` ensures.
unsafe impl Send for Sender {}

impl Sender {
    pub fn new(name: &str, adapter: Option<u64>) -> Option<Self> {
        Some(Self {
            name: own_name(name),
            adapter,
            gpu: Self::gpu(adapter)?,
            texture: None,
            published: None,
            targets: None,
            pixels: Vec::new(),
        })
    }

    fn gpu(adapter: Option<u64>) -> Option<Gpu> {
        adapter.map_or_else(|| Gpu::new(None), Gpu::on)
    }

    pub fn target(&mut self, size: (u32, u32), adapter_luid: u64) -> Target {
        if self.renew().is_none() || self.gpu.luid() != adapter_luid {
            return Target::Elsewhere;
        }
        let targets = match &mut self.targets {
            Some(targets) if targets.size() == size => targets,
            other => other.insert(Targets::new(size)),
        };
        match targets.next(&self.gpu) {
            Some(target) => Target::Ready(target),
            None if targets.work() => Target::Busy,
            None => Target::Elsewhere,
        }
    }

    pub fn share(&mut self, target: &SharedTarget) -> bool {
        let mut shared = || {
            // One drawn before the size changed is left out.
            self.targets.as_ref().filter(|t| t.size() == target.size)?;
            self.publish(target.size)?;
            let (published, (_, texture)) = (self.published.as_ref()?, self.texture.as_ref()?);
            self.targets
                .as_ref()?
                .copy(&self.gpu, target, texture, |copy| {
                    published.access.holding(copy).is_some()
                })
                .then(|| published.count())
        };
        shared().is_some()
    }

    pub fn video(&mut self, size: (u32, u32), rgba: &[u8]) -> bool {
        let mut shared = || {
            self.renew()?;
            self.publish(size)?;
            to_bgrx(rgba, &mut self.pixels);
            let (published, (_, texture)) = (self.published.as_ref()?, self.texture.as_ref()?);
            let context = locked(&self.gpu.context);
            // SAFETY: `pixels` holds the rows of the whole texture, `width * 4` bytes apart.
            published.access.holding(|| unsafe {
                context.UpdateSubresource(
                    texture,
                    0,
                    None,
                    self.pixels.as_ptr().cast(),
                    size.0 * 4,
                    0,
                );
                context.Flush();
            })?;
            published.count();
            Some(())
        };
        shared().is_some()
    }

    /// Goes on with another device when the one it had is lost.
    fn renew(&mut self) -> Option<()> {
        if self.gpu.lost() {
            self.gpu = Self::gpu(self.adapter)?;
            (self.texture, self.targets) = (None, None);
        }
        Some(())
    }

    /// Makes the texture the other programs open, of `size`, and tells them of it.
    fn publish(&mut self, size: (u32, u32)) -> Option<()> {
        if self.published.is_none() {
            self.published = Some(Published::new(&self.name)?);
        }
        if self.texture.as_ref().is_some_and(|(old, _)| *old == size) {
            return Some(());
        }
        let texture = self.gpu.texture(&gpu::drawable(
            size,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_RESOURCE_MISC_SHARED.0 as u32,
        ))?;
        // SAFETY: the texture is alive.
        let handle = unsafe { texture.cast::<IDXGIResource>().ok()?.GetSharedHandle() }.ok()?;
        let info = Info {
            // Handles of shared textures have 32 bits, whatever the program.
            handle: handle.0 as usize as u32,
            width: size.0,
            height: size.1,
            format: DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
        };
        let path = std::env::current_exe().unwrap_or_default();
        let bytes = info.bytes(path.to_string_lossy().as_bytes());
        self.published
            .as_ref()?
            .info
            .change(|shared| shared[..INFO_LEN].copy_from_slice(&bytes))?;
        self.texture = Some((size, texture));
        Some(())
    }
}
