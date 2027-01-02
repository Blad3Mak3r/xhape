//! The people of a live picture ([`xhape_core::people`]), put over nothing or over a background by the GPU, in a texture
//! like that of any other picture.

use xhape_core::people::OnlyPeople;

use crate::Uploaded;
use crate::strokes::TARGET;

/// What a layer keeps from one picture to the next.
struct Kept {
    /// The texture of the small picture, while its size stays.
    small: wgpu::Texture,
    /// The texture the last whole picture was in, for the next to be drawn into.
    other: Option<Uploaded>,
}

pub(super) struct Joiner {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    over_nothing: wgpu::RenderPipeline,
    over_background: wgpu::RenderPipeline,
    layers: Vec<Option<Kept>>,
}

impl Joiner {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let texture = |binding, filterable| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("people"),
            entries: &[
                texture(0, false),
                texture(1, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("people"),
            source: wgpu::ShaderSource::Wgsl(include_str!("people.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("people"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("people"),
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
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: TARGET,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            over_nothing: pipeline("over_nothing"),
            over_background: pipeline("over_background"),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("people"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            layout,
            layers: Vec::new(),
        }
    }

    /// The texture the last whole picture of the layer `slot` was in, which nothing reads any more.
    pub(super) fn take(&mut self, slot: usize) -> Option<Uploaded> {
        self.layers.get_mut(slot)?.as_mut()?.other.take()
    }

    /// Lets go of what the layer `slot` keeps, which its next picture makes again.
    pub(super) fn release(&mut self, slot: usize) {
        if let Some(kept) = self.layers.get_mut(slot) {
            *kept = None;
        }
    }

    /// Draws the `people` of `whole`, the texture of the layer `slot`, into `target`, one of the same size, recording the
    /// pass in `encoder`. It keeps `whole` and answers how many bytes it sent to the GPU.
    pub(super) fn join(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        slot: usize,
        (whole, target): (Uploaded, &wgpu::TextureView),
        people: &OnlyPeople,
    ) -> u64 {
        if self.layers.len() <= slot {
            self.layers.resize_with(slot + 1, || None);
        }
        let size = wgpu::Extent3d {
            width: people.small_size.0,
            height: people.small_size.1,
            depth_or_array_layers: 1,
        };
        let small = match self.layers[slot].take() {
            Some(kept) if kept.small.size() == size => kept.small,
            _ => device.create_texture(&wgpu::TextureDescriptor {
                label: Some("people"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            }),
        };
        queue.write_texture(
            small.as_image_copy(),
            &people.small,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 4),
                rows_per_image: Some(size.height),
            },
            size,
        );
        let small_view = small.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("people"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&whole.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&small_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("people"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(if people.background {
            &self.over_background
        } else {
            &self.over_nothing
        });
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        self.layers[slot] = Some(Kept {
            small,
            other: Some(whole),
        });
        people.small.len() as u64
    }
}

#[cfg(test)]
mod tests {
    use xhape_core::people::OnlyPeople;
    use xhape_core::{YuvFormat, YuvMatrix, YuvRange, yuv_len};

    use crate::{Item, Picture, Pixels, Post, Screen};

    #[test]
    fn the_gpu_should_put_together_what_the_cpu_does() {
        let Ok(mut screen) = Screen::offscreen() else {
            return;
        };
        let size = (150, 90);
        let yuv = YuvFormat {
            wide: false,
            every_row: true,
            matrix: YuvMatrix::Bt601,
            range: YuvRange::Limited,
        };
        let wash = |len: usize, n: usize| (0..len).map(move |i| ((i * 7 + n * 90) / 5 % 256) as u8);
        // Bodies with soft edges, and those with none at all.
        let small = |n: usize| {
            (0..32 * 18).flat_map(move |i| {
                let (x, y) = (i % 32, i / 32);
                let person = [(x * 40).min(255), 255 * ((x + n) % 5 / 3), 255][n % 3];
                [x * 8, y * 14, 255 - x * 8, person].map(|v| v as u8)
            })
        };
        // Each after another in the same layer, whose textures take turns, and of another size the last.
        for (n, (yuv, background, size)) in [
            (None, false, size),
            (Some(yuv), false, size),
            (Some(yuv), true, size),
            (None, true, size),
            (None, true, (64, 200)),
        ]
        .into_iter()
        .enumerate()
        {
            let len = yuv.map_or((size.0 * size.1 * 4) as usize, |yuv| {
                yuv_len(size.0, size.1, yuv)
            });
            let people = OnlyPeople {
                size,
                data: wash(len, n).collect(),
                yuv,
                small: small(n).collect(),
                small_size: (32, 18),
                background,
            };
            let items = [Item::Picture(Picture {
                id: n as u64 + 1,
                width: size.0,
                height: size.1,
                pixels: Pixels::People(&people),
                place: [0.0, 0.0, 1.0, 1.0],
                opacity: 1.0,
                blend: crate::Blend::Alpha,
                mixer: None,
                effects: Default::default(),
                graph: None,
                graph_effects: None,
                projection: None,
                nearest: true,
            })];
            let mut frames = screen.capture(&items, size, &Post::default(), n as u64);
            frames.extend(screen.capture_finish());
            assert!(screen.errors().lock().unwrap().is_none());
            let got = &frames.last().expect("the frame arrives").rgba;
            let want = people.rgba();
            assert_eq!(got.len(), want.len());
            for (at, (got, want)) in got.chunks(4).zip(want.chunks(4)).enumerate() {
                for c in 0..3 {
                    // Over black, as the screen is.
                    let want = f32::from(want[c]) * f32::from(want[3]) / 255.0;
                    let apart = (f32::from(got[c]) - want).abs();
                    // The colours of the planes may be two apart before anything else.
                    assert!(apart <= 3.0, "{n}, pixel {at}: {got:?} for {want}");
                }
            }
        }
    }
}
