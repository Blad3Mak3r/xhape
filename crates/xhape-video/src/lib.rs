//! Video files as the engine shows them. FFmpeg demuxes and decodes them (see
//! `docs/video.md`); which frame a clip shows at a point of the timeline is a pure function of the
//! timeline position ([`source_frame`]), so the picture follows the engine clock and never a timer
//! of its own.

mod audio;
#[cfg(windows)]
mod d3d12;
mod deck;
mod decode;
mod dxv;
mod generate;
mod grid;
mod hap;
mod haptex;
#[cfg(any(windows, target_os = "linux"))]
mod held;
mod layers;
#[cfg(target_os = "linux")]
mod libva;
mod mapping;
mod player;
mod record;
mod reverse;
mod sequence;
mod still;
mod thumbs;
#[cfg(target_os = "linux")]
mod vaapi;

pub use audio::{AudioReader, audio_wav, sound_info};
pub use deck::{
    PRELOAD_FRAMES, PlayerDecoding, PlayerTiming, Shown, ShownMedia, StillWanted, Stills,
    VideoDeck, decode_still,
};
pub use decode::{
    D3d12Stats, Decoding, Frame, Texture, VideoError, VideoFile, VideoInfo, d3d12_stats,
};
pub use generate::{Moment, Raining, RainingText, Scene, generated};
pub use grid::{Fade, GridPlay, Launched, Leaving, PendingClip, frame_at, video_seconds};
pub use hap::{
    convert_sequence_to_hap, convert_to_hap, convert_to_hap_scaled, hap_available, hap_bytes,
    hap_size,
};
pub use layers::{Cue, Flow, GroupLook, Layer, Probe, TransitionMix, beats_at, layers, upcoming};
pub use mapping::{Rate, source_frame, timeline_frames};
pub use player::{DecodeTiming, PlayerState, PlayerStats, VideoPlayer};
pub use record::{Config as RecordConfig, Counters as RecordCounters, Recorder, encoded_size};
pub use reverse::interframe;
pub use sequence::{image_sequence, sequence_name};
pub use still::{first_frame, info};
pub use thumbs::{
    POSTER_HEIGHT, THUMB_HEIGHT, Thumbs, hover_preview, jpeg, poster, poster_at, thumbnails,
    thumbnails_with,
};

/// Starts FFmpeg's global state. Safe to call more than once; [`VideoFile::open`] calls it.
pub fn init() -> Result<(), VideoError> {
    ffmpeg_next::init().map_err(VideoError::from)
}
