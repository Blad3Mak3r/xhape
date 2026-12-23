//! LED fixtures: the shape of a panel, bar or strip kept by name, so many slices use it and follow it when it is
//! edited. A slice keeps a copy of the shape ([`PixelMap::shape`]), which is what is sent and what stays when the
//! fixture is removed. [`FixtureLibrary`] is the file they are kept in to be used in other shows.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::*;
use crate::{ProjectError, Result};

/// Most fixtures a show has, and the library.
pub const MAX_FIXTURES: usize = 256;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fixture {
    pub id: String,
    pub name: String,
    pub shape: PixelShape,
}

/// What can be done to the fixtures of a show.
#[derive(Debug, Clone, PartialEq)]
pub enum FixtureOp {
    /// Adds one; without a name it takes a free number.
    Add {
        name: Option<String>,
        shape: PixelShape,
    },
    /// Makes one of the LEDs of a slice, which then uses it.
    FromSlice {
        slice: String,
    },
    Rename {
        id: String,
        name: String,
    },
    SetShape {
        id: String,
        shape: PixelShape,
    },
    Duplicate {
        id: String,
    },
    /// Takes it away; the slices that used it keep its shape as their own.
    Remove {
        id: String,
    },
}

/// `name`, or with the first number that makes it free.
fn free_name(fixtures: &[Fixture], name: &str) -> String {
    let taken = |name: &str| fixtures.iter().any(|f| f.name == name);
    if !taken(name) {
        return name.into();
    }
    let base: String = name.chars().take(MAX_NAME - 4).collect();
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken(name))
        .unwrap_or(base)
}

/// Edits the fixtures and takes the slices that use them along.
pub fn edit_fixtures(
    fixtures: &mut Vec<Fixture>,
    screens: &mut [VideoScreen],
    op: FixtureOp,
    mut new_id: impl FnMut() -> String,
) -> Result<()> {
    let find = |fixtures: &[Fixture], id: &str| {
        fixtures
            .iter()
            .position(|f| f.id == id)
            .ok_or_else(|| ProjectError::Invalid(format!("no fixture {id}")))
    };
    let mut add = |fixtures: &mut Vec<Fixture>, name: Option<&str>, mut shape: PixelShape| {
        shape.tidy();
        let name = match name.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) => free_name(fixtures, name),
            None => (1..)
                .map(|n| format!("Fixture {n}"))
                .find(|name| !fixtures.iter().any(|f| f.name == *name))
                .unwrap_or_default(),
        };
        let id = new_id();
        fixtures.push(Fixture {
            id: id.clone(),
            name,
            shape,
        });
        id
    };
    match op {
        FixtureOp::Add { name, shape } => {
            add(fixtures, name.as_deref(), shape);
        }
        FixtureOp::FromSlice { slice: id } => {
            let slice = screens
                .iter_mut()
                .flat_map(|screen| &mut screen.slices)
                .find(|slice| slice.id == id);
            let Some((name, pixels)) =
                slice.and_then(|slice| Some((&slice.name, slice.pixels.as_mut()?)))
            else {
                return Err(ProjectError::Invalid(format!("no LEDs on slice {id}")));
            };
            pixels.fixture = Some(add(fixtures, Some(name), pixels.shape.clone()));
        }
        FixtureOp::Rename { id, name } => {
            let at = find(fixtures, &id)?;
            name.trim().clone_into(&mut fixtures[at].name);
        }
        FixtureOp::SetShape { id, mut shape } => {
            let at = find(fixtures, &id)?;
            shape.tidy();
            fixtures[at].shape = shape;
        }
        FixtureOp::Duplicate { id } => {
            let from = fixtures[find(fixtures, &id)?].clone();
            add(fixtures, Some(&from.name), from.shape);
        }
        FixtureOp::Remove { id } => {
            fixtures.remove(find(fixtures, &id)?);
        }
    }
    link_fixtures(fixtures, screens);
    Ok(())
}

