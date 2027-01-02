//! NDI: video over the local network. [`sources`] lists what the network offers, a [`Receiver`]
//! keeps the newest picture of one source on a thread of its own, and a [`Sender`] offers a picture
//! and its sound to every receiver that asks.
//!
//! NDI is a registered trademark of Vizrt NDI AB. Its runtime is not part of Xhape: it is loaded
//! from where the user installed it, and without it everything here answers that there is nothing.
//! Nothing here logs: threads count in [`ReceiverStats`].

use std::ffi::{CStr, CString};
use std::net::IpAddr;
use std::ptr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

mod ffi;

use ffi::{Api, api};
use xhape_core::{YuvFormat, YuvMatrix, YuvRange};

/// The notice its licence asks for, in these words, wherever trademarks are named.
pub const TRADEMARK: &str = "NDI® is a registered trademark of Vizrt NDI AB.";

/// Where the runtime is downloaded from.
#[cfg(target_os = "windows")]
pub const RUNTIME_URL: &str = "https://ndi.link/NDIRedistV6";
#[cfg(target_os = "macos")]
pub const RUNTIME_URL: &str = "https://ndi.link/NDIRedistV6Apple";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const RUNTIME_URL: &str = "https://ndi.video/for-developers/ndi-sdk/";

/// The sources this process sends: hearing one of them would send its sound round and round.
static OWN: Mutex<Vec<CString>> = Mutex::new(Vec::new());

/// How long a new finder takes to hear from the sources of the network.
const FINDING: Duration = Duration::from_millis(1500);
/// How long before a source that is not there is looked for again.
const RETRY: Duration = Duration::from_millis(250);
/// How long a source may be silent, with nobody at the other end, before it is looked for again.
const GONE: Duration = Duration::from_secs(3);
/// How long the end of the app waits for what is open to end.
const CLOSING: Duration = Duration::from_secs(2);
/// How long one wait for a picture is, which is also how long a stopped receiver takes to end.
const WAIT_MS: u32 = 100;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this computer has the NDI runtime.
pub fn available() -> bool {
    api().is_some()
}

