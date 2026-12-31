//! The trial of [`xhape_core::vulkan_trial`]: a Vulkan screen opening the Direct3D 12 textures the decoder's planes are
//! copied to, or the memory of the images that Vulkan Video decodes into. The DX12 way everyone uses is in [`crate::shared`].

use std::ffi::{CStr, c_void};

use ash::vk;
use wgpu::hal::api::Vulkan;

use crate::timing::ImportRefusal;

/// What a Vulkan screen needs to open them.
pub(crate) const FEATURES: wgpu::Features = wgpu::Features::VULKAN_EXTERNAL_MEMORY_WIN32
    .union(wgpu::Features::TEXTURE_FORMAT_NV12)
    .union(wgpu::Features::TEXTURE_FORMAT_P010);

/// The extensions of the uses that the decoder's images are made for, which a device needs to make one like them.
const VIDEO: [&CStr; 9] = [
    c"VK_KHR_video_queue",
    c"VK_KHR_video_decode_queue",
    c"VK_KHR_video_decode_h264",
    c"VK_KHR_video_decode_h265",
    c"VK_KHR_video_decode_av1",
    c"VK_KHR_video_decode_vp9",
    c"VK_KHR_video_encode_queue",
    c"VK_KHR_video_maintenance1",
    c"VK_KHR_external_memory_win32",
];

/// A Vulkan device as wgpu opens it, with [`VIDEO`] too; `None` when `adapter` is not of Vulkan.
pub(crate) fn request_device(
    adapter: &wgpu::Adapter,
    descriptor: &wgpu::DeviceDescriptor<'_>,
) -> Option<Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError>> {
    let open = {
        // SAFETY: the guard is dropped at the end of the block and the adapter only used to open the device.
        let adapter = unsafe { adapter.as_hal::<Vulkan>() }?;
        let known = adapter.physical_device_capabilities();
        let add = |args: wgpu::hal::vulkan::CreateDeviceCallbackArgs<'_, '_, '_>| {
            for name in VIDEO {
                if known.supports_extension(name) && !args.extensions.contains(&name) {
                    args.extensions.push(name);
                }
            }
        };
        // SAFETY: the adapter has the features asked for, and only extensions it has are added.
        unsafe {
            adapter.open_with_callback(
                descriptor.required_features,
                &descriptor.required_limits,
                &descriptor.memory_hints,
                Some(Box::new(add)),
            )
        }
        .ok()?
    };
    // SAFETY: opened from this adapter with the features and the limits of the descriptor.
    Some(unsafe { adapter.create_device_from_hal::<Vulkan>(open, descriptor) })
}

/// The adapter of a Vulkan device, as [`xhape_core::SharedPicture::adapter_luid`] says it.
pub(crate) fn adapter_luid(device: &wgpu::Device) -> Option<u64> {
    // SAFETY: the device is only read.
    let device = unsafe { device.as_hal::<Vulkan>() }?;
    let mut ids = vk::PhysicalDeviceIDProperties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut ids);
    // SAFETY: the physical device is of the instance, and wgpu asks for Vulkan 1.1, which has this call.
    unsafe {
        device
            .shared_instance()
            .raw_instance()
            .get_physical_device_properties2(device.raw_physical_device(), &mut properties);
    }
    (ids.device_luid_valid == vk::TRUE).then(|| u64::from_le_bytes(ids.device_luid))
}

/// The Direct3D texture of `handle`, with one plane, as one of `format` and `size` for `usage`: to read or to draw
/// into. Its owner writes a picture into it, or reads the one drawn, only while no screen holds it and waits for the
/// GPU, so the device uses it with no other wait. The planes are of Direct3D 12, from the decoder, and the colours of
/// Direct3D 11, from Spout.
pub(crate) fn open(
    device: &wgpu::Device,
    handle: isize,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    usage: wgpu::TextureUsages,
) -> Result<wgpu::Texture, ImportRefusal> {
    let (raw, kind) = match format {
        wgpu::TextureFormat::R8Unorm => (vk::Format::R8_UNORM, Kind::D3D12_RESOURCE),
        wgpu::TextureFormat::Rg8Unorm => (vk::Format::R8G8_UNORM, Kind::D3D12_RESOURCE),
        wgpu::TextureFormat::R16Unorm => (vk::Format::R16_UNORM, Kind::D3D12_RESOURCE),
        wgpu::TextureFormat::Rg16Unorm => (vk::Format::R16G16_UNORM, Kind::D3D12_RESOURCE),
        wgpu::TextureFormat::Rgba8UnormSrgb => (vk::Format::R8G8B8A8_SRGB, Kind::D3D11_TEXTURE),
        wgpu::TextureFormat::Bgra8UnormSrgb => (vk::Format::B8G8R8A8_SRGB, Kind::D3D11_TEXTURE),
        // One of Direct3D with more planes may be declared and still be read from the wrong place.
        _ => return Err(ImportRefusal::MissingFormat),
    };
    let image = xhape_core::VulkanImage {
        memory: 0,
        format: raw.as_raw(),
        size,
        flags: 0,
        usage: if usage == wgpu::TextureUsages::RENDER_ATTACHMENT {
            vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        } else {
            vk::ImageUsageFlags::SAMPLED.as_raw()
        },
        tiling: vk::ImageTiling::OPTIMAL.as_raw(),
        families: Vec::new(),
        next: 0,
    };
    // SAFETY: the picture keeps the handle open, which is of a single mip, single sample texture as described, on this
    // adapter, and nothing follows in the description.
    unsafe { take(device, (handle, kind), &image, format, usage) }
}

