use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::Instant;

use ffmpeg_next::codec::context::Context as CodecContext;
use ffmpeg_next::format::{Pixel, context::Input};
use ffmpeg_next::media::Type;
use ffmpeg_next::software::scaling::{Context as Scaler, Flags};
use std::cmp::Ordering;

use ffmpeg_next::ffi::AVHWDeviceType;
use ffmpeg_next::util::error::EAGAIN;
use ffmpeg_next::util::frame::side_data::Type as SideData;
use ffmpeg_next::{Rational, codec, decoder, frame};
use thiserror::Error;
use xhape_core::people::OnlyPeople;
use xhape_core::shapes::Shapes;
use xhape_core::strokes::Strokes;
use xhape_core::zeroed;
use xhape_text::Lettering;

use crate::mapping::Rate;

/// FFmpeg's own time base, in which a whole-file seek is given.
const AV_TIME_BASE: i64 = 1_000_000;

/// A target this many frames ahead or less is reached by decoding on; further away, by a seek.
/// It is about the gap between keyframes of a typical MP4, where seeking would not save work.
const DECODE_AHEAD: u64 = 48;

/// GPU frames the decoder keeps beyond what it needs itself: the frame before the one asked for
/// and one decoded past it are held while a frame is chosen, and a fixed pool (D3D11VA) would
/// otherwise run out.
const EXTRA_HW_FRAMES: i32 = 4;

/// The same for D3D12VA, whose frames stay in the GPU for the screens to read: each is held by the
/// frames in flight, the screens' last draws and the newest one decoded.
const EXTRA_D3D12_FRAMES: i32 = 16;

/// FFmpeg's name of the D3D12VA device (see `XHAPE_D3D12_DECODE`).
const D3D12: &str = "d3d12va";

/// Clips opened on D3D12VA, clips that went on without it, and frames copied to memory (by the
/// decoder when it could not share them, and by a screen that could not open them), since the app
/// started.
static D3D12_CLIPS: AtomicU64 = AtomicU64::new(0);
static D3D12_CLIP_FALLBACKS: AtomicU64 = AtomicU64::new(0);
static D3D12_FRAME_FALLBACKS: AtomicU64 = AtomicU64::new(0);
static D3D12_SCREEN_COPIES: AtomicU64 = AtomicU64::new(0);

/// What the D3D12VA decoding (D3D12 decoding on Windows) has done, for the app to log: this
/// crate never logs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct D3d12Stats {
    /// D3D12VA was asked for.
    pub requested: bool,
    /// Clips opened on D3D12VA.
    pub clips: u64,
    /// Clips that D3D12VA could not decode, which went on with D3D11VA or the CPU.
    pub clip_fallbacks: u64,
    /// Frames of D3D12VA clips that were copied to memory by the decoder instead of kept in the GPU.
    pub frame_fallbacks: u64,
    /// Shared frames copied to memory by any CPU consumer (`SharedPicture::planes`): CPU-drawn monitors, cards, screens that could not open them.
    pub screen_copies: u64,
}

/// A screen copied a shared frame to memory.
#[cfg(windows)]
pub(crate) fn count_screen_copy() {
    D3D12_SCREEN_COPIES.fetch_add(1, AtomicOrdering::Relaxed);
}

/// What the D3D12VA decoding has done since the app started.
pub fn d3d12_stats() -> D3d12Stats {
    D3d12Stats {
        requested: d3d12_requested(),
        clips: D3D12_CLIPS.load(AtomicOrdering::Relaxed),
        clip_fallbacks: D3D12_CLIP_FALLBACKS.load(AtomicOrdering::Relaxed),
        frame_fallbacks: D3D12_FRAME_FALLBACKS.load(AtomicOrdering::Relaxed),
        screen_copies: D3D12_SCREEN_COPIES.load(AtomicOrdering::Relaxed),
    }
}

/// Whether D3D12VA decoding is on (Windows only; see `XHAPE_D3D12_DECODE`).
fn d3d12_requested() -> bool {
    xhape_core::d3d12_decode_requested()
}

/// A D3D12VA device whose frames other devices can open; `None` when too many files are open on one.
#[cfg(windows)]
fn d3d12_device() -> Option<*mut ffmpeg_next::ffi::AVBufferRef> {
    crate::d3d12::has_room()
        .then(crate::d3d12::device)
        .flatten()
}

/// Whether the card decodes the video of `context` with D3D12VA (see [`crate::d3d12::takes`]).
#[cfg(windows)]
fn d3d12_takes(context: &CodecContext) -> bool {
    // SAFETY: the context is valid; these are plain fields, and the descriptors are static.
    let (width, height, depth) = unsafe {
        let raw = context.as_ptr();
        let format = ffmpeg_next::ffi::av_pix_fmt_desc_get((*raw).pix_fmt).as_ref();
        (
            (*raw).width,
            (*raw).height,
            format.map_or(8, |format| format.comp[0].depth),
        )
    };
    let side = |side| u32::try_from(side).unwrap_or(0);
    crate::d3d12::takes(context.id(), depth > 8, side(width), side(height))
}

#[cfg(not(windows))]
fn d3d12_takes(_: &CodecContext) -> bool {
    false
}

/// FFmpeg's D3D12VA device type, which only Windows uses (older FFmpeg headers do not have it).
#[cfg(windows)]
fn d3d12_kind() -> Option<AVHWDeviceType> {
    Some(AVHWDeviceType::AV_HWDEVICE_TYPE_D3D12VA)
}

#[cfg(not(windows))]
fn d3d12_kind() -> Option<AVHWDeviceType> {
    None
}

#[cfg(not(windows))]
fn d3d12_device() -> Option<*mut ffmpeg_next::ffi::AVBufferRef> {
    None
}

/// The GPU decoders tried on this system, best first.
#[cfg(target_os = "windows")]
const DEVICES: &[AVHWDeviceType] = &[
    AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA,
    AVHWDeviceType::AV_HWDEVICE_TYPE_DXVA2,
];
#[cfg(target_os = "macos")]
const DEVICES: &[AVHWDeviceType] = &[AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX];
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const DEVICES: &[AVHWDeviceType] = &[
    AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
    AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA,
];

