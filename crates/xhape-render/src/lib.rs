//! Draws video frames on an output window through the GPU (wgpu). The picture reaches the window as
//! [`Quad`]s: each takes a rectangle of the picture and stretches it between four corners of the
//! window, with the perspective of a projector seen at an angle (a "corner pin"). With no quads the
//! whole picture is fitted to the window keeping its shape, with black around it; the window is
//! black when there is no picture. Several pictures are drawn one over another, each at its own
//! place and opacity, which is how clips fade and cross-fade, and mixed with what is below by its
//! [`Blend`]. A quad can fade out towards its edges (a soft edge, to blend
//! two projectors where their pictures overlap), and [`Mask`]s black out parts of the window.

mod capture;
mod clear;
mod compose;
mod composite;
mod compositor;
pub mod effects;
pub mod mapped;
pub mod palette;
pub mod pattern;
pub mod post;

pub use capture::{Captured, monitor_texture};
pub use composite::{composite, composite_items, composite_post};
pub use compositor::{FrameId, shared_memory};
pub use effects::{Effects, Time};
pub use graph::{time_generator, validate_graph, validate_graph_library};
pub use mapped::{map_screen, map_screen_from};
pub use post::{History, Post};
pub use wgpu;
mod graph;
mod graph_effects;
mod graph_passes;
pub mod isf;
pub use graph_effects::GraphEffects;

mod geometry;
mod letters;
mod memory;
mod people;
mod pipelines;
mod projection;
mod shapes;
mod shared;
mod silhouette;
mod smooth;
mod strokes;
mod timing;
mod types;
mod ycocg;
mod yuv;

pub use geometry::*;
pub use memory::GpuMemory;
use pipelines::*;
pub use projection::Projection;
pub use timing::{DrawStats, ImportRefusal};
pub use types::*;

#[cfg(all(test, windows))]
mod loss_tests;
#[cfg(test)]
mod tests;

use thiserror::Error;
pub use wgpu::rwh;
use wgpu::rwh::{HasDisplayHandle, HasWindowHandle};
use xhape_project::mapping::{Mesh, ShapeVertex};

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("the window cannot be drawn on: {0}")]
    Surface(#[from] wgpu::CreateSurfaceError),
    /// The adapter offers no way to show pictures on it (a display that has just gone).
    #[error("the window cannot be drawn on: the display takes no picture format")]
    NoFormat,
    /// The window took no swap chain: another window is needed.
    #[error("the window cannot be drawn on: {0}")]
    Refused(String),
    #[error("no graphics adapter can draw on the window: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("the graphics device could not start: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
}

/// A rectangle of the picture shown between four points of the window: the slice of a mapping.
#[derive(Debug, Clone, PartialEq)]
pub struct Quad {
    /// `[x, y, width, height]` of the picture, each 0 to 1, from its top left corner.
    pub input: [f32; 4],
    /// Degrees the rectangle is turned clockwise about its middle, in a picture `aspect` times as wide as it is
    /// high (the pixels, so a quarter turn is a quarter turn); 0 is upright.
    pub rotation: f32,
    pub aspect: f32,
    /// Where the rectangle's top left, top right, bottom right and bottom left corners go, as
    /// `[x, y]` from 0 to 1 of the window's width and height, from its top left corner.
    pub corners: [[f32; 2]; 4],
    /// Bends the rectangle through the points of a mesh, which go before the corners.
    pub mesh: Option<Mesh>,
    /// The triangles of a free-form shape, which go before the mesh and the corners: each vertex's place on the
    /// window and in the rectangle, both from 0 to 1.
    pub shape: Option<std::sync::Arc<[ShapeVertex]>>,
    /// How far in from its left, right, top and bottom edges the quad fades to black, each a
    /// fraction (0 to 1) of its width or height; 0 is a hard edge.
    pub soft: [f32; 4],
    /// The fade's curve: 1 fades the light evenly; more keeps it brighter longer, less darker.
    pub gamma: f32,
    /// The routed layer (the index of its [`Item::Route`]) the quad cuts instead of the
    /// composition, which is drawn without the composition's effects; a route that is not drawn
    /// this frame shows nothing.
    pub source: Option<usize>,
}

/// Routes a frame keeps: one for each layer, one for each group a quad cuts (see [`Group::route`]) and one for the mix
/// of each group that is inside another.
pub const ROUTES: usize = 3 * xhape_project::vj::MAX_LAYERS;

/// Most quads drawn at once.
pub const MAX_QUADS: usize = 64;
/// Picture slots available on a screen without layer routing.
pub const MAX_LAYERS: usize = 16;
/// Each bank of picture settings fits in a 64 KiB uniform.
const EFFECTS_BANK_LEN: usize = 30;
/// Two banks hold pictures, groups and one shared identity slot for routes.
const MAX_DRAW_SLOTS: usize = 2 * EFFECTS_BANK_LEN;

/// A shape on the window, as `[x, y]` points from 0 to 1 of its width and height, that hides the
/// picture inside it, or outside it when `invert`.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask {
    pub points: Vec<[f32; 2]>,
    pub invert: bool,
}

/// Most masks drawn at once, and most points of one.
pub const MAX_MASKS: usize = 8;
pub const MAX_MASK_POINTS: usize = 64;
/// The masks' uniform: a header, one line of 4 numbers per mask and two points per line.
const MASKS_SIZE: u64 = 16 + 16 * MAX_MASKS as u64 + 8 * (MAX_MASKS * MAX_MASK_POINTS) as u64;
/// One bank of effects: [`effects::FX_FLOATS`] floats for each picture or group.
const EFFECTS_SIZE: u64 = (effects::FX_FLOATS * EFFECTS_BANK_LEN * 4) as u64;

/// A corner of a quad as the GPU reads it: its place in clip space and its texture coordinate,
/// multiplied by a weight that undoes the perspective (see [`vertices`]).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub uvq: [f32; 3],
    /// Where in the quad it is (0 to 1 across, 0 to 1 down), weighted like `uvq`.
    pub local: [f32; 2],
    pub soft: [f32; 4],
    pub gamma: f32,
    /// Where the picture sits in the composition (see [`Picture::place`]).
    pub place: [f32; 4],
    pub opacity: f32,
    /// [`Blend::shading`].
    pub shading: f32,
    /// The picture's place in the layers, which picks its effects.
    pub fx: f32,
    pub crop: [f32; 4],
}

const VERTEX_SIZE: u64 = size_of::<Vertex>() as u64;

struct Uploaded {
    id: u64,
    width: u32,
    height: u32,
    nearest: bool,
    /// The format of the blocks when the texture is compressed (BC1 is opaque whatever its blocks
    /// say, see `Pixels::Bc1`); `None` for RGBA.
    block: Option<wgpu::TextureFormat>,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    graph: Option<graph::PictureProgram>,
}

/// What [`Screen::stage`] leaves for the passes: the first pass's steps and the vertices of the
/// program's picture.
struct Staged<'a> {
    steps: Vec<compose::Drawn<'a>>,
    program: std::ops::Range<u32>,
}

/// The quads the vertices in [`Screen::quads`] draw, which routes were drawn then, and the runs they make.
struct Kept {
    quads: Vec<Quad>,
    routes: Vec<bool>,
    placed: Placed,
}

/// The vertices of the quads, one run for each stretch of quads with the same source.
type Placed = Vec<(Option<usize>, std::ops::Range<u32>)>;

/// A window the GPU can draw on.
trait Window: HasWindowHandle + HasDisplayHandle + Send + Sync {}
impl<W: HasWindowHandle + HasDisplayHandle + Send + Sync> Window for W {}

/// A window's GPU surface, made before the device that draws on it.
pub struct Target {
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    window: std::sync::Arc<dyn Window>,
}

