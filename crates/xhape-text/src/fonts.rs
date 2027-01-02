use super::*;

use skrifa::charmap::Charmap;
use skrifa::metrics::{GlyphMetrics, Metrics};
use skrifa::outline::OutlineGlyphCollection;
use skrifa::prelude::{LocationRef, Size, Tag};

use crate::outline::Path;

/// The names a weight goes by, in the order of CSS weights from 100.
pub(super) const WEIGHTS: [&str; 9] = [
    "Thin",
    "ExtraLight",
    "Light",
    "Regular",
    "Medium",
    "SemiBold",
    "Bold",
    "ExtraBold",
    "Black",
];

/// The name of a face: its weight, then `Italic` or `Oblique`; `Regular` for the plain one and
/// `Italic` alone for a regular weight that leans.
pub(super) fn style_name(weight: u16, style: Style) -> String {
    let word = WEIGHTS[(usize::from(weight.clamp(100, 900)) / 100 - 1).min(8)];
    let lean = match style {
        Style::Normal => return word.to_owned(),
        Style::Italic => "Italic",
        Style::Oblique => "Oblique",
    };
    if word == "Regular" {
        lean.to_owned()
    } else {
        format!("{word} {lean}")
    }
}

/// The weight and slant a name of [`style_name`] stands for; anything else is `Regular`.
pub(super) fn parse_style(name: &str) -> (u16, Style) {
    let lower = name.to_lowercase();
    let (word, style) = if let Some(word) = lower.strip_suffix("oblique") {
        (word, Style::Oblique)
    } else if let Some(word) = lower.strip_suffix("italic") {
        (word, Style::Italic)
    } else {
        (lower.as_str(), Style::Normal)
    };
    let word = word.trim();
    let weight = WEIGHTS
        .iter()
        .position(|w| w.to_lowercase() == word)
        .map_or(400, |i| 100 * (i as u16 + 1));
    (weight, style)
}

/// One face of a font file, opened for shaping and for drawing from the same bytes.
pub struct Face {
    pub(super) shaper: harfrust::Font,
    pub(super) font: FontRef<'static>,
    charmap: Charmap<'static>,
    pub(super) outlines: OutlineGlyphCollection<'static>,
    /// Where the face is on the axes of its font; none for a font that has none.
    pub(super) place: LocationRef<'static>,
    /// In font units, as all it holds.
    pub(super) advances: GlyphMetrics<'static>,
    pub(super) metrics: Metrics,
    /// Font units in an em.
    pub(super) upem: f32,
    /// Tells two faces apart, for the cache of drawn blocks.
    pub(super) key: u64,
}

impl PartialEq for Face {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Face {
    /// The face at `weight`, for a font that has that axis. `None` when `data` is no font. The bytes live as long as the program: a face is opened once
    /// and kept (see [`Fonts`]), so they are never freed anyway.
    pub(super) fn open(data: &'static [u8], index: u32, weight: Option<u16>) -> Option<Arc<Self>> {
        static KEYS: AtomicU64 = AtomicU64::new(0);
        let font = FontRef::from_index(data, index).ok()?;
        let size = Size::unscaled();
        let place = weight.map_or(LocationRef::default(), |weight| {
            let place = font.axes().location([("wght", f32::from(weight))]);
            LocationRef::from(&*Box::leak(Box::new(place)))
        });
        let metrics = font.metrics(size, place);
        Some(Arc::new(Self {
            upem: f32::from(metrics.units_per_em.max(1)),
            shaper: harfrust::Font::new(data, index)?
                .instance_builder()
                .normalized_coords(place.coords().iter().copied())
                .build(),
            place,
            charmap: font.charmap(),
            outlines: font.outline_glyphs(),
            advances: font.glyph_metrics(size, place),
            metrics,
            font,
            key: KEYS.fetch_add(1, Ordering::Relaxed),
        }))
    }

