//! An image sequence: numbered pictures of one folder (`shot_0001.png`, `shot_0002.png`…) that are the frames of a
//! video. It is written as one HAP video, which plays and links like any other.

use std::path::{Path, PathBuf};

/// The name of a picture without its number, and the number: `shot_` and 12 for `shot_0012.png`.
fn numbered(path: &Path) -> Option<(&str, u64)> {
    let stem = path.file_stem()?.to_str()?;
    let name = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    Some((name, stem[name.len()..].parse().ok()?))
}

/// The pictures of the sequence `picture` is one of, in the order of their numbers, whichever of them it is; a number
/// that is missing is skipped. `None` when the picture has no number or no companion.
pub fn image_sequence(picture: &Path) -> Option<Vec<PathBuf>> {
    let (name, _) = numbered(picture)?;
    let extension = picture.extension()?;
    let mut found: Vec<(u64, PathBuf)> = std::fs::read_dir(picture.parent()?)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(extension))
        })
        .filter_map(|path| {
            let (other, number) = numbered(&path)?;
            (other == name).then_some(number).map(|n| (n, path))
        })
        .collect();
    found.sort();
    (found.len() > 1).then(|| found.into_iter().map(|(_, path)| path).collect())
}

/// What to call the video of the sequence `picture` is one of: its name without the number, or its folder's when the
/// pictures are only numbers.
pub fn sequence_name(picture: &Path) -> Option<String> {
    let name = numbered(picture)?.0.trim_end_matches(['_', '-', '.', ' ']);
    if !name.is_empty() {
        return Some(name.to_owned());
    }
    Some(
        picture
            .parent()?
            .file_name()?
            .to_string_lossy()
            .into_owned(),
    )
}
