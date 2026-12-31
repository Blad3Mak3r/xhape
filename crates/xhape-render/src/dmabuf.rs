//! A Vulkan screen opening the DMA-BUFs that a VA-API decoder leaves its pictures in (Linux, see
//! `XHAPE_DMABUF_DECODE`), so that they are drawn with no copy to memory.

use std::os::fd::BorrowedFd;

use ash::vk;
use wgpu::hal::api::Vulkan;
use xhape_core::DmaPlane;

use crate::timing::ImportRefusal;

/// The GPU of `device` as the major and the minor number of its render node, major first, when it opens DMA-BUFs.
pub(crate) fn render_node(device: &wgpu::Device) -> Option<u64> {
    if !device
        .features()
        .contains(wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF)
    {
        return None;
    }
    // SAFETY: the device is only read.
    let device = unsafe { device.as_hal::<Vulkan>() }?;
    let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
    // SAFETY: the physical device is of the instance, which wgpu asks Vulkan 1.1 of. A driver without
    // `VK_EXT_physical_device_drm` leaves the structure as it is: with no render node.
    unsafe {
        device
            .shared_instance()
            .raw_instance()
            .get_physical_device_properties2(device.raw_physical_device(), &mut properties);
    }
    let number = |part: i64| u32::try_from(part).ok().map(u64::from);
    (drm.has_render == vk::TRUE)
        .then(|| Some(number(drm.render_major)? << 32 | number(drm.render_minor)?))?
}

