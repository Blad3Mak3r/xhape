//! Spout on Windows: named shared memory, and Direct3D 11 textures opened by a shared handle.

use std::ffi::{CString, c_void};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HMODULE, INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice,
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, IDXGIKeyedMutex, IDXGIResource,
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

use crate::protocol::{
    INFO_LEN, Info, Layout, NAME_LEN, names, own_name, shown, to_bgrx, write_names,
};
use crate::{Frame, locked};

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

/// A device on `adapter`, or on the system's first GPU, or drawn by software without one.
fn device(adapter: Option<&IDXGIAdapter>) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    let kinds: &[_] = match adapter {
        Some(_) => &[D3D_DRIVER_TYPE_UNKNOWN],
        None => &[D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP],
    };
    kinds.iter().find_map(|&kind| {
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
    })
}

/// The texture of another program, opened, and the one its pictures are read through.
struct Opened {
    info: Info,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    keyed: Option<IDXGIKeyedMutex>,
    size: (u32, u32),
    layout: Layout,
    access: Option<Owned>,
    counter: Option<Owned>,
    /// The count of pictures at the last one read.
    counted: i32,
}

impl Opened {
    fn new(name: &[u8], info: Info) -> Option<Self> {
        let handle = HANDLE(info.handle as usize as *mut c_void);
        let open = |(device, context): (ID3D11Device, ID3D11DeviceContext)| {
            let mut texture = None::<ID3D11Texture2D>;
            // SAFETY: a handle that is not one of a texture is answered with an error.
            unsafe { device.OpenSharedResource(handle, &mut texture) }.ok()?;
            Some((device, context, texture?))
        };
        // A texture opens only on the GPU it was made on.
        // SAFETY: the calls have no requirements.
        let (device, context, texture) = device(None).and_then(open).or_else(|| unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            (0..)
                .map_while(|at| factory.EnumAdapters(at).ok())
                .find_map(|adapter| device(Some(&adapter)).and_then(open))
        })?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the texture is alive and `desc` has room for the answer.
        unsafe { texture.GetDesc(&mut desc) };
        let layout = Layout::of(desc.Format.0)?;
        let keyed = if desc.MiscFlags & D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0 as u32 != 0 {
            texture.cast().ok()
        } else {
            None
        };
        let staging = texture_of(
            &device,
            &D3D11_TEXTURE2D_DESC {
                MipLevels: 1,
                ArraySize: 1,
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..desc
            },
        )?;
        Some(Self {
            info,
            context,
            texture,
            staging,
            keyed,
            size: (desc.Width, desc.Height),
            layout,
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

    /// Reads the picture. `Ok(None)` when its sender did not let go of it, `Err` when the GPU is lost.
    fn read(&self) -> Result<Option<Vec<u8>>, ()> {
        // SAFETY: both textures are of the same device, size and format.
        let copy = || unsafe {
            self.context.CopyResource(&self.staging, &self.texture);
            self.context.Flush();
        };
        let copied = if let Some(keyed) = &self.keyed {
            // SAFETY: it is released by the same thread, right after. A timeout is a success
            // code other than 0, so it is told apart by asking the vtable's own answer.
            let held = unsafe {
                (Interface::vtable(keyed).AcquireSync)(Interface::as_raw(keyed), 0, PATIENCE_MS)
            };
            (held.0 == 0).then(|| {
                copy();
                // SAFETY: held since just above.
                let _ = unsafe { keyed.ReleaseSync(0) };
            })
        } else if let Some(access) = &self.access {
            access.holding(copy)
        } else {
            copy();
            Some(())
        };
        if copied.is_none() {
            return Ok(None);
        }
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: a staging texture that is not mapped; `mapped` has room for the answer.
        unsafe {
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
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
        unsafe { self.context.Unmap(&self.staging, 0) };
        Ok(Some(rgba))
    }
}

fn texture_of(device: &ID3D11Device, desc: &D3D11_TEXTURE2D_DESC) -> Option<ID3D11Texture2D> {
    let mut texture = None;
    // SAFETY: the description and the place for the answer outlive the call.
    unsafe { device.CreateTexture2D(desc, None, Some(&mut texture)) }.ok()?;
    texture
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
                match open.read() {
                    Ok(Some(rgba)) => {
                        index += 1;
                        *locked(&latest) = Some(Frame {
                            index,
                            width: open.size.0,
                            height: open.size.1,
                            rgba: rgba.into(),
                            alpha: open.layout.alpha(),
                        });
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
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    texture: Option<((u32, u32), ID3D11Texture2D)>,
    published: Option<Published>,
    pixels: Vec<u8>,
}

// SAFETY: the handles and the view belong to the process, not to a thread; a mutex is given back
// before the call that took it ends; and the device context is used by one thread at a time, as
// `&mut self` ensures.
unsafe impl Send for Sender {}

impl Sender {
    pub fn new(name: &str) -> Option<Self> {
        let (device, context) = device(None)?;
        Some(Self {
            name: own_name(name),
            device,
            context,
            texture: None,
            published: None,
            pixels: Vec::new(),
        })
    }

    pub fn video(&mut self, size: (u32, u32), rgba: &[u8]) -> bool {
        self.share(size, rgba).is_some()
    }

    fn share(&mut self, size: (u32, u32), rgba: &[u8]) -> Option<()> {
        // SAFETY: the device is alive.
        if unsafe { self.device.GetDeviceRemovedReason() }.is_err() {
            (self.device, self.context) = device(None)?;
            self.texture = None;
        }
        if self.published.is_none() {
            self.published = Some(Published::new(&self.name)?);
        }
        let published = self.published.as_ref()?;
        if self.texture.as_ref().is_none_or(|(old, _)| *old != size) {
            let texture = texture_of(
                &self.device,
                &D3D11_TEXTURE2D_DESC {
                    Width: size.0,
                    Height: size.1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
                },
            )?;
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
            published
                .info
                .change(|shared| shared[..INFO_LEN].copy_from_slice(&bytes))?;
            self.texture = Some((size, texture));
        }
        let (_, texture) = self.texture.as_ref()?;
        to_bgrx(rgba, &mut self.pixels);
        // SAFETY: `pixels` holds the rows of the whole texture, `width * 4` bytes apart.
        published.access.holding(|| unsafe {
            self.context.UpdateSubresource(
                texture,
                0,
                None,
                self.pixels.as_ptr().cast(),
                size.0 * 4,
                0,
            );
            self.context.Flush();
        })?;
        // One is taken and two are given: one more picture, without ever holding the count.
        if published.counter.wait(0) {
            // SAFETY: the semaphore is open.
            let _ = unsafe { ReleaseSemaphore(published.counter.0, 2, None) };
        }
        Some(())
    }
}