/// Where a file's frames are decoded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Decoding {
    /// On the CPU: the file was opened without acceleration, the codec has no GPU decoder here,
    /// or the GPU failed and decoding went on without it.
    #[default]
    Software,
    /// On the GPU, through FFmpeg's device of this name (`d3d11va`, `videotoolbox`, `vaapi`...).
    Hardware(&'static str),
    /// On the GPU as a texture: the file is compressed as the GPU's own block format (`dxt1`,
    /// `dxt5`, `bc7`, `ycocg` or `ycocg+alpha`),
    /// so the CPU only undoes the file's light compression and the blocks are uploaded as they are.
    Texture(&'static str),
}

#[derive(Debug, Error)]
pub enum VideoError {
    #[error("FFmpeg: {0}")]
    Ffmpeg(#[from] ffmpeg_next::Error),
    #[error("the file has no video stream")]
    NoVideo,
    #[error("the file has no sound")]
    NoSound,
    #[error("the video stream has no frame rate")]
    NoRate,
    #[error("the decoding thread could not start: {0}")]
    Thread(#[from] std::io::Error),
    #[error("the thumbnails could not be encoded: {0}")]
    Encode(String),
    #[error("the SVG could not be read: {0}")]
    Svg(String),
    #[error("this FFmpeg cannot write HAP")]
    NoHap,
    #[error("the conversion was cancelled")]
    Cancelled,
    #[error("a DXV packet is invalid: {0}")]
    Dxv(&'static str),
    #[error("a HAP packet is invalid: {0}")]
    Hap(&'static str),
    #[error("frame {index} is past the end of the video ({frames} frames)")]
    PastEnd { index: u64, frames: u64 },
}

/// What a video file holds, read when it is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub rate: Rate,
    /// Frames in the stream: the container's count, or its duration at `rate` when it has none.
    pub frames: u64,
    /// FFmpeg's short name of the codec, e.g. `h264`, `hevc`, `hap`, `prores`.
    pub codec: String,
    /// The codec's profile when it is worth telling (H.264: `Baseline`, `High`...).
    pub profile: Option<String>,
    pub has_audio: bool,
    /// The picture carries transparency: an alpha channel (ProRes 4444, HAP Alpha, PNG, QuickTime
    /// Animation) or a WebM alpha track.
    pub alpha: bool,
}

/// What a picture is when the GPU takes it as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Texture {
    /// DXT1: opaque, 8 bytes a block.
    Bc1,
    /// DXT5: with alpha, 16 bytes a block.
    Bc3,
    /// BC7, with alpha, 16 bytes a block (HAP R).
    Bc7,
    /// Scaled YCoCg in a BC3 texture, opaque, 16 bytes a block (HAP Q): the GPU turns it into
    /// colour.
    Ycocg,
    /// [`Texture::Ycocg`] followed by a BC4 texture with the alpha, 8 bytes a block (HAP Q Alpha).
    YcocgAlpha,
    /// NV12 or P010, opaque: the luma plane then the interleaved chroma plane, rows without
    /// padding (see [`xhape_core::yuv_len`]), and how the GPU turns them into colour.
    Yuv(xhape_core::YuvFormat),
}

impl Texture {
    /// Whether the picture can be transparent.
    pub(crate) fn alpha(self) -> bool {
        matches!(self, Self::Bc3 | Self::Bc7 | Self::YcocgAlpha)
    }

    /// Bytes of a texture of this kind, `width` and `height` being multiples of 4 for the BC kinds.
    pub(crate) fn len(self, width: u32, height: u32) -> usize {
        match self {
            Self::Bc1 => xhape_core::bc1_len(width, height),
            Self::Bc3 => xhape_core::bc3_len(width, height),
            Self::Bc7 => xhape_core::bc7_len(width, height),
            Self::Ycocg => xhape_core::ycocg_len(width, height, false),
            Self::YcocgAlpha => xhape_core::ycocg_len(width, height, true),
            Self::Yuv(format) => xhape_core::yuv_len(width, height, format),
        }
    }
}

/// A picture as what to draw, for the GPU to do it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drawing {
    /// Lines and fills along slices.
    Strokes(Arc<Strokes>),
    Letters(Arc<Lettering>),
    /// Bars, lines and particles.
    Shapes(Arc<Shapes>),
    People(Arc<OnlyPeople>),
}

/// One decoded picture, packed RGBA (4 bytes a pixel, rows without padding), or a texture (BC1, BC3
/// or YUV: `texture`, with `rgba` empty). Read the pixels with [`Frame::rgba`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub index: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    /// The picture as blocks of the GPU's own format, for it to take as they are.
    pub texture: Option<(Texture, Arc<[u8]>)>,
    /// The picture still in the GPU texture it was decoded into (D3D12VA) or received in (Spout), with
    /// `rgba` empty: the screens that can open it do, and [`Frame::rgba`] copies it to memory for the rest.
    pub shared: Option<Arc<dyn xhape_core::SharedPicture>>,
    /// The picture as what to draw, with `rgba` empty: the GPU draws it, and [`Frame::rgba`] does for the rest.
    pub drawing: Option<Drawing>,
    /// It has an alpha channel: where it is not opaque, what is below it shows.
    pub alpha: bool,
}

impl Frame {
    /// The pixels as packed RGBA, decoded on the CPU when the frame is a texture.
    pub fn rgba(&self) -> Cow<'_, [u8]> {
        if let Some(shared) = &self.shared {
            let mut out = Vec::new();
            shared.rgba_into(self.width, self.height, &mut out);
            return Cow::Owned(out);
        }
        match &self.drawing {
            Some(Drawing::Strokes(strokes)) => {
                let mut out = Vec::new();
                strokes.rgba_into(self.width, self.height, &mut out);
                return Cow::Owned(out);
            }
            Some(Drawing::Letters(letters)) => return Cow::Owned(letters.rgba()),
            Some(Drawing::Shapes(shapes)) => {
                let mut out = Vec::new();
                shapes.rgba_into(self.width, self.height, &mut out);
                return Cow::Owned(out);
            }
            Some(Drawing::People(people)) => return people.rgba(),
            None => {}
        }
        match &self.texture {
            Some((Texture::Bc1, blocks)) => {
                Cow::Owned(xhape_core::bc1_to_rgba(blocks, self.width, self.height))
            }
            Some((Texture::Bc3, blocks)) => {
                Cow::Owned(xhape_core::bc3_to_rgba(blocks, self.width, self.height))
            }
            Some((Texture::Bc7, blocks)) => {
                Cow::Owned(xhape_core::bc7_to_rgba(blocks, self.width, self.height))
            }
            Some((kind @ (Texture::Ycocg | Texture::YcocgAlpha), blocks)) => {
                let mut out = Vec::new();
                let alpha = *kind == Texture::YcocgAlpha;
                xhape_core::ycocg_to_rgba_into(blocks, self.width, self.height, alpha, &mut out);
                Cow::Owned(out)
            }
            Some((Texture::Yuv(format), planes)) => Cow::Owned(xhape_core::yuv_to_rgba(
                planes,
                self.width,
                self.height,
                *format,
            )),
            None => Cow::Borrowed(&self.rgba),
        }
    }
}

/// An open video file that hands out any of its frames by index, exactly: a frame far from the last
/// one decoded is reached by seeking to the keyframe before it and decoding up to it.
pub struct VideoFile {
    input: Input,
    stream: usize,
    decoder: decoder::Video,
    scaler: Option<Scaler>,
    /// The size frames are converted to; `None` keeps the video's own.
    output: Option<(u32, u32)>,
    time_base: Rational,
    start_pts: i64,
    info: VideoInfo,
    /// The last frame handed out, returned again when asked for twice.
    last: Option<Frame>,
    /// A frame decoded past the one asked for (a gap in the timestamps), kept for the next call.
    ahead: Option<(u64, frame::Video)>,
    /// Index of the last frame the decoder produced; `None` right after opening or seeking.
    decoded: Option<u64>,
    /// The frame the last seek aimed at.
    sought: Option<u64>,
    /// No packet has been read since the file was opened: it is still at its start.
    untouched: bool,
    eof: bool,
    decoding: Decoding,
    /// The decoder holds a GPU device, even when FFmpeg went on on the CPU without it.
    gpu: bool,
    /// DXV or HAP, DXT1 or DXT5, read straight from the packets, as BC1 or BC3 blocks (see [`crate::dxv`], [`crate::haptex`]).
    direct: bool,
    /// Like `ahead`, for `direct`: the packet of a frame past the one asked for.
    ahead_packet: Option<(u64, Vec<u8>)>,
    /// Nanoseconds the last decoded frame spent in the GPU-to-memory copy; 0 without one.
    transfer_nanos: u64,
    /// Worker-local counters; taking a sample needs no lock or atomic on the decoder hot path.
    seeks: u64,
    source_pictures: u64,
    /// Keeps the frames of a D3D12VA decoder in the GPU, as shared pictures.
    #[cfg(windows)]
    sharer: Option<crate::d3d12::Sharer>,
}

impl VideoFile {
    /// Opens the file to decode on the CPU, as thumbnails do.
    pub fn open(path: &Path) -> Result<Self, VideoError> {
        Self::open_with(path, false, 0)
    }

    /// Opens the file to read what it is, or its first picture, with a single thread on the CPU. FFmpeg's own choice
    /// of threads decodes a picture ahead on each, which for a 4K video takes hundreds of MiB to show one.
    pub(crate) fn open_light(path: &Path) -> Result<Self, VideoError> {
        Self::open_with(path, false, 1)
    }

    /// Opens the file to decode on the GPU when this computer has a decoder for its codec, and on
    /// the CPU otherwise; a GPU that fails later hands over to the CPU on its own.
    pub fn open_accelerated(path: &Path) -> Result<Self, VideoError> {
        Self::open_with(path, true, 0)
    }

