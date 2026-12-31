//! Pictures that stay in the GPU texture they were decoded into, or that another program shares (see
//! [`xhape_core::SharedPicture`]). A screen on the same Windows adapter, drawing through DX12, opens
//! the texture and reads it, planes in the YUV pass and colours in a copy pass, with no copy to
//! memory; any other screen reads the picture's copy. It draws into a [`SharedTarget`] the same way.
//!
//! The wgpu texture is made again for every picture: its owner leaves the texture in the COMMON
//! state, so each use is a first one, wgpu's barrier goes from COMMON (`TextureUses::UNINITIALIZED`)
//! to the state of the use, and no state is remembered that the owner would not share.

use std::sync::Arc;

use xhape_core::{SharedPicture, SharedTarget};

use crate::timing::ImportRefusal;

/// How many draws a picture stays held after the one that read it, for the GPU to be done with its
/// texture before the decoder reuses it. A surface queues at most a few frames ahead.
const KEEP_FRAMES: u64 = 4;

/// A shared picture as views of its texture.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum Imported {
    /// The planes, to read in the YUV pass.
    Planes {
        luma: wgpu::TextureView,
        chroma: wgpu::TextureView,
        format: xhape_core::Yuv420,
    },
    /// The colours, to read in [`Shared::copy`].
    Colours(wgpu::TextureView),
}

/// What a screen keeps of the textures it opened.
#[derive(Default)]
pub(crate) struct Shared {
    /// Counts the draws.
    frame: u64,
    /// Pictures opened in place, and pictures this screen could not open (so were copied to memory),
    /// since [`Self::take_counts`].
    opened_count: u32,
    copied_count: u32,
    /// Why the first picture not opened since [`Self::take_counts`] was refused.
    refusal: Option<ImportRefusal>,
    /// The pictures read lately, with the draw that read them.
    held: std::collections::VecDeque<(u64, Arc<dyn SharedPicture>)>,
    /// Copies colours from one texture to another of its own format, by the format written.
    copiers: Vec<(wgpu::TextureFormat, wgpu::util::TextureBlitter)>,
    #[cfg(windows)]
    opened: std::collections::HashMap<u64, Opened>,
    /// The textures a Vulkan screen opened, with the draw that last read each (see [`crate::vulkan_import`]).
    #[cfg(windows)]
    opened_vulkan: std::collections::HashMap<u64, (wgpu::Texture, u64)>,
}

#[cfg(windows)]
struct Opened {
    resource: windows::Win32::Graphics::Direct3D12::ID3D12Resource,
    used: u64,
    /// What it is read as in the draw that made it, so that a picture shown twice is one texture.
    read: Option<(u64, wgpu::Texture)>,
}

/// DX12 for every screen (windows and offscreen monitors) when pictures are to be shared and the
/// system has a DX12 adapter, decided once: only a DX12 device opens the decoder's textures, and wgpu
/// picks Vulkan first on Windows. A screen left on Vulkan copies every 4K picture to memory.
/// `None` leaves wgpu's choice (and `WGPU_BACKEND` always wins).
pub(crate) fn backend() -> Option<wgpu::Backends> {
    static CHOICE: std::sync::OnceLock<Option<wgpu::Backends>> = std::sync::OnceLock::new();
    *CHOICE.get_or_init(|| {
        if xhape_core::vulkan_trial().is_some() {
            return Some(wgpu::Backends::VULKAN);
        }
        if !cfg!(windows)
            || !xhape_core::d3d12_decode_requested()
            || wgpu::Backends::from_env().is_some()
        {
            return None;
        }
        let probe = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let found = pollster::block_on(probe.enumerate_adapters(wgpu::Backends::DX12));
        (!found.is_empty()).then_some(wgpu::Backends::DX12)
    })
}

