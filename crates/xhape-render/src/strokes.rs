//! Pictures of lines and fills along slices ([`xhape_core::strokes`]), drawn by the GPU into the picture's RGBA texture,
//! so everything after it treats them like any other picture.

use xhape_core::strokes::{Row, Side, Strokes};

/// The texture format a picture is drawn into: the picture's own.
pub(super) const TARGET: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// The width of a [`make_table`], which every GPU can have.
pub(super) const WIDE: u32 = 2048;
/// A strip: five vectors, its lines and the size of the picture.
const ROW: u64 = 5 * 16 + 2 * 8;

/// What a picture is drawn from, of this picture alone, so those drawn in one encoder do not overwrite each other's
/// before the single submit.
struct Source {
    rows: wgpu::Buffer,
    sides: wgpu::Texture,
    group: wgpu::BindGroup,
}

pub(super) struct Drawer {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// What each layer draws from, kept while it is large enough.
    sources: Vec<Option<Source>>,
}

impl Drawer {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("strokes"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("strokes"),
            source: wgpu::ShaderSource::Wgsl(include_str!("strokes.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("strokes"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        // Where pieces overlap, the most opaque shows.
        let most = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("strokes"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: ROW,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
                        4 => Float32x4, 5 => Uint32x2, 6 => Float32x2
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: TARGET,
                    blend: Some(wgpu::BlendState {
                        color: most,
                        alpha: most,
                    }),
                    write_mask: wgpu::ColorWrites::ALPHA,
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

    /// Room for `rows` strips and `high` rows of lines, and as much again for the picture to change.
    fn make_source(&self, device: &wgpu::Device, rows: u64, high: u32) -> Source {
        let sides = make_table(device, high);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("strokes"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &sides.create_view(&Default::default()),
                ),
            }],
        });
        Source {
            rows: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("strokes"),
                size: rows * ROW,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sides,
            group,
        }
    }

    /// Lets go of what the layer `slot` draws from, which its next picture makes again.
    pub(super) fn release(&mut self, slot: usize) {
        if let Some(source) = self.sources.get_mut(slot) {
            *source = None;
        }
    }

    /// Draws `strokes` into `target`, a view of the texture of layer `slot`, recording the pass in `encoder`: the caller
    /// submits it with the passes that read the texture. Answers how many bytes it sent to the GPU.
    pub(super) fn draw(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        slot: usize,
        target: &wgpu::TextureView,
        strokes: &Strokes,
    ) -> u64 {
        if self.sources.len() <= slot {
            self.sources.resize_with(slot + 1, || None);
        }
        let (rows, sides) = strokes.rows();
        let rows_bytes = row_bytes(&rows, strokes.size());
        let sides_bytes = side_bytes(&sides);
        let high = (sides_bytes.len() as u32 / (WIDE * 16)).max(1);
        let count = rows.len() as u64;
        let source = match self.sources[slot].take() {
            Some(old) if old.rows.size() >= count * ROW && old.sides.height() >= high => old,
            _ => self.make_source(device, count.max(1).next_power_of_two(), high),
        };
        if !rows.is_empty() {
            queue.write_buffer(&source.rows, 0, &rows_bytes);
            write_table(queue, &source.sides, &sides_bytes);
        }
        let [r, g, b] = strokes.colour().map(light);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("strokes"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 0.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &source.group, &[]);
        pass.set_vertex_buffer(0, source.rows.slice(..));
        pass.draw(0..4, 0..rows.len() as u32);
        drop(pass);
        self.sources[slot] = Some(source);
        (rows_bytes.len() + sides_bytes.len()) as u64
    }
}

