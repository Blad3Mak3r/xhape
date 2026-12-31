//! The trial of [`xhape_core::vulkan_trial`]: a Vulkan screen opening the D3D11 textures the decoder's planes are written
//! to, or the memory of the images that Vulkan Video decodes into. The DX12 way everyone uses is in [`crate::shared`].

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

/// Whether the driver declares that it opens D3D11 textures of `format` and this size to read.
fn importable(
    device: &wgpu::hal::vulkan::Device,
    format: wgpu::TextureFormat,
    (width, height): (u32, u32),
) -> bool {
    let format = match format {
        wgpu::TextureFormat::R8Unorm => vk::Format::R8_UNORM,
        wgpu::TextureFormat::Rg8Unorm => vk::Format::R8G8_UNORM,
        wgpu::TextureFormat::R16Unorm => vk::Format::R16_UNORM,
        wgpu::TextureFormat::Rg16Unorm => vk::Format::R16G16_UNORM,
        // A Direct3D one with more planes may be declared and still be read from the wrong place.
        _ => return false,
    };
    let mut external = vk::PhysicalDeviceExternalImageFormatInfo::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE);
    let info = vk::PhysicalDeviceImageFormatInfo2::default()
        .format(format)
        .ty(vk::ImageType::TYPE_2D)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::SAMPLED)
        .push_next(&mut external);
    let mut memory = vk::ExternalImageFormatProperties::default();
    let mut properties = vk::ImageFormatProperties2::default().push_next(&mut memory);
    // SAFETY: as in `adapter_luid`.
    let answer = unsafe {
        device
            .shared_instance()
            .raw_instance()
            .get_physical_device_image_format_properties2(
                device.raw_physical_device(),
                &info,
                &mut properties,
            )
    };
    let largest = properties.image_format_properties.max_extent;
    answer.is_ok()
        && width <= largest.width
        && height <= largest.height
        && memory
            .external_memory_properties
            .external_memory_features
            .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE)
}

/// The texture of `handle` as one of `format`, with one plane, and `size`, to read. Its owner writes a picture into it
/// only while no screen holds it and waits for the GPU, so the device reads it with no other wait.
pub(crate) fn open(
    device: &wgpu::Device,
    handle: isize,
    format: wgpu::TextureFormat,
    (width, height): (u32, u32),
) -> Result<wgpu::Texture, ImportRefusal> {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let hal = {
        // SAFETY: the guard is dropped at the end of the block and the device only used to make the texture.
        let device = unsafe { device.as_hal::<Vulkan>() }.ok_or(ImportRefusal::NotVulkan)?;
        if !importable(&device, format, (width, height)) {
            return Err(ImportRefusal::MissingFormat);
        }
        // SAFETY: the picture keeps the handle open, which is of a single mip, single sample D3D11 texture of this
        // format and size on this adapter.
        unsafe {
            device.texture_from_d3d11_shared_handle(
                windows::Win32::Foundation::HANDLE(handle as *mut _),
                &wgpu::hal::TextureDescriptor {
                    label: Some("shared"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUses::RESOURCE,
                    memory_flags: wgpu::hal::MemoryFlags::empty(),
                    view_formats: vec![],
                },
            )
        }
        .map_err(|_| ImportRefusal::VulkanRefused)?
    };
    Ok(wrap(device, hal, format, size))
}

/// `texture` as wgpu's, to read.
fn wrap(
    device: &wgpu::Device,
    texture: wgpu::hal::vulkan::Texture,
    format: wgpu::TextureFormat,
    size: wgpu::Extent3d,
) -> wgpu::Texture {
    let descriptor = wgpu::TextureDescriptor {
        label: Some("shared"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    // SAFETY: made on this device with a matching descriptor.
    // shortcut: the image is said to be readable already, as a barrier from UNDEFINED may lose the picture. A
    // migration should take it from VK_QUEUE_FAMILY_EXTERNAL with a barrier of its own, which wgpu does not offer.
    unsafe {
        device.create_texture_from_hal::<Vulkan>(texture, &descriptor, wgpu::TextureUses::RESOURCE)
    }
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
    let size = wgpu::Extent3d {
        width: image.size.0,
        height: image.size.1,
        depth_or_array_layers: 1,
    };
    let hal = {
        // SAFETY: the guard is dropped at the end of the block and the device only used to make the texture.
        let device = unsafe { device.as_hal::<Vulkan>() }.ok_or(ImportRefusal::NotVulkan)?;
        // SAFETY: the picture keeps the handle open and what its description points to.
        let (raw, memory) =
            unsafe { import(&device, handle, image) }.ok_or(ImportRefusal::VulkanRefused)?;
        let descriptor = wgpu::hal::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUses::RESOURCE,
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
    Ok(wrap(device, hal, format, size))
}

/// The external handles that FFmpeg makes an image for, which it asks the driver for without the video profiles.
unsafe fn handle_types(
    device: &wgpu::hal::vulkan::Device,
    image: &xhape_core::VulkanImage,
) -> Option<vk::ExternalMemoryHandleTypeFlags> {
    let mut external = vk::PhysicalDeviceExternalImageFormatInfo::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::OPAQUE_WIN32);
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
) -> Option<(vk::Image, vk::DeviceMemory)> {
    // SAFETY: the caller's; what is made is destroyed on every way out but the last.
    unsafe {
        let raw = device.raw_device();
        let external = vk::ExternalMemoryImageCreateInfo {
            p_next: image.next as *const c_void,
            handle_types: handle_types(device, image)?,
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
        let bound = allocate(device, handle, image, made).and_then(|memory| {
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

/// The memory of `handle`, for `made`, asked for as FFmpeg does: it has to be of the same type and size.
///
/// # Safety
/// As [`import`]; `made` is an image like `image`.
unsafe fn allocate(
    device: &wgpu::hal::vulkan::Device,
    handle: isize,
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
        let needs = needs.memory_requirements;
        let dedicated = dedicated.prefers_dedicated_allocation == vk::TRUE
            || dedicated.requires_dedicated_allocation == vk::TRUE;
        if needs.size != image.memory {
            return None;
        }
        let kinds = device
            .shared_instance()
            .raw_instance()
            .get_physical_device_memory_properties(device.raw_physical_device());
        let kind = kinds
            .memory_types_as_slice()
            .iter()
            .enumerate()
            .position(|(at, kind)| {
                needs.memory_type_bits & (1 << at) != 0
                    && kind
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
                .handle_type(vk::ExternalMemoryHandleTypeFlags::OPAQUE_WIN32)
                .handle(handle)
        };
        let info = vk::MemoryAllocateInfo {
            p_next: std::ptr::from_ref(&import).cast(),
            allocation_size: needs.size,
            memory_type_index: u32::try_from(kind).ok()?,
            ..Default::default()
        };
        raw.allocate_memory(&info, None).ok()
    }
}
