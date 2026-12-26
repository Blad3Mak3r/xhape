//! Colour look-up tables (LUTs) read from `.cube` files, for the LUT effect. A project keeps the
//! tables its effects use, so a show never depends on where the file was.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{ProjectError, Result};

/// The most points along each colour a kept table has; a larger file is sampled down to it.
pub const MAX_SIZE: u32 = 65;
/// The most tables a project keeps.
pub const MAX_LUTS: usize = 32;
/// The extension of the files.
pub const EXTENSION: &str = "cube";
const MAX_NAME: usize = 64;
/// The largest tables the format has.
const MAX_SIZE_3D: usize = 256;
const MAX_SIZE_1D: usize = 65_536;

/// A table of `size` points along each colour, over the whole range of the picture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lut {
    /// Made from the colours, so the same file is the same table in every project.
    pub id: String,
    pub name: String,
    pub size: u32,
    pub table: Table,
}

/// The red, green and blue of each point, the red index changing fastest; 65535 is full light. Kept
/// in the file as the base64 of its little-endian numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table(Arc<[u16]>);

impl Table {
    pub fn values(&self) -> &[u16] {
        &self.0
    }

    fn bytes(&self) -> Vec<u8> {
        self.0.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
}

impl Serialize for Table {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(self.bytes()))
    }
}

impl<'de> Deserialize<'de> for Table {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let bytes = STANDARD
            .decode(String::deserialize(deserializer)?)
            .map_err(serde::de::Error::custom)?;
        let (values, rest) = bytes.as_chunks::<2>();
        if !rest.is_empty() {
            return Err(serde::de::Error::custom("a LUT is cut short"));
        }
        Ok(Self(
            values.iter().map(|b| u16::from_le_bytes(*b)).collect(),
        ))
    }
}

/// The table a file describes, before it is brought to the shape the project keeps.
struct Source {
    size: usize,
    /// Three curves instead of a cube.
    curves: bool,
    low: [f32; 3],
    high: [f32; 3],
    points: Vec<[f32; 3]>,
}

fn invalid() -> ProjectError {
    ProjectError::Invalid("not a LUT file that can be read".into())
}

impl Lut {
    /// Reads the text of a `.cube` file, a cube or three curves. `name` is cut to what a name holds.
    pub fn parse(name: &str, text: &str) -> Result<Self> {
        let source = Source::parse(text).ok_or_else(invalid)?;
        // Curves bend anywhere, so they get the finest cube.
        let size = if source.curves {
            MAX_SIZE as usize
        } else {
            source.size.min(MAX_SIZE as usize)
        };
        let along = |i: usize| i as f32 / (size - 1) as f32;
        let mut values = Vec::with_capacity(size * size * size * 3);
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    let colour = source.at([along(r), along(g), along(b)]);
                    values.extend(colour.map(|v| (v.clamp(0.0, 1.0) * 65_535.0).round() as u16));
                }
            }
        }
        let table = Table(values.into());
        let name: String = name
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_NAME)
            .collect();
        Ok(Self {
            id: format!("{size}-{:08x}", crc32fast::hash(&table.bytes())),
            name: if name.trim().is_empty() {
                "LUT".into()
            } else {
                name.trim().into()
            },
            size: size as u32,
            table,
        })
    }

    pub(crate) fn validate(&self) -> Result<()> {
        let points = (self.size as usize).pow(3);
        if !(2..=MAX_SIZE).contains(&self.size)
            || self.table.0.len() != points * 3
            || self.id.is_empty()
            || self.id.len() > MAX_NAME
            || self.name.is_empty()
            || self.name.chars().count() > MAX_NAME
        {
            return Err(invalid());
        }
        Ok(())
    }
}

/// The numbers `words` are, when they are exactly `N` finite ones.
fn numbers<'a, const N: usize>(words: impl Iterator<Item = &'a str>) -> Option<[f32; N]> {
    let numbers: Option<Vec<f32>> = words
        .map(|word| word.parse().ok().filter(|v: &f32| v.is_finite()))
        .collect();
    numbers?.try_into().ok()
}

