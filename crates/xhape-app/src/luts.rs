//! The LUT library: the `.cube` files of the `LUTs` folder of the app's data, which every show can
//! pick from. The folder is the user's; the first time it is made it gets a few looks to start with.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{fs, io};

use xhape_project::lut::EXTENSION;

/// The folder of the library, in the app's data.
const FOLDER: &str = "LUTs";
/// The folder, inside the library, of the looks it starts with.
const STARTERS: &str = "Xhape";
/// How deep the folders are looked into, and the most files that are listed.
const DEPTH: usize = 4;
const MOST: usize = 1000;
/// The points along each colour of the looks it starts with.
const POINTS: usize = 17;

/// A file of the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LutFile {
    /// The folder it is in, from the library's own; empty for the library's own.
    pub folder: String,
    pub name: String,
    pub path: PathBuf,
}

/// The folder of the library in `data`, made with its first looks when it is not there.
pub(crate) fn folder(data: &Path) -> io::Result<PathBuf> {
    let folder = data.join(FOLDER);
    if !folder.is_dir() {
        let starters = folder.join(STARTERS);
        fs::create_dir_all(&starters)?;
        for (name, look) in LOOKS {
            fs::write(
                starters.join(name).with_extension(EXTENSION),
                cube(name, *look),
            )?;
        }
    }
    Ok(folder)
}

/// The files of the library in `folder`: its own first, then those of each folder, by name.
pub(crate) fn list(folder: &Path) -> Vec<LutFile> {
    let mut files = Vec::new();
    look_into(folder, "", DEPTH, &mut files);
    files.sort_by_cached_key(|file| (file.folder.to_lowercase(), file.name.to_lowercase()));
    files
}

fn look_into(dir: &Path, folder: &str, depth: usize, files: &mut Vec<LutFile>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if files.len() >= MOST {
            return;
        }
        let Some(name) = path.file_name().map(|name| name.to_string_lossy()) else {
            continue;
        };
        // What a system leaves beside the files (`._Look.cube`, `.Trash`).
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            if depth > 1 {
                let inner = if folder.is_empty() {
                    name.into_owned()
                } else {
                    format!("{folder} / {name}")
                };
                look_into(&path, &inner, depth - 1, files);
            }
        } else if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION))
        {
            files.push(LutFile {
                folder: folder.to_owned(),
                name: path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                path,
            });
        }
    }
}

type Colour = [f32; 3];
type Look = fn(Colour) -> Colour;

/// The looks the library starts with, on colours as a screen shows them (sRGB).
const LOOKS: &[(&str, Look)] = &[
    ("Bleach Bypass", |c| contrast(saturate(c, 0.35), 1.45)),
    ("Cold", |c| gain(c, [0.86, 0.98, 1.14])),
    ("Cross Process", |[r, g, b]| {
        [curve(r, 1.5), curve(g, 1.25), 0.14 + 0.72 * b]
    }),
    ("Cyberpunk", |c| {
        let c = tint(c, [0.10, 0.0, 0.32], [1.0, 0.45, 0.85], 0.5);
        contrast(saturate(c, 1.35), 1.15)
    }),
    ("Faded Film", |c| saturate(c, 0.75).map(|v| 0.10 + 0.80 * v)),
    ("Golden Hour", |c| {
        tint(
            gain(c, [1.10, 1.0, 0.82]),
            [0.16, 0.05, 0.06],
            [1.0, 0.86, 0.58],
            0.25,
        )
    }),
    ("Moonlight", |c| {
        gain(saturate(c, 0.45), [0.58, 0.74, 1.0]).map(|v| v * 0.9)
    }),
    ("Night Vision", |c| {
        let l = contrast([luma(c); 3], 1.2)[0];
        [l * 0.18, 0.04 + l * 0.96, l * 0.25]
    }),
    ("Noir", |c| contrast([luma(c); 3], 1.6)),
    ("Punch", |c| contrast(saturate(c, 1.4), 1.2)),
    ("Red Room", |c| {
        let l = luma(c);
        [curve(l, 1.2), l * l * 0.16, l * l * 0.10]
    }),
    ("Sepia", |c| {
        tint([luma(c); 3], [0.10, 0.05, 0.02], [1.0, 0.90, 0.70], 1.0)
    }),
    ("Teal and Orange", |c| {
        contrast(tint(c, [0.0, 0.16, 0.22], [1.0, 0.82, 0.58], 0.5), 1.12)
    }),
    ("Warm", |c| gain(c, [1.12, 1.0, 0.86])),
];

