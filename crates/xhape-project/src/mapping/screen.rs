//! Screens: the windows of the output, each on a display of its own.

use serde::{Deserialize, Serialize};

use super::*;
use crate::{ProjectError, Result};

/// The `display` of a screen that is not a window but a source on the network, sent through NDI.
pub const NDI_DISPLAY: &str = "ndi";
/// The `display` of a screen shared with the other programs of a Windows computer, through Spout.
pub const SPOUT_DISPLAY: &str = "spout";

/// A window of the output, on a display of its own, and the slices drawn on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoScreen {
    pub id: String,
    pub name: String,
    /// The display this project's screen opens on, or [`NDI_DISPLAY`] or
    /// [`SPOUT_DISPLAY`]; absent leaves it closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    /// Absent uses the automatic mode based on the display hosting the editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen: Option<bool>,
    /// None is the whole picture fitted to the screen.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slices: Vec<Slice>,
    /// Drawn over the slices, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masks: Vec<Mask>,
    /// Off: the window stays open and shows black.
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub enabled: bool,
    /// Sent to other programs, it is clear where nothing is drawn, instead of black.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub transparent: bool,
}

fn enabled() -> bool {
    true
}

fn is_enabled(on: &bool) -> bool {
    *on
}

impl VideoScreen {
    fn main() -> Self {
        Self {
            id: MAIN_SCREEN.into(),
            name: "Screen 1".into(),
            display: None,
            fullscreen: None,
            slices: Vec::new(),
            masks: Vec::new(),
            enabled: true,
            transparent: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ScreenOp {
    /// A new screen with no slices, named "Screen n".
    Add,
    /// Any screen but the main one.
    Remove {
        id: String,
    },
    Rename {
        id: String,
        name: String,
    },
    /// Assigns the screen to a display or closes it.
    Display {
        id: String,
        display: Option<String>,
    },
    /// A quick output selection is one Advanced Output edit and one undo step.
    RouteMain {
        display: String,
        fullscreen: bool,
    },
    /// Overrides automatic fullscreen placement.
    Fullscreen {
        id: String,
        fullscreen: Option<bool>,
    },
    /// Off: the screen's window outputs black. The main screen too.
    Enable {
        id: String,
        enabled: bool,
    },
    /// Whether a screen sent to other programs is clear where nothing is drawn.
    Transparent {
        id: String,
        transparent: bool,
    },
    /// Fades every slice that shares part of the picture with a neighbour over exactly that part, on whichever
    /// screens they are, so that their projectors blend. Sides that share nothing keep their fade.
    BlendOverlaps,
}

/// A side of a slice that shares part of the picture with a neighbour: its screen and slice by place, and how much
/// of the slice's width or height is shared.
struct Overlap {
    at: (usize, usize),
    side: EdgeField,
    share: f32,
}

/// Every shared side of the visible slices of the enabled screens. Two slices are neighbours along one axis when
/// they cover at least half of each other's smaller side along the other (so the slices of a grid that only meet at
/// a corner are not). A turned slice, or one with a shape of its own, has no side to fade.
fn overlaps(screens: &[VideoScreen]) -> Vec<Overlap> {
    let slices: Vec<_> = screens
        .iter()
        .enumerate()
        .filter(|(_, screen)| screen.enabled)
        .flat_map(|(s, screen)| {
            let slices = screen.slices.iter().enumerate();
            slices.map(move |(i, slice)| ((s, i), slice))
        })
        .filter(|(_, slice)| !slice.hidden && slice.rotation == 0.0 && slice.shape.is_none())
        .collect();
    let mut found = Vec::new();
    for (at, a) in &slices {
        for (other, b) in &slices {
            if a.source != b.source {
                continue;
            }
            let across = |r: Rect| (r.x, r.width);
            let down = |r: Rect| (r.y, r.height);
            for (along, beside, sides) in [
                (
                    across as fn(Rect) -> (f32, f32),
                    down as fn(Rect) -> (f32, f32),
                    [EdgeField::Right, EdgeField::Left],
                ),
                (down, across, [EdgeField::Bottom, EdgeField::Top]),
            ] {
                let ((from, size), (next, next_size)) = (along(a.input), along(b.input));
                let ((p, s), (q, t)) = (beside(a.input), beside(b.input));
                let shared = from + size - next;
                let facing = (p + s).min(q + t) - p.max(q);
                // `a` comes first and ends inside `b`; the pair the other way round is found on its own turn.
                if from < next
                    && from + size < next + next_size
                    && shared > 1e-4
                    && facing >= s.min(t) / 2.0
                {
                    found.push(Overlap {
                        at: *at,
                        side: sides[0],
                        share: shared / size,
                    });
                    found.push(Overlap {
                        at: *other,
                        side: sides[1],
                        share: shared / next_size,
                    });
                }
            }
        }
    }
    found
}

/// Whether [`ScreenOp::BlendOverlaps`] has anything to fade.
pub fn has_overlaps(screens: &[VideoScreen]) -> bool {
    !overlaps(screens).is_empty()
}

/// With two neighbours on one side, the fade covers the wider overlap.
fn blend_overlaps(screens: &mut [VideoScreen]) {
    let found = overlaps(screens);
    let side = |screens: &mut [VideoScreen], overlap: &Overlap, set: fn(f32, f32) -> f32| {
        let edge = &mut screens[overlap.at.0].slices[overlap.at.1].soft_edge;
        let value = match overlap.side {
            EdgeField::Left => &mut edge.left,
            EdgeField::Right => &mut edge.right,
            EdgeField::Top => &mut edge.top,
            EdgeField::Bottom => &mut edge.bottom,
            EdgeField::Gamma => return,
        };
        *value = set(*value, overlap.share.clamp(0.0, 1.0));
    };
    for overlap in &found {
        side(screens, overlap, |_, _| 0.0);
    }
    for overlap in &found {
        side(screens, overlap, f32::max);
    }
}

/// The screens of an output with the main one first, as `screens` lists them or made when it does
/// not.
pub fn screens(screens: &[VideoScreen]) -> Vec<VideoScreen> {
    let mut all = screens.to_vec();
    with_main(&mut all);
    all
}

/// A slice as the outline and chaser generators draw it: its id, its input (the part of the
/// composition it takes) and the degrees that part is turned clockwise about its middle.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineInput {
    pub id: String,
    pub input: Rect,
    pub rotation: f32,
    /// The edge of its free-form shape, each place from 0 to 1 along the sides of `input`; empty for a plain slice.
    pub shape: Vec<Point>,
}

impl From<(String, Rect)> for OutlineInput {
    fn from((id, input): (String, Rect)) -> Self {
        Self {
            id,
            input,
            rotation: 0.0,
            shape: Vec::new(),
        }
    }
}

/// The slices an outline generator can draw: each visible slice of an enabled screen.
pub fn outline_inputs(screens: &[VideoScreen]) -> Vec<OutlineInput> {
    screens
        .iter()
        .filter(|screen| screen.enabled)
        .flat_map(|screen| &screen.slices)
        .filter(|slice| !slice.hidden)
        .map(|slice| OutlineInput {
            id: slice.id.clone(),
            input: slice.input,
            rotation: slice.rotation,
            shape: slice
                .shape
                .as_ref()
                .map_or_else(Vec::new, SliceShape::drawn_input),
        })
        .collect()
}

/// The layers and groups that the visible slices of enabled screens cut instead of the
/// composition, each once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SliceSources {
    pub layers: Vec<String>,
    pub groups: Vec<String>,
}

pub fn slice_sources(screens: &[VideoScreen]) -> SliceSources {
    let mut found = SliceSources::default();
    let slices = screens
        .iter()
        .filter(|screen| screen.enabled)
        .flat_map(|screen| &screen.slices)
        .filter(|slice| !slice.hidden);
    for slice in slices {
        let (list, id) = match &slice.source {
            SliceSource::Composition => continue,
            SliceSource::Layer(id) => (&mut found.layers, id),
            SliceSource::Group(id) => (&mut found.groups, id),
        };
        if !list.contains(id) {
            list.push(id.clone());
        }
    }
    found
}

fn with_main(screens: &mut Vec<VideoScreen>) {
    if !screens.iter().any(|screen| screen.id == MAIN_SCREEN) {
        screens.insert(0, VideoScreen::main());
    }
}

/// The screen `id` of `screens`, the main one added first when it is missing.
pub fn screen_mut<'a>(screens: &'a mut Vec<VideoScreen>, id: &str) -> Result<&'a mut VideoScreen> {
    with_main(screens);
    screens
        .iter_mut()
        .find(|screen| screen.id == id)
        .ok_or_else(|| ProjectError::Invalid(format!("no screen {id}")))
}

