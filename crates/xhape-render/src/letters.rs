//! Pictures of letters ([`xhape_text::Lettering`]), drawn by the GPU into the picture's RGBA texture from the pictures of
//! their glyphs, so everything after it treats them like any other picture.

use std::collections::HashMap;
use std::sync::Arc;

use xhape_text::{Glyph, Lettering};

use crate::strokes::{TARGET, light};

/// Where letters of several colours are mixed, premultiplied: fine enough to take the colour back out.
const MIX: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// A letter: four vectors and how steep its edge is.
const ROW: u64 = 4 * 16 + 4;

/// What a picture is drawn from, of this picture alone, so those drawn in one encoder do not overwrite each other's
/// before the single submit.
struct Source {
    rows: wgpu::Buffer,
    /// Coverage and colours.
    sheets: [wgpu::Texture; 2],
    group: wgpu::BindGroup,
    /// Where each glyph is in its sheet, by its id.
    places: HashMap<u64, [u32; 2]>,
    /// Where its letters are mixed, when they have several colours.
    mix: Option<(wgpu::TextureView, wgpu::BindGroup, (u32, u32))>,
}

pub(super) struct Drawer {
    /// Letters of one colour, which only change how opaque the picture is, and of several.
    plain: wgpu::RenderPipeline,
    mixed: wgpu::RenderPipeline,
    settle: wgpu::RenderPipeline,
    fade: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// What each layer draws from, kept while it is large enough.
    sources: Vec<Option<Source>>,
}

impl Drawer {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("letters"),
            entries: &[texture(0), texture(1)],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("letters"),
            source: wgpu::ShaderSource::Wgsl(include_str!("letters.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("letters"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let rows = [Some(wgpu::VertexBufferLayout {
            array_stride: ROW,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32
            ],
        })];
        let pipeline = |[vs, fs]: [&str; 2], (format, mask), blend| {
            let letters = vs == "vs";
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("letters"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: if letters { &rows } else { &[] },
                },
                primitive: wgpu::PrimitiveState {
                    topology: if letters {
                        wgpu::PrimitiveTopology::TriangleStrip
                    } else {
                        wgpu::PrimitiveTopology::TriangleList
                    },
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: mask,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let all = wgpu::ColorWrites::ALL;
        let opaque = wgpu::ColorWrites::ALPHA;
        // What is there times the constant.
        let less = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::Constant,
            operation: wgpu::BlendOperation::Add,
        };
        Self {
            plain: pipeline(["vs", "fs"], (TARGET, opaque), over),
            mixed: pipeline(["vs", "fs"], (MIX, all), over),
            settle: pipeline(["whole", "settle"], (TARGET, all), None),
            fade: pipeline(
                ["whole", "fade"],
                (TARGET, opaque),
                Some(wgpu::BlendState {
                    color: less,
                    alpha: less,
                }),
            ),
            layout,
            sources: Vec::new(),
        }
    }

    fn group(&self, device: &wgpu::Device, views: [&wgpu::TextureView; 2]) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("letters"),
            layout: &self.layout,
            entries: &[0, 1].map(|at| wgpu::BindGroupEntry {
                binding: at as u32,
                resource: wgpu::BindingResource::TextureView(views[at]),
            }),
        })
    }

    /// Room for `rows` letters and sheets of `sizes`, and as much again for the picture to change.
    fn make_source(&self, device: &wgpu::Device, rows: u64, sizes: [[u32; 2]; 2]) -> Source {
        let formats = [
            wgpu::TextureFormat::R8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ];
        let sheets = [0, 1].map(|at| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("letters"),
                size: extent(sizes[at]),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: formats[at],
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        });
        let views = [0, 1].map(|at| sheets[at].create_view(&Default::default()));
        Source {
            rows: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("letters"),
                size: rows * ROW,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            group: self.group(device, [&views[0], &views[1]]),
            sheets,
            places: HashMap::new(),
            mix: None,
        }
    }

    /// Lets go of what the layer `slot` draws from, which its next picture makes again.
    pub(super) fn release(&mut self, slot: usize) {
        if let Some(source) = self.sources.get_mut(slot) {
            *source = None;
        }
    }

    /// Draws `letters` into `target`, a view of the texture of layer `slot`, recording the passes in `encoder`: the caller
    /// submits it with the passes that read the texture. Answers how many bytes it sent to the GPU, or `None` when its
    /// glyphs do not fit in a texture, for the CPU to draw them.
    pub(super) fn draw(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        slot: usize,
        target: &wgpu::TextureView,
        letters: &Lettering,
    ) -> Option<u64> {
        if self.sources.len() <= slot {
            self.sources.resize_with(slot + 1, || None);
        }
        let count = letters.quads().len() as u64;
        let mut sent = 0;
        let kept = self.sources[slot].take().filter(|old| {
            old.rows.size() >= count * ROW
                && letters
                    .glyphs()
                    .iter()
                    .all(|glyph| old.places.contains_key(&glyph.id))
        });
        let mut source = match kept {
            Some(kept) => kept,
            None => {
                let limit = device.limits().max_texture_dimension_2d;
                let (places, sizes) = pack(letters.glyphs(), limit)?;
                let mut source = self.make_source(device, count.max(1).next_power_of_two(), sizes);
                for glyph in letters.glyphs() {
                    sent += glyph.bytes.len() as u64;
                    send(queue, &source.sheets, glyph, places[&glyph.id]);
                }
                source.places = places;
                source
            }
        };
        let rows = row_bytes(letters, &source.places);
        sent += rows.len() as u64;
        if !rows.is_empty() {
            queue.write_buffer(&source.rows, 0, &rows);
        }
        let plain = letters.is_plain();
        let size = letters.size();
        if plain {
            source.mix = None;
        } else if source.mix.as_ref().is_none_or(|mix| mix.2 != size) {
            let view = device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("letters"),
                    size: extent([size.0, size.1]),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: MIX,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            let group = self.group(device, [&view, &view]);
            source.mix = Some((view, group, size));
        }
        if let Some((mix, ..)) = &source.mix {
            let mut pass = begin(encoder, mix, wgpu::Color::TRANSPARENT);
            self.draw_letters(&mut pass, &self.mixed, &source, count);
        }
        let [r, g, b] = letters.colour().map(light);
        let mut pass = begin(encoder, target, wgpu::Color { r, g, b, a: 0.0 });
        if let Some((_, group, _)) = &source.mix {
            pass.set_pipeline(&self.settle);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        } else {
            self.draw_letters(&mut pass, &self.plain, &source, count);
        }
        if letters.opacity() < 1.0 {
            let a = f64::from(letters.opacity());
            pass.set_pipeline(&self.fade);
            pass.set_bind_group(0, &source.group, &[]);
            pass.set_blend_constant(wgpu::Color {
                r: a,
                g: a,
                b: a,
                a,
            });
            pass.draw(0..3, 0..1);
        }
        drop(pass);
        self.sources[slot] = Some(source);
        Some(sent)
    }

    fn draw_letters(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        source: &Source,
        count: u64,
    ) {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &source.group, &[]);
        pass.set_vertex_buffer(0, source.rows.slice(..));
        pass.draw(0..4, 0..count as u32);
    }
}

fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    clear: wgpu::Color,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("letters"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

fn extent([width, height]: [u32; 2]) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

/// The place of each glyph by its id, and the size of the sheet of coverage and of that of colours.
type Packed = (HashMap<u64, [u32; 2]>, [[u32; 2]; 2]);

/// Lays `glyphs` in rows on their sheets, the tallest first; `None` when they do not fit in a side of `limit`.
fn pack(glyphs: &[Arc<Glyph>], limit: u32) -> Option<Packed> {
    let mut places = HashMap::new();
    let mut sizes = [[1; 2]; 2];
    for (sheet, size) in sizes.iter_mut().enumerate() {
        let mut all: Vec<_> = glyphs
            .iter()
            .filter(|glyph| usize::from(glyph.coloured) == sheet)
            .collect();
        all.sort_by_key(|glyph| std::cmp::Reverse(glyph.height));
        let area: usize = all.iter().map(|glyph| glyph.width * glyph.height).sum();
        let widest = all.iter().map(|glyph| glyph.width).max().unwrap_or(1);
        let wide = ((area as f64 * 1.2).sqrt() as u32)
            .min(limit)
            .max(widest as u32);
        let (mut x, mut y, mut next) = (0, 0, 0);
        for glyph in all {
            let (w, h) = (glyph.width as u32, glyph.height as u32);
            if x + w > wide {
                (x, y) = (0, next);
            }
            places.insert(glyph.id, [x, y]);
            x += w;
            next = next.max(y + h);
        }
        *size = [wide, next.max(1)];
        if size.iter().any(|&side| side > limit) {
            return None;
        }
    }
    Some((places, sizes))
}

fn send(queue: &wgpu::Queue, sheets: &[wgpu::Texture; 2], glyph: &Glyph, [x, y]: [u32; 2]) {
    let (width, height) = (glyph.width as u32, glyph.height as u32);
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &sheets[usize::from(glyph.coloured)],
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        &glyph.bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(if glyph.coloured { width * 4 } else { width }),
            rows_per_image: Some(height),
        },
        extent([width, height]),
    );
}

