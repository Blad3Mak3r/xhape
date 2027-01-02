//! Pictures of bars, lines and particles ([`xhape_core::shapes`]), drawn by the GPU into the picture's RGBA texture, so
//! everything after it treats them like any other picture.

use xhape_core::shapes::{Dot, Mark, Paint, Shapes, Tile, What, tiles};

use crate::strokes::{TARGET, WIDE, make_table, write_table};

/// A mark or a tile: a vector and two numbers.
const ROW: u64 = 4 * 4 + 2 * 4;
/// The size and the colours of the picture.
const LOOK: u64 = 4 * 16;

/// What a picture is drawn from, of this picture alone, so those drawn in one encoder do not overwrite each other's
/// before the single submit.
struct Source {
    rows: wgpu::Buffer,
    look: wgpu::Buffer,
    dots: wgpu::Texture,
    group: wgpu::BindGroup,
}

pub(super) struct Drawer {
    marks: wgpu::RenderPipeline,
    dots: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// What each layer draws from, kept while it is large enough.
    sources: Vec<Option<Source>>,
}

impl Drawer {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shapes"),
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(LOOK),
                    },
                ),
                entry(
                    1,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shapes"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shapes.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shapes"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |vs, fs, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("shapes"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: ROW,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x2],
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
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: TARGET,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // Where marks overlap, the most solid shows; their colour is the same there.
        let most = wgpu::BlendState {
            color: wgpu::BlendComponent::REPLACE,
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Max,
            },
        };
        Self {
            marks: pipeline("mark", "marked", Some(most)),
            dots: pipeline("tile", "dotted", None),
            layout,
            sources: Vec::new(),
        }
    }

    /// Room for `rows` marks or tiles and `high` rows of particles.
    fn make_source(&self, device: &wgpu::Device, rows: u64, high: u32) -> Source {
        let buffer = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("shapes"),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let look = buffer(LOOK, wgpu::BufferUsages::UNIFORM);
        let dots = make_table(device, high);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shapes"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: look.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &dots.create_view(&Default::default()),
                    ),
                },
            ],
        });
        Source {
            rows: buffer(rows * ROW, wgpu::BufferUsages::VERTEX),
            look,
            dots,
            group,
        }
    }

    /// Lets go of what the layer `slot` draws from, which its next picture makes again.
    pub(super) fn release(&mut self, slot: usize) {
        if let Some(source) = self.sources.get_mut(slot) {
            *source = None;
        }
    }

    /// Draws `shapes` into `target`, a view of the texture of layer `slot`, recording the pass in `encoder`: the caller
    /// submits it with the passes that read the texture. Answers how many bytes it sent to the GPU.
    pub(super) fn draw(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        slot: usize,
        target: &wgpu::TextureView,
        shapes: &Shapes,
    ) -> u64 {
        if self.sources.len() <= slot {
            self.sources.resize_with(slot + 1, || None);
        }
        let (pipeline, rows, look, dots) = match &shapes.what {
            What::Marks(marks, paint) => {
                let look = look_bytes(shapes.size, Some(paint));
                (&self.marks, mark_bytes(marks), look, Vec::new())
            }
            What::Dots(dots) => {
                let (tiles, dots) = tiles(dots, shapes.size);
                let look = look_bytes(shapes.size, None);
                (&self.dots, tile_bytes(&tiles), look, dot_bytes(&dots))
            }
        };
        let count = rows.len() as u64 / ROW;
        let high = (dots.len() as u32 / (WIDE * 16)).max(1);
        let source = match self.sources[slot].take() {
            Some(old) if old.rows.size() >= count * ROW && old.dots.height() >= high => old,
            _ => self.make_source(
                device,
                count.max(1).next_power_of_two(),
                high.next_power_of_two(),
            ),
        };
        queue.write_buffer(&source.look, 0, &look);
        queue.write_buffer(&source.rows, 0, &rows);
        write_table(queue, &source.dots, &dots);
        let clear = match &shapes.what {
            What::Marks(_, paint) => {
                let [r, g, b] = paint.colours[0].map(crate::strokes::light);
                wgpu::Color { r, g, b, a: 0.0 }
            }
            What::Dots(_) => wgpu::Color::TRANSPARENT,
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shapes"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &source.group, &[]);
        pass.set_vertex_buffer(0, source.rows.slice(..));
        pass.draw(0..4, 0..count as u32);
        drop(pass);
        self.sources[slot] = Some(source);
        (look.len() + rows.len() + dots.len()) as u64
    }
}

fn bytes(numbers: impl Iterator<Item = f32>) -> Vec<u8> {
    numbers.flat_map(f32::to_ne_bytes).collect()
}

fn share(colour: [u8; 3]) -> [f32; 3] {
    colour.map(|c| f32::from(c) / 255.0)
}

fn look_bytes((w, h): (u32, u32), paint: Option<&Paint>) -> Vec<u8> {
    let size = [w as f32, h as f32];
    let paint = paint.map_or([0.0; 14], |paint| {
        let [[r, g, b], other] = paint.colours.map(share);
        let (middle, axes) = (paint.middle, paint.axes);
        [
            paint.inner,
            paint.reach,
            middle.0,
            middle.1,
            axes.0,
            axes.1,
            r,
            g,
            b,
            0.0,
            other[0],
            other[1],
            other[2],
            0.0,
        ]
    });
    bytes(size.into_iter().chain(paint))
}