/// Applies `op` to `screens`; `new_id` names a new screen. The caller validates the result.
pub fn edit_screens(
    screens: &mut Vec<VideoScreen>,
    op: ScreenOp,
    new_id: impl FnOnce() -> String,
) -> Result<()> {
    with_main(screens);
    match op {
        ScreenOp::Add => {
            if screens.len() >= MAX_SCREENS {
                return Err(ProjectError::Invalid("too many screens".into()));
            }
            let number = (1..)
                .find(|n| !screens.iter().any(|s| s.name == format!("Screen {n}")))
                .unwrap_or(1);
            screens.push(VideoScreen {
                id: new_id(),
                name: format!("Screen {number}"),
                display: None,
                fullscreen: None,
                slices: Vec::new(),
                masks: Vec::new(),
                enabled: true,
                transparent: false,
            });
        }
        ScreenOp::Remove { id } => {
            if id == MAIN_SCREEN {
                return Err(ProjectError::Invalid("the main screen stays".into()));
            }
            let before = screens.len();
            screens.retain(|screen| screen.id != id);
            if screens.len() == before {
                return Err(ProjectError::Invalid(format!("no screen {id}")));
            }
        }
        ScreenOp::Rename { id, name } => {
            screen_mut(screens, &id)?.name = name.trim().to_owned();
        }
        ScreenOp::Display { id, display } => screen_mut(screens, &id)?.display = display,
        ScreenOp::RouteMain {
            display,
            fullscreen,
        } => {
            let main = screen_mut(screens, MAIN_SCREEN)?;
            main.display = Some(display);
            main.fullscreen = Some(fullscreen);
        }
        ScreenOp::Fullscreen { id, fullscreen } => {
            screen_mut(screens, &id)?.fullscreen = fullscreen;
        }
        ScreenOp::Enable { id, enabled } => screen_mut(screens, &id)?.enabled = enabled,
        ScreenOp::Transparent { id, transparent } => {
            screen_mut(screens, &id)?.transparent = transparent;
        }
        ScreenOp::BlendOverlaps => blend_overlaps(screens),
    }
    Ok(())
}