fn row_bytes(letters: &Lettering, places: &HashMap<u64, [u32; 2]>) -> Vec<u8> {
    let (w, h) = letters.size();
    let mut bytes = Vec::with_capacity(letters.quads().len() * ROW as usize);
    for quad in letters.quads() {
        let glyph = &letters.glyphs()[quad.glyph];
        let [x, y] = places.get(&glyph.id).copied().unwrap_or_default();
        let [r, g, b] = quad.colour.map(|c| f32::from(c) / 255.0);
        let vectors = [
            [quad.to[0][0], quad.to[0][1], quad.to[1][0], quad.to[1][1]],
            [quad.start[0], quad.start[1], x as f32, y as f32],
            [glyph.width as f32, glyph.height as f32, w as f32, h as f32],
            [r, g, b, quad.opacity],
        ];
        bytes.extend(vectors.iter().flatten().flat_map(|v| v.to_ne_bytes()));
        let edge = if glyph.coloured { 0.0 } else { quad.edge };
        bytes.extend(edge.to_ne_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Screen;
    use crate::strokes::tests::read_back;
    use xhape_text::{Align, Block, Part, Pose};

    fn drawn(screen: &Screen, drawer: &mut Drawer, letters: &Lettering) -> Vec<u8> {
        read_back(screen, letters.size(), |encoder, view| {
            let gpu = (&screen.device, &screen.queue);
            assert!(drawer.draw(gpu, encoder, 0, view, letters).is_some());
        })
    }

    #[test]
    fn the_gpu_should_draw_the_letters_the_cpu_does() {
        let Ok(screen) = Screen::offscreen() else {
            return;
        };
        let mut drawer = Drawer::new(&screen.device);
        // A multiple of 64, as the rows of a copy have to be.
        let size = (320, 192);
        let block = |text, em, rotation, opacity| Block {
            text,
            family: "",
            style: "",
            size: em,
            colour: [255, 128, 20],
            opacity,
            align: Align::Center,
            centre: [160.0, 96.0],
            rotation,
            tracking: -0.1,
            leading: 0.0,
            fixed_digits: false,
        };
        let turned = |n: usize| Pose {
            shift: [0.1 * n as f32, -0.05],
            scale: [1.2, 0.8],
            turn: 25.0 * n as f32,
            opacity: 0.6,
            ..Pose::default()
        };
        let plain = |parts| (0..parts).map(turned).collect::<Vec<_>>();
        let lit = |parts| {
            (0..parts)
                .map(|n| Pose {
                    colour: (n % 2 == 1).then_some([20, 60, 250]),
                    ..turned(n)
                })
                .collect::<Vec<_>>()
        };
        let small = block("Hey\nyou", 50.0, 0.0, 1.0);
        let large = block("Oh", 200.0, 30.0, 0.5);
        let emoji = block("a😀b", 90.0, 10.0, 0.7);
        for (name, letters) in [
            ("still", Lettering::of(&small, size)),
            ("large", Lettering::of(&large, size)),
            ("emoji", Lettering::of(&emoji, size)),
            (
                "one colour",
                Lettering::parts(&small, size, Part::Letter, plain),
            ),
            ("colours", Lettering::parts(&small, size, Part::Letter, lit)),
            (
                "colours, large",
                Lettering::parts(&large, size, Part::Letter, lit),
            ),
        ] {
            let want = letters.rgba();
            assert!(want.chunks(4).any(|p| p[3] > 80), "{name}: nothing");
            let got = drawn(&screen, &mut drawer, &letters);
            // What barely shows has its colour rounded on the CPU.
            let worst = want
                .as_chunks::<4>()
                .0
                .iter()
                .zip(got.as_chunks::<4>().0)
                .map(|(a, b)| {
                    let seen = f32::from(a[3].max(b[3])) / 255.0;
                    let colour = (0..3).map(|c| f32::from(a[c].abs_diff(b[c])) * seen);
                    colour.fold(f32::from(a[3].abs_diff(b[3])), f32::max)
                })
                .fold(0.0, f32::max);
            assert!(worst <= 3.0, "{name}: {worst} apart");
        }
        // Nothing to draw is clear.
        let clear = drawn(&screen, &mut drawer, &Lettering::empty(&small, size));
        assert!(clear.chunks(4).all(|p| p == [255, 128, 20, 0]));
    }

    #[test]
    fn glyphs_should_not_overlap_on_their_sheet_nor_pass_its_sides() {
        let block = Block {
            text: "The quick brown fox jumps over the lazy dog",
            family: "",
            style: "",
            size: 300.0,
            colour: [255; 3],
            opacity: 1.0,
            align: Align::Left,
            centre: [0.0; 2],
            rotation: 0.0,
            tracking: 0.0,
            leading: 0.0,
            fixed_digits: false,
        };
        let letters = Lettering::of(&block, (64, 64));
        let (places, [[w, h], _]) = pack(letters.glyphs(), 8192).unwrap();
        let boxes: Vec<[u32; 4]> = letters
            .glyphs()
            .iter()
            .map(|glyph| {
                let [x, y] = places[&glyph.id];
                [x, y, x + glyph.width as u32, y + glyph.height as u32]
            })
            .collect();
        assert!(boxes.len() > 20 && boxes.iter().all(|b| b[2] <= w && b[3] <= h));
        for (n, a) in boxes.iter().enumerate() {
            for b in &boxes[..n] {
                assert!(a[0] >= b[2] || b[0] >= a[2] || a[1] >= b[3] || b[1] >= a[3]);
            }
        }
        assert!(pack(letters.glyphs(), 256).is_none());
    }
}