/// What the runtime says of itself, `None` without one.
pub fn version() -> Option<String> {
    let api = api()?;
    // SAFETY: the runtime answers a string of its own that lives as long as it is loaded.
    let version = unsafe { (api.version)() };
    if version.is_null() {
        return Some(String::new());
    }
    // SAFETY: not null, and nul-terminated.
    Some(
        unsafe { CStr::from_ptr(version) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// The addresses in `text`, separated by commas or spaces; `None` when one is not an address.
pub fn addresses(text: &str) -> Option<Vec<IpAddr>> {
    text.split([',', ' '])
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().ok())
        .collect()
}

/// The one finder of the app, made the first time sources are asked for.
struct Finder {
    instance: Option<(ffi::Instance, Instant)>,
    /// The computers asked besides those that announce themselves on the local network.
    extra: String,
    /// The app is quitting: there are no more sources.
    closed: bool,
}

// SAFETY: the instance is only used under the lock of `FINDER`.
unsafe impl Send for Finder {}

static FINDER: Mutex<Finder> = Mutex::new(Finder {
    instance: None,
    extra: String::new(),
    closed: false,
});

impl Finder {
    /// The finder and when it was made, making it now if there is none.
    fn instance(&mut self, api: &Api) -> Option<(ffi::Instance, Instant)> {
        if self.instance.is_none() && !self.closed {
            let extra = CString::new(self.extra.as_str()).ok()?;
            let create = ffi::FindCreate {
                show_local: true,
                groups: ptr::null(),
                extra_ips: if self.extra.is_empty() {
                    ptr::null()
                } else {
                    extra.as_ptr()
                },
            };
            // SAFETY: `create` and its string live through the call, which copies them.
            let made = unsafe { (api.find_create)(&create) };
            self.instance = (!made.is_null()).then(|| (made, Instant::now()));
        }
        self.instance
    }

    /// The sources known now, as their name and address.
    fn sources(&mut self, api: &Api) -> Vec<(CString, CString)> {
        let Some((instance, _)) = self.instance(api) else {
            return Vec::new();
        };
        let mut count = 0;
        // SAFETY: the list and its strings stay valid until the next call on this finder, which
        // needs this same lock; they are copied before it is let go.
        unsafe {
            let list = (api.find_sources)(instance, &mut count);
            if list.is_null() {
                return Vec::new();
            }
            std::slice::from_raw_parts(list, count as usize)
                .iter()
                .filter(|source| !source.name.is_null())
                .map(|source| {
                    let url = if source.url.is_null() {
                        CString::default()
                    } else {
                        CStr::from_ptr(source.url).to_owned()
                    };
                    (CStr::from_ptr(source.name).to_owned(), url)
                })
                .collect()
        }
    }
}

/// Also looks for sources on the computers at `extra`, which may be on another network.
pub fn look_at(extra: &[IpAddr]) {
    let extra = extra
        .iter()
        .map(IpAddr::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let mut finder = locked(&FINDER);
    if finder.extra == extra {
        return;
    }
    finder.extra = extra;
    if let Some((instance, _)) = finder.instance.take()
        && let Some(api) = api()
    {
        // SAFETY: made by this runtime and not used again: it was taken out under the lock.
        unsafe { (api.find_destroy)(instance) };
    }
}

/// How many receivers, listeners and senders the runtime has open.
static OPEN: AtomicUsize = AtomicUsize::new(0);

/// Counts one of [`OPEN`] while it lives.
struct Opened;

impl Opened {
    fn new() -> Self {
        OPEN.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Closes the runtime for good, as it asks before the process ends. Whatever still receives or sends
/// has to be dropped before; this waits a moment for it to end, and answers how much did not.
pub fn close() -> usize {
    let mut finder = locked(&FINDER);
    finder.closed = true;
    let instance = finder.instance.take();
    drop(finder);
    // Without a runtime loaded there is nothing open: it is not loaded just to be closed.
    let Some(api) = ffi::loaded() else {
        return 0;
    };
    if let Some((instance, _)) = instance {
        // SAFETY: made by this runtime and not used again: it was taken out under the lock.
        unsafe { (api.find_destroy)(instance) };
    }
    let asked = Instant::now();
    while OPEN.load(Ordering::Acquire) > 0 && asked.elapsed() < CLOSING {
        thread::sleep(Duration::from_millis(5));
    }
    let left = OPEN.load(Ordering::Acquire);
    if left == 0 {
        // SAFETY: nothing of the runtime is open, and a closed finder opens nothing more.
        unsafe { (api.destroy)() };
    }
    left
}

/// The names of the sources on the network, in order. The first call waits a moment for them to
/// answer, so it is not for the thread of the UI. Empty without a runtime.
pub fn sources() -> Vec<String> {
    let Some(api) = api() else {
        return Vec::new();
    };
    let made = locked(&FINDER).instance(api).map(|(_, made)| made);
    if let Some(left) = made.and_then(|made| FINDING.checked_sub(made.elapsed())) {
        thread::sleep(left);
    }
    let mut names: Vec<String> = locked(&FINDER)
        .sources(api)
        .into_iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// How the planes of a picture are read. The runtime turns them into RGB this way whatever their size, so the colours are
/// the ones it gives.
const YUV: YuvFormat = YuvFormat {
    wide: false,
    every_row: true,
    matrix: YuvMatrix::Bt709,
    range: YuvRange::Limited,
};

/// One picture received, rows without padding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Counts up with each picture, so a caller can tell a new one from the one it has.
    pub index: u64,
    pub width: u32,
    pub height: u32,
    pub data: Arc<[u8]>,
    /// How `data` is read when it is planes of luma and chroma (see [`xhape_core::yuv_len`]), which the GPU takes as they
    /// are; `None` when it is packed RGBA.
    pub yuv: Option<YuvFormat>,
    /// The source sends transparency; the colours are not multiplied by it.
    pub alpha: bool,
}

/// What a receiver did, counted for the log.
#[derive(Debug, Default)]
pub struct ReceiverStats {
    /// Pictures received.
    pub frames: AtomicU64,
    /// Times the source was connected to.
    pub opened: AtomicU64,
}

/// A source being received: a thread keeps its newest picture. A source that is not there is a
/// normal state: it is looked for until it appears. Dropping it stops the thread.
pub struct Receiver {
    latest: Arc<Mutex<Option<Frame>>>,
    stats: Arc<ReceiverStats>,
    /// Dropping this tells the thread to stop.
    _stop: mpsc::Sender<()>,
}

impl Receiver {
    /// Receives the source called `name` (as [`sources`] lists it), with `low` as the small preview it
    /// makes of its picture, which takes far less of the network. It returns at once.
    pub fn start(name: &str, low: bool) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        let latest = Arc::new(Mutex::new(None));
        let stats = Arc::new(ReceiverStats::default());
        if let Some(api) = api() {
            let (latest, stats) = (Arc::clone(&latest), Arc::clone(&stats));
            let name = name.to_owned();
            // No thread is the same as a source that is not there: it shows nothing.
            let _ = thread::Builder::new()
                .name("xhape-ndi-receive".into())
                .spawn(move || {
                    let _open = Opened::new();
                    follow(api, &name, &stopped, |source| {
                        receive(api, source, low, &stopped, &latest, &stats)
                    });
                });
        }
        Self {
            latest,
            stats,
            _stop: stop,
        }
    }

    /// The newest picture, `None` until the first one arrives.
    pub fn latest(&self) -> Option<Frame> {
        locked(&self.latest).clone()
    }

    pub fn stats(&self) -> &ReceiverStats {
        &self.stats
    }
}

/// Looks for the source called `name` and gives it to `receive`, again each time that answers that it
/// went away (`false`), until `stopped` closes.
fn follow(
    api: &Api,
    name: &str,
    stopped: &mpsc::Receiver<()>,
    mut receive: impl FnMut(&(CString, CString)) -> bool,
) {
    loop {
        let found = locked(&FINDER)
            .sources(api)
            .into_iter()
            .find(|(found, _)| found.to_bytes() == name.as_bytes());
        if let Some(source) = found
            && receive(&source)
        {
            return;
        }
        if !matches!(stopped.recv_timeout(RETRY), Err(RecvTimeoutError::Timeout)) {
            return;
        }
    }
}

/// Connects to a source for what `bandwidth` says; null when it cannot.
fn connect(api: &Api, (name, url): &(CString, CString), bandwidth: i32) -> ffi::Instance {
    let create = ffi::RecvCreate {
        source: ffi::Source {
            name: name.as_ptr(),
            url: if url.is_empty() {
                ptr::null()
            } else {
                url.as_ptr()
            },
        },
        color_format: ffi::COLOR_UYVY_RGBA,
        bandwidth,
        allow_fields: false,
        name: c"Xhape".as_ptr(),
    };
    // SAFETY: `create` and its strings live through the call, which copies them.
    unsafe { (api.recv_create)(&create) }
}

/// The sound of a source being listened to, on a connection of its own so that the picture never waits
/// for it. Dropping it stops the thread.
pub struct Listener {
    /// Dropping this tells the thread to stop.
    _stop: mpsc::Sender<()>,
}

/// How long between two looks at how much sound is wanted.
const LISTEN: Duration = Duration::from_millis(4);

impl Listener {
    /// Listens to the source called `name`: every few milliseconds `wanted` says how many frames more
    /// it can take, and `heard` gets them as stereo at `rate` Hz, every left sample and then every right
    /// one. The runtime stretches the sound so that it keeps the pace it is asked for at, whatever the
    /// clock of the sender. A source of this same process is not listened to. It returns at once.
    pub fn start(
        name: &str,
        rate: u32,
        wanted: impl Fn() -> usize + Send + 'static,
        mut heard: impl FnMut(&[f32]) + Send + 'static,
    ) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        if let Some(api) = api() {
            let name = name.to_owned();
            // No thread is the same as a source that is not there: it is silent.
            let _ = thread::Builder::new()
                .name("xhape-ndi-listen".into())
                .spawn(move || {
                    let _open = Opened::new();
                    follow(api, &name, &stopped, |source| {
                        if locked(&OWN).contains(&source.0) {
                            return false;
                        }
                        listen(api, source, rate, &stopped, &wanted, &mut heard)
                    });
                });
        }
        Self { _stop: stop }
    }
}

/// Listens to `source` until it goes away (`false`) or `stopped` closes (`true`).
fn listen(
    api: &Api,
    source: &(CString, CString),
    rate: u32,
    stopped: &mpsc::Receiver<()>,
    wanted: &impl Fn() -> usize,
    heard: &mut impl FnMut(&[f32]),
) -> bool {
    let instance = connect(api, source, ffi::BANDWIDTH_AUDIO_ONLY);
    if instance.is_null() {
        return false;
    }
    // SAFETY: the instance is alive, and outlives the frame sync.
    let sync = unsafe { (api.framesync_create)(instance) };
    let mut connected = Instant::now();
    let mut planar = Vec::new();
    let ended = !sync.is_null()
        && loop {
            match stopped.recv_timeout(LISTEN) {
                Err(RecvTimeoutError::Timeout) => {}
                _ => break true,
            }
            let count = wanted();
            if count > 0 {
                // SAFETY: a zeroed frame is one the runtime fills: numbers and null pointers.
                let mut audio: ffi::AudioFrame = unsafe { std::mem::zeroed() };
                // SAFETY: the frame sync is alive. With no sound to give it answers silence.
                unsafe {
                    (api.framesync_audio)(sync, &mut audio, rate as i32, 2, count as i32);
                }
                planar.clear();
                // SAFETY: the runtime filled `audio`, whose data stays valid until it is freed.
                unsafe { stereo(&audio, count, &mut planar) };
                // SAFETY: it was captured from this frame sync and is freed once.
                unsafe { (api.framesync_free_audio)(sync, &audio) };
                heard(&planar);
            }
            // SAFETY: the instance is alive.
            if unsafe { (api.recv_connections)(instance) } > 0 {
                connected = Instant::now();
            } else if connected.elapsed() > GONE {
                break false;
            }
        };
    // SAFETY: both are alive and not used again; the frame sync goes before what it reads.
    unsafe {
        if !sync.is_null() {
            (api.framesync_destroy)(sync);
        }
        (api.recv_destroy)(instance);
    }
    ended
}

/// Adds to `out` the first two channels of `audio`, or its only one on both sides, as `count` left
/// samples and `count` right ones, silent past what it holds.
///
/// # Safety
/// `audio.data` must be null or hold `channels` runs of `samples` numbers `channel_stride` bytes apart.
unsafe fn stereo(audio: &ffi::AudioFrame, count: usize, out: &mut Vec<f32>) {
    let channels = usize::try_from(audio.channels).unwrap_or(0);
    let held = usize::try_from(audio.samples).unwrap_or(0).min(count);
    let stride = usize::try_from(audio.channel_stride).unwrap_or(0) / size_of::<f32>();
    for side in 0..2usize {
        let end = out.len() + count;
        if !audio.data.is_null() && channels > 0 {
            let channel = side.min(channels - 1);
            // SAFETY: the caller's promise.
            let run = unsafe { std::slice::from_raw_parts(audio.data.add(channel * stride), held) };
            out.extend_from_slice(run);
        }
        out.resize(end, 0.0);
    }
}

/// Receives `source` into `latest` until it goes away (`false`) or `stopped` closes (`true`).
fn receive(
    api: &Api,
    source: &(CString, CString),
    low: bool,
    stopped: &mpsc::Receiver<()>,
    latest: &Mutex<Option<Frame>>,
    stats: &ReceiverStats,
) -> bool {
    let bandwidth = if low {
        ffi::BANDWIDTH_LOWEST
    } else {
        ffi::BANDWIDTH_HIGHEST
    };
    let instance = connect(api, source, bandwidth);
    if instance.is_null() {
        return false;
    }
    let on_air = ffi::Tally {
        on_program: true,
        on_preview: false,
    };
    // A source is received only while a clip shows it: its tally light says so.
    // SAFETY: the instance is alive and the tally is copied.
    unsafe { (api.recv_set_tally)(instance, &on_air) };
    stats.opened.fetch_add(1, Ordering::Relaxed);
    let mut heard = Instant::now();
    let ended = loop {
        if matches!(stopped.try_recv(), Err(TryRecvError::Disconnected)) {
            break true;
        }
        // SAFETY: a zeroed frame is one the runtime fills: numbers and null pointers.
        let mut video: ffi::VideoFrame = unsafe { std::mem::zeroed() };
        // SAFETY: the instance is alive; the runtime allows null for the kinds not wanted.
        let kind = unsafe {
            (api.recv_capture)(
                instance,
                &mut video,
                ptr::null_mut(),
                ptr::null_mut(),
                WAIT_MS,
            )
        };
        if kind == ffi::FRAME_VIDEO {
            heard = Instant::now();
            // SAFETY: the runtime filled `video`, whose data stays valid until it is freed.
            let picture = unsafe { packed(&video, stats.frames.load(Ordering::Relaxed)) };
            // SAFETY: it was captured from this instance and is freed once.
            unsafe { (api.recv_free_video)(instance, &video) };
            if picture.is_some() {
                *locked(latest) = picture;
                stats.frames.fetch_add(1, Ordering::Relaxed);
            }
            continue;
        }
        // A source that sends nothing new keeps its connection: only one that left is given up.
        // SAFETY: the instance is alive.
        if unsafe { (api.recv_connections)(instance) } > 0 {
            heard = Instant::now();
        } else if kind == ffi::FRAME_ERROR || heard.elapsed() > GONE {
            break false;
        }
    };
    // SAFETY: the instance is alive and not used again.
    unsafe { (api.recv_destroy)(instance) };
    ended
}

/// The picture of `video` without the padding of its rows; `None` when it is not one asked for.
///
/// # Safety
/// `video.data` must be null or hold `height` rows of `stride` bytes.
unsafe fn packed(video: &ffi::VideoFrame, index: u64) -> Option<Frame> {
    let width = u32::try_from(video.width).ok().filter(|&w| w > 0)?;
    let height = u32::try_from(video.height).ok().filter(|&h| h > 0)?;
    let (row, stride) = (width as usize * 4, usize::try_from(video.stride).ok()?);
    if video.data.is_null() {
        return None;
    }
    // SAFETY: the caller's promise.
    let data = unsafe { std::slice::from_raw_parts(video.data, stride * height as usize) };
    if video.four_cc == ffi::UYVY {
        return Some(Frame {
            index,
            width,
            height,
            data: xhape_core::unpacked(data, stride, (width, height), false)?,
            yuv: Some(YUV),
            alpha: false,
        });
    }
    if stride < row || !matches!(video.four_cc, ffi::RGBA | ffi::RGBX) {
        return None;
    }
    let data = if stride == row {
        Arc::from(data)
    } else {
        let mut rows = Vec::with_capacity(row * height as usize);
        for line in data.chunks_exact(stride) {
            rows.extend_from_slice(&line[..row]);
        }
        Arc::from(rows)
    };
    Some(Frame {
        index,
        width,
        height,
        data,
        yuv: None,
        alpha: video.four_cc == ffi::RGBA,
    })
}

/// Who is watching a [`Sender`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Audience {
    pub receivers: u32,
    /// A receiver has it on air.
    pub program: bool,
    /// A receiver has it ready to go on air.
    pub preview: bool,
}

/// A source this computer offers to the network, until it is dropped. Pictures and sound may be
/// sent from different threads.
pub struct Sender {
    api: &'static Api,
    instance: ffi::Instance,
    /// The name receivers see it by.
    name: CString,
    /// The timecode of the last picture that had a new one, in the runtime's units, and when it was
    /// sent: the sound goes with the same clock.
    clock: Mutex<Option<(i64, Instant)>>,
    _open: Opened,
}

/// How a picture is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sent {
    /// Pictures a second, as numerator and denominator.
    pub rate: (u32, u32),
    /// The picture is transparent; its colours are not multiplied by it.
    pub alpha: bool,
    /// The show's timecode, as the time of day it reads; without one the runtime counts its own.
    pub timecode: Option<Duration>,
}

/// The runtime counts timecodes in tenths of a microsecond.
fn ticks(time: Duration) -> i64 {
    (time.as_nanos() / 100) as i64
}

// SAFETY: the runtime allows video, audio and queries of one sender from different threads.
unsafe impl Send for Sender {}
// SAFETY: as above.
unsafe impl Sync for Sender {}

impl Sender {
    /// Offers a source called `name`; receivers see it as `COMPUTER (name)`. `None` without a
    /// runtime, or when it refuses. `version` is the app's, told to receivers.
    pub fn new(name: &str, version: &str) -> Option<Self> {
        let api = api()?;
        let name = CString::new(name).ok()?;
        let create = ffi::SendCreate {
            name: name.as_ptr(),
            groups: ptr::null(),
            // The caller keeps the pace of both.
            clock_video: false,
            clock_audio: false,
        };
        // SAFETY: `create` and its string live through the call, which copies them.
        let instance = unsafe { (api.send_create)(&create) };
        if instance.is_null() {
            return None;
        }
        // SAFETY: the instance is alive; the runtime answers a source of its own, valid as long as it.
        let name = unsafe {
            let source = (api.send_source)(instance);
            if source.is_null() || (*source).name.is_null() {
                name
            } else {
                CStr::from_ptr((*source).name).to_owned()
            }
        };
        locked(&OWN).push(name.clone());
        let sender = Self {
            api,
            instance,
            name,
            clock: Mutex::new(None),
            _open: Opened::new(),
        };
        let product = CString::new(format!(
            r#"<ndi_product long_name="Xhape" short_name="Xhape" manufacturer="Xhape" version="{version}" session="default" model_name="Xhape" serial=""/>"#
        ))
        .ok()?;
        let metadata = ffi::MetadataFrame {
            length: 0,
            timecode: ffi::SYNTHESIZE,
            data: product.as_ptr().cast_mut(),
        };
        // SAFETY: the runtime copies the string (length 0: it is nul-terminated) and does not
        // write to it.
        unsafe { (api.send_add_metadata)(instance, &metadata) };
        Some(sender)
    }

    /// Sends a picture of `rgba` packed pixels as `sent` says. It is compressed before this returns. A
    /// picture that is not `width * height` is left out.
    pub fn video(&self, (width, height): (u32, u32), rgba: &[u8], sent: Sent) {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            return;
        }
        let timecode = sent.timecode.map(ticks);
        {
            let mut clock = locked(&self.clock);
            if clock.map(|(last, _)| last) != timecode {
                *clock = timecode.map(|timecode| (timecode, Instant::now()));
            }
        }
        let frame = ffi::VideoFrame {
            width: width as i32,
            height: height as i32,
            four_cc: if sent.alpha { ffi::RGBA } else { ffi::RGBX },
            rate_n: sent.rate.0 as i32,
            rate_d: sent.rate.1 as i32,
            // 0: the pixels are square.
            aspect: 0.0,
            format: ffi::PROGRESSIVE,
            timecode: timecode.unwrap_or(ffi::SYNTHESIZE),
            data: rgba.as_ptr().cast_mut(),
            stride: (width * 4) as i32,
            metadata: ptr::null(),
            timestamp: 0,
        };
        // SAFETY: the instance is alive, and the synchronous call only reads the pixels, whose
        // length was checked, and is done with them when it returns.
        unsafe { (self.api.send_video)(self.instance, &frame) };
    }

    /// Sends stereo sound: `planar` is every left sample, then every right one, at `rate` Hz.
    pub fn audio(&self, planar: &[f32], rate: u32) {
        let samples = planar.len() / 2;
        if samples == 0 {
            return;
        }
        let frame = ffi::AudioFrame {
            rate: rate as i32,
            channels: 2,
            samples: samples as i32,
            timecode: locked(&self.clock).map_or(ffi::SYNTHESIZE, |(timecode, since)| {
                timecode + ticks(since.elapsed())
            }),
            data: planar.as_ptr().cast_mut(),
            channel_stride: (samples * size_of::<f32>()) as i32,
            metadata: ptr::null(),
            timestamp: 0,
        };
        // SAFETY: the instance is alive, and the call reads two channels of `samples` and is done
        // with them when it returns.
        unsafe { (self.api.send_audio)(self.instance, &frame) };
    }

    /// Who is watching now.
    pub fn audience(&self) -> Audience {
        let mut tally = ffi::Tally::default();
        // SAFETY: the instance is alive; a wait of 0 answers at once.
        let receivers = unsafe {
            (self.api.send_tally)(self.instance, &mut tally, 0);
            (self.api.send_connections)(self.instance, 0)
        };
        Audience {
            receivers: receivers.max(0) as u32,
            program: tally.on_program,
            preview: tally.on_preview,
        }
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        let mut own = locked(&OWN);
        if let Some(at) = own.iter().position(|name| *name == self.name) {
            own.swap_remove(at);
        }
        drop(own);
        // SAFETY: the instance is alive and not used again.
        unsafe { (self.api.send_destroy)(self.instance) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn addresses_should_be_read_apart_and_refuse_what_is_not_one() {
        let two = addresses("10.0.0.8, 192.168.1.20").unwrap();
        assert_eq!(two.len(), 2);
        assert_eq!(two[1].to_string(), "192.168.1.20");
        assert_eq!(addresses("  "), Some(Vec::new()));
        assert_eq!(addresses("10.0.0.8,studio"), None);
    }

    fn video(data: &mut [u8], stride: i32, four_cc: u32) -> ffi::VideoFrame {
        // SAFETY: numbers and null pointers.
        let mut video: ffi::VideoFrame = unsafe { std::mem::zeroed() };
        (video.width, video.height, video.stride) = (1, 2, stride);
        (video.four_cc, video.data) = (four_cc, data.as_mut_ptr());
        video
    }

    #[test]
    fn a_picture_should_lose_the_padding_of_its_rows() {
        let mut data = [1, 2, 3, 4, 0, 0, 5, 6, 7, 8, 0, 0];
        let video = video(&mut data, 6, ffi::RGBA);
        // SAFETY: two rows of six bytes.
        let frame = unsafe { packed(&video, 7) }.unwrap();
        assert_eq!(&frame.data[..], [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(frame.yuv, None);
        assert_eq!((frame.index, frame.width, frame.height), (7, 1, 2));
        assert!(frame.alpha);
    }

    #[test]
    fn a_picture_of_luma_and_chroma_should_come_as_its_planes() {
        let mut data = [1, 2, 3, 4, 0, 0, 5, 6, 7, 8, 0, 0];
        let video = video(&mut data, 6, ffi::UYVY);
        // SAFETY: two rows of six bytes.
        let frame = unsafe { packed(&video, 7) }.unwrap();
        assert_eq!(&frame.data[..], [2, 6, 1, 3, 5, 7]);
        assert_eq!((frame.yuv, frame.alpha), (Some(YUV), false));
    }

    #[test]
    fn a_picture_in_another_format_should_be_left_out() {
        let mut data = [0; 8];
        let video = video(&mut data, 4, u32::from_le_bytes(*b"NV12"));
        // SAFETY: two rows of four bytes.
        assert_eq!(unsafe { packed(&video, 0) }, None);
    }

    #[test]
    fn a_source_that_is_not_there_should_have_no_picture() {
        // With or without a runtime on this computer.
        let receiver = Receiver::start("NOWHERE (nothing)", false);
        assert!(receiver.latest().is_none());
    }

    /// Sends a picture and receives it back on this computer:
    /// `NDI_RUNTIME_DIR_V6=<folder> cargo test -p xhape-ndi -- --ignored`.
    fn sent() -> Sent {
        Sent {
            rate: (50, 1),
            alpha: false,
            timecode: None,
        }
    }

    #[test]
    fn sound_should_be_two_sides_whatever_the_source_has() {
        // Three channels of two samples, with room for a third between them.
        let mut data = [0.1, 0.2, 9.0, 0.3, 0.4, 9.0, 0.5, 0.6, 9.0];
        let mut audio = ffi::AudioFrame {
            rate: 48_000,
            channels: 3,
            samples: 2,
            timecode: 0,
            data: data.as_mut_ptr(),
            channel_stride: 12,
            metadata: ptr::null(),
            timestamp: 0,
        };
        let read = |audio: &ffi::AudioFrame, count| {
            let mut out = Vec::new();
            // SAFETY: the runs above.
            unsafe { stereo(audio, count, &mut out) };
            out
        };
        assert_eq!(read(&audio, 2), [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(read(&audio, 3), [0.1, 0.2, 0.0, 0.3, 0.4, 0.0], "short");
        audio.channels = 1;
        assert_eq!(read(&audio, 2), [0.1, 0.2, 0.1, 0.2]);
        audio.data = ptr::null_mut();
        assert_eq!(read(&audio, 2), [0.0; 4]);
    }

    /// The transparency, the timecode, the small preview and the sound of a source, through the runtime.
    #[test]
    #[ignore = "needs the NDI runtime"]
    fn what_goes_with_a_picture_should_arrive() {
        let api = api().expect("no runtime");
        look_at(&addresses("127.0.0.1").unwrap());
        let sender = Sender::new("All of it", "0").unwrap();
        assert!(sender.name.to_string_lossy().contains("(All of it)"));
        let size = (1280, 720);
        let rgba = [200, 30, 60, 128].repeat(size.0 * size.1);
        let size = (size.0 as u32, size.1 as u32);
        let stop = Arc::new(AtomicBool::new(false));
        let name = sender.name.to_string_lossy().into_owned();
        // Its own sound is not heard, unless it is taken for another's.
        locked(&OWN).retain(|own| *own != sender.name);
        let sending = thread::spawn({
            let stop = Arc::clone(&stop);
            move || {
                let tone: Vec<f32> = [0.25; 960].into_iter().chain([-0.5; 960]).collect();
                let begun = Instant::now();
                let mut due = begun;
                while !stop.load(Ordering::Relaxed) {
                    let timecode = Some(Duration::from_secs(3_600) + begun.elapsed());
                    let sent = Sent {
                        alpha: true,
                        timecode,
                        ..sent()
                    };
                    sender.audio(&tone, 48_000);
                    sender.video(size, &rgba, sent);
                    due += Duration::from_millis(20);
                    thread::sleep(due.saturating_duration_since(Instant::now()));
                }
            }
        });
        let started = Instant::now();
        let until = |what: &str, ready: &dyn Fn() -> bool| {
            while !ready() {
                assert!(started.elapsed() < Duration::from_secs(30), "{what}");
                thread::sleep(Duration::from_millis(10));
            }
        };
        until("not found", &|| sources().contains(&name));
        let (whole, small) = (Receiver::start(&name, false), Receiver::start(&name, true));
        let heard = Arc::new(Mutex::new(Vec::new()));
        let into = Arc::clone(&heard);
        let _listener = Listener::start(
            &name,
            48_000,
            || 192,
            move |planar| locked(&into).push((planar[100], planar[292])),
        );
        until("no picture", &|| whole.latest().is_some());
        until("no preview", &|| small.latest().is_some());
        let near = |(l, r): (f32, f32)| (l - 0.25).abs() < 0.02 && (r + 0.5).abs() < 0.02;
        until("no sound", &|| {
            let heard = locked(&heard);
            heard.len() > 100 && heard.iter().rev().take(20).all(|at| near(*at))
        });
        let (whole, small) = (whole.latest().unwrap(), small.latest().unwrap());
        assert_eq!((whole.width, whole.height, whole.alpha), (1280, 720, true));
        assert!(whole.data[3].abs_diff(128) <= 4 && whole.data[0].abs_diff(200) <= 4);
        println!(
            "preview {}x{} alpha {}",
            small.width, small.height, small.alpha
        );
        assert!(small.width < 1280);

        // The timecode, read as another program does.
        let source = locked(&FINDER).sources(api);
        let source = source
            .iter()
            .find(|(found, _)| found.to_string_lossy() == name);
        let instance = connect(api, source.unwrap(), ffi::BANDWIDTH_HIGHEST);
        let hour = 3_600 * 10_000_000;
        let (mut seen, mut sounded) = (None, None);
        while seen.is_none() || sounded.is_none() {
            assert!(started.elapsed() < Duration::from_secs(40));
            // SAFETY: numbers and null pointers, which the runtime fills.
            let (mut video, mut audio) = unsafe {
                (
                    std::mem::zeroed::<ffi::VideoFrame>(),
                    std::mem::zeroed::<ffi::AudioFrame>(),
                )
            };
            // SAFETY: the instance is alive; the frames are left to the process's end.
            match unsafe {
                (api.recv_capture)(instance, &mut video, &mut audio, ptr::null_mut(), 100)
            } {
                ffi::FRAME_VIDEO => seen = Some(video.timecode),
                2 => sounded = Some(audio.timecode),
                _ => {}
            }
        }
        let (seen, sounded) = (seen.unwrap(), sounded.unwrap());
        assert!(seen > hour && seen < hour + 40 * 10_000_000, "{seen}");
        assert!((seen - sounded).abs() < 10_000_000, "{seen} {sounded}");
        // SAFETY: made above and not used again.
        unsafe { (api.recv_destroy)(instance) };
        stop.store(true, Ordering::Relaxed);
        sending.join().unwrap();
    }

    #[test]
    #[ignore = "needs the NDI runtime"]
    fn a_picture_sent_should_be_received() {
        assert!(available(), "no runtime");
        println!("runtime {}", version().unwrap());
        look_at(&addresses("127.0.0.1").unwrap());
        let sender = Sender::new("Loop back", "0").unwrap();
        let rgba = [200, 30, 60, 255].repeat(320 * 180);
        let ready = Arc::new(AtomicBool::new(false));
        let finding = thread::spawn({
            let ready = Arc::clone(&ready);
            move || {
                let started = Instant::now();
                let name = loop {
                    let found = sources()
                        .into_iter()
                        .find(|name| name.contains("Loop back"));
                    if let Some(name) = found {
                        break name;
                    }
                    assert!(started.elapsed() < Duration::from_secs(15), "not found");
                    thread::sleep(Duration::from_millis(100));
                };
                let receiver = Receiver::start(&name, false);
                while receiver.stats().frames.load(Ordering::Relaxed) < 10 {
                    assert!(started.elapsed() < Duration::from_secs(20), "no picture");
                    thread::sleep(Duration::from_millis(20));
                }
                let frame = receiver.latest();
                ready.store(true, Ordering::Relaxed);
                // Long enough for the sender to see the audience.
                thread::sleep(Duration::from_millis(500));
                frame
            }
        });
        let mut audience = Audience::default();
        while !finding.is_finished() {
            sender.video((320, 180), &rgba, sent());
            sender.audio(&[0.0; 1920], 48_000);
            if ready.load(Ordering::Relaxed) {
                audience = sender.audience();
            }
            thread::sleep(Duration::from_millis(20));
        }
        let frame = finding.join().unwrap().unwrap();
        assert_eq!((frame.width, frame.height, frame.alpha), (320, 180, false));
        let rgba = xhape_core::yuv_to_rgba(&frame.data, 320, 180, frame.yuv.unwrap());
        for (sent, got) in [200u8, 30, 60].iter().zip(&rgba[..3]) {
            assert!(sent.abs_diff(*got) <= 4, "{:?}", &rgba[..4]);
        }
        assert_eq!((audience.receivers, audience.program), (1, true));
    }
}