    pub(super) fn glyph(&self, ch: char) -> GlyphId {
        self.charmap.map(ch).unwrap_or(GlyphId::NOTDEF)
    }

    /// Whether the face has a glyph for `ch`.
    pub(super) fn has(&self, ch: char) -> bool {
        self.glyph(ch) != GlyphId::NOTDEF
    }
}

/// A character at a weight, and whether the slant is upright.
pub(super) type Wanted = (char, u16, bool);

/// A face of the system, and the weight of a variable one.
type Opened = (fontdb::ID, Option<u16>);

pub(super) struct Fonts {
    db: Database,
    /// Faces already opened, by family and style as asked.
    pub(super) named: Mutex<HashMap<(String, String), Arc<Face>>>,
    /// The bytes of the faces of the system opened, and where each is in them.
    bytes: Mutex<HashMap<fontdb::ID, (&'static [u8], u32)>>,
    /// Faces of the system opened by id and weight, `None` when the file is no font.
    by_id: Mutex<HashMap<Opened, Option<Arc<Face>>>>,
    /// The face the system has for a character at a weight and slant, `None` when none does.
    fallback: Mutex<HashMap<Wanted, Option<Arc<Face>>>>,
}

pub(super) fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        Fonts {
            db,
            named: Mutex::default(),
            bytes: Mutex::default(),
            by_id: Mutex::default(),
            fallback: Mutex::default(),
        }
    })
}

pub(super) fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads the system's fonts now, on a thread of its own, so the first text does not wait for them.
pub fn warm() {
    std::thread::spawn(|| {
        catalog();
    });
}

pub(super) fn bundled(weight: u16) -> Arc<Face> {
    static CACHE: OnceLock<[Arc<Face>; 2]> = OnceLock::new();
    let both = CACHE.get_or_init(|| {
        [REGULAR, BOLD]
            .map(|bytes| Face::open(bytes, 0, None).expect("the bundled font is a valid font file"))
    });
    both[usize::from(weight >= 600)].clone()
}

impl Fonts {
    /// The face of the system with `id`, opened once; a variable one, as near to `weight` as it goes.
    fn face(&self, id: fontdb::ID, weight: u16) -> Option<Arc<Face>> {
        let weight = self
            .weights(id)
            .map(|[least, most]| weight.clamp(least, most.max(least)));
        if let Some(found) = locked(&self.by_id).get(&(id, weight)) {
            return found.clone();
        }
        let (data, index) = self.bytes(id)?;
        let opened = Face::open(data, index, weight);
        locked(&self.by_id).insert((id, weight), opened.clone());
        opened
    }

    /// The bytes of a face, copied once and kept for good: its faces stay in the cache.
    fn bytes(&self, id: fontdb::ID) -> Option<(&'static [u8], u32)> {
        if let Some(found) = locked(&self.bytes).get(&id) {
            return Some(*found);
        }
        let read = self.db.with_face_data(id, |data, index| {
            (&*Box::leak(data.to_vec().into_boxed_slice()), index)
        })?;
        Some(*locked(&self.bytes).entry(id).or_insert(read))
    }

    /// The lightest and the boldest a variable face goes; `None` for one of a single weight.
    fn weights(&self, id: fontdb::ID) -> Option<[u16; 2]> {
        let axis = self.db.with_face_data(id, |data, index| {
            let font = FontRef::from_index(data, index).ok()?;
            font.axes().get_by_tag(Tag::new(b"wght"))
        })??;
        Some([axis.min_value(), axis.max_value()].map(|end| end.round() as u16))
    }

