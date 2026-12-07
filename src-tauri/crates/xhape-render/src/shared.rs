//! Pictures that stay in the GPU texture they were decoded into (see [`xhape_core::SharedPicture`]).
//! A screen on the same Windows adapter, drawing through DX12, opens the decoder's texture and reads
//! its planes in the YUV pass, with no copy to memory; any other screen reads the picture's copy.
//!
//! The wgpu texture is made again for every picture: the decoder leaves its texture in the COMMON
//! state, so each use is a first one, wgpu's barrier goes from COMMON (`TextureUses::UNINITIALIZED`)
//! to the shader resource states, and no state is remembered that the decoder would not share.

use std::sync::Arc;

use xhape_core::SharedPicture;

use crate::timing::ImportRefusal;

/// How many draws a picture stays held after the one that read it, for the GPU to be done with its
/// texture before the decoder reuses it. A surface queues at most a few frames ahead.
const KEEP_FRAMES: u64 = 4;

/// The planes of a shared picture as views, to read in the YUV pass.
pub(crate) struct Imported {
    pub luma: wgpu::TextureView,
    pub chroma: wgpu::TextureView,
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
    #[cfg(windows)]
    opened: std::collections::HashMap<u64, Opened>,
}

#[cfg(windows)]
struct Opened {
    resource: windows::Win32::Graphics::Direct3D12::ID3D12Resource,
    used: u64,
}

/// DX12 for every screen (windows and offscreen monitors) when pictures are to be shared and the
/// system has a DX12 adapter, decided once: only a DX12 device opens the decoder's textures, and wgpu
/// picks Vulkan first on Windows. A screen left on Vulkan copies every 4K picture to memory.
/// `None` leaves wgpu's choice (and `WGPU_BACKEND` always wins).
pub(crate) fn backend() -> Option<wgpu::Backends> {
    static CHOICE: std::sync::OnceLock<Option<wgpu::Backends>> = std::sync::OnceLock::new();
    *CHOICE.get_or_init(|| {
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
    if cfg!(windows) && xhape_core::d3d12_decode_requested() {
        adapter.features()
            & (wgpu::Features::TEXTURE_FORMAT_NV12 | wgpu::Features::TEXTURE_FORMAT_P010)
    } else {
        wgpu::Features::empty()
    }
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
    }

    /// The pictures opened and the ones not opened since the last call.
    pub(crate) fn take_counts(&mut self) -> (u32, u32, Option<ImportRefusal>) {
        (
            std::mem::take(&mut self.opened_count),
            std::mem::take(&mut self.copied_count),
            self.refusal.take(),
        )
    }

    /// The planes of `picture` as views of its decoder's texture; `None` when this device cannot
    /// open them (not DX12, another adapter, a format it lacks): the caller reads its copy then.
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
        use wgpu::hal::api::Dx12;
        use windows::Win32::Foundation::HANDLE;

        let format = picture.format();
        let (texture_format, luma_format, chroma_format) = if format.wide {
            (
                wgpu::TextureFormat::P010,
                wgpu::TextureFormat::R16Unorm,
                wgpu::TextureFormat::Rg16Unorm,
            )
        } else {
            (
                wgpu::TextureFormat::NV12,
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureFormat::Rg8Unorm,
            )
        };
        if !device.features().contains(if format.wide {
            wgpu::Features::TEXTURE_FORMAT_P010 | wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
        } else {
            wgpu::Features::TEXTURE_FORMAT_NV12
        }) {
            return Err(ImportRefusal::MissingFormat);
        }
        // The raw device is cloned out so that wgpu's lock is not held while it makes the texture.
        // SAFETY: the guard is dropped at the end of the statement and the device only read.
        let raw = unsafe { device.as_hal::<Dx12>() }
            .ok_or(ImportRefusal::NotDx12)?
            .raw_device()
            .clone();
        // SAFETY: plain query of the adapter.
        let luid = unsafe { raw.GetAdapterLuid() };
        if (u64::from(luid.HighPart as u32) << 32 | u64::from(luid.LowPart))
            != picture.adapter_luid()
        {
            return Err(ImportRefusal::OtherAdapter);
        }
        let resource = match self.opened.get_mut(&picture.key()) {
            Some(opened) => {
                opened.used = self.frame;
                opened.resource.clone()
            }
            None => {
                let mut resource = None;
                // SAFETY: the handle is a texture of a device on this adapter, kept open by the
                // picture, which `held` keeps for as long as the texture is used.
                unsafe { raw.OpenSharedHandle(HANDLE(picture.handle() as *mut _), &mut resource) }
                    .map_err(|error| ImportRefusal::OpenFailed(error.code().0))?;
                let resource: windows::Win32::Graphics::Direct3D12::ID3D12Resource =
                    resource.ok_or(ImportRefusal::OpenFailed(0))?;
                self.opened.insert(
                    picture.key(),
                    Opened {
                        resource: resource.clone(),
                        used: self.frame,
                    },
                );
                resource
            }
        };
        let (width, height, layers) = picture.texture_size();
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: layers,
        };
        // SAFETY: `resource` is a single mip, single sample D3D12 texture of the format and size,
        // opened on this device; the picture's frame keeps the decoder from writing it meanwhile.
        let hal = unsafe {
            wgpu::hal::dx12::Device::texture_from_raw(
                resource,
                texture_format,
                wgpu::TextureDimension::D2,
                size,
                1,
                1,
            )
        };
        let descriptor = wgpu::TextureDescriptor {
            label: Some("decoded picture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: texture_format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        // SAFETY: made from this device's adapter with a matching descriptor; its state is the
        // decoder's COMMON, which `UNINITIALIZED` stands for.
        let texture = unsafe {
            device.create_texture_from_hal::<Dx12>(
                hal,
                &descriptor,
                wgpu::TextureUses::UNINITIALIZED,
            )
        };
        let view = |aspect, format| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("decoded plane"),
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
        let imported = Imported {
            luma: view(wgpu::TextureAspect::Plane0, luma_format),
            chroma: view(wgpu::TextureAspect::Plane1, chroma_format),
        };
        self.held.push_back((self.frame, Arc::clone(picture)));
        Ok(imported)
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
}
