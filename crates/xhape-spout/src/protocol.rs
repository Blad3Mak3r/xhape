//! What Spout keeps in shared memory and the pixels of its textures, as plain bytes.
#![cfg_attr(not(windows), allow(dead_code))]

/// The bytes of one name of the list, its nul included.
pub const NAME_LEN: usize = 256;
/// The bytes a name of ours has at most, so that what other programs add to it still fits.
const OWN_NAME: usize = 220;
/// The bytes of a sender's description.
pub const INFO_LEN: usize = 280;

/// The names in the shared list, which ends at the first empty one.
pub fn names(list: &[u8]) -> Vec<Vec<u8>> {
    list.as_chunks::<NAME_LEN>()
        .0
        .iter()
        .map(|entry| entry.split(|&byte| byte == 0).next().unwrap_or_default())
        .take_while(|name| !name.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

/// Puts `names` in the shared list, in order; those that do not fit are left out.
pub fn write_names(list: &mut [u8], names: &[Vec<u8>]) {
    let mut names = names.to_vec();
    names.sort_unstable();
    list.fill(0);
    for (entry, name) in list.as_chunks_mut::<NAME_LEN>().0.iter_mut().zip(&names) {
        let len = name.len().min(NAME_LEN - 1);
        entry[..len].copy_from_slice(&name[..len]);
    }
}

/// A name to show. Programs write theirs in UTF-8 or in the system's code page, taken here as
/// Latin-1, so that two names never read the same.
pub fn shown(name: &[u8]) -> String {
    match std::str::from_utf8(name) {
        Ok(name) => name.to_owned(),
        Err(_) => name.iter().map(|&byte| char::from(byte)).collect(),
    }
}

/// `name` as one a sender may have: the names of system objects have a limit and no backslash.
pub fn own_name(name: &str) -> String {
    let mut name = name.replace(['\\', '\0'], "/");
    name.truncate(name.floor_char_boundary(OWN_NAME));
    name
}

/// The description of a sender.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    pub handle: u32,
    pub width: u32,
    pub height: u32,
    pub format: u32,
}

impl Info {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let number = |at: usize| {
            let four = bytes.get(at * 4..at * 4 + 4)?;
            Some(u32::from_le_bytes(four.try_into().ok()?))
        };
        Some(Self {
            handle: number(0)?,
            width: number(1)?,
            height: number(2)?,
            format: number(3)?,
        })
    }

    /// The description, of a texture that the program at `path` sends.
    pub fn bytes(self, path: &[u8]) -> [u8; INFO_LEN] {
        let mut bytes = [0; INFO_LEN];
        let numbers = [self.handle, self.width, self.height, self.format];
        for (four, number) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(numbers) {
            four.copy_from_slice(&number.to_le_bytes());
        }
        // After the usage, which is 0.
        let len = path.len().min(255);
        bytes[20..20 + len].copy_from_slice(&path[..len]);
        bytes
    }
}

/// How the pixels of a texture are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Rgba8,
    Bgra8,
    /// As `Bgra8`, whose fourth byte means nothing.
    Bgrx8,
    Rgb10A2,
    Rgba16,
    Rgba16Float,
}

impl Layout {
    /// The layout of a `DXGI_FORMAT`, `None` for one that is not received.
    pub fn of(format: i32) -> Option<Self> {
        Some(match format {
            10 => Self::Rgba16Float,
            11 => Self::Rgba16,
            24 => Self::Rgb10A2,
            27..=29 => Self::Rgba8,
            87 | 90 | 91 => Self::Bgra8,
            88 | 92 | 93 => Self::Bgrx8,
            _ => return None,
        })
    }

    pub fn alpha(self) -> bool {
        self != Self::Bgrx8
    }

    pub fn pixel_bytes(self) -> usize {
        match self {
            Self::Rgba16 | Self::Rgba16Float => 8,
            _ => 4,
        }
    }

    /// Adds a row of pixels to `out` as RGBA.
    pub fn unpack(self, row: &[u8], out: &mut Vec<u8>) {
        let pairs =
            |pixel: &[u8]| [0, 2, 4, 6].map(|at| u16::from_le_bytes([pixel[at], pixel[at + 1]]));
        match self {
            Self::Rgba8 => out.extend_from_slice(row),
            Self::Bgra8 => out.extend(
                row.as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[2], p[1], p[0], p[3]]),
            ),
            Self::Bgrx8 => out.extend(
                row.as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[2], p[1], p[0], 255]),
            ),
            Self::Rgb10A2 => out.extend(row.as_chunks::<4>().0.iter().flat_map(|p| {
                let bits = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                let ten = |at: u32| ((bits >> (at + 2)) & 0xff) as u8;
                [ten(0), ten(10), ten(20), (bits >> 30) as u8 * 85]
            })),
            Self::Rgba16 => out.extend(
                row.as_chunks::<8>()
                    .0
                    .iter()
                    .flat_map(|p| pairs(p).map(|value| (value >> 8) as u8)),
            ),
            Self::Rgba16Float => {
                out.extend(
                    row.as_chunks::<8>()
                        .0
                        .iter()
                        .flat_map(|p| pairs(p).map(half_to_byte)),
                );
            }
        }
    }
}

