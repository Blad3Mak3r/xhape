//! Drawing the composition with no window and reading it back, for the recorder. [`Screen::capture`]
//! draws a frame exactly as a window shows the composition (the same passes, through the same
//! shader, into an 8-bit sRGB texture of the composition's size) and starts copying it to the CPU;
//! the copy is finished by a later call, so a render loop never waits for the GPU to hand a frame
//! over.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::compositor::Lock;
use crate::pipelines::Paint;
use crate::{FrameId, ImportRefusal, Item, Mask, Post, Quad, Screen, SharedGpu, compose, shared};

/// What a frame is read back in: what the window's sRGB surface holds.
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// What a monitor texture is stored as: 8-bit bytes the UI samples as they are. It is drawn
/// through an sRGB view (see [`FORMAT`]), so the bytes are the ones of a CPU picture.
const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A texture a monitor's picture of `size` is drawn into by [`Screen::render_to`] and a UI
/// imports as an image: `Rgba8Unorm`, drawn on and sampled.
pub fn monitor_texture(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("monitor"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TARGET_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[FORMAT],
    })
}

/// Frames in flight at once; a capture that finds them all busy draws nothing.
const SLOTS: usize = 3;

const PENDING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

/// A frame read back from the GPU: `rgba` is `width * height` pixels of 8-bit sRGB, rows top to
/// bottom, and `tag` is what the caller gave [`Screen::capture`] when it asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    pub tag: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The bytes of a row of `width` pixels once padded to what a texture copy needs.
pub fn padded_row(width: u32) -> u32 {
    (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT
}

/// `padded` (rows of [`padded_row`] bytes) as `width * height` pixels with no padding.
pub fn unpad(padded: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (row, stride) = (width as usize * 4, padded_row(width) as usize);
    let mut out = Vec::with_capacity(row * height as usize);
    for line in padded.chunks(stride).take(height as usize) {
        out.extend_from_slice(&line[..row]);
    }
    out
}

struct Slot {
    buffer: wgpu::Buffer,
    /// Whether the buffer has mapped yet (it is set by the GPU's callback).
    state: Arc<AtomicU8>,
    /// The tag of the frame being copied into it; `None` when it is free.
    tag: Option<u64>,
}

/// The target a frame is drawn on and the buffers it is copied into.
pub(crate) struct Capture {
    size: (u32, u32),
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    slots: Vec<Slot>,
}

/// A texture a frame is drawn on, to be read as `usage` says.
fn drawn_texture(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("capture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
        view_formats: &[],
    })
}

impl Capture {
    fn new(device: &wgpu::Device, size: (u32, u32)) -> Self {
        let texture = drawn_texture(device, size, wgpu::TextureUsages::COPY_SRC);
        let view = texture.create_view(&Default::default());
        let slots = (0..SLOTS)
            .map(|_| Slot {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("capture"),
                    size: u64::from(padded_row(size.0)) * u64::from(size.1),
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                state: Arc::new(AtomicU8::new(PENDING)),
                tag: None,
            })
            .collect();
        Self {
            size,
            texture,
            view,
            slots,
        }
    }

    /// The frames whose copies have finished, oldest first; their slots are free again.
    fn harvest(&mut self) -> Vec<Captured> {
        let (width, height) = self.size;
        let mut done = Vec::new();
        for slot in &mut self.slots {
            let Some(tag) = slot.tag else { continue };
            match slot.state.load(Ordering::Acquire) {
                MAPPED => {
                    if let Ok(view) = slot.buffer.slice(..).get_mapped_range() {
                        done.push(Captured {
                            tag,
                            width,
                            height,
                            rgba: unpad(&view, width, height),
                        });
                    }
                    slot.buffer.unmap();
                }
                FAILED => {}
                _ => continue,
            }
            slot.tag = None;
        }
        done.sort_by_key(|frame| frame.tag);
        done
    }
}

impl Screen {
    /// Draws `items` as the composition of `composition` pixels, through `post`, as a window shows
    /// it, and starts reading the picture back under `tag`. The answer is the frames that were
    /// started by earlier calls and have arrived by now, oldest first; none when nothing has. When
    /// every buffer is still being read, this frame is not drawn at all (the caller sees its tag
    /// never come back). Only for a screen made with [`Screen::offscreen`].
    pub fn capture(
        &mut self,
        items: &[Item<'_>],
        composition: (u32, u32),
        post: &Post,
        tag: u64,
    ) -> Vec<Captured> {
        self.capture_through(items, composition, &[], &[], post, tag)
    }

    /// [`Self::capture`] with the picture cut and placed by `quads` and hidden by `masks`, as an
    /// output window shows it.
    pub fn capture_through(
        &mut self,
        items: &[Item<'_>],
        composition: (u32, u32),
        quads: &[Quad],
        masks: &[Mask],
        post: &Post,
        tag: u64,
    ) -> Vec<Captured> {
        if self.surface.is_some() {
            return Vec::new();
        }
        if self.transparent {
            // The shared composition is over black.
            self.frame = None;
        }
        let size = compose::work_size(composition, self.device.limits().max_texture_dimension_2d);
        let mut done = Vec::new();
        let mut capture = match self.capture.take() {
            Some(capture) if capture.size == size => capture,
            Some(mut old) => {
                done = finish(&self.device, &mut old);
                Capture::new(&self.device, size)
            }
            None => Capture::new(&self.device, size),
        };
        // Mapping finishes inside a poll, which is not allowed to wait here.
        let _ = self.device.poll(wgpu::PollType::Poll);
        done.extend(capture.harvest());
        if capture.slots.iter().any(|slot| slot.tag.is_none()) {
            self.draw_into(&mut capture, items, composition, quads, masks, post, tag);
        }
        self.capture = Some(capture);
        done
    }

    /// Draws a frame into `capture` and starts copying it into a free slot.
    #[allow(clippy::too_many_arguments)]
    fn draw_into(
        &mut self,
        capture: &mut Capture,
        items: &[Item<'_>],
        composition: (u32, u32),
        quads: &[Quad],
        masks: &[Mask],
        post: &Post,
        tag: u64,
    ) {
        let size = capture.size;
        let shared = self.take_shared();
        let mut composer = shared.as_ref().map(|(shared, id)| (shared.lock(), *id));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.encode_frame(
            &mut encoder,
            &capture.view,
            size,
            items,
            composition,
            quads,
            masks,
            post,
            &mut composer,
        );
        let Some(slot) = capture.slots.iter_mut().find(|slot| slot.tag.is_none()) else {
            return;
        };
        encoder.copy_texture_to_buffer(
            capture.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &slot.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row(size.0)),
                    rows_per_image: Some(size.1),
                },
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        drop(composer);
        slot.state.store(PENDING, Ordering::Release);
        slot.tag = Some(tag);
        let state = Arc::clone(&slot.state);
        slot.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                state.store(
                    if result.is_ok() { MAPPED } else { FAILED },
                    Ordering::Release,
                );
            });
    }