pub fn validate_screens(screens: &[VideoScreen]) -> Result<()> {
    let invalid = |why: &str| Err(ProjectError::Invalid(format!("video screens: {why}")));
    if screens.len() > MAX_SCREENS {
        return invalid("too many screens");
    }
    let mut ids = std::collections::HashSet::new();
    for screen in screens {
        if screen.id.is_empty() || !ids.insert(screen.id.as_str()) {
            return invalid("a screen id is empty or repeated");
        }
        if screen.name.is_empty() || screen.name.chars().count() > MAX_NAME {
            return invalid("a screen name is empty or too long");
        }
        if screen
            .display
            .as_ref()
            .is_some_and(|id| id.trim().is_empty())
        {
            return invalid("a display name is empty");
        }
        validate(&screen.slices)?;
        validate_masks(&screen.masks)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_routes_are_explicit_and_preserve_the_other_screens() {
        let mut list = Vec::new();
        edit_screens(&mut list, ScreenOp::Add, || "second".into()).unwrap();
        let other = list[1].clone();
        list[0].enabled = false;
        for (display, fullscreen) in [("a", true), ("a", true), ("b", false), ("a", false)] {
            edit_screens(
                &mut list,
                ScreenOp::RouteMain {
                    display: display.into(),
                    fullscreen,
                },
                String::new,
            )
            .unwrap();
            assert!(!list[0].enabled);
            assert_eq!(list[0].display.as_deref(), Some(display));
            assert_eq!(list[0].fullscreen, Some(fullscreen));
            assert_eq!(list[1], other);
        }
    }

    #[test]
    fn screens_should_keep_the_main_one() {
        let mut list = Vec::new();
        edit_screens(&mut list, ScreenOp::Add, || "s2".into()).unwrap();
        assert_eq!(
            list.iter()
                .map(|s| (s.id.as_str(), s.name.as_str()))
                .collect::<Vec<_>>(),
            [(MAIN_SCREEN, "Screen 1"), ("s2", "Screen 2")]
        );
        let remove_main = ScreenOp::Remove {
            id: MAIN_SCREEN.into(),
        };
        assert!(edit_screens(&mut list, remove_main, String::new).is_err());
        let rename = ScreenOp::Rename {
            id: "s2".into(),
            name: " Left wall ".into(),
        };
        edit_screens(&mut list, rename, String::new).unwrap();
        assert_eq!(list[1].name, "Left wall");
        apply(
            &mut screen_mut(&mut list, "s2").unwrap().slices,
            MappingOp::Add,
            || "a".into(),
        )
        .unwrap();
        assert!(validate_screens(&list).is_ok());
        edit_screens(&mut list, ScreenOp::Remove { id: "s2".into() }, String::new).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(screens(&[])[0].id, MAIN_SCREEN);
        assert!(screen_mut(&mut list, "gone").is_err());
    }

    #[test]
    fn screens_should_switch_off_and_default_on() {
        let mut list = Vec::new();
        let off = ScreenOp::Enable {
            id: MAIN_SCREEN.into(),
            enabled: false,
        };
        edit_screens(&mut list, off, String::new).unwrap();
        assert!(!list[0].enabled);
        let json = serde_json::to_string(&list[0]).unwrap();
        assert!(json.contains("\"enabled\":false"));
        let on = ScreenOp::Enable {
            id: MAIN_SCREEN.into(),
            enabled: true,
        };
        edit_screens(&mut list, on, String::new).unwrap();
        let json = serde_json::to_string(&list[0]).unwrap();
        assert!(!json.contains("enabled") && !json.contains("transparent"));
        let clear = ScreenOp::Transparent {
            id: MAIN_SCREEN.into(),
            transparent: true,
        };
        edit_screens(&mut list, clear, String::new).unwrap();
        let json = serde_json::to_string(&list[0]).unwrap();
        assert!(json.contains("\"transparent\":true"));
        let old: VideoScreen = serde_json::from_str(r#"{"id":"a","name":"A"}"#).unwrap();
        assert!(old.enabled);
        assert!(old.display.is_none());
        assert!(old.fullscreen.is_none());
        let gone = ScreenOp::Enable {
            id: "gone".into(),
            enabled: false,
        };
        assert!(edit_screens(&mut list, gone, String::new).is_err());
    }

    #[test]
    fn slice_sources_should_list_each_layer_and_group_of_visible_slices_once() {
        let slice = |id: &str, hidden: bool, source: SliceSource| Slice {
            id: id.into(),
            name: id.into(),
            input: Rect::FULL,
            rotation: 0.0,
            corners: FULL_CORNERS,
            mesh: None,
            shape: None,
            pixels: None,
            hidden,
            soft_edge: SoftEdge::default(),
            test_card: TestCard::default(),
            source,
        };
        let mut screen = VideoScreen::main();
        screen.slices = vec![
            slice("a", false, SliceSource::Layer("l1".into())),
            slice("b", false, SliceSource::Layer("l1".into())),
            slice("c", false, SliceSource::Group("g1".into())),
            slice("d", true, SliceSource::Layer("l2".into())),
            slice("e", false, SliceSource::Composition),
        ];
        let found = slice_sources(&[screen]);
        assert_eq!(found.layers, ["l1"]);
        assert_eq!(found.groups, ["g1"]);
    }

    #[test]
    fn outlines_should_skip_hidden_slices_and_disabled_screens() {
        let slice = |id: &str, hidden: bool| Slice {
            id: id.into(),
            name: id.into(),
            input: Rect::FULL,
            rotation: 0.0,
            corners: FULL_CORNERS,
            mesh: None,
            shape: None,
            pixels: None,
            hidden,
            soft_edge: SoftEdge::default(),
            test_card: TestCard::default(),
            source: SliceSource::default(),
        };
        let screen = |id: &str, enabled: bool, slices: Vec<Slice>| VideoScreen {
            transparent: false,
            id: id.into(),
            name: id.into(),
            display: None,
            fullscreen: None,
            slices,
            masks: Vec::new(),
            enabled,
        };
        let list = [
            screen("a", true, vec![slice("s1", false), slice("s2", true)]),
            screen("b", false, vec![slice("s3", false)]),
        ];
        let ids: Vec<_> = outline_inputs(&list)
            .into_iter()
            .map(|slice| slice.id)
            .collect();
        assert_eq!(ids, ["s1"]);
    }

    /// A screen per input rectangle, with one slice that shows it.
    fn walls(inputs: &[Rect]) -> Vec<VideoScreen> {
        inputs
            .iter()
            .enumerate()
            .map(|(at, input)| {
                let mut screen = VideoScreen::main();
                screen.id = format!("s{at}");
                screen.slices = added();
                screen.slices[0].input = *input;
                screen
            })
            .collect()
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn overlapping_slices_should_fade_over_what_they_share() {
        let mut screens = walls(&[rect(0.0, 0.0, 0.6, 1.0), rect(0.5, 0.0, 0.5, 1.0)]);
        screens[0].slices[0].soft_edge.top = 0.3;
        screens[0].slices[0].soft_edge.right = 0.9;
        assert!(has_overlaps(&screens));
        edit_screens(&mut screens, ScreenOp::BlendOverlaps, String::new).unwrap();
        // The main screen joins the list first.
        let edge = |screens: &[VideoScreen], at: usize| screens[at + 1].slices[0].soft_edge;
        let (left, right) = (edge(&screens, 0), edge(&screens, 1));
        assert!((left.right - 1.0 / 6.0).abs() < 1e-5, "{left:?}");
        assert!((right.left - 0.2).abs() < 1e-5, "{right:?}");
        assert_eq!((left.left, left.top, right.right), (0.0, 0.3, 0.0));
    }

    #[test]
    fn only_neighbours_should_be_blended() {
        // A grid of two by two: each slice blends with the one beside and the one below, not with the opposite one.
        let mut grid = walls(&[
            rect(0.0, 0.0, 0.6, 0.6),
            rect(0.4, 0.0, 0.6, 0.6),
            rect(0.0, 0.4, 0.6, 0.6),
            rect(0.4, 0.4, 0.6, 0.6),
        ]);
        assert_eq!(overlaps(&grid).len(), 8);
        grid[1].enabled = false;
        grid[2].slices[0].hidden = true;
        assert!(!has_overlaps(&grid));
        let apart = walls(&[rect(0.0, 0.0, 0.5, 1.0), rect(0.5, 0.0, 0.5, 1.0)]);
        assert!(!has_overlaps(&apart));
        let same = walls(&[Rect::FULL, Rect::FULL]);
        assert!(!has_overlaps(&same));
    }
}
