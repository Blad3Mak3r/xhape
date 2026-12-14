//! Shared harness of the Slint spikes (plans/slint-migration.md, "Spike results"): runs a list of phases and prints
//! the frames per second and the frame time of each.
//!
//! `XSPIKE=sw` (default) draws with the software renderer into a buffer on a headless platform: no display, and the
//! time is step + layout + paint. `XSPIKE=gpu` uses the winit + femtovg-wgpu backend the app uses (run it under
//! `xvfb-run` with `SLINT_WGPU_CPU=1` here: the adapter is lavapipe) and counts the frames the renderer draws.
#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::wgpu_30::{WGPUConfiguration, wgpu};
use slint::{
    ComponentHandle, GraphicsAPI, LogicalSize, PhysicalSize, PlatformError, RenderingState,
    Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode,
};

pub struct Phase {
    pub name: String,
    pub secs: f32,
    /// Called once per frame with the frame number of the phase; changes what the next frame draws.
    pub step: Box<dyn FnMut(usize)>,
    /// Called when the phase has been reported.
    pub done: Box<dyn FnMut()>,
}

impl Phase {
    pub fn done(mut self, done: impl FnMut() + 'static) -> Self {
        self.done = Box::new(done);
        self
    }
}

pub fn phase(name: &str, secs: f32, step: impl FnMut(usize) + 'static) -> Phase {
    Phase {
        name: name.into(),
        secs,
        step: Box::new(step),
        done: Box::new(|| {}),
    }
}

pub fn gpu_mode() -> bool {
    std::env::var("XSPIKE").is_ok_and(|v| v == "gpu")
}

thread_local! {
    static LAST: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
    static DEVICE: RefCell<Option<(wgpu::Device, wgpu::Queue)>> = const { RefCell::new(None) };
}

/// The device and queue Slint renders with (GPU mode, after the first frame has been set up).
pub fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    DEVICE.with(|d| d.borrow().clone())
}

struct Headless;

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        LAST.with(|last| *last.borrow_mut() = Some(window.clone()));
        Ok(window)
    }
}

/// The window of the headless platform (software mode), to feed it events.
pub fn headless_window() -> Rc<MinimalSoftwareWindow> {
    LAST.with(|l| l.borrow().clone())
        .expect("a window was made")
}

/// Chooses the backend; call it before the first component is made.
pub fn init() {
    if gpu_mode() {
        slint::BackendSelector::new()
            .backend_name("winit".into())
            .require_wgpu_30(WGPUConfiguration::default())
            .select()
            .expect("the wgpu backend");
    } else {
        slint::platform::set_platform(Box::new(Headless)).expect("the headless platform");
    }
}

fn report(name: &str, frames: usize, secs: f64, times: &mut [f64]) {
    times.sort_by(|a, b| a.total_cmp(b));
    let n = times.len().max(1);
    let mean = times.iter().sum::<f64>() / n as f64;
    let p95 = times.get(n * 95 / 100).copied().unwrap_or(0.0);
    println!(
        "{name:<46} frames {frames:>5}  fps {:>7.1}  mean {mean:>8.2} ms  p95 {p95:>8.2} ms",
        frames as f64 / secs
    );
}

/// Shows `win` at `width` x `height` and runs the phases one after the other.
pub fn run<C: ComponentHandle + 'static>(win: &C, width: u32, height: u32, phases: Vec<Phase>) {
    println!(
        "== {} renderer, {width}x{height}",
        if gpu_mode() {
            "femtovg-wgpu"
        } else {
            "software"
        }
    );
    if gpu_mode() {
        run_gpu(win, width, height, phases);
    } else {
        run_software(win, width, height, phases);
    }
}

