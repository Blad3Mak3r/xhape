//! The edges of the slices, smoothed: a screen with one that runs at a slant is drawn with four samples to a pixel.
//! Each sample belongs to one slice, so two that share a side leave no line between them, as fading the edge of each
//! would.

use crate::Quad;
use crate::pipelines::{Paint, picture_pipeline};

const SAMPLES: u32 = 4;

/// What a screen with slanted edges is drawn on and with.
pub(crate) struct Smooth {
    key: (Paint, wgpu::TextureFormat),
    pipeline: wgpu::RenderPipeline,
    image: Option<((u32, u32), wgpu::TextureView)>,
}

impl Smooth {
    /// `old` when it draws what is asked, or a new one.
    pub(crate) fn of(
        old: Option<Self>,
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layouts: &[wgpu::PipelineLayout; 2],
        key: (Paint, wgpu::TextureFormat),
    ) -> Self {
        old.filter(|old| old.key == key).unwrap_or_else(|| Self {
            key,
            pipeline: picture_pipeline(device, shader, layouts, key.1, key.0, SAMPLES),
            image: None,
        })
    }

    /// Makes the image of `size` the samples are drawn on.
    pub(crate) fn image(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if self.image.as_ref().is_some_and(|(old, _)| *old == size) {
            return;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("smooth edges"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format: self.key.1,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        self.image = Some((size, texture.create_view(&Default::default())));
    }

    /// The image and the pipeline that draws on it, while the frame has slanted edges.
    pub(crate) fn drawn_on(&self) -> Option<(&wgpu::TextureView, &wgpu::RenderPipeline)> {
        self.image.as_ref().map(|(_, view)| (view, &self.pipeline))
    }

    /// Lets go of the image, which is large, while nothing is at a slant.
    pub(crate) fn release(&mut self) {
        self.image = None;
    }
}

/// Whether an edge of `quad` runs at a slant over a target of `size` pixels. Upright ones gain nothing from more
/// samples, and most screens have no other.
pub(crate) fn slanted(quad: &Quad, size: (u32, u32)) -> bool {
    if quad.shape.is_some() || quad.mesh.is_some() {
        return true;
    }
    let pixels = quad
        .corners
        .map(|[x, y]| [x * size.0 as f32, y * size.1 as f32]);
    (0..4).any(|i| {
        let (a, b) = (pixels[i], pixels[(i + 1) % 4]);
        (a[0] - b[0]).abs().min((a[1] - b[1]).abs()) > 0.05
    })
}