/// A new surface for the window of a [`Screen`], to hand to [`Screen::replace_surface`].
pub struct Fresh(wgpu::Surface<'static>);

/// Makes a new surface of a screen's window. It can be sent to the thread the platform wants
/// windows touched from (the main thread on macOS).
pub struct SurfaceMaker {
    instance: wgpu::Instance,
    window: std::sync::Arc<dyn Window>,
}

impl SurfaceMaker {
    pub fn make(&self) -> Result<Fresh, RenderError> {
        let window = std::sync::Arc::clone(&self.window);
        Ok(Fresh(self.instance.create_surface(window)?))
    }
}

/// The most GPU frame times kept between two reads by the app.
const MAX_GPU_TIMES: usize = 4096;

/// How many refreshes in a row may find the surface lost and be answered by configuring it again
/// before it is made anew from the window.
const LOST_BEFORE_NEW: u32 = 3;

/// Counts the refreshes in a row that found the surface lost.
#[derive(Default)]
struct LostRun(u32);

impl LostRun {
    /// A refresh found the surface lost; `true` once configuring it again has failed
    /// [`LOST_BEFORE_NEW`] times in a row.
    fn lost(&mut self) -> bool {
        self.0 = self.0.saturating_add(1);
        self.0 >= LOST_BEFORE_NEW
    }

    fn drawn(&mut self) {
        self.0 = 0;
    }
}

/// A window the pictures are drawn on.
pub struct Screen {
    /// `None` for a screen that draws offscreen (see [`Screen::offscreen`]).
    surface: Option<wgpu::Surface<'static>>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    /// Draws the composition onto the window.
    present: wgpu::RenderPipeline,
    vertices: wgpu::Buffer,
    /// The vertices of the quads the composition is drawn through.
    quads: wgpu::Buffer,
    /// What those vertices are of, so that they are only made again when it changes.
    placed: Option<Kept>,
    masks: wgpu::Buffer,
    /// The masks, with no effects: what the composition is drawn with.
    window_group: wgpu::BindGroup,
    effects: [wgpu::Buffer; 2],
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The same without smoothing, for the pictures that ask for it.
    nearest: wgpu::Sampler,
    /// The GPU takes BC (DXT) textures, so a BC1 or BC3 picture is uploaded as it is.
    bc_textures: bool,
    /// The GPU takes 16-bit textures, so it converts P010 pictures (NV12 it always does).
    wide_textures: bool,
    /// Turns YUV pictures into RGBA, made by the first.
    yuv: Option<yuv::Converter>,
    ycocg: Option<ycocg::Converter>,
    /// What draws lines along slices, made by the first picture of them.
    strokes: Option<strokes::Drawer>,
    people: Option<people::Joiner>,
    letters: Option<letters::Drawer>,
    shapes: Option<shapes::Drawer>,
    /// The decoder textures this screen reads pictures from (see [`shared`]).
    shared: shared::Shared,
    /// The texture of each layer, from the bottom.
    pictures: Vec<Option<Uploaded>>,
    /// Since when the pictures and the composition are not drawn (see [`memory`]).
    idle: memory::Idle,
    route_size: (u32, u32),
    routes: Vec<Option<std::sync::Arc<compose::RouteTexture>>>,
    ordered_effects: Option<graph_effects::Renderer>,
    /// Where a BC or YUV picture is decoded to RGBA on the CPU, reused by every upload.
    decoded: Vec<u8>,
    errors: Errors,
    shader: wgpu::ShaderModule,
    pipeline_layouts: [wgpu::PipelineLayout; 2],
    masks_layout: wgpu::BindGroupLayout,
    /// The format the composition is drawn in when it has effects (see [`compose`]).
    composition_format: wgpu::TextureFormat,
    /// What draws a composition with effects, made when the first one is drawn.
    compose: Option<compose::Compose>,
    /// The composition has pictures drawn without smoothing, and so is it.
    crisp: bool,
    /// What reads the composition back, made by the first [`Screen::capture`].
    capture: Option<capture::Capture>,
    /// What is drawn before it is copied into a target of another device, with its size.
    sent: Option<((u32, u32), wgpu::TextureView)>,
    /// What is captured is clear, not black, where nothing is drawn.
    transparent: bool,
    /// What draws that, made by the first frame that needs it.
    clear: Option<clear::Clear>,
    /// What smooths the slanted edges of the slices, made by the first frame that has one.
    smooth: Option<smooth::Smooth>,
    adapter: Adapter,
    instance: wgpu::Instance,
    /// What draws the composition once for all the screens of the device (see [`compositor`]);
    /// `None` for a screen that always draws its own.
    compositor: Option<std::sync::Arc<compositor::Compositor>>,
    /// The frame the next draw is of, when it may be shown from the shared composition.
    frame: Option<FrameId>,
    /// Set when the device is lost (the driver reset or the GPU went away); see [`Screen::recover`].
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The window of `surface`, to make the surface again when it stays lost; `None` offscreen.
    window: Option<std::sync::Arc<dyn Window>>,
    lost_run: LostRun,
    /// What the draws cost since [`Screen::take_stats`].
    stats: DrawStats,
    /// Times the frame on the GPU when the adapter can.
    gpu_timer: Option<timing::GpuTimer>,
    /// The GPU times of the frames read since [`Screen::take_gpu_times`], bounded.
    gpu_times: Vec<std::time::Duration>,
}

/// How many times the window's surface was found lost and configured again, for the app to log.
static SURFACE_LOSSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many times a lost window surface was found since the app started.
pub fn surface_losses() -> u64 {
    SURFACE_LOSSES.load(std::sync::atomic::Ordering::Relaxed)
}

/// How many times a lost graphics device was replaced, for the app to log: the render crate never
/// logs.
static DEVICE_RESETS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many lost graphics devices [`Screen::recover`] has replaced since the app started.
pub fn device_resets() -> u64 {
    DEVICE_RESETS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The graphics adapter a screen draws through, without exposing wgpu to the app crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    /// The graphics API it is reached through (`Vulkan`, `Dx12`, `Metal`, `Gl`).
    pub backend: String,
}

/// The last error the GPU reported while drawing, shared with whoever reports it. A GPU error never
/// panics: the picture it hit is lost and drawing goes on.
pub type Errors = std::sync::Arc<std::sync::Mutex<Option<String>>>;

/// Whether Mesa's Vulkan driver for this Intel GPU (PCI ids) is known to be incomplete: Ivy Bridge,
/// Bay Trail and Haswell (Gen7), which Mesa serves with `hasvk`. Its OpenGL driver is mature.
pub fn intel_gen7(vendor: u32, device: u32) -> bool {
    const INTEL: u32 = 0x8086;
    const IVY_BRIDGE_BAY_TRAIL: [u32; 11] = [
        0x0152, 0x0155, 0x0156, 0x0157, 0x015A, 0x0162, 0x0166, 0x016A, 0x0F31, 0x0F32, 0x0F33,
    ];
    vendor == INTEL
        && (IVY_BRIDGE_BAY_TRAIL.contains(&device)
            || (matches!(device >> 8, 0x04 | 0x0A | 0x0C | 0x0D) && device & 0xFF < 0x30))
}

/// Whether an adapter is a GPU whose Vulkan driver is complete.
fn has_full_vulkan(info: &wgpu::AdapterInfo) -> bool {
    info.device_type != wgpu::DeviceType::Cpu && !intel_gen7(info.vendor, info.device)
}

/// The backends to use when `WGPU_BACKEND` does not say: OpenGL when it reaches a GPU and Vulkan none
/// but Intel Gen7 ones, else `None` for wgpu's defaults. wgpu may leave those out of the Vulkan list, where
/// Mesa's software driver can then be alone. Decided once, on Linux only.
fn gl_fallback() -> Option<wgpu::Backends> {
    static CHOICE: std::sync::OnceLock<Option<wgpu::Backends>> = std::sync::OnceLock::new();
    *CHOICE.get_or_init(|| {
        if !cfg!(target_os = "linux") || wgpu::Backends::from_env().is_some() {
            return None;
        }
        let adapters = |backends| {
            let probe = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends,
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            let found = pollster::block_on(probe.enumerate_adapters(backends));
            found.into_iter().map(|adapter| adapter.get_info())
        };
        let serves = !adapters(wgpu::Backends::VULKAN).any(|info| has_full_vulkan(&info))
            && adapters(wgpu::Backends::GL).any(|info| info.device_type != wgpu::DeviceType::Cpu);
        serves.then_some(wgpu::Backends::GL)
    })
}

/// What to log once, if the screens draw through OpenGL because this GPU has no complete Vulkan.
/// The crate never logs itself: the app does, after the first screen started.
pub fn backend_note() -> Option<&'static str> {
    gl_fallback()
        .map(|_| "video output: this GPU has no complete Vulkan driver, drawing through OpenGL")
}

/// The wgpu instance of a screen, windowed or offscreen. `WGPU_BACKEND` wins over everything else.
fn new_instance() -> wgpu::Instance {
    // Without a display handle: Vulkan, DX12 and Metal take what they need from the window,
    // and the GL backend's handle check refuses some window systems' handles.
    wgpu::Instance::new(instance_descriptor())
}