    /// `threads` are those of a decoder on the CPU; 0 leaves FFmpeg to choose.
    fn open_with(path: &Path, accelerate: bool, threads: i32) -> Result<Self, VideoError> {
        crate::init()?;
        let mut input = ffmpeg_next::format::input(path)?;
        let stream = input
            .streams()
            .best(Type::Video)
            .ok_or(VideoError::NoVideo)?;
        let index = stream.index();
        let time_base = stream.time_base();
        let rate = [stream.avg_frame_rate(), stream.rate()]
            .into_iter()
            .find(|r| r.numerator() > 0 && r.denominator() > 0)
            .ok_or(VideoError::NoRate)?;
        let rate = Rate::new(
            rate.numerator().unsigned_abs(),
            rate.denominator().unsigned_abs(),
        );
        let start_pts = Some(stream.start_time())
            .filter(|&t| t != ffmpeg_next::ffi::AV_NOPTS_VALUE)
            .unwrap_or(0);
        let frames = u64::try_from(stream.frames())
            .ok()
            .filter(|&n| n > 0)
            .or_else(|| {
                Some(ticks_to_index(stream.duration().max(0), time_base, rate)).filter(|&n| n > 0)
            })
            // Matroska and WebM keep no count or duration per stream: the container's duration.
            .unwrap_or_else(|| {
                let micros = ffmpeg_next::Rational::new(1, ffmpeg_next::ffi::AV_TIME_BASE);
                ticks_to_index(input.duration().max(0), micros, rate)
            })
            // A still image (PNG, JPEG...) has no length at all: it is one frame.
            .max(1);
        let parameters = stream.parameters();
        // FFmpeg's own VP8 and VP9 decoders leave a WebM alpha track out; libvpx's reads it.
        let alpha_decoder = (stream.metadata().get("alpha_mode") == Some("1"))
            .then(|| match parameters.id() {
                codec::Id::VP8 => ffmpeg_next::decoder::find_by_name("libvpx"),
                codec::Id::VP9 => ffmpeg_next::decoder::find_by_name("libvpx-vp9"),
                _ => None,
            })
            .flatten();
        let texture = if accelerate && matches!(parameters.id(), codec::Id::DXV | codec::Id::HAP) {
            let (width, height) = parameters_size(&parameters);
            let hap = parameters.id() == codec::Id::HAP;
            first_packet_texture(&mut input, index, start_pts, (width, height), hap)?
        } else {
            None
        };
        let direct = texture.is_some();
        let (decoder, decoding) = match alpha_decoder {
            Some(alpha) => (
                {
                    let mut context = CodecContext::from_parameters(parameters)?;
                    set_threads(&mut context, thread_override().unwrap_or(threads));
                    context.decoder().open_as(alpha)?.video()?
                },
                Decoding::Software,
            ),
            None => open_decoder(parameters, accelerate, d3d12_requested(), threads)?,
        };
        let codec = decoder.id().name().to_owned();
        let has_audio = input.streams().best(Type::Audio).is_some();
        let info = VideoInfo {
            width: decoder.width(),
            height: decoder.height(),
            rate,
            frames,
            codec,
            profile: match decoder.profile() {
                ffmpeg_next::codec::Profile::H264(profile) => Some(format!("{profile:?}")),
                _ => None,
            },
            has_audio,
            alpha: match texture {
                Some(texture) => texture.alpha(),
                None => alpha_decoder.is_some() || has_alpha(decoder.format()),
            },
        };
        Ok(Self {
            input,
            stream: index,
            decoder,
            scaler: None,
            output: None,
            time_base,
            start_pts,
            info,
            last: None,
            ahead: None,
            decoded: None,
            sought: None,
            // Looking at the first packet moved the file on.
            untouched: !direct,
            eof: false,
            decoding: match texture {
                Some(Texture::Bc1) => Decoding::Texture("dxt1"),
                Some(Texture::Bc7) => Decoding::Texture("bc7"),
                Some(Texture::Ycocg) => Decoding::Texture("ycocg"),
                Some(Texture::YcocgAlpha) => Decoding::Texture("ycocg+alpha"),
                // Only DXV and HAP are read as textures, which are BC1, BC3, BC7 or YCoCg.
                Some(_) => Decoding::Texture("dxt5"),
                None => decoding,
            },
            gpu: !direct && decoding != Decoding::Software,
            direct,
            ahead_packet: None,
            transfer_nanos: 0,
            seeks: 0,
            source_pictures: 0,
            #[cfg(windows)]
            sharer: (decoding == Decoding::Hardware(D3D12)).then(Default::default),
        })
    }

    /// Where the frames are decoded now.
    pub fn decoding(&self) -> Decoding {
        self.decoding
    }

    /// How long the last frame took to copy from the GPU to memory, 0 when it did not.
    pub fn transfer_nanos(&self) -> u64 {
        self.transfer_nanos
    }

    /// The file is DXV read straight from its packets, which has no inter-frame cost.
    pub(crate) fn is_direct(&self) -> bool {
        self.direct
    }

    /// Seek attempts and source pictures consumed since the last sample. DXV counts packets
    /// visited, including those skipped without unpacking; other codecs count decoder output.
    pub(crate) fn take_decode_work(&mut self) -> (u64, u64) {
        (
            std::mem::take(&mut self.seeks),
            std::mem::take(&mut self.source_pictures),
        )
    }

    /// Goes on decoding after the GPU failed, on the other GPU decoders when `hardware` (D3D12VA
    /// hands over to D3D11VA) and on the CPU when not: the next frame is found by a seek.
    fn fall_back(&mut self, hardware: bool) -> Result<(), VideoError> {
        let parameters = self
            .input
            .stream(self.stream)
            .ok_or(VideoError::NoVideo)?
            .parameters();
        (self.decoder, self.decoding) = open_decoder(parameters, hardware, false, 0)?;
        self.gpu = hardware && self.decoding != Decoding::Software;
        #[cfg(windows)]
        {
            self.sharer = None;
        }
        self.scaler = None;
        self.ahead = None;
        self.decoded = None;
        self.eof = false;
        Ok(())
    }

    /// Converts the frames to `width` x `height` from now on, e.g. for thumbnails.
    pub fn set_output_size(&mut self, width: u32, height: u32) {
        if self.direct {
            // Only the decoder converts sizes: go on with it, from a seek.
            self.direct = false;
            self.decoding = Decoding::Software;
            self.ahead_packet = None;
            self.decoded = None;
        }
        self.output = Some((width.max(1), height.max(1)));
    }

    pub fn info(&self) -> &VideoInfo {
        &self.info
    }

    /// The frame at `index`, counted from 0 at the video's own rate. When the stream skips that
    /// index (a gap in variable frame rate material), the frame before it is the one shown.
    pub fn frame(&mut self, index: u64) -> Result<Frame, VideoError> {
        if index >= self.info.frames {
            return Err(VideoError::PastEnd {
                index,
                frames: self.info.frames,
            });
        }
        if let Some(last) = &self.last {
            if last.index == index {
                return Ok(last.clone());
            }
            // A frame kept from a gap is on screen until the next one starts.
            if let Some(next) = self.ahead_index()
                && last.index < index
                && index < next
            {
                return Ok(Frame {
                    index,
                    ..last.clone()
                });
            }
        }
        self.transfer_nanos = 0;
        let frame = match self.decode(index) {
            Err(VideoError::Ffmpeg(_)) if self.gpu => {
                let d3d12 = self.decoding == Decoding::Hardware(D3D12);
                self.fall_back(d3d12)?;
                match self.decode(index) {
                    Err(VideoError::Ffmpeg(_)) if d3d12 && self.gpu => {
                        D3D12_CLIP_FALLBACKS.fetch_add(1, AtomicOrdering::Relaxed);
                        self.fall_back(false)?;
                        self.decode(index)?
                    }
                    decoded => {
                        D3D12_CLIP_FALLBACKS.fetch_add(u64::from(d3d12), AtomicOrdering::Relaxed);
                        decoded?
                    }
                }
            }
            decoded => decoded?,
        };
        self.last = Some(frame.clone());
        Ok(frame)
    }

    fn decode(&mut self, index: u64) -> Result<Frame, VideoError> {
        let on_course = self
            .decoded
            .is_some_and(|at| at < index && index - at <= DECODE_AHEAD);
        // A file just opened is at its first frame already. A still image (image2) must not be
        // sought there: the demuxer loses its only packet.
        let at_start = index == 0 && self.untouched;
        if !on_course && !at_start {
            self.seek(index)?;
        }
        if self.direct {
            return self.decode_direct(index);
        }
        let picture = self.decode_up_to(index)?;
        self.convert(index, &picture)
    }

    /// The index of the frame kept past the one asked for, if there is one.
    fn ahead_index(&self) -> Option<u64> {
        let packet = self.ahead_packet.as_ref().map(|(at, _)| *at);
        packet.or(self.ahead.as_ref().map(|(at, _)| *at))
    }

    /// [`Self::decode_up_to`] for `direct`: every packet is a whole frame, so the ones before
    /// `index` are not even unpacked.
    fn decode_direct(&mut self, index: u64) -> Result<Frame, VideoError> {
        let mut before = match self.ahead_packet.take() {
            Some((at, packet)) if at == index => return self.texture(index, &packet),
            Some((at, packet)) if at < index => Some(packet),
            Some(_) => {
                self.seek(index)?;
                None
            }
            None => None,
        };
        loop {
            let Some((at, packet)) = self.next_packet() else {
                let shown = before.ok_or(VideoError::PastEnd {
                    index,
                    frames: self.info.frames,
                })?;
                return self.texture(index, &shown);
            };
            self.decoded = Some(at);
            match at.cmp(&index) {
                Ordering::Less => before = Some(packet),
                Ordering::Equal => return self.texture(index, &packet),
                Ordering::Greater => match before {
                    Some(shown) => {
                        self.ahead_packet = Some((at, packet));
                        return self.texture(index, &shown);
                    }
                    // The container's keyframe index was off (see `reseek_before`).
                    None => {
                        let shown = self.sought.unwrap_or(index);
                        if shown == 0 {
                            return self.texture(index, &packet);
                        }
                        self.seek(shown.saturating_sub(DECODE_AHEAD))?;
                        return self.decode_direct(index);
                    }
                },
            }
        }
    }

    /// The next packet of the video stream with the index of its frame; `None` at the end.
    fn next_packet(&mut self) -> Option<(u64, Vec<u8>)> {
        self.untouched = false;
        let (start, time_base, rate) = (self.start_pts, self.time_base, self.info.rate);
        let next = self.input.packets().find_map(|(stream, packet)| {
            let data = packet.data()?;
            let pts = packet.pts().or(packet.dts()).unwrap_or(start);
            (stream.index() == self.stream).then(|| {
                (
                    ticks_to_index((pts - start).max(0), time_base, rate),
                    data.to_vec(),
                )
            })
        });
        self.source_pictures += u64::from(next.is_some());
        next
    }

