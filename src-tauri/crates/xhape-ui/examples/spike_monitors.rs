//! Spike 3: four 640x360 monitors replaced every frame, (a) from a CPU buffer with `Image::from_rgba8`, (b) as
//! `wgpu::Texture`s created on Slint's device and imported with `Image::try_from(texture)` (XSPIKE=gpu only).

mod spike_common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use slint::wgpu_30::wgpu;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use spike_common::{device, gpu_mode, phase, run};

slint::slint! {
    #[edition = "1.19"]
    export { Monitors } from "ui/spike/monitors.slint";
}

const W: u32 = 640;
const H: u32 = 360;

fn set(win: &Monitors, images: [Image; 4]) {
    let [a, b, c, d] = images;
    win.set_m0(a);
    win.set_m1(b);
    win.set_m2(c);
    win.set_m3(d);
}

fn main() {
    spike_common::init();
    let win = Monitors::new().unwrap();
    let fill_ms = Rc::new(Cell::new(0.0f64));
    let step_ms = Rc::new(Cell::new(0.0f64));
    let frames = Rc::new(Cell::new(0usize));
    let (w1, f1, s1, n1) = (
        win.as_weak(),
        fill_ms.clone(),
        step_ms.clone(),
        frames.clone(),
    );
    let cpu = phase(
        "monitors x4 640x360: CPU buffer + from_rgba8",
        4.0,
        move |i| {
            let t = Instant::now();
            let images: [Image; 4] = std::array::from_fn(|m| {
                let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(W, H);
                for (k, p) in buf.make_mut_slice().iter_mut().enumerate() {
                    let (x, y) = ((k as u32 % W) as usize, (k as u32 / W) as usize);
                    *p = Rgba8Pixel {
                        r: (x + i * 3) as u8,
                        g: (y + m * 40) as u8,
                        b: (i * 5) as u8,
                        a: 255,
                    };
                }
                Image::from_rgba8(buf)
            });
            let filled = t.elapsed().as_secs_f64() * 1000.0;
            set(&w1.unwrap(), images);
            f1.set(f1.get() + filled);
            s1.set(s1.get() + t.elapsed().as_secs_f64() * 1000.0);
            n1.set(n1.get() + 1);
        },
    );
    let mut phases = vec![];
    // The texture phase needs Slint's device: GPU mode only. A short phase first lets the renderer set up.
    if gpu_mode() {
        phases.push(phase("warm-up", 1.0, |_| {}));
        let w2 = win.as_weak();
        let (s2, n2) = (step_ms.clone(), frames.clone());
        let mut textures: Vec<[wgpu::Texture; 4]> = Vec::new();
        let tex_phase = phase(
            "monitors x4 640x360: wgpu::Texture + try_from",
            4.0,
            move |i| {
                let Some((dev, queue)) = device() else { return };
                let t = Instant::now();
                if textures.is_empty() {
                    // two sets, so the image of a frame is not equal to the one before
                    for _ in 0..2 {
                        textures.push(std::array::from_fn(|_| {
                            dev.create_texture(&wgpu::TextureDescriptor {
                                label: None,
                                size: wgpu::Extent3d {
                                    width: W,
                                    height: H,
                                    depth_or_array_layers: 1,
                                },
                                mip_level_count: 1,
                                sample_count: 1,
                                dimension: wgpu::TextureDimension::D2,
                                format: wgpu::TextureFormat::Rgba8Unorm,
                                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                    | wgpu::TextureUsages::TEXTURE_BINDING,
                                view_formats: &[],
                            })
                        }));
                    }
                }
                let set_of = &textures[i % 2];
                let mut enc = dev.create_command_encoder(&Default::default());
                for (m, tex) in set_of.iter().enumerate() {
                    let view = tex.create_view(&Default::default());
                    let level = ((i * 4 + m * 60) % 256) as f64 / 255.0;
                    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color {
                                    r: level,
                                    g: 0.3,
                                    b: 1.0 - level,
                                    a: 1.0,
                                }),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                }
                queue.submit([enc.finish()]);
                let images: [Image; 4] =
                    std::array::from_fn(|m| Image::try_from(set_of[m].clone()).expect("import"));
                set(&w2.unwrap(), images);
                s2.set(s2.get() + t.elapsed().as_secs_f64() * 1000.0);
                n2.set(n2.get() + 1);
            },
        );
        phases.push(tex_phase.done(done(&step_ms, &frames, &fill_ms)));
    }
    phases.push(cpu.done(done(&step_ms, &frames, &fill_ms)));
    run(&win, 1280, 720, phases);
}

/// Prints what our own code spent per frame in the phase, then resets it.
fn done(
    step: &Rc<Cell<f64>>,
    frames: &Rc<Cell<usize>>,
    fill: &Rc<Cell<f64>>,
) -> impl FnMut() + 'static {
    let (s, n, f) = (step.clone(), frames.clone(), fill.clone());
    move || {
        let k = n.get().max(1) as f64;
        println!(
            "    our step: {:.2} ms/frame (CPU pixel fill {:.2} ms)",
            s.get() / k,
            f.get() / k
        );
        s.set(0.0);
        n.set(0);
        f.set(0.0);
    }
}