/// A texture of `high` rows of [`WIDE`] vectors, for a shader to read a long list from: two texels a line of
/// strokes or a particle.
pub(super) fn make_table(device: &wgpu::Device, high: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("table"),
        size: wgpu::Extent3d {
            width: WIDE,
            height: high,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// Writes `bytes`, which are whole rows, from the first of `table`.
pub(super) fn write_table(queue: &wgpu::Queue, table: &wgpu::Texture, bytes: &[u8]) {
    let high = bytes.len() as u32 / (WIDE * 16);
    if high == 0 {
        return;
    }
    queue.write_texture(
        table.as_image_copy(),
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(WIDE * 16),
            rows_per_image: Some(high),
        },
        wgpu::Extent3d {
            width: WIDE,
            height: high,
            depth_or_array_layers: 1,
        },
    );
}

/// The light of an sRGB value, which the texture encodes back.
pub(super) fn light(value: u8) -> f64 {
    let v = f64::from(value) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn row_bytes(rows: &[Row], (w, h): (u32, u32)) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(rows.len() * ROW as usize);
    for row in rows {
        let vectors = [row.area, row.band, row.middle_half, row.turn, row.parts];
        bytes.extend(vectors.iter().flatten().flat_map(|v| v.to_ne_bytes()));
        bytes.extend(row.lines.iter().flat_map(|v| v.to_ne_bytes()));
        bytes.extend([w as f32, h as f32].iter().flat_map(|v| v.to_ne_bytes()));
    }
    bytes
}

/// The lines as whole rows of their texture.
fn side_bytes(sides: &[Side]) -> Vec<u8> {
    let mut bytes: Vec<u8> = sides
        .iter()
        .flatten()
        .flat_map(|v| v.to_ne_bytes())
        .collect();
    bytes.resize(bytes.len().next_multiple_of(WIDE as usize * 16), 0);
    bytes
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::Screen;
    use xhape_core::strokes::{Place, Spot, Stroke, Sweep};

    fn drawn(screen: &Screen, strokes: &Strokes) -> Vec<u8> {
        read_back(screen, strokes.size(), |encoder, view| {
            let gpu = (&screen.device, &screen.queue);
            Drawer::new(&screen.device).draw(gpu, encoder, 0, view, strokes);
        })
    }

    /// What `draw` draws in a picture of `width` x `height`, as RGBA.
    pub(crate) fn read_back(
        screen: &Screen,
        (width, height): (u32, u32),
        draw: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView),
    ) -> Vec<u8> {
        let (device, queue) = (&screen.device, &screen.queue);
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TARGET,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(width * height * 4),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let view = texture.create_view(&Default::default());
        draw(&mut encoder, &view);
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: None,
                },
            },
            size,
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        buffer.slice(..).get_mapped_range().unwrap().to_vec()
    }

    #[test]
    fn the_gpu_should_draw_what_the_cpu_does() {
        let Ok(screen) = Screen::offscreen() else {
            return;
        };
        // A multiple of 64, as the rows of a copy have to be.
        let size = (256, 192);
        let star: Vec<Spot> = (0..14)
            .map(|i| {
                let r = if i % 2 == 0 { 0.5 } else { 0.22 };
                let t = i as f32 * std::f32::consts::TAU / 14.0;
                (0.5 + r * t.sin(), 0.5 - r * t.cos())
            })
            .collect();
        let round: Vec<Spot> = (0..90)
            .map(|i| (i as f32 * std::f32::consts::TAU / 90.0).sin_cos())
            .map(|(x, y)| (0.5 + 0.5 * x, 0.5 - 0.5 * y))
            .collect();
        let place = |middle, half, degrees: f32| Place {
            middle,
            half,
            turn: degrees.to_radians().sin_cos(),
        };
        let line = Stroke {
            band: Some((-3.0, 3.0)),
            radius: 0.0,
            fill: 0.0,
            length: 1.0,
            arcs: Vec::new(),
            sweeps: Vec::new(),
        };
        let sweep = |vertical, reverse| Sweep {
            vertical,
            reverse,
            start: 0.2,
        };
        let strokes = [
            line.clone(),
            Stroke {
                band: None,
                fill: 0.5,
                ..line.clone()
            },
            Stroke {
                band: Some((-9.5, 0.0)),
                radius: 12.0,
                fill: 0.3,
                ..line.clone()
            },
            Stroke {
                band: Some((0.0, 6.0)),
                length: 0.3,
                arcs: vec![(0.9, 0.3), (0.35, 0.3)],
                ..line.clone()
            },
            Stroke {
                fill: 1.0,
                length: 0.4,
                sweeps: vec![sweep(false, false), sweep(false, true)],
                ..line.clone()
            },
            Stroke {
                length: 0.4,
                sweeps: vec![sweep(true, true)],
                ..line
            },
        ];
        for (at, stroke) in strokes.iter().enumerate() {
            let mut picture = Strokes::new([255, 128, 20], size);
            for (place, shape) in [
                (place((60.3, 50.0), (40.0, 30.5), 0.0), &[][..]),
                (place((180.0, 55.0), (52.0, 47.0), 0.0), &star),
                (place((60.0, 140.0), (45.0, 20.0), 20.0), &[]),
                // Over the one before and out of the picture.
                (place((110.0, 170.0), (50.0, 40.0), 0.0), &round),
            ] {
                picture.add(place, shape, stroke.clone());
            }
            let mut want = Vec::new();
            picture.rgba_into(size.0, size.1, &mut want);
            let got = drawn(&screen, &picture);
            assert!(want.chunks(4).any(|p| p[3] > 100), "{at}: nothing");
            let worst = want.iter().zip(&got).map(|(a, b)| a.abs_diff(*b)).max();
            assert!(worst <= Some(2), "{at}: {worst:?} apart");
        }
        // Nothing to draw is clear.
        let clear = drawn(&screen, &Strokes::new([9, 9, 9], size));
        assert!(clear.chunks(4).all(|p| p[3] == 0));
    }
}
