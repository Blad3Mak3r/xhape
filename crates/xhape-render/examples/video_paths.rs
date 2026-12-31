//! Measures the ways a clip gets from the GPU's decoder to a window on Windows, one after another, each in a process of
//! its own because the way is chosen once per process:
//!
//! `cargo run --release -p xhape-render --example video_paths -- <clip> [seconds] [rounds]`
//!
//! - `dx12`: D3D12VA, opened by a Direct3D 12 screen with no copy. What Xhape does.
//! - `vulkan-video`: Vulkan Video, whose pictures a Vulkan screen opens with no copy (see `xhape_core::vulkan_trial`).
//! - `vulkan-copy`: D3D11VA, whose planes are written into textures that a Vulkan screen opens: one copy inside the GPU.
//! - `vulkan-memory`: D3D11VA copied to memory and back, which is Vulkan as Xhape has it.
//!
//! `--child <way> <clip> <seconds> [layers]`, with the environment of [`WAYS`], measures one alone and with the clip in
//! that many layers at once. `--decode <clip> <seconds> <files>` only decodes, as fast as it goes.
//!
//! Before the clock starts, each way draws some pictures offscreen from the shared texture and from their copy in
//! memory, and compares them: a texture that opens but reads as rubbish is no result. The table is printed and written
//! to `video-paths.md`, in the working directory. Escape ends the round.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};
use xhape_render::{Blend, Effects, Item, Picture, Pixels, Post, Screen};
use xhape_video::{Frame, PlayerState, Texture, VideoFile, VideoPlayer};

type Failure = Box<dyn std::error::Error + Send + Sync>;

/// Each way with the environment that asks for it.
const WAYS: [(&str, &[(&str, &str)]); 4] = [
    ("dx12", &[("XHAPE_D3D12_DECODE", "1")]),
    ("vulkan-video", &[("XHAPE_VULKAN_DECODE", "video")]),
    ("vulkan-copy", &[("XHAPE_VULKAN_DECODE", "copy")]),
    (
        "vulkan-memory",
        &[("XHAPE_D3D12_DECODE", "0"), ("WGPU_BACKEND", "vulkan")],
    ),
];

/// Not measured: the pipelines are made and the players and caches settle.
const WARM_UP: Duration = Duration::from_secs(5);

/// How long a way may take beyond its time before it counts as stuck.
const PATIENCE: Duration = Duration::from_secs(60);

/// Pictures compared before the clock starts.
const CHECKED: u64 = 24;

/// What starts the line of a child that its parent reads.
const RESULT: &str = "RESULT|";