/// Gives every slice that uses a fixture its shape as it is now; one whose fixture is gone keeps what it had.
pub fn link_fixtures(fixtures: &[Fixture], screens: &mut [VideoScreen]) {
    let maps = screens
        .iter_mut()
        .flat_map(|screen| &mut screen.slices)
        .filter_map(|slice| slice.pixels.as_mut());
    for map in maps {
        let Some(id) = &map.fixture else { continue };
        match fixtures.iter().find(|f| f.id == *id) {
            Some(fixture) if fixture.shape != map.shape => {
                map.shape = fixture.shape.clone();
                map.tidy();
            }
            Some(_) => {}
            None => map.fixture = None,
        }
    }
}

/// The fixtures some slice uses.
pub(super) fn used_fixtures(fixtures: &[Fixture], screens: &[VideoScreen]) -> Vec<Fixture> {
    fixtures
        .iter()
        .filter(|fixture| fixture_uses(screens, &fixture.id) > 0)
        .cloned()
        .collect()
}

/// How many slices use a fixture.
pub fn fixture_uses(screens: &[VideoScreen], id: &str) -> usize {
    screens
        .iter()
        .flat_map(|screen| &screen.slices)
        .filter_map(|slice| slice.pixels.as_ref()?.fixture.as_deref())
        .filter(|fixture| *fixture == id)
        .count()
}

fn validate_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || name.chars().count() > MAX_NAME {
        return Err(ProjectError::Invalid(
            "fixtures: a name is empty or too long".into(),
        ));
    }
    Ok(())
}

pub fn validate_fixtures(fixtures: &[Fixture]) -> Result<()> {
    if fixtures.len() > MAX_FIXTURES {
        return Err(ProjectError::Invalid("fixtures: too many".into()));
    }
    let mut ids = std::collections::HashSet::new();
    for fixture in fixtures {
        if fixture.id.is_empty() || !ids.insert(&fixture.id) {
            return Err(ProjectError::Invalid(
                "fixtures: an empty or repeated id".into(),
            ));
        }
        validate_name(&fixture.name)?;
        fixture.shape.validate()?;
    }
    Ok(())
}

const LIBRARY_VERSION: u32 = 1;

/// A fixture of the library, known by its name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedFixture {
    pub name: String,
    pub shape: PixelShape,
}

/// The fixtures kept on this computer, for any show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixtureLibrary {
    version: u32,
    pub fixtures: Vec<SavedFixture>,
}

impl Default for FixtureLibrary {
    fn default() -> Self {
        Self {
            version: LIBRARY_VERSION,
            fixtures: Vec::new(),
        }
    }
}

impl FixtureLibrary {
    /// The library at `path`; none yet is an empty one, and one that cannot be read is an error, so it is never
    /// written over.
    pub fn load(path: &Path) -> Result<Self> {
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let library: Self = serde_json::from_slice(&crate::limits::read_document(path)?)
            .map_err(crate::vj_presets::invalid)?;
        if library.version != LIBRARY_VERSION {
            return Err(ProjectError::Invalid(format!(
                "unsupported fixture library version {}",
                library.version
            )));
        }
        library.validate()?;
        Ok(library)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(crate::vj_presets::invalid)?;
        crate::vj_presets::write_atomic(path, &bytes)
    }