/// A half float from 0 to 1 as a byte; what is outside is held at the nearest end.
fn half_to_byte(half: u16) -> u8 {
    let (exponent, mantissa) = (i32::from(half >> 10 & 0x1f), f32::from(half & 0x3ff));
    let value = match exponent {
        _ if half >> 15 == 1 => 0.0,
        0 => mantissa * 2f32.powi(-24),
        31 if mantissa > 0.0 => 0.0,
        31 => 1.0,
        _ => (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    };
    (value.min(1.0) * 255.0).round() as u8
}

/// Writes RGBA pixels as opaque BGRA ones, the layout every Spout program reads.
pub fn to_bgrx(rgba: &[u8], out: &mut Vec<u8>) {
    out.clear();
    out.extend(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0], 255]),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_should_read_back_in_order_and_hold_no_more_than_fits() {
        let mut list = [b'x'; NAME_LEN * 2];
        write_names(&mut list, &[b"OBS".to_vec(), b"Arena".to_vec()]);
        assert_eq!(names(&list), [b"Arena".to_vec(), b"OBS".to_vec()]);
        write_names(&mut list, &[b"OBS".to_vec()]);
        assert_eq!(names(&list), [b"OBS".to_vec()]);
        write_names(
            &mut list,
            &["a", "b", "c"].map(|name| name.as_bytes().to_vec()),
        );
        assert_eq!(names(&list).len(), 2);
        assert_eq!(names(&[]), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_name_should_be_shown_whatever_its_encoding() {
        assert_eq!(shown("Cámara".as_bytes()), "Cámara");
        assert_eq!(shown(b"C\xe1mara"), "Cámara");
    }

    #[test]
    fn a_name_of_ours_should_fit_and_have_no_backslash() {
        assert_eq!(own_name(r"Xhape - A\B"), "Xhape - A/B");
        let long = own_name(&"ñ".repeat(200));
        assert_eq!(long.len(), OWN_NAME);
    }

    #[test]
    fn a_description_should_read_back() {
        let info = Info {
            handle: 0x4000_1234,
            width: 1920,
            height: 1080,
            format: 87,
        };
        let bytes = info.bytes(&[b'p'; 400]);
        assert_eq!(Info::read(&bytes), Some(info));
        assert_eq!(bytes[16..20], [0; 4]);
        assert_eq!(
            bytes[274..],
            [b'p', 0, 0, 0, 0, 0],
            "its path ends inside its place"
        );
        assert_eq!(Info::read(&bytes[..8]), None);
    }

    #[test]
    fn every_layout_should_unpack_to_rgba() {
        let unpack = |format, row: &[u8]| {
            let mut out = Vec::new();
            Layout::of(format).unwrap().unpack(row, &mut out);
            out
        };
        assert_eq!(unpack(28, &[1, 2, 3, 4]), [1, 2, 3, 4]);
        assert_eq!(unpack(87, &[3, 2, 1, 4]), [1, 2, 3, 4]);
        assert_eq!(unpack(88, &[3, 2, 1, 0]), [1, 2, 3, 255]);
        let ten = 1023u32 | 512 << 10 | 3 << 30;
        assert_eq!(unpack(24, &ten.to_le_bytes()), [255, 128, 0, 255]);
        assert_eq!(
            unpack(11, &[0, 0, 0, 128, 255, 255, 0, 64]),
            [0, 128, 255, 64]
        );
        // 1.0, 0.5, -1.0 and 2.0.
        let halves = [0x3c00u16, 0x3800, 0xbc00, 0x4000].map(u16::to_le_bytes);
        assert_eq!(unpack(10, &halves.concat()), [255, 128, 0, 255]);
        assert_eq!(Layout::of(71), None);
    }

    #[test]
    fn a_picture_should_be_sent_opaque() {
        let mut out = vec![9];
        to_bgrx(&[1, 2, 3, 0], &mut out);
        assert_eq!(out, [3, 2, 1, 255]);
    }
}