/// The handles that images are opened from.
type Kind = vk::ExternalMemoryHandleTypeFlags;

/// `texture` as wgpu's, for the usage and in the state given.
fn wrap(
    device: &wgpu::Device,
    texture: wgpu::hal::vulkan::Texture,
    format: wgpu::TextureFormat,
    size: wgpu::Extent3d,
    (usage, state): (wgpu::TextureUsages, wgpu::TextureUses),
) -> wgpu::Texture {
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
    // SAFETY: made on this device with a matching descriptor.
    // shortcut: an image to read is said to be readable already, as a barrier from UNDEFINED may lose the picture. A
    // migration should take it from VK_QUEUE_FAMILY_EXTERNAL with a barrier of its own, which wgpu does not offer.
    unsafe { device.create_texture_from_hal::<Vulkan>(texture, &descriptor, state) }
}

/// The image that FFmpeg's device decoded a picture into, from the `handle` of its memory: one made just like it on
/// this device, which is how two devices of one driver share both planes. The owner leaves it ready to read and writes
/// into it only while no screen holds the picture.
pub(crate) fn open_image(
    device: &wgpu::Device,
    handle: isize,
    image: &xhape_core::VulkanImage,
    wide: bool,
) -> Result<wgpu::Texture, ImportRefusal> {
    let format = if wide {
        wgpu::TextureFormat::P010
    } else {
        wgpu::TextureFormat::NV12
    };
    if !device.features().contains(FEATURES) {
        return Err(ImportRefusal::MissingFormat);
    }
    // SAFETY: the picture keeps the handle open and what its description points to.
    unsafe {
        take(
            device,
            (handle, Kind::OPAQUE_WIN32),
            image,
            format,
            wgpu::TextureUsages::TEXTURE_BINDING,
        )
    }
}

/// An image like `image`, with the memory of `handle`, as a texture of `format`.
///
/// # Safety
/// The handle is of the memory of `image`, on this adapter, and `image.next` is valid.
unsafe fn take(
    device: &wgpu::Device,
    (handle, kind): (isize, Kind),
    image: &xhape_core::VulkanImage,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> Result<wgpu::Texture, ImportRefusal> {
    let size = wgpu::Extent3d {
        width: image.size.0,
        height: image.size.1,
        depth_or_array_layers: 1,
    };
    // What is drawn into is drawn whole, so what it had may be lost.
    let (uses, state) = if usage == wgpu::TextureUsages::RENDER_ATTACHMENT {
        (
            wgpu::TextureUses::COLOR_TARGET,
            wgpu::TextureUses::UNINITIALIZED,
        )
    } else {
        (wgpu::TextureUses::RESOURCE, wgpu::TextureUses::RESOURCE)
    };
    let hal = {
        // SAFETY: the guard is dropped at the end of the block and the device only used to make the texture.
        let device = unsafe { device.as_hal::<Vulkan>() }.ok_or(ImportRefusal::NotVulkan)?;
        // SAFETY: the caller's.
        let (raw, memory) =
            unsafe { import(&device, handle, image, kind) }.ok_or(ImportRefusal::VulkanRefused)?;
        let descriptor = wgpu::hal::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: uses,
            memory_flags: wgpu::hal::MemoryFlags::empty(),
            view_formats: vec![],
        };
        // SAFETY: the image is as described, and it and its memory are given to wgpu.
        unsafe {
            device.texture_from_raw(
                raw,
                &descriptor,
                None,
                wgpu::hal::vulkan::TextureMemory::Dedicated(memory),
            )
        }
    };
    Ok(wrap(device, hal, format, size, (usage, state)))
}

/// The external handles to make an image for, as the driver says without the video profiles, which is how FFmpeg asks;
/// `None` when it does not open one of `kind`.
unsafe fn handle_types(
    device: &wgpu::hal::vulkan::Device,
    image: &xhape_core::VulkanImage,
    kind: Kind,
) -> Option<Kind> {
    let mut external = vk::PhysicalDeviceExternalImageFormatInfo::default().handle_type(kind);
    let info = vk::PhysicalDeviceImageFormatInfo2::default()
        .format(vk::Format::from_raw(image.format))
        .ty(vk::ImageType::TYPE_2D)
        .tiling(vk::ImageTiling::from_raw(image.tiling))
        .usage(vk::ImageUsageFlags::from_raw(image.usage))
        .flags(vk::ImageCreateFlags::from_raw(image.flags))
        .push_next(&mut external);
    let mut memory = vk::ExternalImageFormatProperties::default();
    let mut properties = vk::ImageFormatProperties2::default().push_next(&mut memory);
    // SAFETY: as in `adapter_luid`.
    unsafe {
        device
            .shared_instance()
            .raw_instance()
            .get_physical_device_image_format_properties2(
                device.raw_physical_device(),
                &info,
                &mut properties,
            )
    }
    .ok()?;
    let memory = memory.external_memory_properties;
    memory
        .external_memory_features
        .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE)
        .then_some(memory.compatible_handle_types)
}