/// `plane` as a texture of `format` and `size` to read. The decoder is done with the picture, and writes another into
/// it only when no screen holds it.
pub(crate) fn open(
    device: &wgpu::Device,
    plane: &DmaPlane,
    format: wgpu::TextureFormat,
    (width, height): (u32, u32),
) -> Result<wgpu::Texture, ImportRefusal> {
    if !device
        .features()
        .contains(wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF)
    {
        return Err(ImportRefusal::NoDmaBuf);
    }
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = {
        // SAFETY: the guard is dropped at the end of the block and the device only used to make the texture.
        let device = unsafe { device.as_hal::<Vulkan>() }.ok_or(ImportRefusal::NoDmaBuf)?;
        if !reads(&device, format, plane.modifier) {
            return Err(ImportRefusal::OtherLayout);
        }
        // SAFETY: the picture keeps the descriptor open.
        let fd = unsafe { BorrowedFd::borrow_raw(plane.fd) }
            .try_clone_to_owned()
            .map_err(|_| ImportRefusal::DmaBufRefused)?;
        let descriptor = wgpu::hal::TextureDescriptor {
            label: Some("decoded plane"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUses::RESOURCE,
            memory_flags: wgpu::hal::MemoryFlags::empty(),
            view_formats: vec![],
        };
        // SAFETY: the device has the feature, and the descriptor is of a plane laid out as `plane` says.
        unsafe {
            device.texture_from_dmabuf_fd(
                fd,
                &descriptor,
                plane.modifier,
                plane.pitch,
                plane.offset,
            )
        }
        .map_err(|_| ImportRefusal::DmaBufRefused)?
    };
    let descriptor = wgpu::TextureDescriptor {
        label: Some("decoded plane"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    // SAFETY: made on this device with a matching descriptor.
    // shortcut: the image is said to be readable already, as a barrier from UNDEFINED may lose the picture. It should
    // be taken from VK_QUEUE_FAMILY_FOREIGN with a barrier of its own once wgpu offers one.
    Ok(unsafe {
        device.create_texture_from_hal::<Vulkan>(texture, &descriptor, wgpu::TextureUses::RESOURCE)
    })
}

/// Whether `device` reads images of `format` laid out as `modifier` says from a DMA-BUF.
fn reads(device: &wgpu::hal::vulkan::Device, format: wgpu::TextureFormat, modifier: u64) -> bool {
    let format = match format {
        wgpu::TextureFormat::R8Unorm => vk::Format::R8_UNORM,
        wgpu::TextureFormat::Rg8Unorm => vk::Format::R8G8_UNORM,
        wgpu::TextureFormat::R16Unorm => vk::Format::R16_UNORM,
        wgpu::TextureFormat::Rg16Unorm => vk::Format::R16G16_UNORM,
        _ => return false,
    };
    let mut layout = vk::PhysicalDeviceImageDrmFormatModifierInfoEXT::default()
        .drm_format_modifier(modifier)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let mut external = vk::PhysicalDeviceExternalImageFormatInfo::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let info = vk::PhysicalDeviceImageFormatInfo2::default()
        .format(format)
        .ty(vk::ImageType::TYPE_2D)
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .usage(vk::ImageUsageFlags::SAMPLED)
        .push_next(&mut external)
        .push_next(&mut layout);
    let mut memory = vk::ExternalImageFormatProperties::default();
    let mut properties = vk::ImageFormatProperties2::default().push_next(&mut memory);
    // SAFETY: as in `render_node`, and the device has the extensions of what is asked.
    let known = unsafe {
        device
            .shared_instance()
            .raw_instance()
            .get_physical_device_image_format_properties2(
                device.raw_physical_device(),
                &info,
                &mut properties,
            )
    };
    known.is_ok()
        && memory
            .external_memory_properties
            .external_memory_features
            .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE)
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::FileExt;
    use std::sync::Arc;

    use super::*;
    use crate::{Item, Picture, Pixels, Post, Screen};

    const SIZE: (u32, u32) = (64, 32);
    /// Longer than a row, as a decoder's are.
    const PITCH: u64 = 256;

    /// NV12 in a DMA-BUF of the computer's memory, which the kernel makes from a file with no GPU.
    #[derive(Debug)]
    struct Buffer {
        fd: OwnedFd,
        planes: Arc<[u8]>,
    }

    impl Buffer {
        /// `None` where the kernel has no `udmabuf`, as in a container.
        fn new(planes: Arc<[u8]>) -> Option<Self> {
            #[repr(C)]
            struct Create {
                memfd: u32,
                flags: u32,
                offset: u64,
                size: u64,
            }
            // _IOW('u', 0x42, struct udmabuf_create)
            const UDMABUF_CREATE: libc::c_ulong = 0x4018_7542;
            let maker = File::options()
                .read(true)
                .write(true)
                .open("/dev/udmabuf")
                .ok()?;
            let size = 16384;
            // SAFETY: plain calls with valid arguments; each descriptor made is owned once.
            unsafe {
                let raw = libc::memfd_create(c"planes".as_ptr(), libc::MFD_ALLOW_SEALING);
                assert!(raw >= 0, "a file in memory");
                let file = File::from_raw_fd(raw);
                file.set_len(size).unwrap();
                let rows = planes.chunks(SIZE.0 as usize);
                for (at, row) in rows.enumerate() {
                    file.write_all_at(row, at as u64 * PITCH).unwrap();
                }
                assert_eq!(libc::fcntl(raw, libc::F_ADD_SEALS, libc::F_SEAL_SHRINK), 0);
                let create = Create {
                    memfd: file.as_raw_fd() as u32,
                    flags: 0,
                    offset: 0,
                    size,
                };
                let made = libc::ioctl(maker.as_raw_fd(), UDMABUF_CREATE, &create);
                assert!(made >= 0, "{}", std::io::Error::last_os_error());
                let fd = OwnedFd::from_raw_fd(made);
                Some(Self { fd, planes })
            }
        }
    }

    const FORMAT: xhape_core::Yuv420 = xhape_core::Yuv420 {
        wide: false,
        matrix: xhape_core::YuvMatrix::Bt709,
        range: xhape_core::YuvRange::Full,
    };

    impl xhape_core::SharedPicture for Buffer {
        fn handle(&self) -> isize {
            self.fd.as_raw_fd() as isize
        }
        fn key(&self) -> u64 {
            1
        }
        fn adapter_luid(&self) -> u64 {
            0
        }
        fn texture_size(&self) -> (u32, u32, u32) {
            (SIZE.0, SIZE.1, 1)
        }
        fn array_layer(&self) -> u32 {
            0
        }
        fn format(&self) -> xhape_core::SharedFormat {
            xhape_core::SharedFormat::Yuv(FORMAT)
        }
        fn dma_planes(&self) -> Option<[DmaPlane; 2]> {
            let plane = |offset| DmaPlane {
                fd: self.fd.as_raw_fd(),
                // Rows one after another.
                modifier: 0,
                offset,
                pitch: PITCH,
            };
            Some([plane(0), plane(PITCH * u64::from(SIZE.1))])
        }
        fn planes(&self) -> Option<Arc<[u8]>> {
            Some(Arc::clone(&self.planes))
        }
    }

    /// Needs `XHAPE_DMABUF_DECODE=1`, a kernel with `udmabuf` and a Vulkan driver that opens DMA-BUFs.
    #[test]
    fn a_picture_in_a_dma_buf_should_be_drawn_as_its_copy() {
        let (width, height) = SIZE;
        let luma = (0..width * height).map(|at| (at * 7 % 251) as u8);
        let chroma = (0..width * height / 2).map(|at| (at * 13 % 253) as u8);
        let planes: Arc<[u8]> = luma.chain(chroma).collect();
        let Some(buffer) = Buffer::new(Arc::clone(&planes)) else {
            eprintln!("no udmabuf: DMA-BUF test skipped");
            return;
        };
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: DMA-BUF test skipped");
            return;
        };
        if !xhape_core::dmabuf_decode_requested() {
            eprintln!("not asked for: DMA-BUF test skipped");
            return;
        }
        let shared: Arc<dyn xhape_core::SharedPicture> = Arc::new(buffer);
        let mut draw = |id, pixels| {
            let picture = Item::Picture(Picture {
                id,
                width,
                height,
                pixels,
                place: [0.0, 0.0, 1.0, 1.0],
                projection: None,
                opacity: 1.0,
                blend: Default::default(),
                mixer: None,
                effects: Default::default(),
                graph: None,
                graph_effects: None,
                nearest: true,
            });
            let mut drawn = screen.capture(&[picture], SIZE, &Post::default(), id);
            drawn.extend(screen.capture_finish());
            assert_eq!(screen.errors().lock().unwrap().take(), None);
            (drawn.remove(0).rgba, screen.take_stats())
        };
        let (want, _) = draw(1, Pixels::Yuv(&planes, FORMAT));
        let (read, stats) = draw(2, Pixels::Shared(&shared));
        assert_eq!((stats.shared, stats.shared_refusal), (1, None));
        assert!(read == want, "the pixels differ");
    }
}
