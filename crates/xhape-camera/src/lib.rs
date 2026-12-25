//! The cameras of phones, tablets and other computers of the network. Their browser sends the picture through WebRTC,
//! and it is received here on a thread for each camera that keeps only the newest one, as `xhape-ndi` does with a
//! source.
//!
//! [`join`] answers the offer of a browser; who may do so is decided by the caller. A camera is known by its name, so a
//! clip finds it again after the phone reconnects. Its pictures are decoded only while a [`Receiver`] wants them, on a
//! thread of their own: the browser takes an answer that comes late for a slow network, and sends less. The threads
//! never log.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use socket2::SockRef;
use str0m::change::SdpOffer;
use str0m::format::Codec;
use str0m::media::{KeyframeRequestKind, MediaData, Mid};
use str0m::net::{Protocol, Receive};
use str0m::rtp::{Extension, ExtensionMap};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig, RtcError};
use xhape_capture::Decoder;

pub use xhape_capture::Planes;

/// Cameras at once: each takes a thread and, while it is shown, the work of decoding it.
const MAX_CAMERAS: usize = 8;
/// A camera that sends nothing for this long is gone; its page connects again by itself.
const SILENT_FOR: Duration = Duration::from_secs(8);
/// How often it is asked whether the camera may go on.
const CHECK_EVERY: Duration = Duration::from_millis(500);
/// The least time between two requests of a whole picture, which are large.
const KEY_EVERY: Duration = Duration::from_millis(500);
/// Pictures that wait to be decoded at most: beyond them this computer cannot keep up, and it is better to miss some
/// than to show them late.
const WAITING: usize = 6;
/// What the socket keeps while the thread is not looking: a whole picture that comes at once. Windows has 64 KB.
const SOCKET_BUFFER: usize = 1 << 20;
/// What the browser begins with, and what it never goes under, in kilobits a second. By itself it begins at 300, as if
/// over the Internet, takes many seconds to reach a sharp picture, and goes down when a Wi-Fi loses a packet.
const RAMP: &str = "x-google-start-bitrate=6000;x-google-min-bitrate=2500";
/// The largest datagram there is.
const DATAGRAM: usize = 65_535;

/// The number of the next picture, of any camera: one that comes back never repeats those it had.
static PICTURES: AtomicU64 = AtomicU64::new(1);
static CAMERAS: Mutex<Vec<Arc<Camera>>> = Mutex::new(Vec::new());
/// The names a [`Receiver`] is open for.
static WANTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Camera {
    /// The device it belongs to.
    device: String,
    name: String,
    latest: Mutex<Option<Arc<Planes>>>,
    /// The same device joined again, which ends this one.
    replaced: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The names of the cameras that are in.
pub fn sources() -> Vec<String> {
    let mut names: Vec<_> = lock(&CAMERAS).iter().map(|c| c.name.clone()).collect();
    names.sort();
    names
}

/// Wants the pictures of the camera `name`, whether it is there or comes later, until it is dropped.
pub struct Receiver {
    name: String,
    /// The last picture, kept when the camera leaves.
    last: Mutex<Option<Arc<Planes>>>,
}

impl Receiver {
    pub fn start(name: &str) -> Self {
        lock(&WANTED).push(name.to_owned());
        Self {
            name: name.to_owned(),
            last: Mutex::new(None),
        }
    }

    /// The newest picture, `None` until the first one arrives.
    pub fn latest(&self) -> Option<Arc<Planes>> {
        let new = lock(&CAMERAS)
            .iter()
            .find(|camera| camera.name == self.name)
            .and_then(|camera| lock(&camera.latest).clone());
        let mut last = lock(&self.last);
        if new.is_some() {
            *last = new;
        }
        last.clone()
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let mut wanted = lock(&WANTED);
        if let Some(at) = wanted.iter().position(|name| *name == self.name) {
            wanted.swap_remove(at);
        }
    }
}

/// Why a camera cannot join.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// There are too many.
    Full,
    /// Its offer is not one to send video, or the network failed.
    Offer,
}