    /// The frame at `index` out of `packet`, as the blocks in it.
    fn texture(&self, index: u64, packet: &[u8]) -> Result<Frame, VideoError> {
        let (width, height) = (self.info.width, self.info.height);
        let (texture, blocks) = texture_blocks(packet, width, height, self.info.codec == "hap")
            .unwrap_or(Err(VideoError::Dxv("the packet is not DXT1 or DXT5")))?;
        Ok(Frame {
            index,
            width,
            height,
            rgba: Arc::default(),
            texture: Some((texture, blocks)),
            shared: None,
            drawing: None,
            alpha: texture.alpha(),
        })
    }

    fn seek(&mut self, index: u64) -> Result<(), VideoError> {
        // FFmpeg tries the GPU again after every seek: once it has refused the stream, it is let go.
        if self.gpu && self.decoding == Decoding::Software {
            self.fall_back(false)?;
        }
        let pts = self.start_pts + index_to_ticks(index, self.time_base, self.info.rate);
        let ts = rescale(pts, self.time_base, Rational::new(1, AV_TIME_BASE as i32));
        // The keyframe at or before `ts` (FFmpeg takes the end of the range as inclusive).
        self.seeks += 1;
        self.input.seek(ts, ..ts)?;
        self.decoder.flush();
        self.ahead = None;
        self.ahead_packet = None;
        self.decoded = None;
        self.sought = Some(index);
        self.eof = false;
        Ok(())
    }

    /// Decodes until the frame at `index` or, if the stream has none there, the last one before it.
    fn decode_up_to(&mut self, index: u64) -> Result<frame::Video, VideoError> {
        let mut before = match self.ahead.take() {
            Some((at, picture)) if at == index => return Ok(picture),
            Some((at, picture)) if at < index => Some(picture),
            // Only a seek reaches an earlier frame.
            Some(_) => {
                self.seek(index)?;
                None
            }
            None => None,
        };
        loop {
            let mut picture = frame::Video::empty();
            match self.decoder.receive_frame(&mut picture) {
                Ok(()) => {
                    self.source_pictures += 1;
                    let at = self.index_of(&picture);
                    self.decoded = Some(at);
                    match at.cmp(&index) {
                        Ordering::Less => before = Some(picture),
                        Ordering::Equal => return Ok(picture),
                        Ordering::Greater => match before {
                            Some(shown) => {
                                self.ahead = Some((at, picture));
                                return Ok(shown);
                            }
                            None => return self.reseek_before(index, picture),
                        },
                    }
                }
                Err(ffmpeg_next::Error::Eof) => {
                    return before.ok_or(VideoError::PastEnd {
                        index,
                        frames: self.info.frames,
                    });
                }
                Err(ffmpeg_next::Error::Other { errno }) if errno == EAGAIN => self.feed()?,
                Err(err) => return Err(err.into()),
            }
        }
    }

    /// The first frame after a seek is already past `index`: the container's keyframe index was
    /// off. Seeking further back and decoding again finds the frame; when the seek was already at
    /// the start, the stream begins after `index` and its first frame is the one shown.
    fn reseek_before(
        &mut self,
        index: u64,
        first: frame::Video,
    ) -> Result<frame::Video, VideoError> {
        let shown = self.sought.unwrap_or(index);
        if shown == 0 {
            return Ok(first);
        }
        self.seek(shown.saturating_sub(DECODE_AHEAD))?;
        self.decode_up_to(index)
    }

    /// Sends the decoder the next packet of the video stream, or the end of the file.
    fn feed(&mut self) -> Result<(), VideoError> {
        if self.eof {
            return Err(ffmpeg_next::Error::Eof.into());
        }
        self.untouched = false;
        for (stream, packet) in self.input.packets() {
            if stream.index() == self.stream {
                self.decoder.send_packet(&packet)?;
                return Ok(());
            }
        }
        self.eof = true;
        self.decoder.send_eof()?;
        Ok(())
    }

    fn index_of(&self, picture: &frame::Video) -> u64 {
        let pts = picture
            .timestamp()
            .or(picture.pts())
            .unwrap_or(self.start_pts);
        ticks_to_index(
            (pts - self.start_pts).max(0),
            self.time_base,
            self.info.rate,
        )
    }

    fn convert(&mut self, index: u64, picture: &frame::Video) -> Result<Frame, VideoError> {
        // The next GPU decoder, D3D11VA, adds the grain (see `Self::frame`).
        if self.decoding == Decoding::Hardware(D3D12)
            && self.info.codec == "av1"
            && lacks_grain(picture)
        {
            return Err(ffmpeg_next::Error::DecoderNotFound.into());
        }
        // A D3D12VA frame stays in its texture, for the screens to open.
        #[cfg(windows)]
        if self.output.is_none()
            && let Some(frame) = self.share(index, picture)
        {
            return Ok(frame);
        }
        // A frame on the GPU is copied into memory first, in the GPU's own layout (NV12, P010).
        let copied;
        // SAFETY: `picture` is a valid frame; its `hw_frames_ctx` is only read.
        let picture = if unsafe { (*picture.as_ptr()).hw_frames_ctx.is_null() } {
            // FFmpeg goes on on the CPU by itself when the GPU cannot take this stream, with the one
            // thread that a GPU needs. That is an error, so that the next GPU decoder gets its turn or
            // the CPU all its threads (see `Self::frame`). A still image cannot be read twice.
            if self.decoding == Decoding::Hardware(D3D12) || (self.gpu && self.info.frames > 1) {
                return Err(ffmpeg_next::Error::DecoderNotFound.into());
            }
            self.decoding = Decoding::Software;
            picture
        } else {
            let mut memory = frame::Video::empty();
            // SAFETY: both frames are valid; FFmpeg allocates `memory`'s buffers.
            let started = Instant::now();
            let result = unsafe {
                ffmpeg_next::ffi::av_hwframe_transfer_data(memory.as_mut_ptr(), picture.as_ptr(), 0)
            };
            self.transfer_nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
            if result < 0 {
                return Err(ffmpeg_next::Error::from(result).into());
            }
            keep_colours(picture, &mut memory);
            copied = memory;
            &copied
        };
        // A full-size picture the GPU can convert is kept as it is: no scaling and no RGBA copy.
        if self.output.is_none()
            && let Some(frame) = yuv_frame(index, picture)
        {
            return Ok(frame);
        }
        let (source_width, source_height) = (picture.width(), picture.height());
        let (width, height) = self.output.unwrap_or((source_width, source_height));
        let row = width as usize * 4;
        // Same-size RGBA through swscale costs several ms per 1080p frame, so skip it when it
        // would only copy. `rgb0` (what HAP gives) has junk in the 4th byte: opaque it.
        if (width, height) == (source_width, source_height)
            && matches!(picture.format(), Pixel::RGBA | Pixel::RGBZ)
        {
            let mut rgba = pack_rows(picture.data(0), picture.stride(0), row, height as usize);
            if picture.format() == Pixel::RGBZ
                && let Some(bytes) = Arc::get_mut(&mut rgba)
            {
                bytes.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            }
            return Ok(Frame {
                texture: None,
                shared: None,
                drawing: None,
                index,
                width,
                height,
                rgba,
                alpha: has_alpha(picture.format()),
            });
        }
        let scaler = match &mut self.scaler {
            Some(scaler)
                if scaler.input().width == source_width
                    && scaler.input().height == source_height
                    && scaler.input().format == picture.format()
                    && (scaler.output().width, scaler.output().height) == (width, height) =>
            {
                scaler
            }
            slot => slot.insert(Scaler::get(
                picture.format(),
                source_width,
                source_height,
                Pixel::RGBA,
                width,
                height,
                // Area averaging keeps small pictures from shimmering; same size is a copy.
                if self.output.is_some() {
                    Flags::AREA
                } else {
                    Flags::BILINEAR
                },
            )?),
        };
        read_colours(scaler, picture);
        let mut rgba = frame::Video::empty();
        scaler.run(picture, &mut rgba)?;
        let packed = pack_rows(rgba.data(0), rgba.stride(0), row, height as usize);
        Ok(Frame {
            texture: None,
            shared: None,
            drawing: None,
            index,
            width,
            height,
            rgba: packed,
            alpha: has_alpha(picture.format()),
        })
    }
}