    /// The size a composition of `composition` pixels is captured at.
    pub fn captured_size(&self, composition: (u32, u32)) -> (u32, u32) {
        compose::work_size(composition, self.device.limits().max_texture_dimension_2d)
    }

    /// The adapter the screen draws on (a Windows LUID, high part first), when it can draw into the
    /// textures of other devices on it: only on DX12.
    pub fn adapter_luid(&self) -> Option<u64> {
        shared::adapter_luid(&self.device)
    }

    /// Draws what [`Self::capture_through`] does into `target`, of [`Self::captured_size`], with no
    /// copy to memory. `done` is told once the GPU has drawn it, from a later call of this or of
    /// [`Self::settle`]. Nothing is drawn when the target cannot be opened.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_shared(
        &mut self,
        items: &[Item<'_>],
        composition: (u32, u32),
        quads: &[Quad],
        masks: &[Mask],
        post: &Post,
        target: &xhape_core::SharedTarget,
        done: impl FnOnce() + Send + 'static,
    ) -> Result<(), ImportRefusal> {
        if self.transparent {
            self.frame = None;
        }
        let size = target.size;
        let texture = self.shared.target(&self.device, target)?;
        let drawn = match self.sent.take() {
            Some((old, view)) if old == size => view,
            _ => drawn_texture(&self.device, size, wgpu::TextureUsages::TEXTURE_BINDING)
                .create_view(&Default::default()),
        };
        let shared = self.take_shared();
        let mut composer = shared.as_ref().map(|(shared, id)| (shared.lock(), *id));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.encode_frame(
            &mut encoder,
            &drawn,
            size,
            items,
            composition,
            quads,
            masks,
            post,
            &mut composer,
        );
        let view = texture.create_view(&Default::default());
        self.shared.copy(
            &self.device,
            &mut encoder,
            &drawn,
            (&view, shared::TARGET_FORMAT),
        );
        shared::Shared::give_back(&mut encoder, &texture);
        self.sent = Some((size, drawn));
        self.queue.submit([encoder.finish()]);
        drop(composer);
        self.queue.on_submitted_work_done(done);
        Ok(())
    }

    /// Tells the pictures of [`Self::draw_shared`] that the GPU has drawn by now, without waiting.
    pub fn settle(&self) {
        let _ = self.device.poll(wgpu::PollType::Poll);
    }

    /// Draws `items` as [`Screen::capture`] does, but into `target` (made by [`monitor_texture`])
    /// and with no copy to the CPU: the texture is the picture, to be shown by whatever shares
    /// this screen's device, and nothing is waited for. Only for a screen made with
    /// [`Screen::on_gpu`] or [`Screen::offscreen`]; `false` when nothing was drawn.
    pub fn render_to(
        &mut self,
        items: &[Item<'_>],
        composition: (u32, u32),
        post: &Post,
        target: &wgpu::Texture,
    ) -> bool {
        if self.surface.is_some() || target.format() != TARGET_FORMAT {
            return false;
        }
        let view = target.create_view(&wgpu::TextureViewDescriptor {
            format: Some(FORMAT),
            ..Default::default()
        });
        let size = (target.width(), target.height());
        let shared = self.take_shared();
        let mut composer = shared.as_ref().map(|(shared, id)| (shared.lock(), *id));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.encode_frame(
            &mut encoder,
            &view,
            size,
            items,
            composition,
            &[],
            &[],
            post,
            &mut composer,
        );
        self.queue.submit([encoder.finish()]);
        true
    }

    /// Creates an editor viewer screen with errors attributed to the setup request.
    pub fn viewer_on_gpu(gpu: &SharedGpu) -> Result<Self, String> {
        scoped_gpu(&gpu.device, || Screen::on_gpu(gpu))
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())
    }