/// The features a screen asks of the adapter to open pictures, where it has them.
pub(crate) fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
    #[cfg(windows)]
    if xhape_core::vulkan_trial().is_some() {
        return adapter.features() & crate::vulkan_import::FEATURES;
    }
    if cfg!(windows) && xhape_core::d3d12_decode_requested() {
        adapter.features()
            & (wgpu::Features::TEXTURE_FORMAT_NV12 | wgpu::Features::TEXTURE_FORMAT_P010)
    } else {
        wgpu::Features::empty()
    }
}

/// The device of a screen that opens the images of Vulkan Video, in that trial.
pub(crate) fn trial_device(
    adapter: &wgpu::Adapter,
    descriptor: &wgpu::DeviceDescriptor<'_>,
) -> Option<Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError>> {
    #[cfg(windows)]
    if xhape_core::vulkan_trial() == Some(xhape_core::VulkanTrial::Video) {
        return crate::vulkan_import::request_device(adapter, descriptor);
    }
    let _ = (adapter, descriptor);
    None
}

impl Shared {
    /// A draw starts: the pictures read long ago are let go, with the textures not used since.
    pub(crate) fn begin_frame(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        while self
            .held
            .front()
            .is_some_and(|(used, _)| used + KEEP_FRAMES < frame)
        {
            self.held.pop_front();
        }
        #[cfg(windows)]
        self.opened
            .retain(|_, opened| opened.used + 2 * KEEP_FRAMES >= frame);
        #[cfg(windows)]
        self.opened_vulkan
            .retain(|_, (_, used)| *used + 2 * KEEP_FRAMES >= frame);
    }

    /// The pictures opened and the ones not opened since the last call.
    pub(crate) fn take_counts(&mut self) -> (u32, u32, Option<ImportRefusal>) {
        (
            std::mem::take(&mut self.opened_count),
            std::mem::take(&mut self.copied_count),
            self.refusal.take(),
        )
    }

    /// Draws `from` over all of `to`, a texture of `format` with the same size, as it is.
    pub(crate) fn copy(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        from: &wgpu::TextureView,
        (to, format): (&wgpu::TextureView, wgpu::TextureFormat),
    ) {
        let at = self.copiers.iter().position(|(f, _)| *f == format);
        let at = at.unwrap_or_else(|| {
            let copier = wgpu::util::TextureBlitter::new(device, format);
            self.copiers.push((format, copier));
            self.copiers.len() - 1
        });
        self.copiers[at].1.copy(device, encoder, from, to);
    }