impl VideoFile {
    /// `picture` kept in its D3D12 texture; `None` when it is copied to memory instead.
    #[cfg(windows)]
    fn share(&mut self, index: u64, picture: &frame::Video) -> Option<Frame> {
        let sharer = self.sharer.as_mut()?;
        let started = Instant::now();
        let (width, height) = (picture.width(), picture.height());
        let shared = sharer.share(picture, |wide| {
            yuv_format(picture.color_space(), picture.color_range(), height, wide)
        });
        self.transfer_nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let Some(shared) = shared else {
            D3D12_FRAME_FALLBACKS.fetch_add(1, AtomicOrdering::Relaxed);
            return None;
        };
        Some(Frame {
            index,
            width,
            height,
            rgba: Arc::default(),
            texture: None,
            shared: Some(shared),
            drawing: None,
            alpha: false,
        })
    }
}

/// `picture` as a YUV texture when it is NV12 or P010 (8 or 10 bits, what a GPU decoder gives).
fn yuv_frame(index: u64, picture: &frame::Video) -> Option<Frame> {
    let wide = match picture.format() {
        Pixel::NV12 => false,
        Pixel::P010LE => true,
        _ => return None,
    };
    let (width, height) = (picture.width(), picture.height());
    let format = yuv_format(picture.color_space(), picture.color_range(), height, wide);
    let planes = pack_semi_planar(
        [picture.data(0), picture.data(1)],
        [picture.stride(0), picture.stride(1)],
        (width, height),
        wide,
    );
    Some(Frame {
        index,
        width,
        height,
        rgba: Arc::default(),
        texture: Some((Texture::Yuv(format), planes)),
        shared: None,
        drawing: None,
        alpha: false,
    })
}

/// Copies to `memory` how the colours of `picture` are read: a copy from the GPU carries only its samples.
fn keep_colours(picture: &frame::Video, memory: &mut frame::Video) {
    memory.set_color_space(picture.color_space());
    memory.set_color_range(picture.color_range());
}

/// Has `scaler` read the colours of a YUV `picture` as [`yuv_format`] says, like the GPU does. By
/// itself it takes every picture for BT.601.
fn read_colours(scaler: &mut Scaler, picture: &frame::Video) {
    use ffmpeg_next::ffi;
    use xhape_core::{YuvMatrix, YuvRange};
    // SAFETY: the descriptors are static; an unknown format has none.
    let descriptor = unsafe { ffi::av_pix_fmt_desc_get(picture.format().into()).as_ref() };
    if descriptor
        .is_none_or(|d| d.nb_components < 3 || d.flags & ffi::AV_PIX_FMT_FLAG_RGB as u64 != 0)
    {
        return;
    }
    let format = yuv_format(
        picture.color_space(),
        picture.color_range(),
        picture.height(),
        false,
    );
    let matrix = match format.matrix {
        YuvMatrix::Bt601 => ffi::SWS_CS_ITU601,
        YuvMatrix::Bt709 => ffi::SWS_CS_ITU709,
        YuvMatrix::Bt2020 => ffi::SWS_CS_BT2020,
    };
    let (mut from, mut to) = (std::ptr::null_mut(), std::ptr::null_mut());
    let (mut from_full, mut to_full) = (0, 0);
    let (mut brightness, mut contrast, mut saturation) = (0, 0, 0);
    // SAFETY: the context is valid and the tables are static or its own. swscale does nothing when
    // the values are those it has.
    unsafe {
        let context = scaler.as_mut_ptr();
        if ffi::sws_getColorspaceDetails(
            context,
            &mut from,
            &mut from_full,
            &mut to,
            &mut to_full,
            &mut brightness,
            &mut contrast,
            &mut saturation,
        ) >= 0
        {
            ffi::sws_setColorspaceDetails(
                context,
                ffi::sws_getCoefficients(matrix),
                i32::from(format.range == YuvRange::Full),
                to,
                to_full,
                brightness,
                contrast,
                saturation,
            );
        }
    }
}

/// How to read a picture's colours: the matrix and range it says, and when it says nothing, BT.709
/// from 720 lines up (BT.601 below) and limited range.
fn yuv_format(
    space: ffmpeg_next::color::Space,
    range: ffmpeg_next::color::Range,
    height: u32,
    wide: bool,
) -> xhape_core::YuvFormat {
    use ffmpeg_next::color::{Range, Space};
    use xhape_core::{YuvMatrix, YuvRange};
    let matrix = match space {
        Space::BT709 => YuvMatrix::Bt709,
        Space::BT470BG | Space::SMPTE170M => YuvMatrix::Bt601,
        Space::BT2020NCL | Space::BT2020CL => YuvMatrix::Bt2020,
        _ if height >= 720 => YuvMatrix::Bt709,
        _ => YuvMatrix::Bt601,
    };
    xhape_core::YuvFormat {
        wide,
        every_row: false,
        matrix,
        range: if range == Range::JPEG {
            YuvRange::Full
        } else {
            YuvRange::Limited
        },
    }
}

/// The luma plane then the chroma plane of a `width` x `height` picture, each row without the
/// padding of its stride; `wide` samples are two bytes.
pub(crate) fn pack_semi_planar(
    planes: [&[u8]; 2],
    strides: [usize; 2],
    (width, height): (u32, u32),
    wide: bool,
) -> Arc<[u8]> {
    let sample = if wide { 2 } else { 1 };
    let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
    let (luma, chroma) = (width as usize * sample, cw as usize * 2 * sample);
    let mut packed = zeroed(luma * height as usize + chroma * ch as usize);
    if let Some(bytes) = Arc::get_mut(&mut packed) {
        let (first, second) = bytes.split_at_mut(luma * height as usize);
        pack_into(first, planes[0], strides[0], luma);
        pack_into(second, planes[1], strides[1], chroma);
    }
    packed
}

fn parameters_size(parameters: &codec::Parameters) -> (u32, u32) {
    // SAFETY: the parameters are valid; `width` and `height` are plain fields.
    let raw = unsafe { &*parameters.as_ptr() };
    (raw.width.unsigned_abs(), raw.height.unsigned_abs())
}

/// The blocks of a DXV packet ([`crate::dxv`]) or, with `hap`, of a HAP one ([`crate::haptex`]).
fn texture_blocks(
    packet: &[u8],
    width: u32,
    height: u32,
    hap: bool,
) -> Option<Result<crate::dxv::Blocks, VideoError>> {
    if hap {
        crate::haptex::blocks(packet, width, height)
    } else {
        crate::dxv::blocks(packet, width, height)
    }
}

/// The kind of texture of the stream's first packet when it is DXV or HAP that [`texture_blocks`] reads. The
/// file is put back at its start after.
fn first_packet_texture(
    input: &mut Input,
    stream: usize,
    start_pts: i64,
    (width, height): (u32, u32),
    hap: bool,
) -> Result<Option<Texture>, VideoError> {
    let found = input
        .packets()
        .find(|(s, _)| s.index() == stream)
        .and_then(|(_, packet)| {
            texture_blocks(packet.data()?, width, height, hap)?
                .ok()
                .map(|(texture, _)| texture)
        });
    if found.is_some() {
        let ts = rescale(
            start_pts,
            input.stream(stream).ok_or(VideoError::NoVideo)?.time_base(),
            Rational::new(1, AV_TIME_BASE as i32),
        );
        input.seek(ts, ..ts)?;
    }
    Ok(found)
}

/// Whether pictures in `format` carry an alpha channel.
fn has_alpha(format: Pixel) -> bool {
    // SAFETY: the descriptors are static; an unknown format has none.
    let descriptor = unsafe { ffmpeg_next::ffi::av_pix_fmt_desc_get(format.into()).as_ref() };
    descriptor.is_some_and(|d| d.flags & ffmpeg_next::ffi::AV_PIX_FMT_FLAG_ALPHA as u64 != 0)
}

/// `XHAPE_DECODE_THREADS=<n>`: the decoder thread count to use instead of the default (0 is FFmpeg's
/// own choice), to compare memory and speed on a machine.
fn thread_override() -> Option<i32> {
    std::env::var("XHAPE_DECODE_THREADS")
        .ok()
        .and_then(|value| value.trim().parse::<i32>().ok())
        .filter(|threads| *threads >= 0)
}

/// Sets the decoder's thread count; 0 lets FFmpeg pick it. Its default is one thread, which leaves software
/// decoding (DXV and HAP slices, H.264 frames, ProRes, PNG, libvpx) on a single core.
fn set_threads(context: &mut CodecContext, threads: i32) {
    // SAFETY: the context is not open yet; `thread_count` is a plain field read when it opens.
    unsafe { (*context.as_mut_ptr()).thread_count = threads };
}

/// Packs `height` rows of `row` bytes out of a plane with `stride` bytes per line.
/// Written once into the shared slice, which is the frame's final buffer.
fn pack_rows(data: &[u8], stride: usize, row: usize, height: usize) -> Arc<[u8]> {
    let mut packed = zeroed(row * height);
    if let Some(bytes) = Arc::get_mut(&mut packed) {
        pack_into(bytes, data, stride, row);
    }
    packed
}