fn instance_descriptor() -> wgpu::InstanceDescriptor {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    if let Some(backends) = wgpu::Backends::from_env()
        .or_else(gl_fallback)
        .or_else(shared::backend)
    {
        descriptor.backends = backends;
    }
    if xhape_core::independent_devices() {
        descriptor.backend_options.dx12.agility_sdk = Some(shared::own_runtime());
    }
    descriptor
}

/// The display of a window, for the instance that draws on it.
struct WindowDisplay(std::sync::Arc<dyn Window>);

impl std::fmt::Debug for WindowDisplay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WindowDisplay")
    }
}

impl HasDisplayHandle for WindowDisplay {
    fn display_handle(&self) -> Result<wgpu::rwh::DisplayHandle<'_>, wgpu::rwh::HandleError> {
        self.0.display_handle()
    }
}

/// A window of Windows, whose handle was asked for on its own thread: winit gives it on no other, and a lost device is
/// replaced on the one that draws, also when the interface does not answer.
struct Win32Window {
    handle: wgpu::rwh::Win32WindowHandle,
    /// Keeps the window open.
    _window: std::sync::Arc<dyn Window>,
}

impl HasWindowHandle for Win32Window {
    fn window_handle(&self) -> Result<wgpu::rwh::WindowHandle<'_>, wgpu::rwh::HandleError> {
        let raw = wgpu::rwh::RawWindowHandle::Win32(self.handle);
        // SAFETY: the window lives as long as `self`, and Direct3D takes its handle on any thread.
        Ok(unsafe { wgpu::rwh::WindowHandle::borrow_raw(raw) })
    }
}

impl HasDisplayHandle for Win32Window {
    fn display_handle(&self) -> Result<wgpu::rwh::DisplayHandle<'_>, wgpu::rwh::HandleError> {
        Ok(wgpu::rwh::DisplayHandle::windows())
    }
}

/// `window` as one a surface can be made of on any thread, where the system allows it. Call it on the window's thread.
fn on_any_thread(window: std::sync::Arc<dyn Window>) -> std::sync::Arc<dyn Window> {
    let raw = window.window_handle().map(|handle| handle.as_raw());
    match raw {
        Ok(wgpu::rwh::RawWindowHandle::Win32(handle)) => std::sync::Arc::new(Win32Window {
            handle,
            _window: window,
        }),
        _ => window,
    }
}

/// An instance to draw on `window` through OpenGL, which only draws on the windows of the display it
/// was opened on; `None` when the screens use another API.
fn gl_instance(window: &std::sync::Arc<dyn Window>) -> Option<wgpu::Instance> {
    let descriptor = instance_descriptor();
    (descriptor.backends == wgpu::Backends::GL).then(|| {
        let display = WindowDisplay(std::sync::Arc::clone(window));
        wgpu::Instance::new(descriptor.with_display_handle(Box::new(display)))
    })
}

/// Makes the swap chain of a new surface. Windows refuses one to a window at full screen whose last one was of a lost
/// device (asking again for 200 ms did not help), and wgpu panics when a surface without one is drawn on.
fn configure(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) -> Result<(), RenderError> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    surface.configure(device, config);
    match pollster::block_on(scope.pop()) {
        None => Ok(()),
        Some(error) => Err(RenderError::Refused(error.to_string())),
    }
}

/// Presents one cleared black frame of `surface`, which needs no pipeline.
fn show_black(device: &wgpu::Device, queue: &wgpu::Queue, surface: &wgpu::Surface<'_>) {
    if let wgpu::CurrentSurfaceTexture::Success(frame)
    | wgpu::CurrentSurfaceTexture::Suboptimal(frame) = surface.get_current_texture()
    {
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("black"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        queue.submit([encoder.finish()]);
        queue.present(frame);
    }
}

/// Whether `dxcompiler.dll` sits next to the executable, which is where wgpu's DX12 backend looks
/// for the fast shader compiler (it falls back to the slow FXC without it).
pub fn dxc_beside_exe() -> bool {
    cfg!(windows)
        && std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("dxcompiler.dll")))
            .is_some_and(|dll| dll.exists())
}

const TIMESTAMPS: wgpu::Features =
    wgpu::Features::TIMESTAMP_QUERY.union(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);

/// Opens the device of `adapter` with what the screens use of it, watching it for a loss and for
/// errors (which go to `errors`).
fn request_device(
    adapter: &wgpu::Adapter,
    memory_hints: wgpu::MemoryHints,
    errors: &Errors,
) -> Result<
    (
        wgpu::Device,
        wgpu::Queue,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    ),
    RenderError,
> {
    let available = adapter.features();
    let mut required_features = wgpu::Features::empty();
    // Asked for only where the adapter has them: the frame's GPU time is then measured.
    if available.contains(TIMESTAMPS) {
        required_features |= TIMESTAMPS;
    }
    required_features |= available & wgpu::Features::TEXTURE_COMPRESSION_BC;
    required_features |= available & wgpu::Features::TEXTURE_FORMAT_16BIT_NORM;
    required_features |= shared::features(adapter);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("xhape-render"),
        required_features,
        memory_hints,
        ..Default::default()
    }))?;
    if let Some(luid) = shared::adapter_luid(&device) {
        xhape_core::set_screens_adapter(luid);
    }
    let lost = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&lost);
    // Dropping a device reports it as destroyed, which is not a loss.
    device.set_device_lost_callback(move |reason, _| {
        if reason == wgpu::DeviceLostReason::Unknown {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    let flag = std::sync::Arc::clone(&lost);
    let sink = std::sync::Arc::clone(errors);
    device.on_uncaptured_error(std::sync::Arc::new(move |error: wgpu::Error| {
        if matches!(error, wgpu::Error::OutOfMemory { .. }) {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        *sink
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(error.to_string());
    }));
    Ok((device, queue, lost))
}

/// A GPU device made to be shared: a UI renders on it and the screens made with
/// [`Screen::on_gpu`] draw into textures the UI shows as they are. Clones are the same device.
#[derive(Clone)]
pub struct SharedGpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
    errors: Errors,
}

/// The fastest adapter, of those that can draw on `surface`.
fn best_adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
) -> Result<wgpu::Adapter, RenderError> {
    let options = wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: surface,
        ..Default::default()
    };
    Ok(pollster::block_on(instance.request_adapter(&options))?)
}

impl SharedGpu {
    /// Opens the best adapter and a device on it for the UI to draw on.
    pub fn request() -> Result<Self, RenderError> {
        let instance = new_instance();
        let adapter = best_adapter(&instance, None)?;
        Self::on(instance, adapter, memory::UI_BLOCKS, Errors::default())
    }

    /// Opens a device on `adapter` that takes the blocks of `memory_hints`, whose errors go to `errors`.
    fn on(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        memory_hints: wgpu::MemoryHints,
        errors: Errors,
    ) -> Result<Self, RenderError> {
        let (device, queue, lost) = request_device(&adapter, memory_hints, &errors)?;
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            lost,
            errors,
        })
    }

    /// Whether the UI can draw its windows on this device. One of OpenGL is not tied to the display of
    /// the windows, so it can only draw offscreen.
    pub fn draws_windows(&self) -> bool {
        self.adapter.get_info().backend != wgpu::Backend::Gl
    }

    /// Whether this device can hold a picture the UI imports (see [`monitor_texture`]). It is drawn
    /// through an sRGB view of an `Rgba8Unorm` texture, which the GL backend does not support (the
    /// draw silently writes nothing), so there the monitors fall back to reading the picture back.
    pub fn can_share_pictures(&self) -> bool {
        let downlevel = self.adapter.get_downlevel_capabilities();
        if !downlevel.flags.contains(wgpu::DownlevelFlags::VIEW_FORMATS) {
            return false;
        }
        let format = self.adapter.get_texture_format_features(capture::FORMAT);
        format
            .allowed_usages
            .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
    }
}

