//! HAP Q and HAP Q Alpha pictures: scaled YCoCg in a BC3 texture, and the alpha in a BC4 one. The
//! blocks are uploaded as they are and one pass turns them into the picture's RGBA texture, so
//! everything after it treats them like any other picture.

/// The texture format a picture is converted into: the picture's own.
const TARGET: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// A picture's blocks on the GPU, and what reads them.
struct Source {
    size: (u32, u32),
    colour: wgpu::Texture,
    alpha: wgpu::Texture,
    /// Whether the picture has alpha, of this picture alone, so conversions recorded in one encoder
    /// do not overwrite each other's before the single submit.
    params: wgpu::Buffer,
    group: wgpu::BindGroup,
}

pub(super) struct Converter {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// The blocks of each layer, kept while its size stays.
    sources: Vec<Option<Source>>,
}

fn texture_binding(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

impl Converter {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ycocg"),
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
                texture_binding(1),
                texture_binding(2),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ycocg"),
            source: wgpu::ShaderSource::Wgsl(include_str!("ycocg.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ycocg"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ycocg"),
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
        Self {
            pipeline,
            layout,
            sources: Vec::new(),
        }
    }

    fn make_source(&self, device: &wgpu::Device, size: (u32, u32)) -> Source {
        let blocks = |label, (width, height), format| {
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
        let colour = blocks("ycocg", size, wgpu::TextureFormat::Bc3RgbaUnorm);
        let alpha = blocks("ycocg alpha", size, wgpu::TextureFormat::Bc4RUnorm);
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ycocg"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ycocg"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &colour.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(
                        &alpha.create_view(&Default::default()),
                    ),
                },
            ],
        });
        Source {
            size,
            colour,
            alpha,
            params,
            group,
        }
    }

    /// Lets go of the blocks of the layer `slot`, which its next picture makes again.
    pub(super) fn release(&mut self, slot: usize) {
        if let Some(source) = self.sources.get_mut(slot) {
            *source = None;
        }
    }

    /// Draws `blocks` (see [`xhape_core::ycocg_len`]), `size` pixels, into `target`, a view of the
    /// texture of layer `slot`, recording the pass in `encoder`: the caller submits it with the
    /// passes that read the texture. `alpha` says the BC4 blocks follow the BC3 ones.
    pub(super) fn convert(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        slot: usize,
        (target, size): (&wgpu::TextureView, (u32, u32)),
        blocks: &[u8],
        alpha: bool,
    ) {
        if self.sources.len() <= slot {
            self.sources.resize_with(slot + 1, || None);
        }
        let source = match self.sources[slot].take() {
            Some(source) if source.size == size => source,
            _ => self.make_source(device, size),
        };
        let colour_len = xhape_core::bc3_len(size.0, size.1);
        let write = |texture: &wgpu::Texture, bytes: &[u8], block: u32| {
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
                    bytes_per_row: Some(size.0 / 4 * block),
                    rows_per_image: Some(size.1 / 4),
                },
                wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
            );
        };
        write(&source.colour, &blocks[..colour_len], 16);
        if alpha {
            write(&source.alpha, &blocks[colour_len..], 8);
        }
        let flag = if alpha { 1.0f32 } else { 0.0 };
        let bytes: Vec<u8> = [flag, 0.0, 0.0, 0.0]
            .iter()
            .flat_map(|n| n.to_ne_bytes())
            .collect();
        queue.write_buffer(&source.params, 0, &bytes);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ycocg"),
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
        pass.set_bind_group(0, &source.group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        self.sources[slot] = Some(source);
    }
}
