//! Pictures kept as luma and chroma planes (NV12, P010, NV16), which a GPU decoder or a live input
//! hands over at half the size of RGBA: the planes are uploaded as they are and one pass turns them into the picture's
//! RGBA texture, so everything after it treats them like any other picture.

use xhape_core::YuvFormat;

/// The texture format a picture is converted into: the picture's own.
const TARGET: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// A picture's planes on the GPU, and what reads them.
struct Planes {
    size: (u32, u32),
    format: YuvFormat,
    luma: wgpu::Texture,
    chroma: wgpu::Texture,
    /// The matrix and levels of this picture alone, so conversions recorded in one encoder do not
    /// overwrite each other's parameters before the single submit.
    params: wgpu::Buffer,
    group: wgpu::BindGroup,
}

pub(super) struct Converter {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The planes of each layer, kept while its size and format stay.
    planes: Vec<Option<Planes>>,
}

fn plane_binding(binding: u32, filterable: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

impl Converter {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("yuv"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                plane_binding(1, false),
                plane_binding(2, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("yuv"),
            source: wgpu::ShaderSource::Wgsl(include_str!("yuv.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("yuv"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yuv"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: TARGET,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("chroma"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            layout,
            sampler,
            planes: Vec::new(),
        }
    }

    fn make_planes(&self, device: &wgpu::Device, size: (u32, u32), format: YuvFormat) -> Planes {
        let (cw, ch) = format.chroma_size(size.0, size.1);
        let plane = |label, width, height, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let (luma_format, chroma_format) = if format.wide {
            (
                wgpu::TextureFormat::R16Unorm,
                wgpu::TextureFormat::Rg16Unorm,
            )
        } else {
            (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm)
        };
        let luma = plane("luma", size.0, size.1, luma_format);
        let chroma = plane("chroma", cw, ch, chroma_format);
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("yuv"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("yuv"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &luma.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(
                        &chroma.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        Planes {
            size,
            format,
            luma,
            chroma,
            params,
            group,
        }
    }

    /// How many layers have planes.
    #[cfg(test)]
    pub(super) fn held(&self) -> usize {
        self.planes.iter().flatten().count()
    }

    /// Lets go of the planes of the layer `slot`, which its next picture makes again.
    pub(super) fn release(&mut self, slot: usize) {
        if let Some(planes) = self.planes.get_mut(slot) {
            *planes = None;
        }
    }

    /// Draws `data` (see [`xhape_core::yuv_len`]), `size` pixels, into `target`, a view of the
    /// texture of layer `slot`, recording the pass in `encoder`: the caller submits it with the
    /// passes that read the texture, and each slot has parameters of its own.
    pub(super) fn convert(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        slot: usize,
        (target, size): (&wgpu::TextureView, (u32, u32)),
        data: &[u8],
        format: YuvFormat,
    ) {
        if self.planes.len() <= slot {
            self.planes.resize_with(slot + 1, || None);
        }
        let planes = match self.planes[slot].take() {
            Some(planes) if planes.size == size && planes.format == format => planes,
            _ => self.make_planes(device, size, format),
        };
        let sample = if format.wide { 2 } else { 1 };
        let (cw, ch) = format.chroma_size(size.0, size.1);
        let luma_len = size.0 as usize * size.1 as usize * sample;
        let write = |texture: &wgpu::Texture, bytes: &[u8], (w, h): (u32, u32), texel: u32| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * texel),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        };
        let texel = sample as u32;
        write(&planes.luma, &data[..luma_len], size, texel);
        write(&planes.chroma, &data[luma_len..], (cw, ch), texel * 2);
        queue.write_buffer(&planes.params, 0, &params(format, size));
        self.draw(encoder, target, &planes.group);
        self.planes[slot] = Some(planes);
    }

    /// Like [`Self::convert`] for planes that are in textures already: `luma` and `chroma` are views
    /// of them, which can be larger than the picture of `size` pixels (only its area is read).
    pub(super) fn convert_views(
        &self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        (target, size): (&wgpu::TextureView, (u32, u32)),
        (luma, chroma): (&wgpu::TextureView, &wgpu::TextureView),
        format: YuvFormat,
    ) {
        // The textures change from one picture to the next, so the group is made for each.
        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("yuv"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&params_buffer, 0, &params(format, size));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("yuv"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(luma),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(chroma),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.draw(encoder, target, &group);
    }

    fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        group: &wgpu::BindGroup,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("yuv"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The shader's parameters for a picture of `width` x `height`: its matrix and levels, and the chroma
/// area it reads, which a texture larger than the picture exceeds.
fn params(format: YuvFormat, (width, height): (u32, u32)) -> Vec<u8> {
    let (cw, ch) = format.chroma_size(width, height);
    let [rv, gu, gv, bu] = format.matrix.factors();
    let [scale, y_offset, y_span, c_centre, c_span] = format.levels();
    let numbers = [
        rv,
        gu,
        gv,
        bu,
        scale,
        y_offset,
        y_span,
        c_centre,
        c_span,
        cw as f32,
        ch as f32,
        format.chroma_rows(),
    ];
    numbers.iter().flat_map(|n| n.to_ne_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_params_should_end_with_the_chroma_area_the_shader_reads() {
        let format = YuvFormat {
            wide: false,
            every_row: false,
            matrix: xhape_core::YuvMatrix::Bt709,
            range: xhape_core::YuvRange::Limited,
        };
        let bytes = params(format, (1920, 1080));
        assert_eq!(bytes.len(), 48);
        let float = |n: usize| f32::from_ne_bytes(bytes[n * 4..n * 4 + 4].try_into().unwrap());
        assert_eq!((float(9), float(10), float(11)), (960.0, 540.0, 0.5));
        assert_eq!(float(8), format.levels()[4]);
    }
}