fn mark_bytes(marks: &[Mark]) -> Vec<u8> {
    bytes(marks.iter().flat_map(|mark| match *mark {
        Mark::Block([left, top, right, bottom]) => [left, top, right, bottom, -1.0, 0.0],
        Mark::Line { ends: [a, b], half } => [a.0, a.1, b.0, b.1, half, 0.0],
    }))
}

fn tile_bytes(tiles: &[Tile]) -> Vec<u8> {
    bytes(tiles.iter().flat_map(|tile| {
        let [left, top, right, bottom] = tile.area;
        [left, top, right, bottom, tile.first, tile.count].map(|v| v as f32)
    }))
}

/// The particles as whole rows of their texture.
fn dot_bytes(dots: &[Dot]) -> Vec<u8> {
    let mut bytes = bytes(dots.iter().flat_map(|dot| {
        let [r, g, b] = share(dot.colour);
        let (x, y) = dot.middle;
        [x, y, dot.radius, dot.edge, r, g, b, dot.strong]
    }));
    bytes.resize(bytes.len().next_multiple_of(WIDE as usize * 16), 0);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Screen;
    use crate::strokes::tests::read_back;

    #[test]
    fn the_gpu_should_draw_the_shapes_the_cpu_does() {
        let Ok(screen) = Screen::offscreen() else {
            return;
        };
        let mut drawer = Drawer::new(&screen.device);
        // A multiple of 64, as the rows of a copy have to be.
        let size = (256, 192);
        let paint = Paint {
            colours: [[0, 180, 255], [255, 60, 20]],
            middle: (0.0, 192.0),
            axes: (0.0, 1.0),
            inner: 0.0,
            reach: 192.0,
        };
        let round = Paint {
            middle: (128.0, 96.0),
            axes: (1.0, 1.0),
            inner: 20.0,
            reach: 70.0,
            ..paint
        };
        let blocks = [
            [3.3, 40.2, 30.8, 192.0],
            // Over the one before, thinner than a pixel, past the sides and empty.
            [20.5, 90.0, 60.0, 150.7],
            [70.2, 20.0, 70.6, 180.0],
            [200.0, -10.0, 300.0, 250.0],
            [100.0, 192.0, 120.0, 192.0],
        ];
        let line = |a, b, half| Mark::Line { ends: [a, b], half };
        let lines = vec![
            line((10.0, 10.0), (200.3, 150.0), 2.0),
            line((200.3, 150.0), (250.0, 20.0), 2.0),
            line((60.0, 120.0), (60.0, 120.0), 14.5),
            line((-20.0, 180.0), (300.0, 181.0), 0.5),
            line((150.0, 30.0), (150.0, 90.0), 30.0),
        ];
        let dot = |n: usize, radius: f32, softness: f32| {
            let at = n as f32;
            Dot {
                middle: ((at * 61.7) % 290.0 - 15.0, (at * 37.3) % 210.0 - 10.0),
                radius,
                edge: radius * softness + 1.0,
                strong: if n.is_multiple_of(5) { 0.4 } else { 1.0 },
                colour: [(n * 40 % 256) as u8, 120, 255 - (n * 23 % 256) as u8],
            }
        };
        let small = (0..40).map(|n| dot(n, 0.5 + n as f32 / 8.0, 0.0));
        // So many that most of them are over others, in tiles larger than the small ones'.
        let large = (0..90).map(|n| dot(n, 10.0 + n as f32 / 2.0, 0.5));
        for (name, what) in [
            (
                "blocks",
                What::Marks(blocks.map(Mark::Block).to_vec(), paint),
            ),
            ("lines", What::Marks(lines.clone(), paint)),
            ("lines, round", What::Marks(lines, round)),
            ("small dots", What::Dots(small.collect())),
            ("large dots", What::Dots(large.collect())),
        ] {
            let shapes = Shapes { size, what };
            let mut want = Vec::new();
            shapes.rgba_into(size.0, size.1, &mut want);
            assert!(want.chunks(4).any(|p| p[3] > 200), "{name}: nothing");
            let got = read_back(&screen, size, |encoder, view| {
                let gpu = (&screen.device, &screen.queue);
                drawer.draw(gpu, encoder, 0, view, &shapes);
            });
            let (want, got) = (want.as_chunks::<4>().0, got.as_chunks::<4>().0);
            let worst = want.iter().zip(got).map(|(a, b)| {
                let colour = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
                // The colour of what is clear does not show.
                a[3].abs_diff(b[3]).max(if a[3] > 0 { colour } else { 0 })
            });
            let worst = worst.max();
            assert!(worst <= Some(2), "{name}: {worst:?} apart");
        }
        // Nothing to draw is clear.
        for what in [What::Dots(Vec::new()), What::Marks(Vec::new(), paint)] {
            let clear = read_back(&screen, size, |encoder, view| {
                let gpu = (&screen.device, &screen.queue);
                drawer.draw(gpu, encoder, 0, view, &Shapes { size, what });
            });
            assert!(clear.chunks(4).all(|p| p[3] == 0));
        }
    }
}