const HEADER: &str = "| Way | Screen | Decoder | FPS | Frame p95 / p99 / max (ms) | Late frames | New pictures | Longest picture (ms) | Decode avg / max (ms) | GPU frame p95 (ms) | CPU (cores) | GPU (%) | Memory (MiB) | Video memory (MiB) | Opened / copied to memory | Picture check |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [child, way, clip, seconds, rest @ ..] if child == "--child" => {
            let layers = rest.first().and_then(|layers| layers.parse().ok());
            let seconds = seconds.parse().unwrap_or(30);
            measure(way, Path::new(clip), seconds, layers.unwrap_or(1))
        }
        [decode, clip, seconds, files] if decode == "--decode" => decode_speed(
            Path::new(clip),
            Duration::from_secs(seconds.parse().unwrap_or(10)),
            files.parse().unwrap_or(1),
        ),
        [clip, rest @ ..] if !clip.starts_with('-') => {
            let number = |at: usize, otherwise| {
                rest.get(at)
                    .map_or(Ok(otherwise), |value| value.parse::<u64>())
            };
            match (number(0, 30), number(1, 2)) {
                (Ok(seconds), Ok(rounds)) => compare(clip, seconds.max(1), rounds.max(1)),
                _ => Err("the seconds and the rounds are whole numbers".into()),
            }
        }
        _ => Err("usage: video_paths <clip> [seconds] [rounds]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Runs every way, forwards and then backwards so that what warms up along the way favours none.
fn compare(clip: &str, seconds: u64, rounds: u64) -> Result<(), Failure> {
    let mut report = format!("# {clip}, {seconds} s each\n\n{HEADER}\n");
    println!("{HEADER}");
    for round in 0..rounds {
        let mut ways = WAYS;
        if round % 2 == 1 {
            ways.reverse();
        }
        for (way, environment) in ways {
            let line = run_child(way, environment, clip, seconds)
                .unwrap_or_else(|error| format!("| {way} | failed: {error} |"));
            println!("{line}");
            report.push_str(&line);
            report.push('\n');
            // After each one: a driver that takes the computer down leaves the rest.
            std::fs::write("video-paths.md", &report)?;
        }
    }
    println!("\nWritten to video-paths.md");
    Ok(())
}

fn run_child(
    way: &str,
    environment: &[(&str, &str)],
    clip: &str,
    seconds: u64,
) -> Result<String, Failure> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["--child", way, clip, &seconds.to_string()])
        .stdout(Stdio::piped());
    for name in ["XHAPE_D3D12_DECODE", "XHAPE_VULKAN_DECODE", "WGPU_BACKEND"] {
        command.env_remove(name);
    }
    let mut child = command.envs(environment.iter().copied()).spawn()?;
    let limit = Instant::now() + WARM_UP + Duration::from_secs(seconds) + PATIENCE;
    while child.try_wait()?.is_none() {
        if Instant::now() > limit {
            child.kill()?;
            child.wait()?;
            return Err("it got stuck".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let output = child.wait_with_output()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix(RESULT).map(str::to_owned))
        .ok_or_else(|| format!("it ended with {}", output.status).into())
}

/// One way, in this process: the check, then the window.
fn measure(way: &str, clip: &Path, seconds: u64, layers: u64) -> Result<(), Failure> {
    let check = check(clip)?;
    let mut app = App {
        way: way.to_owned(),
        clip: clip.to_owned(),
        seconds,
        layers,
        check,
        stop: Arc::new(AtomicBool::new(false)),
        drawing: None,
        failure: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.failure.map_or(Ok(()), Err)
}

struct App {
    way: String,
    clip: PathBuf,
    seconds: u64,
    /// How many times the clip is on screen, each its own player.
    layers: u64,
    check: String,
    stop: Arc<AtomicBool>,
    drawing: Option<std::thread::JoinHandle<Result<String, Failure>>>,
    failure: Option<Failure>,
}

impl App {
    fn open(
        &self,
        event_loop: &ActiveEventLoop,
    ) -> Result<std::thread::JoinHandle<Result<String, Failure>>, Failure> {
        let attributes = Window::default_attributes()
            .with_title("Xhape video paths")
            .with_fullscreen(Some(Fullscreen::Borderless(None)));
        let window = Arc::new(event_loop.create_window(attributes)?);
        window.set_cursor_visible(false);
        let target = Screen::target(Arc::clone(&window))?;
        let (way, clip, check) = (self.way.clone(), self.clip.clone(), self.check.clone());
        let (stop, time) = (Arc::clone(&self.stop), Duration::from_secs(self.seconds));
        let layers = self.layers;
        // On a thread of its own, as the output windows of the app.
        Ok(std::thread::spawn(move || {
            let size = window.inner_size();
            let screen = Screen::new(target, size.width, size.height, 1)?;
            play(&way, screen, (&clip, layers), time, &stop, &check)
        }))
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.drawing.is_some() {
            return;
        }
        match self.open(event_loop) {
            Ok(drawing) => self.drawing = Some(drawing),
            Err(error) => {
                self.failure = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let escape = matches!(
            &event,
            WindowEvent::KeyboardInput {
                event: KeyEvent {
                    logical_key: Key::Named(NamedKey::Escape),
                    state: ElementState::Pressed,
                    ..
                },
                ..
            }
        );
        if escape || matches!(event, WindowEvent::CloseRequested) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self
            .drawing
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
        {
            match self.drawing.take().map(std::thread::JoinHandle::join) {
                Some(Ok(Ok(line))) => {
                    println!("{RESULT}{line}");
                    let _ = std::io::stdout().flush();
                }
                Some(Ok(Err(error))) => self.failure = Some(error),
                _ => self.failure = Some("the drawing thread panicked".into()),
            }
            event_loop.exit();
            return;
        }
        event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(100),
        ));
    }
}

/// Decodes `clip` from start to end over and over in as many `files` at once, as fast as they go and with nothing on
/// screen, and says how many pictures a second come out ready to draw, all together.
fn decode_speed(clip: &Path, time: Duration, files: usize) -> Result<(), Failure> {
    let decode = || -> Result<(u64, xhape_video::Decoding), Failure> {
        let mut file = VideoFile::open_accelerated(clip)?;
        let frames = file.info().frames;
        let (began, mut pictures) = (Instant::now(), 0);
        while began.elapsed() < time {
            file.frame(pictures % frames)?;
            pictures += 1;
        }
        Ok((pictures, file.decoding()))
    };
    let done = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..files.max(1)).map(|_| scope.spawn(decode)).collect();
        threads
            .into_iter()
            .map(|thread| thread.join().map_err(|_| "a decoding thread panicked")?)
            .collect::<Result<Vec<_>, Failure>>()
    })?;
    let pictures: u64 = done.iter().map(|(pictures, _)| pictures).sum();
    println!(
        "DECODE| {} | {files} at once | {:.0} pictures/s",
        done.first()
            .map_or(String::new(), |(_, decoding)| format!("{decoding:?}")),
        pictures as f64 / time.as_secs_f64(),
    );
    Ok(())
}