    /// Keeps a fixture, in the place of the one of the same name.
    pub fn put(&mut self, fixture: SavedFixture) {
        match self.fixtures.iter_mut().find(|f| f.name == fixture.name) {
            Some(kept) => *kept = fixture,
            None => self.fixtures.push(fixture),
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.fixtures.retain(|f| f.name != name);
    }

    fn validate(&self) -> Result<()> {
        if self.fixtures.len() > MAX_FIXTURES {
            return Err(ProjectError::Invalid("fixtures: too many".into()));
        }
        for fixture in &self.fixtures {
            validate_name(&fixture.name)?;
            fixture.shape.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show() -> (Vec<Fixture>, Vec<VideoScreen>) {
        let mut screens = screens(&[]);
        screens[0].slices = support::added();
        screens[0].slices[0].pixels = Some(PixelMap {
            channel: 510,
            ..PixelMap::default()
        });
        (Vec::new(), screens)
    }

    fn go(show: &mut (Vec<Fixture>, Vec<VideoScreen>), op: FixtureOp) -> Result<()> {
        let id = format!("f{}", show.0.len());
        edit_fixtures(&mut show.0, &mut show.1, op, || id.clone())
    }

    fn pixels(show: &(Vec<Fixture>, Vec<VideoScreen>)) -> &PixelMap {
        show.1[0].slices[0].pixels.as_ref().unwrap()
    }

    #[test]
    fn a_slice_should_follow_its_fixture_and_keep_the_shape_when_it_goes() {
        let mut show = show();
        let slice = show.1[0].slices[0].id.clone();
        go(&mut show, FixtureOp::FromSlice { slice }).unwrap();
        assert_eq!(show.0[0].name, show.1[0].slices[0].name);
        assert_eq!(pixels(&show).fixture.as_deref(), Some("f0"));
        let shape = PixelShape {
            columns: 8,
            rows: 0,
            order: PixelOrder::Rgbw,
            ..PixelShape::default()
        };
        let id = "f0".to_owned();
        go(&mut show, FixtureOp::SetShape { id, shape }).unwrap();
        // The numbers are kept in range, and the first channel leaves room for a wider pixel.
        let map = pixels(&show);
        assert_eq!((map.shape.columns, map.shape.rows), (8, 1));
        assert_eq!(map.channel, 509);
        assert_eq!(fixture_uses(&show.1, "f0"), 1);
        go(&mut show, FixtureOp::Remove { id: "f0".into() }).unwrap();
        assert_eq!(pixels(&show).fixture, None);
        assert_eq!(pixels(&show).shape.columns, 8);
    }

    #[test]
    fn names_should_be_free_and_never_empty() {
        let mut show = show();
        for _ in 0..2 {
            let op = FixtureOp::Add {
                name: None,
                shape: PixelShape::default(),
            };
            go(&mut show, op).unwrap();
        }
        go(&mut show, FixtureOp::Duplicate { id: "f0".into() }).unwrap();
        let names: Vec<_> = show.0.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Fixture 1", "Fixture 2", "Fixture 1 2"]);
        assert!(validate_fixtures(&show.0).is_ok());
        let op = FixtureOp::Rename {
            id: "f0".into(),
            name: " ".into(),
        };
        go(&mut show, op).unwrap();
        assert!(validate_fixtures(&show.0).is_err());
        assert!(go(&mut show, FixtureOp::Remove { id: "gone".into() }).is_err());
    }

    #[test]
    fn the_library_should_keep_one_fixture_of_each_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixtures.json");
        let mut library = FixtureLibrary::load(&path).unwrap();
        assert!(library.fixtures.is_empty());
        for columns in [4, 8] {
            library.put(SavedFixture {
                name: "Bar".into(),
                shape: PixelShape {
                    columns,
                    ..PixelShape::default()
                },
            });
        }
        library.save(&path).unwrap();
        let mut read = FixtureLibrary::load(&path).unwrap();
        assert_eq!(read, library);
        assert_eq!(read.fixtures.len(), 1);
        assert_eq!(read.fixtures[0].shape.columns, 8);
        read.remove("Bar");
        assert!(read.fixtures.is_empty());
        std::fs::write(&path, r#"{"version":2,"fixtures":[]}"#).unwrap();
        assert!(FixtureLibrary::load(&path).is_err());
    }

    #[test]
    fn a_map_from_before_fixtures_should_read_as_its_own_shape() {
        let map: PixelMap =
            serde_json::from_str(r#"{"columns":4,"rows":2,"order":"grb","channel":7}"#).unwrap();
        assert_eq!((map.shape.columns, map.shape.rows), (4, 2));
        assert_eq!((map.shape.order, map.channel), (PixelOrder::Grb, 7));
        assert_eq!(map.fixture, None);
        let text = serde_json::to_string(&map).unwrap();
        assert_eq!(serde_json::from_str::<PixelMap>(&text).unwrap(), map);
    }
}
