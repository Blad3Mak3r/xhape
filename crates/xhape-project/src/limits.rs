//! How much is read of the files that come from someone else, so that a damaged or hostile one cannot fill the memory.
//! What an archive says of the size of an entry is not trusted: the bytes are counted as they are unpacked.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::error::{ProjectError, Result};

/// `project.json` once unpacked. The largest real ones are a few megabytes.
pub(crate) const MAX_PROJECT_JSON: u64 = 128 * 1024 * 1024;
/// The waveform preview of an asset.
pub(crate) const MAX_PREVIEW: u64 = 64 * 1024 * 1024;
/// A file of settings (mappings, presets, templates) or a drawing.
pub const MAX_DOCUMENT: u64 = 32 * 1024 * 1024;

/// All of `reader`, or [`ProjectError::TooLarge`] when it holds more than `max` bytes.
pub(crate) fn read_all(reader: impl Read, max: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(ProjectError::TooLarge);
    }
    Ok(bytes)
}

/// The file at `path`, up to [`MAX_DOCUMENT`].
pub fn read_document(path: &Path) -> Result<Vec<u8>> {
    read_all(File::open(path)?, MAX_DOCUMENT)
}

/// The text of the file at `path`, up to [`MAX_DOCUMENT`].
pub fn read_text(path: &Path) -> Result<String> {
    String::from_utf8(read_document(path)?)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_all_should_take_what_fits_and_refuse_what_does_not() {
        assert_eq!(read_all(&b"1234"[..], 4).unwrap(), b"1234");
        assert!(matches!(
            read_all(std::io::repeat(0), 4),
            Err(ProjectError::TooLarge)
        ));
    }
}