    /// Draws a fresh texture for an editor viewer and attributes errors to this request.
    /// The device can also be drawing a monitor or another viewer, so do not read its shared mailbox.
    pub fn render_viewer(
        &mut self,
        items: &[Item<'_>],
        size: (u32, u32),
        post: &Post,
    ) -> Result<Option<wgpu::Texture>, wgpu::Error> {
        let device = self.device.clone();
        scoped_gpu(&device, || {
            let texture = monitor_texture(&device, size);
            self.render_to(items, size, post, &texture)
                .then_some(texture)
        })
    }

    /// The passes that draw the composition into `view`, of `size` pixels. The `composer` it may be
    /// drawn by is held until they are submitted.
    #[allow(clippy::too_many_arguments)]
    fn encode_frame(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        items: &[Item<'_>],
        composition: (u32, u32),
        quads: &[Quad],
        masks: &[Mask],
        post: &Post,
        composer: &mut Option<(Lock<'_>, FrameId)>,
    ) {
        (self.config.width, self.config.height) = size;
        let from = self.compose(encoder, items, composition, post, composer);
        let placed = self.place(from, quads, masks, composition);
        if !self.transparent {
            self.present_pass(encoder, (view, Paint::Over), from, &placed);
            return;
        }
        let mut clear = self.clear.take().unwrap_or_else(|| {
            crate::clear::Clear::new(
                &self.device,
                &self.shader,
                &self.pipeline_layouts,
                self.composition_format,
                self.config.format,
            )
        });
        let image = clear.image(&self.device, size);
        self.clear = Some(clear);
        self.present_pass(encoder, (&image, Paint::Slice), from, &placed);
        if let Some(clear) = &self.clear {
            clear.finish(encoder, view);
        }
    }

    /// Whether what is captured is clear, with straight colours, where nothing is drawn, instead of
    /// black. Only for a screen made with [`Screen::offscreen`].
    pub fn set_transparent(&mut self, transparent: bool) {
        if self.transparent != transparent {
            self.transparent = transparent;
            // The old frames were made over another background.
            self.forget_capture_history();
        }
    }

    /// Waits for the frames still being read and answers them, oldest first. It blocks until the
    /// GPU is done, so call it once, when the capture ends.
    pub fn capture_finish(&mut self) -> Vec<Captured> {
        match self.capture.as_mut() {
            Some(capture) => finish(&self.device, capture),
            None => Vec::new(),
        }
    }

    /// Whether this tag is still in a readback slot.
    pub fn capture_pending(&self, tag: u64) -> bool {
        self.capture
            .as_ref()
            .is_some_and(|capture| capture.slots.iter().any(|slot| slot.tag == Some(tag)))
    }

    /// Starts a new sequence without carrying feedback from the previous composition.
    pub fn forget_capture_history(&mut self) {
        if let Some(compose) = &mut self.compose {
            compose.forget();
        }
    }
}

fn scoped_gpu<T>(device: &wgpu::Device, draw: impl FnOnce() -> T) -> Result<T, wgpu::Error> {
    let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = draw();
    // Scopes are thread-local and must all be popped in reverse order, even after an error.
    let validation = pollster::block_on(validation.pop());
    let internal = pollster::block_on(internal.pop());
    let allocation = pollster::block_on(allocation.pop());
    match validation.or(internal).or(allocation) {
        Some(error) => Err(error),
        None => Ok(result),
    }
}

fn finish(device: &wgpu::Device, capture: &mut Capture) -> Vec<Captured> {
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    capture.harvest()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_should_pad_to_256_bytes() {
        assert_eq!(padded_row(64), 256);
        assert_eq!(padded_row(65), 512);
        assert_eq!(padded_row(1920), 7680);
        assert_eq!(padded_row(1), 256);
    }

    #[test]
    fn unpad_should_drop_the_padding_of_each_row() {
        // 3 pixels wide: 12 bytes of picture in rows of 256.
        let mut padded = vec![0u8; 256 * 2];
        padded[..12].copy_from_slice(&[1; 12]);
        padded[256..268].copy_from_slice(&[2; 12]);
        let out = unpad(&padded, 3, 2);
        assert_eq!(out.len(), 24);
        assert_eq!(&out[..12], &[1; 12]);
        assert_eq!(&out[12..], &[2; 12]);
    }

    /// BC1 pictures (as the GPU takes them, or decoded when it cannot) are opaque: a block whose
    /// every texel is the "transparent black" of the three-colour form draws black over white,
    /// and a red block draws red.
    #[test]
    fn a_bc1_picture_should_draw_opaque() {
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: capture test skipped");
            return;
        };
        let white = [255u8; 16 * 4];
        // colour0 <= colour1, every texel index 3.
        let clear: [u8; 8] = [0, 0, 1, 0, 255, 255, 255, 255];
        // colour0 = pure red > colour1, every texel index 0.
        let red: [u8; 8] = [0x00, 0xF8, 0, 0, 0, 0, 0, 0];
        let picture = |id, pixels, place| crate::Picture {
            id,
            width: 4,
            height: 4,
            pixels,
            place,
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            projection: None,
            nearest: false,
        };
        let items = [
            Item::Picture(picture(
                1,
                crate::Pixels::Rgba(&white),
                [0.0, 0.0, 1.0, 1.0],
            )),
            Item::Picture(picture(2, crate::Pixels::Bc1(&clear), [0.0, 0.0, 0.5, 1.0])),
            Item::Picture(picture(3, crate::Pixels::Bc1(&red), [0.5, 0.0, 0.5, 1.0])),
        ];
        let mut frames = screen.capture(&items, (60, 34), &Post::default(), 1);
        frames.extend(screen.capture_finish());
        let frame = frames.first().expect("the frame arrives");
        let at = |x: usize| &frame.rgba[(17 * 60 + x) * 4..][..4];
        assert_eq!(at(15), [0, 0, 0, 255], "clear block is opaque black");
        assert_eq!(at(45), [255, 0, 0, 255], "red block");
    }

    #[test]
    fn a_rotated_and_cropped_clip_should_follow_its_layer_on_cpu_and_gpu() {
        use xhape_project::vj::Transform;
        let size = (8, 4);
        let full = [0.0, 0.0, 1.0, 1.0];
        let clip = Transform {
            rotation: 90.0,
            ..Default::default()
        };
        let layer = Transform {
            scale_x: 0.5,
            position: [0.25, 0.0],
            ..Default::default()
        };
        let projection = crate::Projection::new(full, clip, layer, [0.0, 0.0, 0.5, 0.0], size);
        assert!(projection.is_some());
        let picture = crate::Picture {
            id: 1,
            width: 1,
            height: 1,
            pixels: crate::Pixels::Rgba(&[255, 0, 0, 255]),
            place: full,
            projection,
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            nearest: false,
        };
        let cpu = crate::composite(&[picture], size.0, size.1);
        let red_pixels = |rgba: &[u8]| {
            rgba.as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter_map(|(at, pixel)| (pixel[0] == 255).then_some(at))
                .collect::<Vec<_>>()
        };
        assert_eq!(red_pixels(&cpu), [5, 6, 13, 14]);
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: GPU part skipped");
            return;
        };
        let mut frames = screen.capture(&[Item::Picture(picture)], size, &Post::default(), 1);
        frames.extend(screen.capture_finish());
        assert_eq!(red_pixels(&frames[0].rgba), red_pixels(&cpu));
    }

    #[test]
    fn the_keys_should_draw_alike_on_cpu_and_gpu() {
        use xhape_project::vj_effects::{Effect, EffectKind};
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: GPU part skipped");
            return;
        };
        // Every mix of five levels of each colour, over what is below through what is cleared.
        let pixels: Vec<u8> = (0..128u8)
            .flat_map(|i| [i % 5 * 63, i / 5 % 5 * 63, i / 25 % 5 * 63, 255])
            .collect();
        let size = (16, 8);
        let kinds = [
            EffectKind::ChromaKey {
                colour: "#30a050".into(),
                tolerance: 0.15,
                softness: 0.1,
                spill: 0.3,
            },
            EffectKind::LumaKey {
                level: 0.3,
                softness: 0.4,
                invert: false,
            },
            EffectKind::LumaKey {
                level: 0.3,
                softness: 0.4,
                invert: true,
            },
        ];
        for (tag, kind) in kinds.into_iter().enumerate() {
            let stack = [Effect {
                id: "key".into(),
                bypass: false,
                solo: false,
                modulation: Default::default(),
                kind,
            }];
            let picture = crate::Picture {
                id: 1,
                width: size.0,
                height: size.1,
                pixels: crate::Pixels::Rgba(&pixels),
                place: [0.0, 0.0, 1.0, 1.0],
                projection: None,
                opacity: 1.0,
                blend: crate::Blend::Alpha,
                mixer: None,
                effects: crate::Effects::new(&stack, Default::default()),
                graph: None,
                graph_effects: None,
                nearest: true,
            };
            let below = crate::Picture {
                id: 2,
                width: 1,
                height: 1,
                pixels: crate::Pixels::Rgba(&[255, 0, 255, 255]),
                effects: Default::default(),
                ..picture
            };
            let cpu = crate::composite(&[below, picture], size.0, size.1);
            assert!(
                cpu.as_chunks::<4>().0.contains(&[255, 0, 255, 255]),
                "{tag}"
            );
            let items = [Item::Picture(below), Item::Picture(picture)];
            let mut frames = screen.capture(&items, size, &Post::default(), tag as u64 + 1);
            frames.extend(screen.capture_finish());
            let gpu = &frames.last().expect("the frame arrives").rgba;
            for (at, (a, b)) in cpu.iter().zip(gpu).enumerate() {
                assert!(a.abs_diff(*b) <= 3, "{tag}: byte {at} is {a} and {b}");
            }
        }
    }