/// Lets the camera of `device` in as `name`, answering the SDP `offer` of its browser with another. `local` is the
/// address of this computer that the browser reaches. The camera goes on while `may_go_on` says so, which is asked
/// twice a second on the thread of the camera and dropped when it ends.
pub fn join(
    device: &str,
    name: &str,
    local: Ipv4Addr,
    offer: &str,
    may_go_on: impl FnMut() -> bool + Send + 'static,
) -> Result<String, Refused> {
    let offer = SdpOffer::from_sdp_string(offer).map_err(|_| Refused::Offer)?;
    let socket = UdpSocket::bind((local, 0)).map_err(|_| Refused::Offer)?;
    // A smaller one also works.
    let _ = SockRef::from(&socket).set_recv_buffer_size(SOCKET_BUFFER);
    let address = socket.local_addr().map_err(|_| Refused::Offer)?;
    let mut rtc = config().build(Instant::now());
    let candidate = Candidate::host(address, Protocol::Udp).map_err(|_| Refused::Offer)?;
    rtc.add_local_candidate(candidate);
    let answer = rtc
        .sdp_api()
        .accept_offer(offer)
        .map_err(|_| Refused::Offer)?;

    let camera = enter(device, name)?;
    let session = Session {
        rtc,
        socket,
        address,
        video: None,
        camera: Entered(camera),
        decoder: None,
        key_asked: None,
    };
    thread::Builder::new()
        .name("xhape-camera".into())
        .spawn(move || session.run(may_go_on))
        .map_err(|_| Refused::Offer)?;
    Ok(ramped(&answer.to_sdp_string()))
}

/// The SDP `answer` with [`RAMP`] in the parameters of H.264 and VP8, where Chrome and Safari look for it.
fn ramped(answer: &str) -> String {
    let mut said = String::with_capacity(answer.len() + 1024);
    for line in answer.split_inclusive('\n') {
        said.push_str(line);
        let codec = line
            .strip_prefix("a=rtpmap:")
            .and_then(|codec| codec.split_once(' '));
        if let Some((number, name)) = codec
            && (name.starts_with("H264/") || name.starts_with("VP8/"))
        {
            said.push_str(&format!("a=fmtp:{number} {RAMP}\r\n"));
        }
    }
    said
}

/// What is asked of a browser: H.264, which phones encode in hardware, or else VP8.
fn config() -> RtcConfig {
    // Without the extension that says how the phone is held, the browser turns the picture itself.
    let mut extensions = ExtensionMap::empty();
    extensions.set(2, Extension::AbsoluteSendTime);
    extensions.set(3, Extension::TransportSequenceNumber);
    extensions.set(4, Extension::RtpMid);
    let mut config = RtcConfig::new()
        .set_crypto_provider(Arc::new(str0m::crypto::from_feature_flags()))
        .clear_codecs()
        .set_extension_map(extensions);
    // Each profile, at level 5.1: phones lower the size or the rate to what the level allows.
    let codecs = config.codec_config();
    for (at, profile) in [0x42_e033, 0x42_0033, 0x4d_0033, 0x64_0033]
        .into_iter()
        .enumerate()
    {
        let first = 100 + 4 * at as u8;
        codecs.add_h264(first.into(), Some((first + 1).into()), true, profile);
        codecs.add_h264((first + 2).into(), Some((first + 3).into()), false, profile);
    }
    config.enable_vp8(true)
}

/// Lists the camera, in the place of another of the same device, under a name no other has.
fn enter(device: &str, name: &str) -> Result<Arc<Camera>, Refused> {
    let mut cameras = lock(&CAMERAS);
    cameras.retain(|camera| {
        let same = camera.device == device;
        if same {
            camera.replaced.store(true, Ordering::Relaxed);
        }
        !same
    });
    if cameras.len() >= MAX_CAMERAS {
        return Err(Refused::Full);
    }
    let taken = |name: &str| cameras.iter().any(|camera| camera.name == name);
    let name = std::iter::once(name.to_owned())
        .chain((2..).map(|n| format!("{name} ({n})")))
        .find(|name| !taken(name))
        .unwrap_or_default();
    let camera = Arc::new(Camera {
        device: device.to_owned(),
        name,
        latest: Mutex::new(None),
        replaced: AtomicBool::new(false),
    });
    cameras.push(Arc::clone(&camera));
    Ok(camera)
}

/// A camera on the list, taken off when dropped.
struct Entered(Arc<Camera>);

impl Drop for Entered {
    fn drop(&mut self) {
        lock(&CAMERAS).retain(|camera| !Arc::ptr_eq(camera, &self.0));
    }
}

struct Session {
    rtc: Rtc,
    socket: UdpSocket,
    address: SocketAddr,
    video: Option<Mid>,
    camera: Entered,
    /// `None` while nobody wants the pictures, and until a whole one arrives.
    decoder: Option<(Codec, Decoding)>,
    key_asked: Option<Instant>,
}

impl Session {
    /// Receives until the camera leaves or may not go on. An error of the connection ends it too: the page tries again.
    fn run(mut self, mut may_go_on: impl FnMut() -> bool) {
        let mut buffer = vec![0; DATAGRAM];
        let mut heard = Instant::now();
        let mut checked = Instant::now();
        while self.rtc.is_alive() && heard.elapsed() < SILENT_FOR {
            if checked.elapsed() >= CHECK_EVERY {
                checked = Instant::now();
                if self.camera.0.replaced.load(Ordering::Relaxed) || !may_go_on() {
                    self.say_goodbye();
                    return;
                }
            }
            let Ok(until) = self.answer() else { return };
            match self.receive(&mut buffer, until) {
                Ok(true) => heard = Instant::now(),
                Ok(false) => {}
                Err(_) => return,
            }
        }
    }