    /// Leaves `texture`, of another device, in the COMMON state its owner takes it in, which is
    /// where the one a window presents is left too.
    pub(crate) fn give_back(encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture) {
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture,
                selector: None,
                state: wgpu::TextureUses::PRESENT,
            }),
        );
    }

    /// `picture` as views of its own texture; `None` when this device cannot
    /// open it (not DX12, another adapter, a format it lacks): the caller reads its copy then.
    /// Counts the outcome either way.
    pub(crate) fn import(
        &mut self,
        device: &wgpu::Device,
        picture: &Arc<dyn SharedPicture>,
    ) -> Option<Imported> {
        match self.try_import(device, picture) {
            Ok(imported) => {
                self.opened_count += 1;
                Some(imported)
            }
            Err(refusal) => {
                self.copied_count += 1;
                self.refusal.get_or_insert(refusal);
                None
            }
        }
    }

    #[cfg(windows)]
    fn try_import(
        &mut self,
        device: &wgpu::Device,
        picture: &Arc<dyn SharedPicture>,
    ) -> Result<Imported, ImportRefusal> {
        use wgpu::{Features, TextureAspect, TextureFormat};
        use xhape_core::SharedFormat;

        if xhape_core::vulkan_trial().is_some() {
            return self.import_vulkan(device, picture);
        }
        let (texture_format, needs) = match picture.format() {
            SharedFormat::Yuv(format) if format.wide => (
                TextureFormat::P010,
                Features::TEXTURE_FORMAT_P010 | Features::TEXTURE_FORMAT_16BIT_NORM,
            ),
            SharedFormat::Yuv(_) => (TextureFormat::NV12, Features::TEXTURE_FORMAT_NV12),
            SharedFormat::Rgba => (TextureFormat::Rgba8UnormSrgb, Features::empty()),
            SharedFormat::Bgra => (TextureFormat::Bgra8UnormSrgb, Features::empty()),
        };
        if !device.features().contains(needs) {
            return Err(ImportRefusal::MissingFormat);
        }
        let texture = self.open_dx12(device, picture, texture_format)?;
        let view = |aspect, format| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("shared picture"),
                format: Some(format),
                dimension: Some(wgpu::TextureViewDimension::D2),
                aspect,
                base_mip_level: 0,
                mip_level_count: Some(1),
                base_array_layer: picture.array_layer(),
                array_layer_count: Some(1),
                usage: None,
            })
        };
        let imported = match picture.format() {
            SharedFormat::Yuv(format) => {
                let (luma, chroma) = if format.wide {
                    (TextureFormat::R16Unorm, TextureFormat::Rg16Unorm)
                } else {
                    (TextureFormat::R8Unorm, TextureFormat::Rg8Unorm)
                };
                Imported::Planes {
                    luma: view(TextureAspect::Plane0, luma),
                    chroma: view(TextureAspect::Plane1, chroma),
                    format,
                }
            }
            SharedFormat::Rgba | SharedFormat::Bgra => {
                Imported::Colours(view(TextureAspect::All, texture_format))
            }
        };
        self.held.push_back((self.frame, Arc::clone(picture)));
        Ok(imported)
    }

    /// The texture of `picture`, made again for each draw.
    #[cfg(windows)]
    fn open_dx12(
        &mut self,
        device: &wgpu::Device,
        picture: &Arc<dyn SharedPicture>,
        format: wgpu::TextureFormat,
    ) -> Result<wgpu::Texture, ImportRefusal> {
        let resource = self.open(
            device,
            picture.handle(),
            picture.key(),
            picture.adapter_luid(),
        )?;
        let frame = self.frame;
        let opened = self.opened.get_mut(&picture.key());
        let read = opened.map(|opened| &mut opened.read);
        let made = || {
            wrap(
                device,
                resource,
                format,
                picture.texture_size(),
                wgpu::TextureUsages::TEXTURE_BINDING,
            )
        };
        Ok(match read {
            Some(Some((at, texture))) if *at == frame => texture.clone(),
            Some(read) => read.insert((frame, made())).1.clone(),
            None => made(),
        })
    }

    /// `picture`, whose planes are in a texture each or in a Vulkan image, on a Vulkan screen.
    #[cfg(windows)]
    fn import_vulkan(
        &mut self,
        device: &wgpu::Device,
        picture: &Arc<dyn SharedPicture>,
    ) -> Result<Imported, ImportRefusal> {
        use wgpu::TextureFormat;

        let luid = crate::vulkan_import::adapter_luid(device).ok_or(ImportRefusal::NotVulkan)?;
        if luid != picture.adapter_luid() {
            return Err(ImportRefusal::OtherAdapter);
        }
        let (key, handle) = (picture.key(), picture.handle());
        let (width, height, _) = picture.texture_size();
        let to_read = wgpu::TextureUsages::TEXTURE_BINDING;
        let mut open = |key, handle, format, size| {
            let texture = self.open_vulkan(key, || {
                crate::vulkan_import::open(device, handle, format, size, to_read)
            })?;
            Ok(texture.create_view(&Default::default()))
        };
        let format = match picture.format() {
            xhape_core::SharedFormat::Yuv(format) => format,
            colours => {
                let format = if colours == xhape_core::SharedFormat::Rgba {
                    TextureFormat::Rgba8UnormSrgb
                } else {
                    TextureFormat::Bgra8UnormSrgb
                };
                let view = open(key, handle, format, (width, height))?;
                self.held.push_back((self.frame, Arc::clone(picture)));
                return Ok(Imported::Colours(view));
            }
        };
        let formats = if format.wide {
            [TextureFormat::R16Unorm, TextureFormat::Rg16Unorm]
        } else {
            [TextureFormat::R8Unorm, TextureFormat::Rg8Unorm]
        };
        if format.wide
            && !device
                .features()
                .contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
        {
            return Err(ImportRefusal::MissingFormat);
        }
        let (luma, chroma) = if let Some(image) = picture.vulkan() {
            let texture = self.open_vulkan(key, || {
                crate::vulkan_import::open_image(device, handle, image, format.wide)
            })?;
            let plane = |aspect, format| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("shared picture"),
                    format: Some(format),
                    aspect,
                    ..Default::default()
                })
            };
            (
                plane(wgpu::TextureAspect::Plane0, formats[0]),
                plane(wgpu::TextureAspect::Plane1, formats[1]),
            )
        } else {
            // A Direct3D texture with both planes is not to be opened: see `xhape-video`'s `planes.rs`.
            let (chroma, chroma_key) = picture.chroma().ok_or(ImportRefusal::MissingFormat)?;
            let half = (width.div_ceil(2), height.div_ceil(2));
            (
                open(key, handle, formats[0], (width, height))?,
                open(chroma_key, chroma, formats[1], half)?,
            )
        };
        self.held.push_back((self.frame, Arc::clone(picture)));
        Ok(Imported::Planes {
            luma,
            chroma,
            format,
        })
    }

    /// The texture `key` on a Vulkan screen, opened once for as long as it is used.
    #[cfg(windows)]
    fn open_vulkan(
        &mut self,
        key: u64,
        open: impl FnOnce() -> Result<wgpu::Texture, ImportRefusal>,
    ) -> Result<wgpu::Texture, ImportRefusal> {
        if let Some((texture, used)) = self.opened_vulkan.get_mut(&key) {
            *used = self.frame;
            return Ok(texture.clone());
        }
        let texture = open()?;
        self.opened_vulkan
            .insert(key, (texture.clone(), self.frame));
        Ok(texture)
    }

    /// `target` as a texture to draw into.
    #[cfg(windows)]
    pub(crate) fn target(
        &mut self,
        device: &wgpu::Device,
        target: &SharedTarget,
    ) -> Result<wgpu::Texture, ImportRefusal> {
        if xhape_core::vulkan_trial().is_some() {
            if adapter_luid(device) != Some(target.adapter_luid) {
                return Err(ImportRefusal::OtherAdapter);
            }
            return self.open_vulkan(target.key, || {
                crate::vulkan_import::open(
                    device,
                    target.handle,
                    TARGET_FORMAT,
                    target.size,
                    wgpu::TextureUsages::RENDER_ATTACHMENT,
                )
            });
        }
        let resource = self.open(device, target.handle, target.key, target.adapter_luid)?;
        Ok(wrap(
            device,
            resource,
            TARGET_FORMAT,
            (target.size.0, target.size.1, 1),
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        ))
    }

    /// Opens the texture `key` through `handle`, once for as long as it is used.
    #[cfg(windows)]
    fn open(
        &mut self,
        device: &wgpu::Device,
        handle: isize,
        key: u64,
        luid: u64,
    ) -> Result<windows::Win32::Graphics::Direct3D12::ID3D12Resource, ImportRefusal> {
        use windows::Win32::Foundation::HANDLE;

        let raw = raw_device(device).ok_or(ImportRefusal::NotDx12)?;
        if luid_of(&raw) != luid {
            return Err(ImportRefusal::OtherAdapter);
        }
        if let Some(opened) = self.opened.get_mut(&key) {
            opened.used = self.frame;
            return Ok(opened.resource.clone());
        }
        let mut resource = None;
        // SAFETY: the handle is a texture of a device on this adapter, kept open by the picture or
        // the target, which the caller keeps for as long as the texture is used.
        unsafe { raw.OpenSharedHandle(HANDLE(handle as *mut _), &mut resource) }
            .map_err(|error| ImportRefusal::OpenFailed(error.code().0))?;
        let resource: windows::Win32::Graphics::Direct3D12::ID3D12Resource =
            resource.ok_or(ImportRefusal::OpenFailed(0))?;
        self.opened.insert(
            key,
            Opened {
                resource: resource.clone(),
                used: self.frame,
                read: None,
            },
        );
        Ok(resource)
    }

    /// Only Windows opens pictures.
    #[cfg(not(windows))]
    fn try_import(
        &mut self,
        _device: &wgpu::Device,
        _picture: &Arc<dyn SharedPicture>,
    ) -> Result<Imported, ImportRefusal> {
        Err(ImportRefusal::NotDx12)
    }

    #[cfg(not(windows))]
    pub(crate) fn target(
        &mut self,
        _device: &wgpu::Device,
        _target: &SharedTarget,
    ) -> Result<wgpu::Texture, ImportRefusal> {
        Err(ImportRefusal::NotDx12)
    }
}