/// `pixels` over the whole of a composition of its size.
fn item<'a>(id: u64, frame: &Frame, pixels: Pixels<'a>) -> Item<'a> {
    Item::Picture(Picture {
        id,
        width: frame.width,
        height: frame.height,
        pixels,
        graph: None,
        graph_effects: None,
        place: [0.0, 0.0, 1.0, 1.0],
        projection: None,
        opacity: 1.0,
        blend: Blend::Alpha,
        mixer: None,
        effects: Effects::default(),
        nearest: false,
    })
}

fn pixels(frame: &Frame) -> Pixels<'_> {
    match (&frame.shared, &frame.texture) {
        (Some(shared), _) => Pixels::Shared(shared),
        (None, Some((Texture::Yuv(format), planes))) => Pixels::Yuv(planes, *format),
        // The clips to measure are of a GPU decoder, which gives one of the above.
        _ => Pixels::Rgba(&frame.rgba),
    }
}

/// Draws the first pictures of `clip` from their shared texture and from memory, and says how far apart they are.
fn check(clip: &Path) -> Result<String, Failure> {
    let mut file = VideoFile::open_accelerated(clip)?;
    let mut screen = Screen::offscreen()?;
    let mut worst = 0;
    for index in 0..CHECKED.min(file.info().frames) {
        let frame = file.frame(index)?;
        let Some(shared) = &frame.shared else {
            return Ok(format!("nothing shared ({:?})", file.decoding()));
        };
        let xhape_core::SharedFormat::Yuv(format) = shared.format() else {
            return Err("a decoder's picture is not YUV".into());
        };
        let size = (frame.width, frame.height);
        let mut drawn = |id, pixels| {
            screen.capture(&[item(id, &frame, pixels)], size, &Post::default(), id);
            screen.capture_finish().pop()
        };
        let opened = drawn(2 * index + 1, Pixels::Shared(shared));
        let planes = shared
            .planes()
            .ok_or("the picture cannot be copied to memory")?;
        let copied = drawn(2 * index + 2, Pixels::Yuv(&planes, format));
        let (Some(opened), Some(copied)) = (opened, copied) else {
            return Err("nothing was drawn offscreen".into());
        };
        worst = worst.max(farthest(&opened.rgba, &copied.rgba));
    }
    let stats = screen.take_stats();
    if let Some(refusal) = stats.shared_refusal {
        return Ok(format!("not opened: {refusal}"));
    }
    let verdict = if worst <= 2 { "right" } else { "WRONG" };
    Ok(format!("{verdict}, at most {worst}/255 apart"))
}

/// The largest difference between two bytes in the same place.
fn farthest(a: &[u8], b: &[u8]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0)
}