/// An image like `image` with the memory of `handle`.
///
/// # Safety
/// The handle is of the memory of `image`, on this adapter, and `image.next` is valid.
unsafe fn import(
    device: &wgpu::hal::vulkan::Device,
    handle: isize,
    image: &xhape_core::VulkanImage,
    kind: Kind,
) -> Option<(vk::Image, vk::DeviceMemory)> {
    // SAFETY: the caller's; what is made is destroyed on every way out but the last.
    unsafe {
        let raw = device.raw_device();
        let external = vk::ExternalMemoryImageCreateInfo {
            p_next: image.next as *const c_void,
            handle_types: handle_types(device, image, kind)?,
            ..Default::default()
        };
        let sharing = if image.families.len() > 1 {
            vk::SharingMode::CONCURRENT
        } else {
            vk::SharingMode::EXCLUSIVE
        };
        let info = vk::ImageCreateInfo {
            p_next: std::ptr::from_ref(&external).cast(),
            ..vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk::Format::from_raw(image.format))
                .extent(vk::Extent3D {
                    width: image.size.0,
                    height: image.size.1,
                    depth: 1,
                })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .flags(vk::ImageCreateFlags::from_raw(image.flags))
                .tiling(vk::ImageTiling::from_raw(image.tiling))
                .usage(vk::ImageUsageFlags::from_raw(image.usage))
                .sharing_mode(sharing)
                .queue_family_indices(&image.families)
        };
        let made = raw.create_image(&info, None).ok()?;
        let bound = allocate(device, (handle, kind), image, made).and_then(|memory| {
            if raw.bind_image_memory(made, memory, 0).is_ok() {
                return Some(memory);
            }
            raw.free_memory(memory, None);
            None
        });
        if bound.is_none() {
            raw.destroy_image(made, None);
        }
        Some((made, bound?))
    }
}

/// The memory of `handle`, for `made`, asked for as FFmpeg does when it is its own: it has to be of the same type and
/// size then.
///
/// # Safety
/// As [`import`]; `made` is an image like `image`.
unsafe fn allocate(
    device: &wgpu::hal::vulkan::Device,
    (handle, kind): (isize, Kind),
    image: &xhape_core::VulkanImage,
    made: vk::Image,
) -> Option<vk::DeviceMemory> {
    // SAFETY: the caller's.
    unsafe {
        let raw = device.raw_device();
        let mut dedicated = vk::MemoryDedicatedRequirements::default();
        let mut needs = vk::MemoryRequirements2::default().push_next(&mut dedicated);
        raw.get_image_memory_requirements2(
            &vk::ImageMemoryRequirementsInfo2::default().image(made),
            &mut needs,
        );
        let mut needs = needs.memory_requirements;
        let mut dedicated = dedicated.prefers_dedicated_allocation == vk::TRUE
            || dedicated.requires_dedicated_allocation == vk::TRUE;
        if kind != Kind::OPAQUE_WIN32 {
            // A resource is a whole one, and the driver says in which memory it is.
            dedicated = true;
            let mut lies = vk::MemoryWin32HandlePropertiesKHR::default();
            ash::khr::external_memory_win32::Device::new(
                device.shared_instance().raw_instance(),
                raw,
            )
            .get_memory_win32_handle_properties(kind, handle, &mut lies)
            .ok()?;
            needs.memory_type_bits &= lies.memory_type_bits;
        } else if needs.size != image.memory {
            return None;
        }
        let types = device
            .shared_instance()
            .raw_instance()
            .get_physical_device_memory_properties(device.raw_physical_device());
        let index = types
            .memory_types_as_slice()
            .iter()
            .enumerate()
            .position(|(at, memory)| {
                needs.memory_type_bits & (1 << at) != 0
                    && memory
                        .property_flags
                        .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
            })?;
        let alone = vk::MemoryDedicatedAllocateInfo::default().image(made);
        let import = vk::ImportMemoryWin32HandleInfoKHR {
            p_next: if dedicated {
                std::ptr::from_ref(&alone).cast()
            } else {
                std::ptr::null()
            },
            ..vk::ImportMemoryWin32HandleInfoKHR::default()
                .handle_type(kind)
                .handle(handle)
        };
        let info = vk::MemoryAllocateInfo {
            p_next: std::ptr::from_ref(&import).cast(),
            allocation_size: needs.size,
            memory_type_index: u32::try_from(index).ok()?,
            ..Default::default()
        };
        raw.allocate_memory(&info, None).ok()
    }
}