    /// The face of the system that has `ch`, the closest to `want` in weight and slant first; one
    /// in colour (bitmaps or COLR layers) first, else one with an outline, else any.
    pub(super) fn covering(&self, ch: char, want: (u16, Style)) -> Option<Arc<Face>> {
        let key = (ch, want.0, want.1 == Style::Normal);
        if let Some(found) = locked(&self.fallback).get(&key) {
            return found.clone();
        }
        let mut faces: Vec<&fontdb::FaceInfo> = self.db.faces().collect();
        faces.sort_by_key(|f| (f.style != want.1, f.weight.0.abs_diff(want.0)));
        // The cmap is read from the file without opening the face for drawing.
        let covers = |face: &fontdb::FaceInfo, pass: u8| {
            self.db
                .with_face_data(face.id, |data, index| {
                    let face = FontRef::from_index(data, index).ok()?;
                    let glyph = face.charmap().map(ch).filter(|id| *id != GlyphId::NOTDEF)?;
                    match pass {
                        0 => {
                            face.bitmap_strikes()
                                .glyph_for_size(Size::new(128.0), glyph)
                                .is_some()
                                || face.color_glyphs().get(glyph).is_some()
                        }
                        1 => !Path::of(&face.outline_glyphs(), LocationRef::default(), glyph)
                            .is_empty(),
                        _ => true,
                    }
                    .then_some(())
                })
                .flatten()
                .is_some()
        };
        let found = (0..3)
            .find_map(|pass| faces.iter().find(|f| covers(f, pass)))
            .and_then(|f| self.face(f.id, want.0));
        locked(&self.fallback).insert(key, found.clone());
        found
    }
}

/// The face for `family` in `style`: the closest one the machine has, else the bundled font. It
/// never fails.
pub fn font(family: &str, style: &str) -> Arc<Face> {
    let (weight, slant) = parse_style(style);
    let fonts = fonts();
    let key = (family.to_lowercase(), style.to_lowercase());
    if let Some(found) = locked(&fonts.named).get(&key) {
        return found.clone();
    }
    let query = Query {
        families: &[Family::Name(family)],
        weight: Weight(weight),
        stretch: Stretch::Normal,
        style: slant,
    };
    let found = fonts
        .db
        .query(&query)
        .and_then(|id| fonts.face(id, weight))
        .unwrap_or_else(|| bundled(weight));
    locked(&fonts.named).insert(key, found.clone());
    found
}

/// The families the machine has, by name, each with its faces from the lightest; the bundled one
/// is in the list too, so there is always something to pick.
pub fn families() -> Vec<FontFamily> {
    catalog().to_vec()
}

/// The startup-warmed catalogue shared by font pickers and callers of `families`.
pub fn catalog() -> &'static [FontFamily] {
    static CATALOG: OnceLock<Vec<FontFamily>> = OnceLock::new();
    CATALOG.get_or_init(build_catalog)
}

fn build_catalog() -> Vec<FontFamily> {
    let mut found: HashMap<String, Vec<(u16, Style)>> = HashMap::new();
    for face in fonts().db.faces() {
        let Some((name, _)) = face.families.first() else {
            continue;
        };
        let styles = found.entry(name.clone()).or_default();
        match fonts().weights(face.id) {
            // A variable face has the weights with a name that it reaches.
            Some([least, most]) if least < most => {
                let named = (1..=9).map(|n| n * 100);
                let reached = named.filter(|weight| (least..=most).contains(weight));
                styles.extend(reached.map(|weight| (weight, face.style)));
            }
            _ => styles.push((face.weight.0, face.style)),
        }
    }
    found
        .entry(BUNDLED_FAMILY.to_owned())
        .or_insert_with(|| vec![(400, Style::Normal), (700, Style::Normal)]);
    let mut all: Vec<FontFamily> = found
        .into_iter()
        .map(|(name, mut faces)| {
            faces.sort_by_key(|&(weight, style)| (style != Style::Normal, weight));
            let mut styles: Vec<String> = Vec::new();
            for (weight, style) in faces {
                let named = style_name(weight, style);
                if !styles.contains(&named) {
                    styles.push(named);
                }
            }
            FontFamily { name, styles }
        })
        .collect();
    all.sort_by_key(|family| family.name.to_lowercase());
    all
}

// ---------------------------------------------------------------------------------------------
// Layout and drawing