impl Screen {
    /// Makes the GPU surface of `window`. Call it on the thread the platform wants windows touched
    /// from (the main thread on macOS, any other on Linux); [`Screen::new`] can then run on any thread.
    pub fn target<W>(window: W) -> Result<Target, RenderError>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let window = on_any_thread(std::sync::Arc::new(window));
        let instance = compositor::instance_for(&window);
        let surface = instance.create_surface(std::sync::Arc::clone(&window))?;
        Ok(Target {
            instance,
            surface,
            window,
        })
    }

    /// Starts the GPU on `target`, whose drawable area is `width` x `height` pixels. Blocks until
    /// the device is ready, which can take a moment. `frame_latency` is how many frames the window's
    /// surface may queue ahead of the display (1 is the lowest latency).
    pub fn new(
        target: Target,
        width: u32,
        height: u32,
        frame_latency: u32,
    ) -> Result<Self, RenderError> {
        let Target {
            instance,
            surface,
            window,
        } = target;
        let adapter = best_adapter(&instance, Some(&surface))?;
        let mut surface = Some(surface);
        let mut screen = Self::sharing(
            instance,
            adapter,
            &mut surface,
            (width, height),
            frame_latency,
            Errors::default(),
        )?;
        screen.window = Some(window);
        Ok(screen)
    }

    /// Whether the surface stayed lost after being configured again, so that it must be made
    /// anew: see [`Screen::surface_maker`].
    pub fn surface_stale(&self) -> bool {
        self.lost_run.0 >= LOST_BEFORE_NEW
    }

    /// What makes a new surface of this screen's window, if it has one.
    pub fn surface_maker(&self) -> Option<SurfaceMaker> {
        Some(SurfaceMaker {
            instance: self.instance.clone(),
            window: self.window.clone()?,
        })
    }

    /// Draws on `fresh` from now on, in place of the lost surface.
    pub fn replace_surface(&mut self, fresh: Fresh) {
        fresh.0.configure(&self.device, &self.config);
        self.surface = Some(fresh.0);
        self.lost_run = LostRun::default();
    }

    /// Starts the GPU with no window, to draw the composition with [`Screen::capture`].
    pub fn offscreen() -> Result<Self, RenderError> {
        let instance = new_instance();
        let adapter = best_adapter(&instance, None)?;
        Self::on_gpu(&SharedGpu::on(
            instance,
            adapter,
            memory::BLOCKS,
            Errors::default(),
        )?)
    }

    /// A screen as [`Screen::offscreen`] makes, that can show the composition other screens show
    /// (see [`Screen::show_frame`]).
    pub fn offscreen_sharing() -> Result<Self, RenderError> {
        let instance = compositor::instance();
        let adapter = best_adapter(&instance, None)?;
        let errors = Errors::default();
        Self::sharing(instance, adapter, &mut None, (1, 1), 1, errors)
    }

    /// Starts on `adapter`, on the device of the other screens there when they can share one. The
    /// `surface` is taken only once there is a device.
    fn sharing(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        surface: &mut Option<wgpu::Surface<'static>>,
        size: (u32, u32),
        frame_latency: u32,
        errors: Errors,
    ) -> Result<Self, RenderError> {
        let shared = compositor::shares(adapter.get_info().backend, surface.is_some());
        let (compositor, gpu) = if shared {
            let compositor =
                compositor::Compositor::open(instance, adapter, surface.as_ref(), errors)?;
            let gpu = compositor.gpu.clone();
            (Some(compositor), gpu)
        } else {
            (
                None,
                SharedGpu::on(instance, adapter, memory::BLOCKS, errors)?,
            )
        };
        let mut screen = Self::build(&gpu, surface.take(), size, frame_latency)?;
        screen.compositor = compositor;
        Ok(screen)
    }

    /// Whether this screen can show a composition another one drew.
    pub fn is_sharing(&self) -> bool {
        self.compositor.is_some()
    }

    /// Says that what the next draw is given is the frame `id`: if a screen of this device drew
    /// that frame or a later one of the same show, its picture is shown, without drawing the
    /// composition again. A draw with no frame draws its own. Only for a screen
    /// that [is sharing](Self::is_sharing); for any other it does nothing.
    pub fn show_frame(&mut self, id: FrameId) {
        self.frame = Some(id);
    }

    /// Whether the graphics device was lost, which leaves the screen drawing nothing until
    /// [`Screen::recover`] makes a new one.
    pub fn device_lost(&self) -> bool {
        self.lost.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Why Direct3D removed the device (an HRESULT), for the app to log; `None` when it did not, or on another API.
    pub fn removed_reason(&self) -> Option<i32> {
        shared::removed_reason(&self.device)
    }

    /// Replaces a lost device by a new one on the same window, keeping the surface and the place
    /// the errors are reported to. Everything drawn so far (textures, programs, histories) starts
    /// again with the next frame. On failure the screen stays as it was, lost, to try again later.
    pub fn recover(&mut self) -> Result<(), RenderError> {
        let instance = self.instance.clone();
        // The swap chain of a D3D12 window belongs to the lost device, and the window takes no other while it lives.
        if cfg!(windows)
            && self.surface.is_some()
            && let Some(maker) = self.surface_maker()
        {
            self.surface = Some(maker.make()?.0);
        }
        let adapter = best_adapter(&instance, self.surface.as_ref())?;
        let size = (self.config.width, self.config.height);
        let (latency, errors) = (self.config.desired_maximum_frame_latency, self.errors());
        let mut fresh = if self.is_sharing() {
            Self::sharing(instance, adapter, &mut self.surface, size, latency, errors)?
        } else {
            let gpu = SharedGpu::on(instance, adapter, memory::BLOCKS, errors)?;
            Self::build(&gpu, self.surface.take(), size, latency)?
        };
        fresh.window = self.window.take();
        fresh.transparent = self.transparent;
        std::mem::swap(self, &mut fresh);
        DEVICE_RESETS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// Starts the GPU on the device of `gpu`, with no window: the same device a UI renders on, so
    /// that a texture drawn by [`Screen::render_to`] is shown with no copy through the CPU.
    pub fn on_gpu(gpu: &SharedGpu) -> Result<Self, RenderError> {
        Self::build(gpu, None, (1, 1), 1)
    }

    fn build(
        gpu: &SharedGpu,
        surface: Option<wgpu::Surface<'static>>,
        (width, height): (u32, u32),
        frame_latency: u32,
    ) -> Result<Self, RenderError> {
        let SharedGpu {
            instance,
            adapter,
            device,
            queue,
            lost,
            errors,
        } = gpu.clone();
        let info = adapter.get_info();
        let features = device.features();
        let bc_textures = features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let wide_textures = features.contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM);
        let timed = features.contains(TIMESTAMPS);
        let features = adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Float);
        let composition_format =
            compose::composition_format(features.allowed_usages, features.flags);

        let config = match &surface {
            Some(surface) => {
                let caps = surface.get_capabilities(&adapter);
                // The pictures are sRGB, so an sRGB surface keeps their colours as they are.
                let format = caps
                    .formats
                    .iter()
                    .copied()
                    .find(wgpu::TextureFormat::is_srgb)
                    .or(caps.formats.first().copied())
                    .ok_or(RenderError::NoFormat)?;
                let config = wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format,
                    width: width.max(1),
                    height: height.max(1),
                    // Waits for the display: one picture per refresh, never torn.
                    present_mode: wgpu::PresentMode::Fifo,
                    desired_maximum_frame_latency: frame_latency.max(1),
                    alpha_mode: caps.alpha_modes.first().copied().unwrap_or_default(),
                    view_formats: vec![],
                    color_space: wgpu::SurfaceColorSpace::Auto,
                };
                configure(surface, &device, &config)?;
                // Before the pipelines below, which can take seconds to compile: the window shows
                // black, not the system's white, while they are made.
                show_black(&device, &queue, surface);
                config
            }
            None => wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: capture::FORMAT,
                width: 1,
                height: 1,
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 1,
                alpha_mode: wgpu::CompositeAlphaMode::Auto,
                view_formats: vec![],
                color_space: wgpu::SurfaceColorSpace::Auto,
            },
        };
        let format = config.format;

        let layout = picture_group_layout(&device);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("picture"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let masks_layout = masks_group_layout(&device);
        let masks = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("masks"),
            size: MASKS_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // A new buffer is zeros, which is no effect at all.
        let no_effects = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("no effects"),
            size: EFFECTS_SIZE,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let window_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composition on the window"),
            layout: &masks_layout,
            entries: &[(0, &masks), (1, &no_effects), (2, &no_effects)].map(|(binding, buffer)| {
                wgpu::BindGroupEntry {
                    binding,
                    resource: buffer.as_entire_binding(),
                }
            }),
        });
        let effects = std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("effects"),
                size: EFFECTS_SIZE,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let pipeline_layouts = pipeline_layouts(&device, &layout, &masks_layout);
        let present = picture_pipeline(&device, &shader, &pipeline_layouts, format, Paint::Over, 1);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("picture"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("picture crisp"),
            ..Default::default()
        });
        let vertices = vertex_buffer(&device, VERTEX_SIZE * 6 * (MAX_DRAW_SLOTS + 1) as u64);
        let quads = vertex_buffer(&device, VERTEX_SIZE * 6 * MAX_QUADS as u64);
        let gpu_timer = timed.then(|| timing::GpuTimer::new(&device, &queue));
        Ok(Self {
            surface,
            device,
            queue,
            config,
            present,
            vertices,
            quads,
            placed: None,
            masks,
            window_group,
            effects,
            layout,
            sampler,
            nearest,
            bc_textures,
            wide_textures,
            yuv: None,
            ycocg: None,
            strokes: None,
            people: None,
            letters: None,
            shapes: None,
            shared: Default::default(),
            pictures: (0..MAX_DRAW_SLOTS).map(|_| None).collect(),
            idle: Default::default(),
            route_size: (0, 0),
            routes: Vec::new(),
            ordered_effects: None,
            decoded: Vec::new(),
            errors,
            shader,
            pipeline_layouts,
            masks_layout,
            composition_format,
            compose: None,
            crisp: false,
            capture: None,
            sent: None,
            transparent: false,
            clear: None,
            smooth: None,
            adapter: Adapter {
                name: info.name,
                vendor: info.vendor,
                device: info.device,
                backend: format!("{:?}", info.backend),
            },
            instance,
            compositor: None,
            frame: None,
            lost,
            window: None,
            lost_run: LostRun::default(),
            stats: DrawStats::default(),
            gpu_timer,
            gpu_times: Vec::new(),
        })
    }

    /// The graphics adapter this screen draws through.
    pub fn adapter(&self) -> &Adapter {
        &self.adapter
    }

    /// Where the last GPU error is kept.
    pub fn errors(&self) -> Errors {
        std::sync::Arc::clone(&self.errors)
    }

    /// The window's drawable area changed size.
    pub fn resize(&mut self, width: u32, height: u32) {
        if (width, height) != (self.config.width, self.config.height) && width > 0 && height > 0 {
            self.config.width = width;
            self.config.height = height;
            if let Some(surface) = &self.surface {
                surface.configure(&self.device, &self.config);
            }
        }
    }

    /// Draws `items` one over another from the first (at most [`MAX_DRAW_SLOTS`] pictures and groups
    /// together, the top ones kept), each placed in a composition of `composition` pixels,
    /// through `quads` (at most [`MAX_QUADS`]) or with the composition fitted to the window when
    /// there are none, with `masks` hiding parts of it; black for no picture. Waits for the
    /// display's next refresh, so a loop calling it runs at the display's rate.
    ///
    /// The pictures are drawn into a texture of the composition's size first, which the effects
    /// change (and remember, for the next frame) and which is then drawn onto the window through
    /// the quads and masks as if it were a picture.
    pub fn draw(
        &mut self,
        items: &[Item<'_>],
        composition: (u32, u32),
        quads: &[Quad],
        masks: &[Mask],
        post: &Post,
    ) -> Result<bool, RenderError> {
        let shared = self.take_shared();
        let Some(surface) = &self.surface else {
            return Ok(false);
        };
        let started = std::time::Instant::now();
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.lost_run.drawn();
                frame
            }
            wgpu::CurrentSurfaceTexture::Timeout => {
                self.stats.timeouts += 1;
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                self.stats.occluded += 1;
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Validation => {
                surface.configure(&self.device, &self.config);
                self.stats.outdated += 1;
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                // Configuring again often brings it back; if not, the app makes it anew.
                surface.configure(&self.device, &self.config);
                SURFACE_LOSSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.lost_run.lost();
                self.stats.lost += 1;
                return Ok(false);
            }
        };
        let acquired = std::time::Instant::now();
        self.stats.acquire += acquired.duration_since(started);
        if let Some(timer) = &mut self.gpu_timer
            && let Some(time) = timer.harvest(&self.device)
            && self.gpu_times.len() < MAX_GPU_TIMES
        {
            self.gpu_times.push(time);
        }
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        if let Some(timer) = &mut self.gpu_timer {
            timer.begin(&mut encoder);
        }
        // Held until the frame is submitted: the next composition is drawn over this one.
        let mut composer = shared.as_ref().map(|(shared, id)| (shared.lock(), *id));
        let from = self.compose(&mut encoder, items, composition, post, &mut composer);
        let composed_at = std::time::Instant::now();
        let placed = self.place(from, quads, masks, composition);
        self.present_pass(&mut encoder, (&view, Paint::Over), from, &placed);
        if let Some(timer) = &mut self.gpu_timer {
            timer.end(&mut encoder);
        }
        let encoded = std::time::Instant::now();
        self.stats.encode += encoded.duration_since(composed_at);
        self.queue.submit([encoder.finish()]);
        drop(composer);
        if let Some(timer) = &mut self.gpu_timer {
            timer.submitted();
        }
        let submitted = std::time::Instant::now();
        self.stats.submit += submitted.duration_since(encoded);
        self.stats.submits += 1;
        self.queue.present(frame);
        self.stats.present += submitted.elapsed();
        self.stats.frames += 1;
        Ok(true)
    }

    /// What the draws cost since the last call.
    pub fn take_stats(&mut self) -> DrawStats {
        let (shared, shared_fallbacks, shared_refusal) = self.shared.take_counts();
        let mut stats = std::mem::take(&mut self.stats);
        stats.shared += shared;
        stats.shared_fallbacks += shared_fallbacks;
        stats.shared_refusal = stats.shared_refusal.or(shared_refusal);
        stats
    }

    /// The GPU time of the frames measured since the last call (none when the adapter has no
    /// timestamp queries); a frame is measured only once the last result has been read.
    pub fn take_gpu_times(&mut self) -> Vec<std::time::Duration> {
        std::mem::take(&mut self.gpu_times)
    }

    /// Uploads the pictures and writes the vertices and effects of a frame: what the passes of
    /// [`Self::draw_composition`] read.
    fn stage<'a>(
        &mut self,
        items: &[Item<'a>],
        composition: (u32, u32),
        post: &Post,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Staged<'a> {
        // The pictures always go into the composition's textures, each over the whole of it: every
        // blend reads the light below, and the quads and masks cut the result afterwards.
        if post.is_empty()
            && let Some(compose) = &mut self.compose
        {
            compose.forget();
        }
        let whole = [whole_quad()];
        let into = &whole[..];
        // Each picture's vertices, and the range of them it draws.
        let mut data: Vec<Vertex> = Vec::new();
        let mut steps = Vec::new();
        let mut uses_scratch = [false; MAX_DRAW_SLOTS + 2];
        uses_scratch[MAX_DRAW_SLOTS + 1] = post.graph_effects.is_some();
        let mut active_routes = [false; ROUTES];
        for item in items {
            let (Item::Route { index, .. }
            | Item::Group(Group {
                route: Some(index), ..
            })) = item
            else {
                continue;
            };
            if let Some(active) = active_routes.get_mut(*index) {
                *active = true;
            }
        }
        let route_size =
            compose::work_size(composition, self.device.limits().max_texture_dimension_2d);
        if route_size != self.route_size {
            self.routes.clear();
            self.route_size = route_size;
        }
        let has_routes = active_routes.contains(&true);
        self.routes.resize_with(active_routes.len(), || None);
        for (route, active) in self.routes.iter_mut().zip(active_routes) {
            if active {
                route.get_or_insert_with(|| {
                    std::sync::Arc::new(compose::RouteTexture::new(
                        &self.device,
                        self.composition_format,
                        route_size,
                        &self.layout,
                        &self.sampler,
                    ))
                });
            } else {
                *route = None;
            }
        }
        let has_ordered_effects = uses_scratch[MAX_DRAW_SLOTS + 1]
            || items.iter().any(|item| match item {
                Item::Picture(picture) => picture.graph_effects.is_some(),
                Item::Group(group) => {
                    group.graph_effects.is_some()
                        || group
                            .pictures
                            .iter()
                            .any(|picture| picture.graph_effects.is_some())
                }
                Item::Route { pictures, .. } => pictures
                    .iter()
                    .any(|picture| picture.graph_effects.is_some()),
            });
        if has_ordered_effects && self.ordered_effects.is_none() {
            self.ordered_effects = Some(graph_effects::Renderer::new(
                (&self.device, &self.queue),
                &self.sampler,
                &self.layout,
                self.composition_format,
            ));
        }
        let mut effects = [Effects::default().pack(); MAX_DRAW_SLOTS];
        let slot_limit = if has_routes {
            MAX_DRAW_SLOTS - 1
        } else {
            self.pictures[MAX_LAYERS..].fill_with(|| None);
            MAX_LAYERS
        };
        // The textures are per picture, from the bottom; the pictures of the bottom are the ones
        // left out when there are too many.
        let mut skip = items
            .iter()
            .map(Item::count)
            .sum::<usize>()
            .saturating_sub(slot_limit);
        let mut slot = 0;
        let mut graph_drawn = [false; MAX_DRAW_SLOTS];
        let mut drawn = [false; MAX_DRAW_SLOTS];
        for item in items {
            let (pictures, group) = match item {
                Item::Picture(picture) => (std::slice::from_ref(picture), None),
                Item::Group(group) => (&group.pictures[..], Some(group)),
                Item::Route { pictures, .. } => (&pictures[..], None),
            };
            let mut staged = Vec::new();
            let mut source_effect = None;
            for picture in pictures {
                let simple = picture.simple_route();
                if skip > 0 && !simple {
                    skip -= 1;
                    continue;
                }
                let at = if simple { MAX_DRAW_SLOTS - 1 } else { slot };
                let route = match picture.pixels {
                    Pixels::Routed(index) => self.routes.get(index).and_then(Option::clone),
                    _ => None,
                };
                let ready = at < MAX_DRAW_SLOTS
                    && (simple || slot < slot_limit)
                    && picture.opacity > 0.0
                    && (route.is_some()
                        || match picture.graph {
                            Some(source) => {
                                graph_drawn[at] = true;
                                self.draw_graph_picture(
                                    at,
                                    (picture.id, source),
                                    composition,
                                    post,
                                    encoder,
                                )
                            }
                            None => self.upload(at, *picture, encoder),
                        });
                if ready {
                    drawn[at] = true;
                    let (source, size, block) = if let Some(route) = &route {
                        (
                            graph_effects::Source {
                                view: route.view().clone(),
                                picture: route.picture.clone(),
                            },
                            route_size,
                            None,
                        )
                    } else if let Some(uploaded) = &self.pictures[at] {
                        (
                            graph_effects::Source {
                                view: uploaded.view.clone(),
                                picture: uploaded.bind_group.clone(),
                            },
                            (uploaded.width, uploaded.height),
                            uploaded.block,
                        )
                    } else {
                        continue;
                    };
                    let processed = picture
                        .graph_effects
                        .zip(self.ordered_effects.as_mut())
                        .and_then(|(chain, renderer)| {
                            uses_scratch[at] = true;
                            if route.is_some() {
                                source_effect = Some((chain, at, source.clone()));
                                return None;
                            }
                            renderer.run(encoder, (at, size), &source, chain, post.graph_signals)
                        });
                    let binding = processed.map_or(source.picture, |image| image.picture.clone());
                    let first = data.len() as u32;
                    data.extend(into.iter().flat_map(vertices).map(|vertex| {
                        let mut vertex = Vertex {
                            place: picture.place,
                            opacity: picture.opacity.min(1.0),
                            shading: picture.blend.shading(),
                            fx: at as f32,
                            ..vertex
                        };
                        if let Some(projection) = picture.projection {
                            vertex.uvq = projection.map(vertex.uvq);
                            vertex.place = [0.0, 0.0, 1.0, 1.0];
                            vertex.crop = projection.bounds;
                        }
                        vertex
                    }));
                    if processed.is_none() && source_effect.is_none() {
                        effects[at] = picture.effects.pack();
                        // The shader's fourth number: the picture is BC1, opaque whatever it says.
                        effects[at][3] = f32::from(u8::from(
                            block == Some(wgpu::TextureFormat::Bc1RgbaUnormSrgb),
                        ));
                    }
                    staged.push((binding, first..data.len() as u32, picture.mixer));
                }
                slot += usize::from(!simple);
            }
            if let Item::Route {
                index,
                mask,
                opacity,
                transition,
                ..
            } = item
            {
                if let Some(Some(output)) = self.routes.get(*index) {
                    steps.push(compose::Drawn::Route {
                        pictures: staged,
                        output: output.clone(),
                        mask: mask
                            .and_then(|(index, by)| Some((self.routes.get(index)?.clone()?, by))),
                        opacity: *opacity,
                        transition: *transition,
                        source_effect,
                    });
                }
                continue;
            }
            match group {
                None => {
                    steps.extend(staged.pop().map(|(binding, range, mixer)| {
                        compose::Drawn::Picture(binding, range, mixer)
                    }))
                }
                Some(group) if !staged.is_empty() && slot < slot_limit && group.opacity > 0.0 => {
                    // The group's mix is drawn whole, with its own effects in the slot after its
                    // pictures'.
                    let at = slot;
                    slot += 1;
                    let first = data.len() as u32;
                    data.extend(into.iter().flat_map(vertices).map(|vertex| Vertex {
                        place: [0.0, 0.0, 1.0, 1.0],
                        opacity: group.opacity.min(1.0),
                        shading: group.blend.shading(),
                        fx: at as f32,
                        ..vertex
                    }));
                    if group.graph_effects.is_none() {
                        effects[at] = group.effects.pack();
                    } else {
                        uses_scratch[MAX_DRAW_SLOTS] = true;
                    }
                    steps.push(compose::Drawn::Group {
                        route: group
                            .route
                            .and_then(|index| self.routes.get(index).and_then(Option::clone)),
                        pictures: staged,
                        range: first..data.len() as u32,
                        chain: group.graph_effects,
                        mixer: group.mixer,
                        transition: group.transition,
                    });
                }
                Some(_) => {}
            }
        }
        // The composition's program: one picture the size of the composition.
        let first = data.len() as u32;
        data.extend(vertices(&whole[0]));
        let program = first..data.len() as u32;
        for (buffer, bank) in self
            .effects
            .iter()
            .zip(effects.as_chunks::<EFFECTS_BANK_LEN>().0)
            .take(if has_routes { 2 } else { 1 })
        {
            self.queue.write_buffer(buffer, 0, &effect_bytes(bank));
        }
        fill_vertices(&self.device, &self.queue, &mut self.vertices, &data);
        if let Some(renderer) = &mut self.ordered_effects {
            renderer.forget_inactive(&uses_scratch);
        }
        // A graph that is not drawn lets go of its textures and history.
        for (picture, drawn) in self.pictures.iter_mut().zip(graph_drawn) {
            if let Some(program) = picture
                .as_mut()
                .filter(|_| !drawn)
                .and_then(|p| p.graph.as_mut())
            {
                program.release();
            }
        }
        self.release_idle(drawn, std::time::Instant::now());
        Staged { steps, program }
    }

    /// The vertices of `quads` (the whole of the composition fitted to the target when there are
    /// none) and the masks: what [`Self::present_pass`] reads. They cut what `from` composed.
    fn place(
        &mut self,
        from: Option<&Screen>,
        quads: &[Quad],
        masks: &[Mask],
        composition: (u32, u32),
    ) -> Placed {
        let target = (self.config.width, self.config.height);
        self.queue
            .write_buffer(&self.masks, 0, &mask_bytes(masks, target));
        let fitted;
        let quads = if quads.is_empty() {
            fitted = [fitted_quad(composition, target)];
            &fitted[..]
        } else {
            &quads[..quads.len().min(MAX_QUADS)]
        };
        let slanted = quads.iter().any(|quad| smooth::slanted(quad, target));
        self.prepare_smooth(slanted, target);
        let routes = &from.unwrap_or(self).routes;
        let drawn = || routes.iter().map(Option::is_some);
        if let Some(kept) = &self.placed
            && kept.quads == quads
            && kept.routes.iter().copied().eq(drawn())
        {
            return kept.placed.clone();
        }
        let kept_routes = drawn().collect();
        let mut data: Vec<Vertex> = Vec::new();
        let mut placed = Placed::new();
        for quad in quads {
            // A quad cutting a route that is not drawn this frame (its group is bypassed, say)
            // shows nothing: the composition is not what it was asked to cut.
            let source = match quad.source {
                Some(index) if routes.get(index).is_some_and(Option::is_some) => Some(index),
                Some(_) => continue,
                None => None,
            };
            let at = data.len() as u32;
            data.extend(quad_vertices(quad));
            match placed.last_mut() {
                Some((last, range)) if *last == source => range.end = data.len() as u32,
                _ => placed.push((source, at..data.len() as u32)),
            }
        }
        fill_vertices(&self.device, &self.queue, &mut self.quads, &data);
        self.placed = Some(Kept {
            quads: quads.to_vec(),
            routes: kept_routes,
            placed: placed.clone(),
        });
        placed
    }

    /// Draws the composition, or finds the frame already drawn by the `composer` shared with other
    /// screens; the answer is the screen that has it, when it is not this one.
    fn compose<'c>(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        items: &[Item<'_>],
        composition: (u32, u32),
        post: &Post,
        composer: &'c mut Option<(compositor::Lock<'_>, FrameId)>,
    ) -> Option<&'c Screen> {
        self.shared.begin_frame();
        let Some((composer, id)) = composer else {
            // Black takes no composition, whose pipelines may take a moment to make the first time.
            let drawn = self.compose.as_ref().is_some_and(|c| c.is_drawn());
            let empty = items.is_empty() && post.is_empty();
            if empty && !drawn {
                return None;
            }
            let started = std::time::Instant::now();
            let staged = self.stage(items, composition, post, encoder);
            let staged_at = std::time::Instant::now();
            self.stats.stage += staged_at.duration_since(started);
            self.draw_composition(encoder, &staged.steps, staged.program, post, composition);
            self.crisp = items.iter().any(Item::nearest);
            self.stats.encode += staged_at.elapsed();
            self.stats.compositions += u32::from(!items.is_empty());
            self.release_empty(empty, std::time::Instant::now());
            return None;
        };
        self.release_composition();
        let screen = composer.show(*id, composition, |screen| {
            screen.compose(encoder, items, composition, post, &mut None);
        });
        self.stats.add(&screen.take_stats());
        Some(screen)
    }

    /// Lets go of the textures of a composition of its own, when it had one.
    fn release_composition(&mut self) {
        if self.compose.as_mut().is_some_and(compose::Compose::release) {
            self.pictures.fill_with(|| None);
            self.routes.clear();
            self.ordered_effects = None;
        }
    }

    /// The composition the next draw shares, and which frame of it.
    fn take_shared(&mut self) -> Option<(std::sync::Arc<compositor::Compositor>, FrameId)> {
        let id = self.frame.take()?;
        Some((self.compositor.clone()?, id))
    }

    /// Makes what the next frame is drawn on when it has `slanted` edges, or lets go of it.
    fn prepare_smooth(&mut self, slanted: bool, size: (u32, u32)) {
        if !slanted {
            if let Some(smooth) = &mut self.smooth {
                smooth.release();
            }
            return;
        }
        let key = if self.transparent {
            (Paint::Slice, self.composition_format)
        } else {
            (Paint::Over, self.config.format)
        };
        let old = self.smooth.take();
        let (device, layouts) = (&self.device, &self.pipeline_layouts);
        let mut smooth = smooth::Smooth::of(old, device, &self.shader, layouts, key);
        smooth.image(device, size);
        self.smooth = Some(smooth);
    }

    /// Records the pass that draws the composition's result onto `view` through the quads: over black, or as
    /// [`Paint::Slice`] over nothing. It is the result of `from`, or this screen's own.
    fn present_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        (view, paint): (&wgpu::TextureView, Paint),
        from: Option<&Screen>,
        placed: &Placed,
    ) {
        let samples = self.smooth.as_ref().and_then(smooth::Smooth::drawn_on);
        let (plain, ground) = match (paint, &self.clear) {
            (Paint::Slice, Some(clear)) => (&clear.slices, wgpu::Color::TRANSPARENT),
            _ => (&self.present, wgpu::Color::BLACK),
        };
        let pipeline = samples.map_or(plain, |(_, pipeline)| pipeline);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("picture"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: samples.map_or(view, |(samples, _)| samples),
                depth_slice: None,
                resolve_target: samples.map(|_| view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(ground),
                    // Only what the samples make is kept.
                    store: if samples.is_some() {
                        wgpu::StoreOp::Discard
                    } else {
                        wgpu::StoreOp::Store
                    },
                },
            })],
            ..Default::default()
        });
        pass.set_vertex_buffer(0, self.quads.slice(..));
        let from = from.unwrap_or(self);
        if let Some(compose) = &from.compose
            && let Some(group) = compose.result(from.crisp)
        {
            pass.set_bind_group(1, &self.window_group, &[]);
            pass.set_pipeline(pipeline);
            for (source, range) in placed {
                let picture = source
                    .and_then(|index| from.routes.get(index)?.as_ref())
                    .map_or(group, |route| &route.picture);
                pass.set_bind_group(0, picture, &[]);
                pass.draw(range.clone(), 0..1);
            }
        }
    }

    /// Records the passes that draw the pictures into the composition and apply `post` to it.
    fn draw_composition(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        steps: &[compose::Drawn<'_>],
        program: std::ops::Range<u32>,
        post: &Post,
        composition: (u32, u32),
    ) {
        if self.compose.is_none() {
            let shared = compose::Shared {
                masks_layout: &self.masks_layout,
                effects: [&self.effects[0], &self.effects[1]],
            };
            let (device, shader, layouts) = (&self.device, &self.shader, &self.pipeline_layouts);
            self.compose = Some(compose::Compose::new(
                device,
                self.composition_format,
                &shared,
                |format, paint| picture_pipeline(device, shader, layouts, format, paint, 1),
            ));
        }
        let Some(compose) = self.compose.as_mut() else {
            return;
        };
        compose.run(
            compose::Inputs {
                device: &self.device,
                queue: &self.queue,
                encoder,
                vertices: &self.vertices,
                layers: steps,
                program,
                post,
                composition,
                transparent: self.transparent,
            },
            &self.sampler,
            &self.layout,
            self.ordered_effects.as_mut(),
        );
    }

    /// Puts `picture` in the texture of layer `slot`; `false` when it cannot be shown.
    fn upload(
        &mut self,
        slot: usize,
        picture: Picture<'_>,
        encoder: &mut wgpu::CommandEncoder,
    ) -> bool {
        let started = std::time::Instant::now();
        let shown = self.upload_picture(slot, picture, encoder);
        self.stats.upload += started.elapsed();
        shown
    }

    fn upload_picture(
        &mut self,
        slot: usize,
        picture: Picture<'_>,
        encoder: &mut wgpu::CommandEncoder,
    ) -> bool {
        if picture.width == 0
            || picture.height == 0
            || !picture.pixels.fits(picture.width, picture.height)
        {
            return false;
        }
        if self.pictures[slot]
            .as_ref()
            .is_some_and(|p| p.graph.is_none() && p.id == picture.id)
        {
            return true;
        }
        if let Pixels::People(people) = picture.pixels {
            return self.upload_people(slot, picture, people, encoder);
        }
        let size = wgpu::Extent3d {
            width: picture.width,
            height: picture.height,
            depth_or_array_layers: 1,
        };
        // The graph's effects read the picture in their own passes, which know no BC textures.
        let compressed = picture
            .pixels
            .blocks()
            .filter(|_| self.bc_textures && picture.graph_effects.is_none());
        let block = compressed.map(|(_, format)| format);
        let reuse = self.pictures[slot].take().filter(|p| {
            p.graph.is_none()
                && (p.width, p.height, p.nearest, p.block)
                    == (picture.width, picture.height, picture.nearest, block)
        });
        let uploaded =
            reuse.unwrap_or_else(|| self.picture_texture(size, picture.nearest, None, block));
        // A picture still in a texture of its own is read from it where this screen can open it;
        // elsewhere it is copied to memory, and goes on from there.
        let copied;
        let picture = match picture.pixels {
            Pixels::Shared(shared) => {
                if let Some(imported) = self.shared.import(&self.device, shared) {
                    let view = uploaded.texture.create_view(&Default::default());
                    self.stats.uploads += 1;
                    match imported {
                        shared::Imported::Planes {
                            luma,
                            chroma,
                            format,
                        } => self
                            .yuv
                            .get_or_insert_with(|| yuv::Converter::new(&self.device))
                            .convert_views(
                                (&self.device, &self.queue),
                                encoder,
                                (&view, (picture.width, picture.height)),
                                (&luma, &chroma),
                                format,
                            ),
                        shared::Imported::Colours(from) => {
                            let to = (&view, uploaded.texture.format());
                            self.shared.copy(&self.device, encoder, &from, to);
                            shared::Shared::give_back(encoder, from.texture());
                        }
                    }
                    self.pictures[slot] = Some(Uploaded {
                        id: picture.id,
                        ..uploaded
                    });
                    return true;
                }
                let Some(planes) = shared.planes() else {
                    self.pictures[slot] = Some(uploaded);
                    return false;
                };
                copied = planes;
                Picture {
                    pixels: match shared.format() {
                        xhape_core::SharedFormat::Yuv(format) => Pixels::Yuv(&copied, format),
                        _ => Pixels::Rgba(&copied),
                    },
                    ..picture
                }
            }
            _ => picture,
        };
        // Planes the GPU converts into the texture; a GPU without 16-bit textures leaves P010 to the CPU.
        if let Pixels::Yuv(planes, format) = picture.pixels
            && (self.wide_textures || !format.wide)
        {
            let view = uploaded.texture.create_view(&Default::default());
            self.stats.uploads += 1;
            self.stats.upload_bytes += planes.len() as u64;
            self.stats.yuv += 1;
            self.yuv
                .get_or_insert_with(|| yuv::Converter::new(&self.device))
                .convert(
                    (&self.device, &self.queue),
                    encoder,
                    slot,
                    (&view, (picture.width, picture.height)),
                    planes,
                    format,
                );
            self.pictures[slot] = Some(Uploaded {
                id: picture.id,
                ..uploaded
            });
            return true;
        }
        if let Pixels::Strokes(strokes) = picture.pixels {
            let view = uploaded.texture.create_view(&Default::default());
            self.stats.uploads += 1;
            self.stats.upload_bytes += self
                .strokes
                .get_or_insert_with(|| strokes::Drawer::new(&self.device))
                .draw((&self.device, &self.queue), encoder, slot, &view, strokes);
            self.pictures[slot] = Some(Uploaded {
                id: picture.id,
                ..uploaded
            });
            return true;
        }
        if let Pixels::Letters(letters) = picture.pixels {
            let view = uploaded.texture.create_view(&Default::default());
            let sent = self
                .letters
                .get_or_insert_with(|| letters::Drawer::new(&self.device))
                .draw((&self.device, &self.queue), encoder, slot, &view, letters);
            if let Some(sent) = sent {
                self.stats.uploads += 1;
                self.stats.upload_bytes += sent;
                self.pictures[slot] = Some(Uploaded {
                    id: picture.id,
                    ..uploaded
                });
                return true;
            }
        }
        if let Pixels::Shapes(shapes) = picture.pixels {
            let view = uploaded.texture.create_view(&Default::default());
            self.stats.uploads += 1;
            self.stats.upload_bytes += self
                .shapes
                .get_or_insert_with(|| shapes::Drawer::new(&self.device))
                .draw((&self.device, &self.queue), encoder, slot, &view, shapes);
            self.pictures[slot] = Some(Uploaded {
                id: picture.id,
                ..uploaded
            });
            return true;
        }
        // Scaled YCoCg blocks the GPU converts into the texture.
        if let (Pixels::Ycocg(blocks) | Pixels::YcocgAlpha(blocks), true) = (
            picture.pixels,
            self.bc_textures && picture.graph_effects.is_none(),
        ) {
            let view = uploaded.texture.create_view(&Default::default());
            self.stats.uploads += 1;
            self.stats.upload_bytes += blocks.len() as u64;
            self.ycocg
                .get_or_insert_with(|| ycocg::Converter::new(&self.device))
                .convert(
                    (&self.device, &self.queue),
                    encoder,
                    slot,
                    (&view, (picture.width, picture.height)),
                    blocks,
                    matches!(picture.pixels, Pixels::YcocgAlpha(_)),
                );
            self.pictures[slot] = Some(Uploaded {
                id: picture.id,
                ..uploaded
            });
            return true;
        }
        let (data, bytes_per_row, rows) = match compressed {
            Some((blocks, format)) => (
                blocks,
                picture.width / 4 * format.block_copy_size(None).unwrap_or(16),
                picture.height / 4,
            ),
            None => (
                picture
                    .pixels
                    .rgba_in(picture.width, picture.height, &mut self.decoded),
                picture.width * 4,
                picture.height,
            ),
        };
        self.stats.uploads += 1;
        self.stats.upload_bytes += data.len() as u64;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &uploaded.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(rows),
            },
            size,
        );
        self.pictures[slot] = Some(Uploaded {
            id: picture.id,
            ..uploaded
        });
        true
    }

    /// [`Self::upload_picture`] of the `people` of a live picture: the whole picture goes to a texture as any other, and
    /// they are put together in a second one. The two take turns, so nothing is made while the size stays.
    fn upload_people(
        &mut self,
        slot: usize,
        picture: Picture<'_>,
        people: &xhape_core::people::OnlyPeople,
        encoder: &mut wgpu::CommandEncoder,
    ) -> bool {
        let pixels = match people.yuv {
            Some(format) => Pixels::Yuv(&people.data, format),
            None => Pixels::Rgba(&people.data),
        };
        if !self.upload_picture(slot, Picture { pixels, ..picture }, encoder) {
            return false;
        }
        let Some(whole) = self.pictures[slot].take() else {
            return false;
        };
        let joiner = self
            .people
            .get_or_insert_with(|| people::Joiner::new(&self.device));
        let other = joiner.take(slot).filter(|other| {
            (other.width, other.height, other.nearest) == (whole.width, whole.height, whole.nearest)
        });
        let other = other.unwrap_or_else(|| {
            self.picture_texture(whole.texture.size(), whole.nearest, None, None)
        });
        if let Some(joiner) = &mut self.people {
            self.stats.upload_bytes += joiner.join(
                (&self.device, &self.queue),
                encoder,
                slot,
                (whole, &other.view),
                people,
            );
        }
        self.pictures[slot] = Some(Uploaded {
            id: picture.id,
            ..other
        });
        true
    }

    fn picture_texture(
        &self,
        size: wgpu::Extent3d,
        nearest: bool,
        graph: Option<graph::PictureProgram>,
        block: Option<wgpu::TextureFormat>,
    ) -> Uploaded {
        use wgpu::TextureUsages as U;
        let (format, usage) = if graph.is_some() {
            (
                self.composition_format,
                U::TEXTURE_BINDING | U::RENDER_ATTACHMENT,
            )
        } else {
            (
                block.unwrap_or(wgpu::TextureFormat::Rgba8UnormSrgb),
                // An RGBA texture is also drawn into, when its picture is YUV, YCoCg or what to draw (see [`yuv`]).
                if block.is_none() {
                    U::TEXTURE_BINDING | U::COPY_DST | U::RENDER_ATTACHMENT
                } else {
                    U::TEXTURE_BINDING | U::COPY_DST
                },
            )
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("picture"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(if nearest {
                        &self.nearest
                    } else {
                        &self.sampler
                    }),
                },
            ],
        });
        Uploaded {
            id: 0,
            width: size.width,
            height: size.height,
            nearest,
            block,
            texture,
            view,
            bind_group,
            graph,
        }
    }

    fn draw_graph_picture(
        &mut self,
        slot: usize,
        (clip, source): (u64, GraphSource<'_>),
        size: (u32, u32),
        post: &Post,
        encoder: &mut wgpu::CommandEncoder,
    ) -> bool {
        let size = compose::work_size(size, self.device.limits().max_texture_dimension_2d);
        let previous = self.pictures[slot].take();
        let picture = match previous {
            Some(picture) if (picture.width, picture.height) == size && picture.graph.is_some() => {
                picture
            }
            previous => {
                let graph = previous
                    .and_then(|picture| picture.graph)
                    .unwrap_or_else(|| {
                        graph::PictureProgram::new(
                            &self.device,
                            self.composition_format,
                            source.patch,
                        )
                    });
                let extent = wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                };
                self.picture_texture(extent, false, Some(graph), None)
            }
        };
        let mut picture = picture;
        if picture
            .graph
            .as_ref()
            .is_some_and(|program| !graph::same_program(&program.patch, source.patch))
        {
            picture.graph = Some(graph::PictureProgram::new(
                &self.device,
                self.composition_format,
                source.patch,
            ));
        }
        let drawn = picture.graph.as_mut().is_some_and(|program| {
            program.draw(
                (&self.device, &self.queue),
                encoder,
                &picture.view,
                (size, clip),
                (
                    source,
                    // A graph's media nodes take places of their own in the converter, after the layers'.
                    graph_passes::Upload {
                        yuv: Some(&mut self.yuv),
                        letters: Some(&mut self.letters),
                        shared: Some(&mut self.shared),
                        wide: self.wide_textures,
                        slot: memory::media_slots(slot).start,
                    },
                ),
                post.graph_signals,
            )
        });
        self.pictures[slot] = Some(picture);
        drawn
    }
}