/// Plays `clip` in a loop at its own rate for `time`, as many times at once as `layers`, and answers the line of the
/// table. The pictures on show are of the layer at the bottom.
fn play(
    way: &str,
    mut screen: Screen,
    (clip, layers): (&Path, u64),
    time: Duration,
    stop: &AtomicBool,
    check: &str,
) -> Result<String, Failure> {
    let players = (0..layers.max(1))
        .map(|_| VideoPlayer::start(clip))
        .collect::<Result<Vec<_>, _>>()?;
    for player in &players {
        while player.state() == PlayerState::Pending {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let player = &players[0];
    let info = player.info().ok_or("the clip does not open")?;
    let (rate, frames) = (info.rate, info.frames);
    let rate = f64::from(rate.num) / f64::from(rate.den.max(1));
    let began = Instant::now();
    let mut run = Run::default();
    let mut started = None;
    let mut load = None;
    while !stop.load(Ordering::Relaxed) {
        let now = began.elapsed();
        if now >= WARM_UP && started.is_none() {
            // What was counted so far is the warm-up's.
            screen.take_stats();
            screen.take_gpu_times();
            player.stats().take_timing();
            started = Some((Instant::now(), process_usage()));
            load = Some(GpuLoad::watch(&screen));
        }
        if now >= WARM_UP + time {
            break;
        }
        let index = (now.as_secs_f64() * rate) as u64;
        for (layer, player) in (0..).zip(&players) {
            // Apart, so that no two decode the same picture at once.
            player.request((index + layer * 97) % frames);
        }
        let shown: Vec<_> = players.iter().map(VideoPlayer::latest).collect();
        let items: Vec<_> = (0..)
            .zip(&shown)
            .filter_map(|(layer, frame)| {
                let frame = frame.as_ref()?;
                let mut item = item(layer * frames + frame.index + 1, frame, pixels(frame));
                if let Item::Picture(picture) = &mut item {
                    picture.opacity = 1.0 / (layer + 1) as f32;
                }
                Some(item)
            })
            .collect();
        let latest = shown.first().and_then(Option::as_ref);
        let size = latest.map_or((1920, 1080), |frame| (frame.width, frame.height));
        let presented = screen.draw(&items, size, &[], &[], &Post::default())?;
        if started.is_some() && presented {
            run.presented(Instant::now(), latest.map(|frame| frame.index));
            run.gpu.extend(screen.take_gpu_times());
        } else if !presented {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let (since, before) = started.ok_or("it was stopped in the warm-up")?;
    let after = process_usage();
    let measured = since.elapsed().as_secs_f64();
    let gpu_load = load.and_then(GpuLoad::average);
    let stats = screen.take_stats();
    let decoded = player.stats().take_timing();
    let errors = screen.errors();
    let error = errors
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map_or_else(String::new, |error| {
            format!("; GPU error: {}", error.replace(['|', '\n', '\r'], " "))
        });
    let intervals = sorted(&run.intervals);
    let usual = percentile(&intervals, 0.5);
    let late = intervals.iter().filter(|&&ms| ms > 1.5 * usual).count();
    let gpu: Vec<f64> = run.gpu.iter().map(|t| t.as_secs_f64() * 1e3).collect();
    let cores = before
        .zip(after)
        .map(|(before, after)| (after.cpu.saturating_sub(before.cpu)).as_secs_f64() / measured);
    let mib = |bytes: u64| format!("{:.0}", bytes as f64 / f64::from(1 << 20));
    Ok(format!(
        "| {way} | {} ({}) | {:?} | {:.1} | {:.2} / {:.2} / {:.2} | {late} | {} of {:.0} | {:.1} | {:.1} / {:.1} | {:.2} | {} | {} | {} | {} | {} / {} | {check}{error} |",
        screen.adapter().backend,
        screen.adapter().name,
        player.decoding(),
        intervals.len() as f64 / measured,
        percentile(&intervals, 0.95),
        percentile(&intervals, 0.99),
        intervals.last().copied().unwrap_or(0.0),
        run.pictures,
        measured * rate,
        run.longest.as_secs_f64() * 1e3,
        decoded.total_nanos as f64 / decoded.frames.max(1) as f64 / 1e6,
        decoded.max_nanos as f64 / 1e6,
        percentile(&sorted(&gpu), 0.95),
        cores.map_or("?".into(), |cores| format!("{cores:.2}")),
        gpu_load.map_or("?".into(), |percent| format!("{percent:.0}")),
        after.map_or("?".into(), |usage| mib(usage.memory)),
        after.map_or("?".into(), |usage| mib(usage.video_memory)),
        stats.shared,
        stats.shared_fallbacks,
    ))
}

/// What is seen on the display while it is measured.
#[derive(Default)]
struct Run {
    last: Option<Instant>,
    /// Milliseconds between one frame and the next.
    intervals: Vec<f64>,
    gpu: Vec<Duration>,
    /// The picture on show and since when.
    showing: Option<(u64, Instant)>,
    /// Pictures that took the place of another.
    pictures: u64,
    longest: Duration,
}

impl Run {
    fn presented(&mut self, now: Instant, picture: Option<u64>) {
        if let Some(last) = self.last.replace(now) {
            self.intervals
                .push(now.duration_since(last).as_secs_f64() * 1e3);
        }
        let Some(picture) = picture else { return };
        match self.showing {
            Some((shown, _)) if shown == picture => {}
            before => {
                if let Some((_, since)) = before {
                    self.pictures += 1;
                    self.longest = self.longest.max(now.duration_since(since));
                }
                self.showing = Some((picture, now));
            }
        }
    }
}

fn sorted(values: &[f64]) -> Vec<f64> {
    let mut values = values.to_vec();
    values.sort_by(f64::total_cmp);
    values
}

/// The value `share` of `sorted` are under, 0 of none.
fn percentile(sorted: &[f64], share: f64) -> f64 {
    let last = sorted.len().saturating_sub(1);
    sorted
        .get((last as f64 * share).round() as usize)
        .copied()
        .unwrap_or(0.0)
}

/// The load of the computer's GPU, asked every second on a thread that does not hold the drawing back.
struct GpuLoad {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Vec<f32>>,
}

impl GpuLoad {
    fn watch(screen: &Screen) -> Self {
        let adapter = screen.adapter();
        let gpu = xhape_hardware::Gpu {
            name: adapter.name.clone(),
            vendor: adapter.vendor,
            device: adapter.device,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let stop = Arc::clone(&stop);
            move || {
                let mut sampler = xhape_hardware::Sampler::default();
                let mut loads = Vec::new();
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_secs(1));
                    loads.extend(sampler.sample(std::slice::from_ref(&gpu)).gpu_percent);
                }
                loads
            }
        });
        Self { stop, thread }
    }

    fn average(self) -> Option<f32> {
        self.stop.store(true, Ordering::Relaxed);
        let loads = self.thread.join().ok()?;
        (!loads.is_empty()).then(|| loads.iter().sum::<f32>() / loads.len() as f32)
    }
}

/// What this process has used of the computer.
#[derive(Clone, Copy)]
struct ProcessUsage {
    cpu: Duration,
    memory: u64,
    video_memory: u64,
}

#[cfg(windows)]
fn process_usage() -> Option<ProcessUsage> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
        DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3,
        IDXGIFactory6,
    };
    use windows::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    let mut times = [FILETIME::default(); 4];
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut video = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: every out-pointer is to a local of the type asked for, and the counters say their size.
    unsafe {
        let process = GetCurrentProcess();
        GetProcessTimes(process, created, exited, kernel, user).ok()?;
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let counters = (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>();
        K32GetProcessMemoryInfo(process, counters, size).ok().ok()?;
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        let adapter: IDXGIAdapter3 = factory
            .EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            .ok()?;
        adapter
            .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut video)
            .ok()?;
    }
    // In units of 100 ns.
    let ticks =
        |time: &FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    Some(ProcessUsage {
        cpu: Duration::from_nanos((ticks(&times[2]) + ticks(&times[3])) * 100),
        memory: memory.PrivateUsage as u64,
        video_memory: video.CurrentUsage,
    })
}

#[cfg(not(windows))]
fn process_usage() -> Option<ProcessUsage> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_counts_the_pictures_and_the_longest_one() {
        let start = Instant::now();
        let mut run = Run::default();
        for (at, picture) in [(0, 7), (4, 7), (8, 8), (12, 8), (30, 9)] {
            run.presented(start + Duration::from_millis(at), Some(picture));
        }
        assert_eq!((run.pictures, run.longest), (2, Duration::from_millis(22)));
        assert_eq!(run.intervals.len(), 4);
        assert!((percentile(&sorted(&run.intervals), 1.0) - 18.0).abs() < 1e-6);
    }
}
