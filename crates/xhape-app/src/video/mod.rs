//! The video backend: what FFmpeg reads of the project's videos ([`files`]), the output windows and
//! what they draw ([`output`]), the monitors' frame streams ([`frames`]), recording ([`record`])
//! and snapshots ([`snapshot`]). The platform gives the windows through [`Windowing`].

pub mod files;
pub mod frames;
pub mod output;
pub(crate) mod pixels;
pub mod record;
pub mod slices_svg;
pub mod snapshot;
pub mod windowing;

pub use files::{
    ConvertProgress, MediaKind, SharedProbes, VideoProbe, VideoProbes, VideoSound, VideoThumbs,
};
pub use frames::{FrameSource, FrameStreams};
pub(crate) use output::HardwareOutput;
pub use output::{
    Control, Display, MonitorFrame, MonitorTexture, NdiAudience, OutputState, Scope, ScreenStatus,
    SharedVideoOutput, Snapshot, VideoOutputStatus, VideoOutputs, gpu_shared, share_gpu,
    video_card_base,
};
pub use record::{RecordState, RecordStop, SharedRecording};
pub use windowing::{LABEL_PREFIX, Monitor, OutputWindow, WindowSpec, Windowing};