fn run_software<C: ComponentHandle>(win: &C, width: u32, height: u32, phases: Vec<Phase>) {
    win.show().unwrap();
    let surface = LAST.with(|l| l.borrow().clone()).unwrap();
    surface.set_size(PhysicalSize::new(width, height));
    let mut pixels = vec![slint::Rgb8Pixel::default(); (width * height) as usize];
    for mut phase in phases {
        let mut times = Vec::new();
        let start = Instant::now();
        let mut i = 0;
        while start.elapsed().as_secs_f32() < phase.secs {
            let t = Instant::now();
            (phase.step)(i);
            i += 1;
            slint::platform::update_timers_and_animations();
            if surface.draw_if_needed(|r| {
                r.render(&mut pixels, width as usize);
            }) {
                times.push(t.elapsed().as_secs_f64() * 1000.0);
            }
        }
        report(
            &phase.name,
            times.len(),
            start.elapsed().as_secs_f64(),
            &mut times,
        );
        (phase.done)();
    }
}

fn run_gpu<C: ComponentHandle + 'static>(win: &C, width: u32, height: u32, phases: Vec<Phase>) {
    // Per frame: the time between the start of the render and its end, in ms.
    let times: Rc<RefCell<Vec<f64>>> = Rc::default();
    let began: Rc<Cell<Option<Instant>>> = Rc::default();
    {
        let (times, began) = (times.clone(), began.clone());
        win.window()
            .set_rendering_notifier(move |state, api| match state {
                RenderingState::RenderingSetup => {
                    if let GraphicsAPI::WGPU30 { device, queue, .. } = api {
                        DEVICE.with(|d| *d.borrow_mut() = Some((device.clone(), queue.clone())));
                        let info = device.adapter_info();
                        println!("adapter: {} ({:?})", info.name, info.device_type);
                    }
                }
                RenderingState::BeforeRendering => began.set(Some(Instant::now())),
                RenderingState::AfterRendering => {
                    if let Some(t) = began.take() {
                        times.borrow_mut().push(t.elapsed().as_secs_f64() * 1000.0);
                    }
                }
                _ => {}
            })
            .expect("a rendering notifier");
    }
    win.window()
        .set_size(LogicalSize::new(width as f32, height as f32));
    win.show().unwrap();

    let phases = Rc::new(RefCell::new(phases.into_iter().collect::<Vec<_>>()));
    phases.borrow_mut().reverse();
    let state = Rc::new(RefCell::new((None::<Phase>, Instant::now(), 0usize)));
    let weak = win.as_weak();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::ZERO, move || {
        let mut st = state.borrow_mut();
        let over =
            st.0.as_ref()
                .is_some_and(|p| st.1.elapsed().as_secs_f32() >= p.secs);
        if st.0.is_none() || over {
            if let Some(mut p) = st.0.take() {
                let mut t = std::mem::take(&mut *times.borrow_mut());
                report(&p.name, t.len(), st.1.elapsed().as_secs_f64(), &mut t);
                (p.done)();
            }
            match phases.borrow_mut().pop() {
                Some(next) => {
                    times.borrow_mut().clear();
                    *st = (Some(next), Instant::now(), 0);
                }
                None => {
                    slint::quit_event_loop().ok();
                    return;
                }
            }
        }
        let i = st.2;
        st.2 += 1;
        if let Some(p) = st.0.as_mut() {
            (p.step)(i);
        }
        if let Some(w) = weak.upgrade() {
            w.window().request_redraw();
        }
    });
    slint::run_event_loop().unwrap();
}

/// A tile `w` x `h`: a waveform-like column pattern, `seed` varies it.
pub fn tile(w: u32, h: u32, seed: u32) -> slint::Image {
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let px = buf.make_mut_slice();
    for x in 0..w {
        let amp = ((x * 7 + seed * 13) % 17) as f32 / 17.0 * 0.5 + 0.3;
        let half = (amp * h as f32 / 2.0) as u32;
        for y in 0..h {
            let on = y.abs_diff(h / 2) <= half;
            px[(y * w + x) as usize] = Rgba8Pixel {
                r: 255,
                g: 255,
                b: 255,
                a: if on { 140 } else { 0 },
            };
        }
    }
    slint::Image::from_rgba8(buf)
}