    /// Tells the page, so that it does not wait to find out.
    fn say_goodbye(&mut self) {
        if self.rtc.close().is_ok() {
            let _ = self.answer();
        }
    }

    /// Sends and handles what there is, and answers until when to wait for more.
    fn answer(&mut self) -> Result<Instant, RtcError> {
        loop {
            match self.rtc.poll_output()? {
                Output::Timeout(until) => return Ok(until),
                // A datagram that is not sent is one that got lost.
                Output::Transmit(sent) => {
                    let _ = self.socket.send_to(&sent.contents, sent.destination);
                }
                Output::Event(Event::MediaAdded(media)) => self.video = Some(media.mid),
                Output::Event(Event::MediaData(data)) => self.show(&data),
                Output::Event(_) => {}
            }
        }
    }

    /// Waits for a datagram until `until`; whether one of this camera came.
    fn receive(&mut self, buffer: &mut [u8], until: Instant) -> Result<bool, RtcError> {
        let wait = until
            .saturating_duration_since(Instant::now())
            .clamp(Duration::from_millis(1), CHECK_EVERY);
        self.socket.set_read_timeout(Some(wait))?;
        let received = self.socket.recv_from(buffer);
        let now = Instant::now();
        if let Ok((length, source)) = received
            && let Ok(contents) = buffer[..length].try_into()
        {
            let input = Input::Receive(
                now,
                Receive {
                    proto: Protocol::Udp,
                    source,
                    destination: self.address,
                    contents,
                },
            );
            // Anybody can send to the port.
            if self.rtc.accepts(&input) {
                self.rtc.handle_input(input)?;
                return Ok(true);
            }
        } else if let Err(error) = received
            // Windows answers "reset" when a datagram sent before found nobody.
            && !matches!(
                error.kind(),
                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::ConnectionReset | ErrorKind::Interrupted
            )
        {
            return Err(error.into());
        }
        self.rtc.handle_input(Input::Timeout(now))?;
        Ok(false)
    }

    /// Decodes a picture, when somebody wants it.
    fn show(&mut self, data: &MediaData) {
        if !lock(&WANTED).contains(&self.camera.0.name) {
            self.decoder = None;
            return;
        }
        let codec = data.params.spec().codec;
        let same = self.decoder.as_ref().is_some_and(|(old, _)| *old == codec);
        if !same || !data.contiguous {
            self.decoder = None;
            // What comes before a whole picture is only changes of one that is not here.
            if !data.is_keyframe() {
                self.ask_for_key();
                return;
            }
            self.decoder = Decoding::start(codec, &self.camera.0).map(|decoding| (codec, decoding));
        }
        // It failed, or it has too much to do: it goes on from the next whole picture.
        if let Some((_, decoding)) = &self.decoder
            && decoding.packets.try_send(Arc::clone(&data.data)).is_err()
        {
            self.decoder = None;
            self.ask_for_key();
        }
    }

    fn ask_for_key(&mut self) {
        if self.key_asked.is_some_and(|at| at.elapsed() < KEY_EVERY) {
            return;
        }
        self.key_asked = Some(Instant::now());
        if let Some(mut writer) = self.video.and_then(|mid| self.rtc.writer(mid)) {
            let _ = writer.request_keyframe(None, KeyframeRequestKind::Pli);
        }
    }
}

/// The thread that decodes what a camera sends. It ends with this, or when a packet cannot be decoded.
struct Decoding {
    packets: SyncSender<Arc<[u8]>>,
}

impl Decoding {
    fn start(codec: Codec, camera: &Arc<Camera>) -> Option<Self> {
        let mut decoder = Decoder::new(match codec {
            Codec::H264 => xhape_capture::Codec::H264,
            Codec::Vp8 => xhape_capture::Codec::Vp8,
            _ => return None,
        })?;
        let camera = Arc::clone(camera);
        let (packets, coming) = mpsc::sync_channel::<Arc<[u8]>>(WAITING);
        let decode = move || {
            while let Ok(packet) = coming.recv() {
                // Of those that came together only the last is shown.
                for packet in std::iter::once(packet).chain(coming.try_iter().take(WAITING)) {
                    if decoder.decode(&packet).is_err() {
                        return;
                    }
                }
                let index = PICTURES.fetch_add(1, Ordering::Relaxed);
                if let Some(picture) = decoder.picture(index) {
                    *lock(&camera.latest) = Some(Arc::new(picture));
                }
            }
        };
        thread::Builder::new()
            .name("xhape-camera-decode".into())
            .spawn(decode)
            .ok()?;
        Some(Self { packets })
    }
}

#[cfg(test)]
mod tests;
