use std::io;

use serde::{Serialize, Serializer};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("invalid archive: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("invalid project.json: {0}")]
    Json(#[from] serde_json::Error),
    /// A value of `project.json` this version cannot read. `resettable` says that taking the values like it out
    /// (so each falls back to its default) lets the project open.
    #[error("incompatible value at {path}: {reason}")]
    Value {
        path: String,
        reason: String,
        resettable: bool,
    },
    /// The file holds more than one of its kind ever does, so it is not read into memory.
    #[error("the file is too large to open")]
    TooLarge,
    #[error("archive has no project.json")]
    MissingProjectJson,
    #[error("project format version {found} is newer than the supported version {supported}")]
    UnsupportedVersion { found: u32, supported: u32 },
    #[error("media file is missing: {0}")]
    MissingAsset(String),
    #[error("embedded media is still being unpacked: {0}")]
    Extracting(String),
    #[error("invalid asset path: {0}")]
    InvalidAssetPath(String),
    #[error("invalid project: {0}")]
    Invalid(String),
    #[error(transparent)]
    AudioRouting(#[from] crate::routing::RoutingError),
}

/// Tauri sends command errors to the frontend as serialized values: use the message.
impl Serialize for ProjectError {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        if let Self::Invalid(code) = self
            && (code.starts_with("show.error.") || code.starts_with("media.error."))
        {
            return serializer.serialize_str(code);
        }
        serializer.collect_str(self)
    }
}

pub type Result<T> = std::result::Result<T, ProjectError>;