/// The text of the `.cube` file of a look.
fn cube(name: &str, look: Look) -> String {
    let mut text = format!("TITLE \"{name}\"\nLUT_3D_SIZE {POINTS}\n");
    let along = |i: usize| i as f32 / (POINTS - 1) as f32;
    for b in 0..POINTS {
        for g in 0..POINTS {
            for r in 0..POINTS {
                let [r, g, b] = look([along(r), along(g), along(b)]).map(|v| v.clamp(0.0, 1.0));
                // Writing to a string cannot fail.
                let _ = writeln!(text, "{r:.5} {g:.5} {b:.5}");
            }
        }
    }
    text
}

fn luma([r, g, b]: Colour) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn saturate(c: Colour, amount: f32) -> Colour {
    let l = luma(c);
    c.map(|v| mix(l, v, amount))
}

fn gain(c: Colour, by: Colour) -> Colour {
    std::array::from_fn(|i| c[i] * by[i])
}

fn contrast(c: Colour, amount: f32) -> Colour {
    c.map(|v| curve(v, amount))
}

/// An S that keeps black, the middle and white where they are, `amount` steep in the middle.
fn curve(v: f32, amount: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v < 0.5 {
        0.5 * (2.0 * v).powf(amount)
    } else {
        1.0 - 0.5 * (2.0 - 2.0 * v).powf(amount)
    }
}

/// `amount` of the way to the light of the colour drawn from `dark` to `light`.
fn tint(c: Colour, dark: Colour, light: Colour, amount: f32) -> Colour {
    let l = luma(c);
    std::array::from_fn(|i| mix(c[i], mix(dark[i], light[i], l), amount))
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::lut::Lut;

    #[test]
    fn the_library_should_start_with_looks_and_then_be_the_users() {
        let dir = tempfile::TempDir::new().unwrap();
        let library = folder(dir.path()).unwrap();
        let first = list(&library);
        assert_eq!(first.len(), LOOKS.len());
        let mut ids = std::collections::HashSet::new();
        for file in &first {
            assert_eq!(file.folder, STARTERS);
            let lut = Lut::parse(&file.name, &fs::read_to_string(&file.path).unwrap()).unwrap();
            assert!(ids.insert(lut.id), "{} repeats another", file.name);
        }

        // What the user deletes stays deleted.
        fs::remove_file(&first[0].path).unwrap();
        assert_eq!(list(&folder(dir.path()).unwrap()).len(), LOOKS.len() - 1);
    }

    #[test]
    fn the_files_should_be_listed_by_folder_and_name() {
        let dir = tempfile::TempDir::new().unwrap();
        fs::create_dir_all(dir.path().join("Films/Old")).unwrap();
        for name in [
            "b.cube",
            "A.CUBE",
            "._A.cube",
            "notes.txt",
            "Films/x.cube",
            "Films/Old/y.cube",
        ] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        let listed: Vec<_> = list(dir.path())
            .into_iter()
            .map(|file| (file.folder, file.name))
            .collect();
        let listed: Vec<_> = listed.iter().map(|(f, n)| (&f[..], &n[..])).collect();
        assert_eq!(
            listed,
            [("", "A"), ("", "b"), ("Films", "x"), ("Films / Old", "y")]
        );
        assert!(list(&dir.path().join("gone")).is_empty());
    }
}