    #[test]
    fn a_slice_past_the_picture_should_draw_alike_on_cpu_and_gpu() {
        let (width, height) = (8, 8);
        let slice = |input, rotation| crate::Quad {
            input,
            rotation,
            ..crate::fitted_quad((width, height), (width, height))
        };
        let white = [255u8; 8 * 8 * 4];
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: GPU part skipped");
            return;
        };
        for (tag, quad) in [
            slice([-0.5, 0.0, 1.0, 1.0], 0.0),
            slice([0.0, 0.25, 1.0, 1.0], 0.0),
            slice([0.0, 0.0, 1.0, 1.0], 90.0),
            slice([0.5, 0.0, 1.0, 1.0], 180.0),
        ]
        .into_iter()
        .enumerate()
        {
            let quads = [quad];
            let cpu = crate::map_screen(&white, (8, 8), &quads, &[], (8, 8));
            let picture = crate::Picture {
                id: 1,
                width: 8,
                height: 8,
                pixels: crate::Pixels::Rgba(&white),
                place: [0.0, 0.0, 1.0, 1.0],
                projection: None,
                opacity: 1.0,
                blend: crate::Blend::Alpha,
                mixer: None,
                effects: Default::default(),
                graph: None,
                graph_effects: None,
                nearest: false,
            };
            let items = [Item::Picture(picture)];
            let mut frames = screen.capture_through(
                &items,
                (width, height),
                &quads,
                &[],
                &Post::default(),
                tag as u64,
            );
            frames.extend(screen.capture_finish());
            assert_eq!(frames[0].rgba, cpu, "slice {tag}");
        }
    }

    #[test]
    fn a_turned_card_should_draw_where_the_preview_lays_it() {
        use crate::pattern::{CardSlice, layout, preview};
        let size = (400, 200);
        let slices = [CardSlice {
            name: "Wall".into(),
            input: [0.4, 0.3, 0.8, 0.5],
            rotation: 30.0,
            card: Default::default(),
            logo: None,
        }];
        let cards = layout(&slices, size, "");
        let (_, _, cpu) = preview(&cards, size, size.0);
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: GPU part skipped");
            return;
        };
        let card = &cards[0];
        let [x, y, w, h] = card.rect.map(|v| v as f32);
        let place = [x / 400.0, y / 200.0, w / 400.0, h / 200.0];
        let turn = xhape_project::vj::Transform {
            rotation: card.rotation,
            ..Default::default()
        };
        let picture = crate::Picture {
            id: 1,
            width: card.size[0],
            height: card.size[1],
            pixels: crate::Pixels::Rgba(&card.fixed),
            place,
            projection: crate::Projection::new(place, turn, Default::default(), [0.0; 4], size),
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            nearest: false,
        };
        let mut frames = screen.capture(&[Item::Picture(picture)], size, &Post::default(), 1);
        frames.extend(screen.capture_finish());
        let gpu = &frames[0].rgba;
        let lit = |rgba: &[u8], at: usize| rgba[at..at + 3].iter().any(|&v| v > 8);
        // The edge may fall a pixel to either side.
        let differ = (0..400 * 200)
            .filter(|&at| lit(gpu, at * 4) != (cpu[at * 4 + 3] > 0))
            .count();
        let covered = (0..400 * 200).filter(|&at| cpu[at * 4 + 3] > 0).count();
        assert!(covered > 10_000 && differ < 400, "{differ} of {covered}");
    }

    /// BC3 pictures keep their alpha: a red block with alpha 0 leaves the white below, and one with
    /// alpha 128 lets it through, half way.
    #[test]
    fn a_bc3_picture_should_keep_its_alpha() {
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: capture test skipped");
            return;
        };
        let white = [255u8; 16 * 4];
        // Both alpha end points the same, every texel index 0; colour0 = pure red, index 0.
        let block = |alpha: u8| -> [u8; 16] {
            [alpha, alpha, 0, 0, 0, 0, 0, 0, 0x00, 0xF8, 0, 0, 0, 0, 0, 0]
        };
        let (clear, half) = (block(0), block(128));
        let picture = |id, pixels, place| crate::Picture {
            id,
            width: 4,
            height: 4,
            pixels,
            place,
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            projection: None,
            nearest: false,
        };
        let items = [
            Item::Picture(picture(
                1,
                crate::Pixels::Rgba(&white),
                [0.0, 0.0, 1.0, 1.0],
            )),
            Item::Picture(picture(2, crate::Pixels::Bc3(&clear), [0.0, 0.0, 0.5, 1.0])),
            Item::Picture(picture(3, crate::Pixels::Bc3(&half), [0.5, 0.0, 0.5, 1.0])),
        ];
        let mut frames = screen.capture(&items, (60, 34), &Post::default(), 1);
        frames.extend(screen.capture_finish());
        let frame = frames.first().expect("the frame arrives");
        let at = |x: usize| &frame.rgba[(17 * 60 + x) * 4..][..4];
        assert_eq!(at(15), [255, 255, 255, 255], "alpha 0 shows what is below");
        let mixed = at(45);
        assert_eq!(mixed[0], 255, "red over white stays full red");
        assert!(
            (60..200).contains(&mixed[1]) && mixed[1] == mixed[2],
            "alpha 128 is a mix: {mixed:?}"
        );
    }

    /// NV12 and P010 pictures are converted on the GPU (P010 only where it takes 16-bit textures):
    /// what it draws matches the CPU's conversion of the same planes.
    #[test]
    fn a_yuv_picture_should_draw_as_the_cpu_converts_it() {
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: capture test skipped");
            return;
        };
        use xhape_core::{YuvFormat, YuvMatrix, YuvRange};
        let (width, height) = (6u32, 4u32);
        for (id, (wide, every_row, matrix, range)) in [
            (false, false, YuvMatrix::Bt709, YuvRange::Limited),
            (false, false, YuvMatrix::Bt601, YuvRange::Full),
            (true, false, YuvMatrix::Bt2020, YuvRange::Limited),
            (false, true, YuvMatrix::Bt601, YuvRange::Limited),
        ]
        .into_iter()
        .enumerate()
        {
            let format = YuvFormat {
                wide,
                every_row,
                matrix,
                range,
            };
            // A gradient of luma and of chroma, so interpolation shows, and a flat block of it.
            let len = xhape_core::yuv_len(
                width,
                height,
                YuvFormat {
                    wide: false,
                    ..format
                },
            );
            let values: Vec<u8> = (0..len)
                .map(|i| {
                    if i < (width * height) as usize {
                        (40 + i * 37 % 200) as u8
                    } else if i < len - 4 {
                        (60 + (i - (width * height) as usize) * 17) as u8
                    } else {
                        128
                    }
                })
                .collect();
            let data: Vec<u8> = if wide {
                values.iter().flat_map(|v| [0, *v]).collect()
            } else {
                values
            };
            let pixels = crate::Pixels::Yuv(&data, format);
            let items = [Item::Picture(crate::Picture {
                id: id as u64 + 1,
                width,
                height,
                pixels,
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
            let mut frames = screen.capture(&items, (width, height), &Post::default(), 1);
            frames.extend(screen.capture_finish());
            assert!(screen.errors().lock().unwrap().is_none());
            assert!(screen.yuv.is_some(), "the GPU converted it");
            let frame = frames.first().expect("the frame arrives");
            let cpu = pixels.rgba(width, height);
            assert_eq!(frame.rgba.len(), cpu.len());
            for (i, (gpu, cpu)) in frame.rgba.iter().zip(cpu.iter()).enumerate() {
                assert!(
                    gpu.abs_diff(*cpu) <= 2,
                    "{format:?} byte {i}: GPU {gpu}, CPU {cpu}"
                );
            }
        }
    }

    /// HAP Q (scaled YCoCg), HAP Q Alpha and HAP R (BC7) blocks are drawn on the GPU as the CPU
    /// decodes them: YCoCg is converted by a pass of its own, BC7 is the GPU's own format.
    #[test]
    fn hap_textures_should_draw_as_the_cpu_decodes_them() {
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: capture test skipped");
            return;
        };
        let (width, height) = (8u32, 8u32);
        let white = [255u8; 8 * 8 * 4];
        // YCoCg DXT5 blocks: luma 200 to 60 in the alpha block, and as RGB565 chroma end points
        // around 128 with scale 1 (blue 0), so the conversion is nothing but additions.
        let ycocg: Vec<u8> = (0..4u8)
            .flat_map(|n| {
                let word = |r: u16, g: u16| ((r >> 3) << 11) | ((g >> 2) << 5);
                let (c0, c1) = (word(140 + n as u16, 120), word(116, 136 - n as u16));
                let mut block = [200, 60, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                block[2..8].copy_from_slice(&[0x88 + n, 0x1F, 0xC4, 0x51, 0x72, 0xA3]);
                block[8..10].copy_from_slice(&c0.to_le_bytes());
                block[10..12].copy_from_slice(&c1.to_le_bytes());
                block[12..16].copy_from_slice(&[0x1B, 0xE4, 0x4E, 0xB1]);
                block
            })
            .collect();
        // The alpha: the two left blocks clear, the two right ones opaque.
        let alpha: Vec<u8> = [0u8, 255, 0, 255]
            .iter()
            .flat_map(|v| [*v, *v, 0, 0, 0, 0, 0, 0])
            .collect();
        let with_alpha = [ycocg.clone(), alpha].concat();
        // BC7 mode 6 blocks: every field a pattern, opaque alpha (127 and the P-bit make 255).
        let bc7: Vec<u8> = (0..4u8)
            .flat_map(|n| {
                let mut block = [0u8; 16];
                let mut at = 0usize;
                let mut put = |value: u32, count: usize| {
                    for i in 0..count {
                        block[at / 8] |= u8::from(value >> i & 1 == 1) << (at % 8);
                        at += 1;
                    }
                };
                put(0b1000000, 7);
                for value in [
                    90 + u32::from(n) * 7,
                    20,
                    40,
                    110 - u32::from(n) * 5,
                    70,
                    5,
                    127,
                    127,
                ] {
                    put(value, 7);
                }
                put(1, 1);
                put(1, 1);
                for i in 0..63 {
                    put(u32::from((i * 5 + n as usize) % 7 > 2), 1);
                }
                block
            })
            .collect();
        let cases: [(u64, crate::Pixels<'_>); 3] = [
            (2, crate::Pixels::Ycocg(&ycocg)),
            (3, crate::Pixels::YcocgAlpha(&with_alpha)),
            (4, crate::Pixels::Bc7(&bc7)),
        ];
        for (id, pixels) in cases {
            let picture = |id, pixels| {
                Item::Picture(crate::Picture {
                    id,
                    width,
                    height,
                    pixels,
                    place: [0.0, 0.0, 1.0, 1.0],
                    opacity: 1.0,
                    blend: crate::Blend::Alpha,
                    mixer: None,
                    effects: Default::default(),
                    graph: None,
                    graph_effects: None,
                    projection: None,
                    nearest: true,
                })
            };
            let items = [picture(1, crate::Pixels::Rgba(&white)), picture(id, pixels)];
            let mut frames = screen.capture(&items, (width, height), &Post::default(), 2);
            frames.extend(screen.capture_finish());
            assert!(screen.errors().lock().unwrap().is_none());
            let frame = frames.last().expect("the frame arrives");
            let cpu = pixels.rgba(width, height);
            assert_eq!(frame.rgba.len(), cpu.len());
            for (i, px) in frame.rgba.as_chunks::<4>().0.iter().enumerate() {
                // Over white: where the picture is clear what is below shows.
                let clear = cpu[i * 4 + 3] == 0;
                let want: Vec<u8> = if clear {
                    vec![255; 3]
                } else {
                    cpu[i * 4..i * 4 + 3].to_vec()
                };
                for c in 0..3 {
                    assert!(
                        px[c].abs_diff(want[c]) <= 3,
                        "picture {id} pixel {i} channel {c}: GPU {}, CPU {}",
                        px[c],
                        want[c]
                    );
                }
            }
        }
        eprintln!("BC textures: {}", screen.bc_textures);
        assert!(
            !screen.bc_textures || screen.ycocg.is_some(),
            "the GPU converted the YCoCg blocks"
        );
    }

    /// Two YUV pictures with other matrices and ranges in one frame are converted in the frame's
    /// encoder and submitted once: each keeps its own parameters.
    #[test]
    fn yuv_pictures_in_one_frame_should_each_keep_their_parameters() {
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: capture test skipped");
            return;
        };
        use xhape_core::{YuvFormat, YuvMatrix, YuvRange};
        let (width, height) = (6u32, 4u32);
        let formats = [
            YuvFormat {
                wide: false,
                every_row: false,
                matrix: YuvMatrix::Bt709,
                range: YuvRange::Limited,
            },
            YuvFormat {
                wide: false,
                every_row: false,
                matrix: YuvMatrix::Bt601,
                range: YuvRange::Full,
            },
        ];
        let datas: Vec<Vec<u8>> = formats
            .iter()
            .enumerate()
            .map(|(n, format)| {
                let len = xhape_core::yuv_len(width, height, *format);
                (0..len)
                    .map(|i| (50 + (i * (37 + n * 20)) % 180) as u8)
                    .collect()
            })
            .collect();
        let picture = |n: usize| crate::Picture {
            id: n as u64 + 1,
            width,
            height,
            pixels: crate::Pixels::Yuv(&datas[n], formats[n]),
            place: [n as f32 * 0.5, 0.0, 0.5, 1.0],
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            projection: None,
            nearest: true,
        };
        let items = [Item::Picture(picture(0)), Item::Picture(picture(1))];
        let mut frames = screen.capture(&items, (width * 2, height), &Post::default(), 1);
        frames.extend(screen.capture_finish());
        assert!(screen.errors().lock().unwrap().is_none());
        let frame = frames.first().expect("the frame arrives");
        for n in 0..2 {
            let cpu = crate::Pixels::Yuv(&datas[n], formats[n]).rgba(width, height);
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let at = (y * width as usize * 2 + n * width as usize + x) * 4;
                    let want = &cpu[(y * width as usize + x) * 4..][..4];
                    for (g, c) in frame.rgba[at..at + 4].iter().zip(want) {
                        assert!(g.abs_diff(*c) <= 2, "picture {n} at ({x},{y}): {g} vs {c}");
                    }
                }
            }
        }
    }

    /// A solid red picture drawn offscreen comes back red, with the size asked for; skipped when
    /// the machine has no graphics adapter.
    #[test]
    fn a_captured_frame_should_hold_what_was_drawn() {
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: capture test skipped");
            return;
        };
        let rgba = [255u8, 0, 0, 255].repeat(16);
        let picture = crate::Picture {
            id: 1,
            width: 4,
            height: 4,
            pixels: crate::Pixels::Rgba(&rgba),
            place: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            projection: None,
            nearest: false,
        };
        let items = [Item::Picture(picture)];
        let mut frames = screen.capture(&items, (60, 34), &Post::default(), 7);
        frames.extend(screen.capture_finish());
        let frame = frames.first().expect("the frame arrives");
        assert_eq!((frame.tag, frame.width, frame.height), (7, 60, 34));
        assert!(!screen.capture_pending(7));
        assert_eq!(frame.rgba.len(), 60 * 34 * 4);
        let middle = &frame.rgba[(17 * 60 + 30) * 4..][..4];
        assert!(
            middle[0] > 250 && middle[1] < 5 && middle[2] < 5,
            "{middle:?}"
        );

        let picture = crate::Picture {
            place: [0.5, 0.0, 0.5, 1.0],
            ..picture
        };
        let items = [Item::Group(crate::Group {
            route: None,
            graph_effects: None,
            pictures: vec![picture],
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            transition: None,
            effects: Default::default(),
        })];
        let mut frames = screen.capture(&items, (60, 34), &Post::default(), 8);
        frames.extend(screen.capture_finish());
        let frame = frames.first().expect("the group frame arrives");
        assert_eq!(frame.tag, 8);
        let cpu = crate::composite_items(
            &items,
            60,
            34,
            &Post::default(),
            &mut crate::History::default(),
        );
        for x in [15, 45] {
            let at = (17 * 60 + x) * 4;
            assert!(
                cpu[at..at + 4]
                    .iter()
                    .zip(&frame.rgba[at..at + 4])
                    .all(|(cpu, gpu)| cpu.abs_diff(*gpu) <= 2),
                "GPU and CPU disagree inside a group at x={x}"
            );
        }
    }

    #[test]
    fn a_routed_layer_uses_source_pixels_and_masks_them_before_compositing() {
        masked_route([255; 3], crate::MaskBy::Luminance);
    }

    #[test]
    fn a_mask_by_its_alpha_shows_the_layer_whatever_its_colours() {
        masked_route([0; 3], crate::MaskBy::Alpha);
    }

    /// Checks a red layer masked by a half transparent picture of `colour` on its left half.
    fn masked_route([r, g, b]: [u8; 3], by: crate::MaskBy) {
        let red = [255, 0, 0, 255].repeat(4);
        let matte = [r, g, b, 128].repeat(4);
        let source = crate::Picture {
            id: 1,
            width: 2,
            height: 2,
            pixels: crate::Pixels::Rgba(&red),
            place: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            projection: None,
            nearest: false,
        };
        let route = |index, pictures, mask| Item::Route {
            index,
            pictures,
            mask,
            opacity: 1.0,
            transition: None,
        };
        let input = |index| crate::Picture {
            pixels: crate::Pixels::Routed(index),
            ..source
        };
        let mut items = vec![route(0, vec![source], None)];
        // Fill the first uniform bank before staging the mask to exercise both banks.
        items.extend((1..crate::EFFECTS_BANK_LEN).map(|id| {
            Item::Picture(crate::Picture {
                id: id as u64 + 2,
                opacity: 0.0,
                ..source
            })
        }));
        let mask_index = xhape_project::vj::MAX_LAYERS - 1;
        items.extend([
            route(
                mask_index,
                vec![crate::Picture {
                    id: 2,
                    place: [0.0, 0.0, 0.5, 1.0],
                    pixels: crate::Pixels::Rgba(&matte),
                    ..source
                }],
                None,
            ),
            route(2, vec![input(0)], Some((mask_index, by))),
            Item::Picture(input(2)),
        ]);
        let size = (8, 4);
        let post = Post::default();
        let cpu = crate::composite_items(
            &items,
            size.0,
            size.1,
            &post,
            &mut crate::History::default(),
        );
        assert_eq!(&cpu[..4], &[128, 0, 0, 255]);
        assert_eq!(&cpu[28..32], &[0, 0, 0, 255]);
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: GPU routing test skipped");
            return;
        };
        let mut frames = screen.capture(&items, size, &post, 1);
        assert_eq!(screen.routes.iter().flatten().count(), 3);
        frames.extend(screen.capture_finish());
        assert!(screen.errors().lock().unwrap().is_none());
        let frame = frames.first().expect("the routed frame arrives");
        for at in [0, 28] {
            assert!(
                cpu[at..at + 4]
                    .iter()
                    .zip(&frame.rgba[at..at + 4])
                    .all(|(cpu, gpu)| cpu.abs_diff(*gpu) <= 2),
                "GPU and CPU disagree on routed pixel {at}: {:?} vs {:?}",
                &frame.rgba[at..at + 4],
                &cpu[at..at + 4]
            );
        }
    }

    #[test]
    fn a_quad_with_a_routed_source_cuts_that_layer_without_the_composition_effects() {
        let colour = |rgba: [u8; 4]| rgba.repeat(4);
        let (red, green) = (colour([255, 0, 0, 255]), colour([0, 255, 0, 255]));
        let picture = |id, pixels| crate::Picture {
            id,
            width: 2,
            height: 2,
            pixels,
            place: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            projection: None,
            nearest: false,
        };
        // The layer is red and routed; green is drawn over it in the composition.
        let items = [
            Item::Route {
                index: 0,
                pictures: vec![picture(1, crate::Pixels::Rgba(&red))],
                mask: None,
                opacity: 1.0,
                transition: None,
            },
            Item::Picture(picture(2, crate::Pixels::Rgba(&green))),
        ];
        let half = |x: f32, source| crate::Quad {
            input: [x, 0.0, 0.5, 1.0],
            rotation: 0.0,
            aspect: 1.0,
            corners: [[x, 0.0], [x + 0.5, 0.0], [x + 0.5, 1.0], [x, 1.0]],
            mesh: None,
            shape: None,
            soft: [0.0; 4],
            gamma: 1.0,
            source,
        };
        let quads = [half(0.0, None), half(0.5, Some(0)), half(0.5, Some(9))];
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: GPU source test skipped");
            return;
        };
        let mut frames = screen.capture_through(&items, (8, 4), &quads, &[], &Post::default(), 1);
        frames.extend(screen.capture_finish());
        let frame = frames.first().expect("the frame arrives");
        // Left: the composition (green). Right: the routed layer (red); the quad of a route that is
        // not drawn (9) shows nothing, not the composition.
        assert_eq!(&frame.rgba[..4], [0, 255, 0, 255]);
        assert_eq!(&frame.rgba[28..32], [255, 0, 0, 255]);
        let quads = [half(0.0, None), half(0.5, Some(9))];
        let mut frames = screen.capture_through(&items, (8, 4), &quads, &[], &Post::default(), 2);
        frames.extend(screen.capture_finish());
        assert_eq!(&frames[0].rgba[28..32], [0, 0, 0, 255]);
    }

    #[test]
    fn many_meshes_draw_bent_and_outgrow_the_first_vertex_buffer() {
        let green = [0, 255, 0, 255].repeat(4);
        let items = [Item::Picture(crate::Picture {
            id: 1,
            width: 2,
            height: 2,
            pixels: crate::Pixels::Rgba(&green),
            place: [0.0, 0.0, 1.0, 1.0],
            blend: crate::Blend::Alpha,
            opacity: 1.0,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            projection: None,
            nearest: false,
        })];
        let mut mesh =
            xhape_project::mapping::Mesh::flat(2, 1, xhape_project::mapping::FULL_CORNERS);
        // The middle of the top edge goes down to the middle of the window.
        mesh.points[1].y = 0.5;
        let quad = crate::Quad {
            mesh: Some(mesh),
            ..crate::fitted_quad((8, 8), (8, 8))
        };
        let quads = vec![quad; crate::MAX_QUADS];
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: GPU mesh test skipped");
            return;
        };
        let mut frames = screen.capture_through(&items, (8, 8), &quads, &[], &Post::default(), 1);
        frames.extend(screen.capture_finish());
        let rgba = &frames[0].rgba;
        let pixel = |x: usize, y: usize| &rgba[(y * 8 + x) * 4..][..3];
        assert_eq!(pixel(4, 1), [0, 0, 0]);
        assert_eq!(pixel(0, 1), [0, 255, 0]);
        assert_eq!(pixel(4, 6), [0, 255, 0]);
    }

    #[test]
    fn a_quad_with_a_group_source_cuts_the_group_with_its_own_opacity() {
        let (red, green) = ([255, 0, 0, 255].repeat(4), [0, 255, 0, 255].repeat(4));
        let picture = |id, pixels| crate::Picture {
            id,
            width: 2,
            height: 2,
            pixels,
            place: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            projection: None,
            nearest: false,
        };
        let route = crate::ROUTES - 1;
        let items = [
            Item::Group(crate::Group {
                route: Some(route),
                pictures: vec![picture(1, crate::Pixels::Rgba(&red))],
                graph_effects: None,
                opacity: 0.5,
                blend: crate::Blend::Alpha,
                mixer: None,
                transition: None,
                effects: Default::default(),
            }),
            Item::Picture(picture(2, crate::Pixels::Rgba(&green))),
        ];
        let quad = crate::Quad {
            input: [0.0, 0.0, 1.0, 1.0],
            rotation: 0.0,
            aspect: 1.0,
            corners: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            mesh: None,
            shape: None,
            soft: [0.0; 4],
            gamma: 1.0,
            source: Some(route),
        };
        let Ok(mut screen) = Screen::offscreen() else {
            eprintln!("no graphics adapter: GPU source test skipped");
            return;
        };
        let mut frames = screen.capture_through(&items, (4, 4), &[quad], &[], &Post::default(), 1);
        frames.extend(screen.capture_finish());
        let pixel = &frames[0].rgba[..4];
        // Half red over black (188 once sRGB encoded); the green drawn over the group in the composition is not in it.
        assert!(pixel[0].abs_diff(188) <= 3 && pixel[1] == 0, "{pixel:?}");
    }

    /// A frame drawn into a texture of the shared device holds the bytes a capture of it reads.
    #[test]
    fn a_texture_of_the_shared_device_should_hold_the_picture_a_capture_reads() {
        let Ok(gpu) = crate::SharedGpu::request() else {
            eprintln!("no graphics adapter: shared texture test skipped");
            return;
        };
        // A device that cannot view the texture as sRGB (GL) is not shared: the monitors read
        // the picture back instead.
        let view_formats = gpu
            .adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::VIEW_FORMATS);
        if !view_formats {
            assert!(!gpu.can_share_pictures());
            return;
        }
        let mut screen = Screen::on_gpu(&gpu).expect("a screen on the shared device");
        let red = [255u8, 0, 0, 255].repeat(16);
        let items = [Item::Picture(crate::Picture {
            id: 1,
            width: 4,
            height: 4,
            pixels: crate::Pixels::Rgba(&red),
            place: [0.0, 0.0, 0.5, 1.0],
            opacity: 1.0,
            blend: crate::Blend::Alpha,
            mixer: None,
            effects: Default::default(),
            graph: None,
            graph_effects: None,
            projection: None,
            nearest: false,
        })];
        let size = (64, 32);
        let mut frames = screen.capture(&items, size, &Post::default(), 1);
        frames.extend(screen.capture_finish());
        let expected = frames.first().expect("the capture arrives");

        let texture = monitor_texture(&gpu.device, size);
        assert!(screen.render_to(&items, size, &Post::default(), &texture));
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read"),
            size: u64::from(padded_row(size.0)) * u64::from(size.1),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row(size.0)),
                    rows_per_image: Some(size.1),
                },
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| ());
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let read = unpad(
            &buffer.slice(..).get_mapped_range().unwrap(),
            size.0,
            size.1,
        );
        assert_eq!(read, expected.rgba);
        assert_eq!(&read[..4], [255, 0, 0, 255]);
    }

    /// A transparent screen is clear where nothing is drawn, and over black it is the opaque one,
    /// whatever effects draw light past the picture.
    #[test]
    fn a_transparent_screen_should_be_the_opaque_one_with_nothing_behind() {
        use xhape_project::vj_effects::{Effect, EffectKind, FeedbackBlend, TrailMode};
        let size = (64, 32);
        let post = |kind: Option<EffectKind>| {
            let effect = kind.map(|kind| Effect {
                id: "e".into(),
                bypass: false,
                solo: false,
                modulation: Default::default(),
                kind,
            });
            Post::new(effect.as_slice(), crate::Time::default(), 1.0 / 60.0)
        };
        let light = [
            None,
            Some(EffectKind::Trails {
                decay: 0.8,
                mode: TrailMode::Add,
            }),
            Some(EffectKind::Feedback {
                amount: 0.9,
                zoom: 1.5,
                rotate: 0.0,
                x: 0.0,
                y: 0.0,
                hue: 40.0,
                blend: FeedbackBlend::Add,
            }),
            Some(EffectKind::Bloom {
                threshold: 0.1,
                intensity: 1.0,
                radius: 1.0,
            }),
        ];
        // The picture is the left half, half there.
        let picture = |place| {
            Item::Picture(crate::Picture {
                id: 1,
                width: 1,
                height: 1,
                pixels: crate::Pixels::Rgba(&[200, 100, 50, 128]),
                place,
                projection: None,
                opacity: 1.0,
                blend: crate::Blend::Alpha,
                mixer: None,
                effects: Default::default(),
                graph: None,
                graph_effects: None,
                nearest: true,
            })
        };
        let items = [picture([0.0, 0.0, 0.5, 1.0])];
        let draw = |transparent, post: &Post, quads: &[Quad], masks: &[Mask]| {
            let mut screen = Screen::offscreen().ok()?;
            screen.set_transparent(transparent);
            let mut frames = Vec::new();
            for tag in 0..3 {
                frames = screen.capture_through(&items, size, quads, masks, post, tag);
                frames.extend(screen.capture_finish());
            }
            assert_eq!(screen.errors().lock().unwrap().take(), None);
            frames.pop().map(|frame| frame.rgba)
        };
        let at = |rgba: &[u8], x: usize| -> [u8; 4] {
            rgba[(16 * 64 + x) * 4..][..4].try_into().unwrap()
        };
        for kind in light {
            let post = post(kind.clone());
            let Some(opaque) = draw(false, &post, &[], &[]) else {
                eprintln!("no graphics adapter: transparent screen test skipped");
                return;
            };
            let clear = draw(true, &post, &[], &[]).unwrap();
            // Between a picture and what is clear the texels of an old frame mix with colourless ones.
            for x in (0..29).chain(36..64) {
                let (solid, seen) = (at(&opaque, x), at(&clear, x));
                assert_eq!(solid[3], 255);
                for channel in 0..3 {
                    let over = f32::from(seen[channel]) * f32::from(seen[3]) / 255.0;
                    let off = (over - f32::from(solid[channel])).abs();
                    assert!(off < 6.0, "{kind:?} at {x}: {seen:?} for {solid:?}");
                }
            }
            if kind.is_none() {
                assert_eq!(
                    (at(&clear, 8), at(&clear, 56)),
                    ([200, 100, 50, 128], [0; 4])
                );
            }
        }

        // An effect that changes colours leaves what is clear as it is.
        let inverted = draw(
            true,
            &post(Some(EffectKind::Invert { amount: 1.0 })),
            &[],
            &[],
        );
        let inverted = inverted.unwrap();
        assert_eq!((at(&inverted, 8)[3], at(&inverted, 56)), (128, [0; 4]));

        // A soft edge and a mask are clear too, not dark.
        let soft = Quad {
            soft: [0.5, 0.0, 0.0, 0.0],
            ..crate::fitted_quad(size, size)
        };
        let faded = draw(true, &post(None), &[soft], &[]).unwrap();
        let edge = at(&faded, 8);
        assert!(edge[3] > 5 && edge[3] < 100, "{edge:?}");
        assert!(
            edge[0].abs_diff(200) < 4 && edge[1].abs_diff(100) < 4,
            "{edge:?}"
        );
    }
}
