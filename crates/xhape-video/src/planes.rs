//! The trial of [`xhape_core::vulkan_trial`] that decodes with D3D12VA, as Xhape does, for screens on Vulkan.
//!
//! Vulkan cannot open the decoder's NV12 or P010 texture itself: nothing says where Direct3D keeps its second plane, and
//! an NVIDIA RTX 4080 reported errors as soon as one was drawn. So the GPU copies each plane into a texture with one
//! plane, which has no such doubt. The picture never goes through memory, but this is one copy, not none.

use std::mem::ManuallyDrop;
use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_COPY, D3D12_COMMAND_QUEUE_DESC, D3D12_FENCE_FLAG_NONE,
    D3D12_HEAP_FLAG_SHARED, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
    D3D12_RESOURCE_STATE_COMMON, D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_LOCATION_0,
    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, ID3D12CommandAllocator, ID3D12CommandQueue,
    ID3D12Device, ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM,
    DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Interface;

use crate::d3d12::{Handle, WAIT_MS, make_handle};

/// Most pictures kept in textures of their own: past it, screens hold more than they should.
const MAX_COPIES: usize = 32;

/// A texture with one plane, shared.
struct Plane {
    texture: ID3D12Resource,
    format: DXGI_FORMAT,
    size: (u32, u32),
    handle: Arc<Handle>,
}

impl Plane {
    fn new(device: &ID3D12Device, format: DXGI_FORMAT, size: (u32, u32)) -> Option<Self> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size.0),
            Height: size.1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let mut texture: Option<ID3D12Resource> = None;
        // SAFETY: the descriptions and the place for the answer outlive the call.
        unsafe {
            device
                .CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_SHARED,
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut texture,
                )
                .ok()?;
        }
        let texture = texture?;
        Some(Self {
            handle: make_handle(&texture)?,
            texture,
            format,
            size,
        })
    }
}

/// Copies the planes of the decoder's pictures, on a queue of its own.
pub(crate) struct Planes {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    /// Says when the last copy is done.
    fence: ID3D12Fence,
    value: u64,
    event: HANDLE,
    /// The luma and the chroma of each picture shared; a pair is free once only this holds its handles.
    pictures: Vec<[Plane; 2]>,
}

impl Planes {
    /// What copies the pictures of the device of `texture`.
    pub(crate) fn new(texture: &ID3D12Resource) -> Option<Self> {
        let queue = D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_COPY,
            ..Default::default()
        };
        // SAFETY: plain creations on the texture's device with valid arguments; a new list is open, and is closed for
        // the first copy to reset it.
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            texture.GetDevice(&mut device).ok()?;
            let device = device?;
            let allocator: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)
                .ok()?;
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)
                .ok()?;
            list.Close().ok()?;
            Some(Self {
                queue: device.CreateCommandQueue(&queue).ok()?,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?,
                event: CreateEventW(None, false, false, None).ok()?,
                device,
                allocator,
                list,
                value: 0,
                pictures: Vec::new(),
            })
        }
    }

    /// Copies the picture in `layer` of the decoder's `texture`, which is decoded when its fence reaches the value
    /// given, and answers the handles of its luma and its chroma once they can be read. After a `None` it is not to
    /// be used again: a copy may still be running.
    pub(crate) fn copy(
        &mut self,
        (texture, desc): (&ID3D12Resource, &D3D12_RESOURCE_DESC),
        layer: u32,
        (decoded, value): (&ID3D12Fence, u64),
    ) -> Option<(Arc<Handle>, Arc<Handle>)> {
        let formats = match desc.Format {
            DXGI_FORMAT_NV12 => [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM],
            DXGI_FORMAT_P010 => [DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM],
            _ => return None,
        };
        let (width, height) = (u32::try_from(desc.Width).ok()?, desc.Height);
        let sizes = [(width, height), (width.div_ceil(2), height.div_ceil(2))];
        let at = self.free_pair(formats, sizes)?;
        let pair = &self.pictures[at];
        // SAFETY: the objects are of one device, and the allocator and the list are of no copy still running, as each
        // is waited for. No barriers: on a copy queue textures go from COMMON to what the copy needs and back.
        unsafe {
            self.allocator.Reset().ok()?;
            self.list.Reset(&self.allocator, None).ok()?;
            for (plane, to) in (0..).zip(pair) {
                let from = plane * u32::from(desc.DepthOrArraySize) + layer;
                let mut to = location(&to.texture, 0);
                let mut from = location(texture, from);
                self.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                ManuallyDrop::drop(&mut to.pResource);
                ManuallyDrop::drop(&mut from.pResource);
            }
            self.list.Close().ok()?;
            self.queue.Wait(decoded, value).ok()?;
            self.queue
                .ExecuteCommandLists(&[Some(self.list.cast().ok()?)]);
            self.value += 1;
            self.queue.Signal(&self.fence, self.value).ok()?;
            if self.fence.GetCompletedValue() < self.value {
                self.fence
                    .SetEventOnCompletion(self.value, self.event)
                    .ok()?;
                if WaitForSingleObject(self.event, WAIT_MS) != WAIT_OBJECT_0 {
                    return None;
                }
            }
            // A device that was removed answers that everything is done.
            self.device.GetDeviceRemovedReason().ok()?;
        }
        let [luma, chroma] = pair;
        Some((Arc::clone(&luma.handle), Arc::clone(&chroma.handle)))
    }

    /// The place of a pair that no picture uses, a new one if there is none.
    fn free_pair(&mut self, formats: [DXGI_FORMAT; 2], sizes: [(u32, u32); 2]) -> Option<usize> {
        let free = |pair: &[Plane; 2]| {
            pair.iter()
                .all(|plane| Arc::strong_count(&plane.handle) == 1)
        };
        let fits = |pair: &[Plane; 2]| {
            (0..2).all(|at| (pair[at].format, pair[at].size) == (formats[at], sizes[at]))
        };
        self.pictures.retain(|pair| fits(pair) || !free(pair));
        let found = self
            .pictures
            .iter()
            .position(|pair| fits(pair) && free(pair));
        if found.is_none() && self.pictures.len() < MAX_COPIES {
            let luma = Plane::new(&self.device, formats[0], sizes[0])?;
            let chroma = Plane::new(&self.device, formats[1], sizes[1])?;
            self.pictures.push([luma, chroma]);
            return Some(self.pictures.len() - 1);
        }
        found
    }
}

impl Drop for Planes {
    fn drop(&mut self) {
        // SAFETY: the event is ours, closed once.
        let _ = unsafe { CloseHandle(self.event) };
    }
}

/// The part `index` of `texture`, whose reference is the caller's to drop.
fn location(texture: &ID3D12Resource, index: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: ManuallyDrop::new(Some(texture.clone())),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: index,
        },
    }
}