/// What a [`SharedTarget`] is drawn as.
pub(crate) const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

/// The adapter of `device` (a Windows LUID, high part first), when it is a DX12 one, or of Vulkan in its trial.
#[cfg(windows)]
pub(crate) fn adapter_luid(device: &wgpu::Device) -> Option<u64> {
    if xhape_core::vulkan_trial().is_some() {
        return crate::vulkan_import::adapter_luid(device);
    }
    raw_device(device).map(|raw| luid_of(&raw))
}

#[cfg(not(windows))]
pub(crate) fn adapter_luid(_device: &wgpu::Device) -> Option<u64> {
    None
}

/// The raw device, cloned out so that wgpu's lock is not held while it is used.
#[cfg(windows)]
fn raw_device(device: &wgpu::Device) -> Option<windows::Win32::Graphics::Direct3D12::ID3D12Device> {
    // SAFETY: the guard is dropped at the end of the statement and the device only read.
    let guard = unsafe { device.as_hal::<wgpu::hal::api::Dx12>() }?;
    Some(guard.raw_device().clone())
}

#[cfg(windows)]
fn luid_of(raw: &windows::Win32::Graphics::Direct3D12::ID3D12Device) -> u64 {
    // SAFETY: plain query of the adapter.
    let luid = unsafe { raw.GetAdapterLuid() };
    u64::from(luid.HighPart as u32) << 32 | u64::from(luid.LowPart)
}

/// `resource`, opened on `device`, as a texture of `format` and `size` (width, height and layers).
#[cfg(windows)]
fn wrap(
    device: &wgpu::Device,
    resource: windows::Win32::Graphics::Direct3D12::ID3D12Resource,
    format: wgpu::TextureFormat,
    (width, height, depth_or_array_layers): (u32, u32, u32),
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers,
    };
    // SAFETY: `resource` is a single mip, single sample D3D12 texture of the format and size, opened
    // on this device; what shares it does not touch it while it is held.
    let hal = unsafe {
        wgpu::hal::dx12::Device::texture_from_raw(
            resource,
            format,
            wgpu::TextureDimension::D2,
            size,
            1,
            1,
        )
    };
    let descriptor = wgpu::TextureDescriptor {
        label: Some("shared"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    };
    // SAFETY: made on this device with a matching descriptor; its state is the COMMON its owner
    // leaves it in, which `UNINITIALIZED` stands for.
    unsafe {
        device.create_texture_from_hal::<wgpu::hal::api::Dx12>(
            hal,
            &descriptor,
            wgpu::TextureUses::UNINITIALIZED,
        )
    }
}
