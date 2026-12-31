//! The trial of [`xhape_core::vulkan_trial`]: a Vulkan screen opening the D3D11 textures the decoder's planes are written
//! to. The DX12 way everyone uses is in [`crate::shared`].

use ash::vk;
use wgpu::hal::api::Vulkan;

use crate::timing::ImportRefusal;

/// What a Vulkan screen needs to open them.
pub(crate) const FEATURES: wgpu::Features = wgpu::Features::VULKAN_EXTERNAL_MEMORY_WIN32;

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
        // One with more planes may be declared and still be read from the wrong place.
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
    Ok(unsafe {
        device.create_texture_from_hal::<Vulkan>(hal, &descriptor, wgpu::TextureUses::RESOURCE)
    })
}