impl Source {
    fn parse(text: &str) -> Option<Self> {
        let mut size = None;
        let (mut low, mut high) = ([0.0; 3], [1.0; 3]);
        let mut points = Vec::new();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let mut words = line.split_whitespace();
            let Some(first) = words.next().filter(|word| !word.starts_with('#')) else {
                continue;
            };
            match first {
                "LUT_1D_SIZE" | "LUT_3D_SIZE" => {
                    let curves = first == "LUT_1D_SIZE";
                    let most = if curves { MAX_SIZE_1D } else { MAX_SIZE_3D };
                    let points: usize = words.next()?.parse().ok()?;
                    // A file with both is a pair of tables, which is not read.
                    if size.is_some() || !(2..=most).contains(&points) {
                        return None;
                    }
                    size = Some((points, curves));
                }
                "DOMAIN_MIN" => low = numbers(words)?,
                "DOMAIN_MAX" => high = numbers(words)?,
                "LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE" => {
                    let [from, to] = numbers(words)?;
                    (low, high) = ([from; 3], [to; 3]);
                }
                // A title, or a word this does not know.
                word if word.starts_with(|c: char| c.is_ascii_alphabetic()) => {}
                _ => points.push(numbers(line.split_whitespace())?),
            }
        }
        let (size, curves) = size?;
        let count = if curves { size } else { size * size * size };
        let ranged = low.iter().zip(&high).all(|(low, high)| low < high);
        (points.len() == count && ranged).then_some(Self {
            size,
            curves,
            low,
            high,
            points,
        })
    }

    /// The colour the table gives `colour`, between its nearest points.
    fn at(&self, colour: [f32; 3]) -> [f32; 3] {
        let last = (self.size - 1) as f32;
        let place: [(usize, f32); 3] = std::array::from_fn(|c| {
            let along = (colour[c] - self.low[c]) / (self.high[c] - self.low[c]);
            let along = along.clamp(0.0, 1.0) * last;
            let from = along.floor().min(last - 1.0);
            (from as usize, along - from)
        });
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        if self.curves {
            return std::array::from_fn(|c| {
                let (from, t) = place[c];
                mix(self.points[from][c], self.points[from + 1][c], t)
            });
        }
        let [(r, x), (g, y), (b, z)] = place;
        let point = |dr, dg, db| -> [f32; 3] {
            self.points[(r + dr) + self.size * ((g + dg) + self.size * (b + db))]
        };
        std::array::from_fn(|c| {
            let row = |dg, db| mix(point(0, dg, db)[c], point(1, dg, db)[c], x);
            let face = |db| mix(row(0, db), row(1, db), y);
            mix(face(0), face(1), z)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cube of two points along each colour that turns each into its negative.
    const NEGATIVE: &str = "\u{feff}TITLE \"Negative\"\r\n# made by hand\r\nLUT_3D_SIZE 2\r\n\
        1 1 1\r\n0 1 1\r\n1 0 1\r\n0 0 1\r\n1 1 0\r\n0 1 0\r\n1 0 0\r\n0 0 0\r\n";

    #[test]
    fn a_cube_should_be_read_with_red_changing_fastest() {
        let lut = Lut::parse("Negative", NEGATIVE).unwrap();
        lut.validate().unwrap();
        assert_eq!((lut.size, lut.name.as_str()), (2, "Negative"));
        assert_eq!(
            lut.table.values()[..6],
            [65_535, 65_535, 65_535, 0, 65_535, 65_535]
        );
        // The name is not part of what it is.
        assert_eq!(Lut::parse("Other", NEGATIVE).unwrap().id, lut.id);
    }

    #[test]
    fn curves_and_a_range_of_their_own_should_become_a_cube_over_the_whole_picture() {
        // Half the light, over an input that goes up to 2: a quarter at the picture's white.
        let text = "LUT_1D_SIZE 3\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2\n0 0 0\n0.25 0.5 1\n1 1 1\n";
        let lut = Lut::parse("", text).unwrap();
        assert_eq!((lut.size, lut.name.as_str()), (MAX_SIZE, "LUT"));
        let values = lut.table.values();
        assert_eq!(values[..3], [0; 3]);
        assert_eq!(values[values.len() - 3..], [16_384, 32_768, 65_535]);
    }

    #[test]
    fn a_large_cube_should_be_sampled_down() {
        let size = 70;
        let mut text = format!("LUT_3D_SIZE {size}\n");
        for at in 0..size * size * size {
            let along = |i: usize| i as f32 / (size - 1) as f32;
            let (r, g, b) = (at % size, at / size % size, at / size / size);
            text += &format!("{} {} {}\n", along(r), along(g), along(b));
        }
        let lut = Lut::parse("Large", &text).unwrap();
        assert_eq!(lut.size, MAX_SIZE);
        let middle = 32 * (1 + 65 + 65 * 65) * 3;
        for value in &lut.table.values()[middle..middle + 3] {
            assert!(value.abs_diff(32_768) <= 2, "{value}");
        }
    }

    #[test]
    fn a_file_that_is_not_a_whole_table_should_be_refused() {
        for text in [
            "",
            "0 0 0\n1 1 1\n",
            "LUT_3D_SIZE 2\n0 0 0\n",
            "LUT_3D_SIZE 1\n0 0 0\n",
            "LUT_3D_SIZE 99999999\n0 0 0\n",
            "LUT_1D_SIZE 2\nLUT_3D_SIZE 2\n0 0 0\n1 1 1\n",
            "LUT_1D_SIZE 2\n0 0\n1 1 1\n",
            "LUT_1D_SIZE 2\nDOMAIN_MIN 1 1 1\n0 0 0\n1 1 1\n",
        ] {
            assert!(Lut::parse("x", text).is_err(), "{text}");
        }
        let mut cut = Lut::parse("x", NEGATIVE).unwrap();
        cut.size = 3;
        assert!(cut.validate().is_err());
    }

    #[test]
    fn a_table_should_survive_the_file() {
        let lut = Lut::parse("Negative", NEGATIVE).unwrap();
        let text = serde_json::to_string(&lut).unwrap();
        assert_eq!(serde_json::from_str::<Lut>(&text).unwrap(), lut);
        assert!(serde_json::from_str::<Table>("\"AAA=\"").is_ok());
        assert!(serde_json::from_str::<Table>("\"AA==\"").is_err());
        assert!(serde_json::from_str::<Table>("\"?\"").is_err());
    }
}