/// Copies the rows of a plane with `stride` bytes per line into `out`, `row` bytes each.
fn pack_into(out: &mut [u8], data: &[u8], stride: usize, row: usize) {
    if row == 0 {
        return;
    }
    for (y, line) in out.chunks_exact_mut(row).enumerate() {
        line.copy_from_slice(&data[y * stride..y * stride + row]);
    }
}

/// A decoder for a stream of `parameters`, on the GPU when `accelerate` and this computer has a
/// GPU decoder for its codec, and on the CPU otherwise.
///
/// With `d3d12`, D3D12VA is tried before the others (see [`d3d12_requested`]).
fn open_decoder(
    parameters: codec::Parameters,
    accelerate: bool,
    d3d12: bool,
    threads: i32,
) -> Result<(decoder::Video, Decoding), VideoError> {
    let mut context = CodecContext::from_parameters(parameters.clone())?;
    set_threads(&mut context, thread_override().unwrap_or(threads));
    let try_d3d12 = accelerate
        && d3d12
        && (codec::version() >= AVCODEC_9_1 || !coded_beyond_texture(&parameters))
        && d3d12_takes(&context);
    let device = (accelerate && !gpu_cannot_decode(&context))
        .then(|| gpu_device(context.id(), try_d3d12))
        .flatten();
    let Some((decoder, device, name)) = device else {
        return Ok((context.decoder().video()?, Decoding::Software));
    };
    if d3d12 && name != D3D12 {
        D3D12_CLIP_FALLBACKS.fetch_add(1, AtomicOrdering::Relaxed);
    }
    // A GPU decodes the pictures, so the threads would only add pictures and surfaces to hold: with
    // one the owner's 4K and 1080p clips took about 400 MiB less on Windows and played as before.
    set_threads(&mut context, thread_override().unwrap_or(1));
    let h264 = context.id() == codec::Id::H264;
    let av1 = context.id() == codec::Id::AV1;
    // SAFETY: the context is not open yet; it takes over the device reference and frees it.
    unsafe {
        let raw = context.as_mut_ptr();
        (*raw).hw_device_ctx = device;
        (*raw).extra_hw_frames = if name == D3D12 {
            EXTRA_D3D12_FRAMES
        } else {
            EXTRA_HW_FRAMES
        };
        if name == D3D12 && av1 {
            // Its pictures then say when they lack their film grain (see `lacks_grain`).
            (*raw).export_side_data |= ffmpeg_next::ffi::AV_CODEC_EXPORT_DATA_FILM_GRAIN;
        }
        if h264 {
            // Phone videos are tagged Baseline (not Constrained Baseline) without using FMO or
            // ASO, so GPUs decode them; FFmpeg's hwaccels refuse the profile unless told not to
            // and the file would silently fall back to the CPU.
            (*raw).hwaccel_flags |= ffmpeg_next::ffi::AV_HWACCEL_FLAG_ALLOW_PROFILE_MISMATCH;
        }
    }
    match context
        .decoder()
        .open_as(decoder)
        .and_then(|opened| opened.video())
    {
        Ok(decoder) => {
            D3D12_CLIPS.fetch_add(u64::from(name == D3D12), AtomicOrdering::Relaxed);
            Ok((decoder, Decoding::Hardware(name)))
        }
        Err(_) if name == D3D12 => {
            D3D12_CLIP_FALLBACKS.fetch_add(1, AtomicOrdering::Relaxed);
            open_decoder(parameters, true, false, threads)
        }
        Err(_) => open_decoder(parameters, false, false, threads),
    }
}

/// Whether `picture`, decoded with its film grain parameters exported, still has to get that grain, which AV1
/// adds after decoding: FFmpeg's D3D12VA leaves it out.
fn lacks_grain(picture: &frame::Video) -> bool {
    picture.side_data(SideData::FILM_GRAIN_PARAMS).is_some()
}

/// The least width and height given to a GPU: the largest minimum of NVIDIA's decoders (HEVC). On an RTX 4080 a
/// 64x36 AV1 or VP9 file took D3D12VA away from all the files open, and one this small costs the CPU nothing.
const GPU_MIN_SIDE: i32 = 144;

/// Whether GPUs do not decode the video of `context`: it is too small for them (see [`GPU_MIN_SIDE`]), or
/// an H.264 profile that they do not take: High 4:2:2 (122), High 4:4:4
/// Predictive (244, which lossless files use) and CAVLC 4:4:4 Intra (44). With the profile
/// mismatch allowed, drivers accept them and give wrong pictures, so they decode on the CPU.
fn gpu_cannot_decode(context: &CodecContext) -> bool {
    const UNSUPPORTED: [i32; 3] = [44, 122, 244];
    // SAFETY: the context is valid; these are plain fields.
    let (profile, width, height) = unsafe {
        let raw = context.as_ptr();
        ((*raw).profile, (*raw).width, (*raw).height)
    };
    // A size of 0 is one the file does not say: the decoder finds it.
    let small = |side| (1..GPU_MIN_SIDE).contains(&side);
    small(width)
        || small(height)
        || (context.id() == codec::Id::H264 && UNSUPPORTED.contains(&profile))
}

/// The version of libavcodec in FFmpeg 9.1.
const AVCODEC_9_1: u32 = 63 << 16 | 24 << 8;

/// Whether the pictures of `parameters` are coded larger than the texture that FFmpeg before 9.1 gives D3D12VA
/// for them. It makes the texture of the size shown, which only rounds up to 16 lines, and the driver
/// then removes the device, which is the one of the whole process: the app closed. HEVC pictures
/// coded in blocks of 32, as NVENC makes them, are 2176 lines for 2160 and 736 for 720. FFmpeg 9.1
/// takes the coded size: this is for a build with an older one, which the download falls back to.
fn coded_beyond_texture(parameters: &codec::Parameters) -> bool {
    if parameters.id() != codec::Id::HEVC {
        return false;
    }
    // The size coded is in the stream's header, which a decoder reads as it opens.
    let decoder = CodecContext::from_parameters(parameters.clone())
        .and_then(|context| context.decoder().video());
    decoder.is_ok_and(|decoder| {
        // SAFETY: the context is open; these are plain fields.
        let (shown, coded) = unsafe {
            let raw = decoder.as_ptr();
            (
                ((*raw).width, (*raw).height),
                ((*raw).coded_width, (*raw).coded_height),
            )
        };
        exceeds_texture(shown, coded)
    })
}

/// Whether a picture `coded` pixels wide and high does not fit a texture made for the size `shown`.
fn exceeds_texture(shown: (i32, i32), coded: (i32, i32)) -> bool {
    let rounded = |size: i32| (size + 15) & !15;
    coded.0 > rounded(shown.0) || coded.1 > rounded(shown.1)
}

/// The decoder of `codec` that can use a GPU. For AV1 FFmpeg gives dav1d first, which only knows the CPU.
/// Its own decoder is the one for GPUs, and gives an error without one: only dav1d is for the CPU.
fn gpu_decoder(codec: codec::Id) -> Option<ffmpeg_next::Codec> {
    match codec {
        codec::Id::AV1 => ffmpeg_next::decoder::find_by_name("av1"),
        _ => ffmpeg_next::decoder::find(codec),
    }
}

/// The [`gpu_decoder`] of `codec` and a GPU device it can decode on, with its name: the first of
/// [`DEVICES`] that the decoder supports and that opens on this computer, after D3D12VA if `d3d12`.
fn gpu_device(
    codec: codec::Id,
    d3d12: bool,
) -> Option<(
    ffmpeg_next::Codec,
    *mut ffmpeg_next::ffi::AVBufferRef,
    &'static str,
)> {
    let decoder = gpu_decoder(codec)?;
    let method = ffmpeg_next::ffi::AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32;
    let first = d3d12.then(d3d12_kind).flatten();
    first.iter().chain(DEVICES).find_map(|&kind| {
        // SAFETY: the configurations are static and read until the first null one.
        let supported = (0..).map_while(|i| unsafe {
            ffmpeg_next::ffi::avcodec_get_hw_config(decoder.as_ptr(), i).as_ref()
        });
        if !supported
            .into_iter()
            .any(|config| config.device_type == kind && config.methods & method != 0)
        {
            return None;
        }
        let device = if Some(kind) == d3d12_kind() {
            // Without one, the next kind has its turn.
            d3d12_device()?
        } else {
            #[cfg(target_os = "linux")]
            if kind == AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI && !crate::libva::ready() {
                return None;
            }
            let mut device = std::ptr::null_mut();
            let mut options = ffmpeg_next::Dictionary::new();
            if kind == AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI {
                // Without a GPU to open, FFmpeg goes on with libva-x11, and ends the process if it is missing.
                options.set("connection_type", "drm");
            }
            // SAFETY: on success `device` is a new reference that the caller owns. The options are only read.
            let opened = unsafe {
                ffmpeg_next::ffi::av_hwdevice_ctx_create(
                    &mut device,
                    kind,
                    std::ptr::null(),
                    options.as_mut_ptr(),
                    0,
                )
            };
            if opened < 0 || device.is_null() {
                return None;
            }
            device
        };
        // SAFETY: FFmpeg's names of device types are static strings.
        let name =
            unsafe { std::ffi::CStr::from_ptr(ffmpeg_next::ffi::av_hwdevice_get_type_name(kind)) };
        Some((decoder, device, name.to_str().unwrap_or("gpu")))
    })
}

/// `value` in time base `from`, in time base `to`, rounded to the nearest.
fn rescale(value: i64, from: Rational, to: Rational) -> i64 {
    let num = i128::from(value) * i128::from(from.numerator()) * i128::from(to.denominator());
    let den = i128::from(from.denominator()) * i128::from(to.numerator());
    i64::try_from((num + den / 2).div_euclid(den)).unwrap_or(i64::MAX)
}

/// The timestamp, in the stream's time base, at which frame `index` starts.
fn index_to_ticks(index: u64, time_base: Rational, rate: Rate) -> i64 {
    let num = i128::from(index) * i128::from(rate.den) * i128::from(time_base.denominator());
    let den = i128::from(rate.num) * i128::from(time_base.numerator());
    i64::try_from(num / den).unwrap_or(i64::MAX)
}

/// The frame a timestamp (from the stream's start) falls in, rounded to the nearest so a time base
/// that cannot hold the frame duration exactly (1/90000 at 29.97) still lands on the right frame.
fn ticks_to_index(ticks: i64, time_base: Rational, rate: Rate) -> u64 {
    let num = i128::from(ticks) * i128::from(time_base.numerator()) * i128::from(rate.num);
    let den = i128::from(time_base.denominator()) * i128::from(rate.den);
    u64::try_from((num + den / 2) / den).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exceeds_texture_should_hold_for_the_sizes_that_lost_the_device() {
        // Seen with HEVC of NVENC on an RTX 4080.
        for (shown, coded) in [(2160, 2176), (1200, 1216), (900, 928), (720, 736)] {
            assert!(exceeds_texture((1280, shown), (1280, coded)), "{shown}");
        }
        for (shown, coded) in [(2160, 2160), (2168, 2176), (1080, 1088), (1440, 1440)] {
            assert!(!exceeds_texture((1280, shown), (1280, coded)), "{shown}");
        }
    }

    #[test]
    fn coded_beyond_texture_should_read_the_coded_size_from_the_file() {
        let beyond = |file: &str| {
            let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
            let input = ffmpeg_next::format::input(&fixtures.join(file)).unwrap();
            let stream = input.streams().best(Type::Video).unwrap();
            coded_beyond_texture(&stream.parameters())
        };
        // 64 x 48 in blocks of 32: 64 lines are coded.
        assert!(beyond("hevc-tall.mp4"));
        assert!(!beyond("gray25.mp4"));
    }

    #[test]
    fn gpu_decoder_should_support_gpus_for_every_codec_documented() {
        crate::init().unwrap();
        for id in [
            codec::Id::H264,
            codec::Id::HEVC,
            codec::Id::VP9,
            codec::Id::AV1,
        ] {
            let decoder = gpu_decoder(id).unwrap();
            // SAFETY: the configurations are static; the first one is null when there is none.
            let config = unsafe { ffmpeg_next::ffi::avcodec_get_hw_config(decoder.as_ptr(), 0) };
            assert!(!config.is_null(), "{}", decoder.name());
        }
    }

    #[test]
    fn a_video_too_small_for_a_gpu_should_stay_on_the_cpu() {
        crate::init().unwrap();
        let refused = |width, height| {
            let mut context = CodecContext::new_with_codec(gpu_decoder(codec::Id::AV1).unwrap());
            // SAFETY: the context is not open; these are plain fields.
            unsafe {
                (*context.as_mut_ptr()).width = width;
                (*context.as_mut_ptr()).height = height;
            }
            gpu_cannot_decode(&context)
        };
        assert!(refused(64, 36) && refused(1920, 100) && refused(100, 1080));
        assert!(!refused(144, 144) && !refused(3840, 2160) && !refused(0, 0));
    }

    #[test]
    fn a_picture_with_grain_left_to_add_should_be_told_apart() {
        let mut picture = frame::Video::new(Pixel::NV12, 16, 16);
        assert!(!lacks_grain(&picture));
        picture.new_side_data(SideData::FILM_GRAIN_PARAMS, 8);
        assert!(lacks_grain(&picture));
    }

    /// FFmpeg's AV1 decoder has no pictures of its own to give when the GPU refuses the file.
    #[test]
    fn an_av1_file_the_gpu_refuses_should_go_on_on_the_cpu() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gray25-av1.mp4");
        let mut reference = VideoFile::open(&path).unwrap();
        let mut file = VideoFile::open(&path).unwrap();
        let parameters = file.input.stream(file.stream).unwrap().parameters();
        let context = CodecContext::from_parameters(parameters).unwrap();
        // With no device it refuses every picture, as with one that cannot decode AV1.
        file.decoder = context
            .decoder()
            .open_as(gpu_decoder(codec::Id::AV1).unwrap())
            .and_then(|opened| opened.video())
            .unwrap();
        file.decoding = Decoding::Hardware("none");
        file.gpu = true;
        for index in [0, 1, 30, 13] {
            let frame = file.frame(index).unwrap();
            assert_eq!(frame.rgba(), reference.frame(index).unwrap().rgba());
        }
        assert_eq!(file.decoding(), Decoding::Software);
    }

    #[test]
    fn semi_planar_packing_should_drop_the_padding_and_round_chroma_up() {
        // 3 x 3: luma rows of 3 in a stride of 4, then 2 chroma rows of 2 pairs in a stride of 6.
        let luma = [1, 2, 3, 9, 4, 5, 6, 9, 7, 8, 9, 9];
        let chroma = [10, 11, 12, 13, 9, 9, 14, 15, 16, 17, 9, 9];
        let packed = pack_semi_planar([&luma, &chroma], [4, 6], (3, 3), false);
        assert_eq!(
            &packed[..],
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17]
        );
        assert_eq!(
            packed.len(),
            xhape_core::yuv_len(
                3,
                3,
                xhape_core::YuvFormat {
                    wide: false,
                    every_row: false,
                    matrix: xhape_core::YuvMatrix::Bt709,
                    range: xhape_core::YuvRange::Limited
                }
            )
        );
        // 16-bit samples: every width is doubled.
        let luma = [1u8, 0, 2, 0, 9, 9, 3, 0, 4, 0, 9, 9];
        let chroma = [5u8, 0, 6, 0, 9, 9];
        let packed = pack_semi_planar([&luma, &chroma], [6, 6], (2, 2), true);
        assert_eq!(&packed[..], [1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0]);
    }

    #[test]
    fn the_matrix_and_range_should_follow_the_stream_or_its_height() {
        use ffmpeg_next::color::{Range, Space};
        use xhape_core::{YuvMatrix, YuvRange};
        let pick = |space, range, height| {
            let format = yuv_format(space, range, height, false);
            (format.matrix, format.range)
        };
        assert_eq!(
            pick(Space::BT709, Range::MPEG, 480),
            (YuvMatrix::Bt709, YuvRange::Limited)
        );
        assert_eq!(
            pick(Space::SMPTE170M, Range::JPEG, 1080),
            (YuvMatrix::Bt601, YuvRange::Full)
        );
        assert_eq!(pick(Space::BT470BG, Range::MPEG, 1080).0, YuvMatrix::Bt601);
        assert_eq!(
            pick(Space::BT2020NCL, Range::Unspecified, 2160),
            (YuvMatrix::Bt2020, YuvRange::Limited)
        );
        assert_eq!(
            pick(Space::Unspecified, Range::Unspecified, 720).0,
            YuvMatrix::Bt709
        );
        assert_eq!(
            pick(Space::Unspecified, Range::Unspecified, 576).0,
            YuvMatrix::Bt601
        );
    }

    /// The path a GPU decoder's NV12 frame takes: kept as planes, and read back as the right colour.
    #[test]
    fn an_nv12_picture_should_become_a_yuv_frame() {
        let (width, height) = (5, 3);
        let mut picture = frame::Video::new(Pixel::NV12, width, height);
        picture.set_color_space(ffmpeg_next::color::Space::BT709);
        picture.set_color_range(ffmpeg_next::color::Range::MPEG);
        let (stride0, stride1) = (picture.stride(0), picture.stride(1));
        picture.data_mut(0).fill(235);
        picture.data_mut(1).fill(128);
        // The last luma sample of the first row is black.
        picture.data_mut(0)[4] = 16;
        assert!(stride0 >= 5 && stride1 >= 6);
        let frame = yuv_frame(7, &picture).expect("NV12 is a YUV picture");
        let Some((Texture::Yuv(format), planes)) = &frame.texture else {
            panic!("the frame is a YUV texture");
        };
        assert!(!format.wide && frame.rgba.is_empty() && !frame.alpha);
        assert_eq!(planes.len(), 15 + 12);
        let rgba = frame.rgba();
        assert_eq!(&rgba[..4], [255, 255, 255, 255]);
        assert_eq!(&rgba[16..20], [0, 0, 0, 255]);
        let rgb = frame::Video::new(Pixel::RGBA, 2, 2);
        assert!(yuv_frame(0, &rgb).is_none());
    }

    /// A picture is the same colour whether the GPU decodes it (NV12, read by a shader) or the CPU
    /// (planar, read by swscale).
    #[test]
    fn swscale_should_read_the_colours_as_the_gpu_does() {
        use ffmpeg_next::color::{Range, Space};
        for (space, range, height) in [
            (Space::BT709, Range::MPEG, 64),
            (Space::SMPTE170M, Range::MPEG, 64),
            (Space::BT2020NCL, Range::MPEG, 64),
            (Space::BT709, Range::JPEG, 64),
            (Space::Unspecified, Range::Unspecified, 720),
        ] {
            let filled = |format, planes: &[&[u8]]| {
                let mut picture = frame::Video::new(format, 64, height);
                picture.set_color_space(space);
                picture.set_color_range(range);
                for (plane, samples) in planes.iter().enumerate() {
                    let data = picture.data_mut(plane);
                    for (at, byte) in data.iter_mut().enumerate() {
                        *byte = samples[at % samples.len()];
                    }
                }
                picture
            };
            let gpu = filled(Pixel::NV12, &[&[120], &[90, 170]]);
            let cpu = filled(Pixel::YUV420P, &[&[120], &[90], &[170]]);
            let expected = yuv_frame(0, &gpu).expect("NV12 is a YUV picture");
            let expected = expected.rgba();
            let mut scaler = Scaler::get(
                Pixel::YUV420P,
                64,
                height,
                Pixel::RGBA,
                64,
                height,
                Flags::BILINEAR,
            )
            .unwrap();
            // Twice, as the scaler is kept from one frame to the next.
            for _ in 0..2 {
                read_colours(&mut scaler, &cpu);
                let mut rgba = frame::Video::empty();
                scaler.run(&cpu, &mut rgba).unwrap();
                for (a, b) in rgba.data(0)[..4].iter().zip(&expected[..4]) {
                    assert!(
                        a.abs_diff(*b) <= 2,
                        "{space:?} {range:?} {height}: {:?} is not {:?}",
                        &rgba.data(0)[..4],
                        &expected[..4]
                    );
                }
            }
        }
    }

    #[test]
    fn a_copy_from_the_gpu_should_keep_how_its_colours_are_read() {
        use ffmpeg_next::color::{Range, Space};
        let mut picture = frame::Video::new(Pixel::NV12, 16, 16);
        picture.set_color_space(Space::SMPTE170M);
        picture.set_color_range(Range::JPEG);
        let mut memory = frame::Video::new(Pixel::NV12, 16, 16);
        keep_colours(&picture, &mut memory);
        assert_eq!(memory.color_space(), Space::SMPTE170M);
        assert_eq!(memory.color_range(), Range::JPEG);
    }

    /// Timing of the two ways a 4K NV12 frame reaches the GPU: `cargo test --release -- --ignored
    /// --nocapture nv12_costs`.
    #[test]
    #[ignore = "a timing, not a check"]
    fn nv12_costs() {
        use std::time::Instant;
        let mut picture = frame::Video::new(Pixel::NV12, 3840, 2160);
        picture.data_mut(0).fill(100);
        picture.data_mut(1).fill(120);
        let mut scaler = Scaler::get(
            Pixel::NV12,
            3840,
            2160,
            Pixel::RGBA,
            3840,
            2160,
            Flags::BILINEAR,
        )
        .unwrap();
        let runs = 20;
        let start = Instant::now();
        for _ in 0..runs {
            let mut rgba = frame::Video::empty();
            scaler.run(&picture, &mut rgba).unwrap();
            std::hint::black_box(pack_rows(rgba.data(0), rgba.stride(0), 3840 * 4, 2160));
        }
        println!("swscale + pack RGBA: {:?} a frame", start.elapsed() / runs);
        let start = Instant::now();
        for _ in 0..runs {
            std::hint::black_box(yuv_frame(0, &picture));
        }
        println!("pack NV12: {:?} a frame", start.elapsed() / runs);
    }

    #[test]
    fn pack_rows_should_drop_the_stride_padding() {
        let data = [1, 2, 3, 9, 9, 4, 5, 6, 9, 9];
        assert_eq!(&pack_rows(&data, 5, 3, 2)[..], [1, 2, 3, 4, 5, 6]);
    }

    // The tiny interframe fixture gives a reproducible work baseline, independent of GPU or wall time.
    // Compare the actual frame contents too: skipping source frames must not change the picture chosen.
    #[test]
    fn playback_speed_probe_preserves_frame_content_and_reports_decoder_work() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gray25.mp4");
        let mut reference = VideoFile::open(&path).unwrap();
        let levels: Vec<_> = (0..50)
            .map(|index| reference.frame(index).unwrap().rgba()[0])
            .collect();
        for stride in [1, 2, 4] {
            for reverse in [false, true] {
                let mut file = VideoFile::open(&path).unwrap();
                let mut requested: Vec<_> = (0..50u64).step_by(stride).collect();
                if reverse {
                    requested.reverse();
                }
                for &index in &requested {
                    let picture = file.frame(index).unwrap();
                    assert_eq!(picture.index, index);
                    assert_eq!(picture.rgba()[0], levels[index as usize]);
                }
                let (seeks, pictures) = file.take_decode_work();
                assert!(pictures >= requested.len() as u64);
                println!(
                    "{stride}x reverse={reverse}: {} requests, {seeks} seeks, {pictures} source pictures",
                    requested.len()
                );
                assert_eq!(file.take_decode_work(), (0, 0));
            }
        }
        let mut file = VideoFile::open(&path).unwrap();
        file.frame(37).unwrap();
        assert!(file.take_decode_work().0 > 0, "a cold random access seeks");
    }

    /// Measure the actual DXV clip reported in #333, without a window or compositor.
    #[test]
    #[ignore = "needs a representative 4K DXV clip in XHAPE_DXV_CLIP"]
    fn dxv_playback_speed_probe() {
        let path = std::env::var("XHAPE_DXV_CLIP").expect("XHAPE_DXV_CLIP");
        let path = Path::new(&path);
        for stride in [1, 2, 4] {
            for reverse in [false, true] {
                let mut file = VideoFile::open_accelerated(path).unwrap();
                let info = file.info().clone();
                assert_eq!(info.codec, "dxv");
                let end = info.frames.min(240);
                let mut requested: Vec<_> = (0..end).step_by(stride).collect();
                if reverse {
                    requested.reverse();
                }
                let mut samples = Vec::with_capacity(requested.len());
                for index in requested {
                    let started = Instant::now();
                    let picture = file.frame(index).unwrap();
                    samples.push(started.elapsed().as_secs_f64() * 1_000.0);
                    assert_eq!(picture.index, index);
                }
                let (seeks, pictures) = file.take_decode_work();
                let avg = samples.iter().sum::<f64>() / samples.len() as f64;
                samples.sort_by(f64::total_cmp);
                let p95 = samples[(samples.len() - 1) * 95 / 100];
                println!(
                    "DXV {}x{} {:?}, {stride}x reverse={reverse}: {} requests, {seeks} seeks, {pictures} source pictures, avg {avg:.2} ms p95 {p95:.2} ms",
                    info.width,
                    info.height,
                    file.decoding(),
                    samples.len()
                );
            }
        }
    }

    #[test]
    fn timestamps_and_indexes_should_round_trip_at_common_time_bases() {
        let cases = [
            (Rational::new(1, 25), Rate::new(25, 1)),
            (Rational::new(1, 12_800), Rate::new(25, 1)),
            (Rational::new(1, 30_000), Rate::new(30_000, 1_001)),
            (Rational::new(1, 90_000), Rate::new(30_000, 1_001)),
            (Rational::new(1, 24_000), Rate::new(24_000, 1_001)),
        ];
        for (time_base, rate) in cases {
            for index in [0, 1, 2, 29, 1_000, 107_892] {
                let ticks = index_to_ticks(index, time_base, rate);
                assert_eq!(
                    ticks_to_index(ticks, time_base, rate),
                    index,
                    "{time_base} {index}"
                );
            }
        }
    }

    #[test]
    fn rescale_should_round_to_the_nearest() {
        assert_eq!(
            rescale(1_001, Rational::new(1, 30_000), Rational::new(1, 1_000_000)),
            33_367
        );
        assert_eq!(
            rescale(1, Rational::new(1, 25), Rational::new(1, 1_000_000)),
            40_000
        );
    }
}
