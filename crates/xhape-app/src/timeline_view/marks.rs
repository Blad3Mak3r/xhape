//! The two rails under the ruler: markers, regions and tempo changes, and the loops and waits of the show.

use xhape_project::{ControlKind, Timeline};

use super::lanes::hex;
use super::scale::frame_x;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Marker,
    Region,
    Tempo,
    Wait,
    Loop,
}

/// A mark in frames from the origin.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub id: String,
    pub kind: MarkKind,
    pub start: f64,
    pub end: f64,
    pub name: String,
    pub color: Option<[u8; 3]>,
    /// The colour as the project stores it (`#rrggbb`), for the rows that tick it.
    pub hex: Option<String>,
}

/// A mark in content pixels. `w` is 0 for a line with its name beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkSlot {
    pub id: String,
    pub kind: MarkKind,
    pub x: f64,
    pub w: f64,
    pub name: String,
    pub color: Option<[u8; 3]>,
    /// The mark that is picked.
    pub selected: bool,
}

/// The marks of the lane under the ruler and the controls of the rail under that, each in order.
pub fn of(timeline: &Timeline) -> (Vec<Mark>, Vec<Mark>) {
    let mut marks: Vec<Mark> = Vec::new();
    for region in &timeline.regions {
        marks.push(Mark {
            id: region.id.clone(),
            kind: MarkKind::Region,
            start: region.start as f64,
            end: region.end as f64,
            name: region.name.clone(),
            color: region.color.as_deref().and_then(hex),
            hex: region.color.clone(),
        });
    }
    for marker in &timeline.markers {
        marks.push(Mark {
            id: marker.id.clone(),
            kind: MarkKind::Marker,
            start: marker.at as f64,
            end: marker.at as f64,
            name: marker.name.clone(),
            color: marker.color.as_deref().and_then(hex),
            hex: marker.color.clone(),
        });
    }
    for change in &timeline.tempo_changes {
        marks.push(Mark {
            id: change.id.clone(),
            kind: MarkKind::Tempo,
            start: change.at as f64,
            end: change.at as f64,
            name: format!(
                "{} · {}/{}",
                change.bpm, change.beats_per_bar, change.beat_unit
            ),
            color: None,
            hex: None,
        });
    }
    marks.sort_by(|a, b| a.start.total_cmp(&b.start));
    let controls = timeline
        .controls
        .iter()
        .map(|control| match control.kind {
            ControlKind::Wait => Mark {
                id: control.id.clone(),
                kind: MarkKind::Wait,
                start: control.at as f64,
                end: control.at as f64,
                name: control.name.clone(),
                color: None,
                hex: None,
            },
            ControlKind::Loop { end, .. } => Mark {
                id: control.id.clone(),
                kind: MarkKind::Loop,
                start: control.at as f64,
                end: end as f64,
                name: control.name.clone(),
                color: None,
                hex: None,
            },
        })
        .collect();
    (marks, controls)
}

/// The marks that touch `[left, left + width]` pixels, with room for a name past a line.
pub fn visible(
    marks: &[Mark],
    selected: Option<&str>,
    left: f64,
    width: f64,
    px: f64,
) -> Vec<MarkSlot> {
    const NAME_REACH: f64 = 240.0;
    marks
        .iter()
        .filter_map(|mark| {
            let x = frame_x(mark.start, px);
            let w = if mark.end > mark.start {
                (frame_x(mark.end, px) - x).max(2.0)
            } else {
                0.0
            };
            let reach = if w > 0.0 { w } else { NAME_REACH };
            (x <= left + width && x + reach >= left).then(|| MarkSlot {
                id: mark.id.clone(),
                selected: selected == Some(mark.id.as_str()),
                kind: mark.kind,
                x,
                w,
                name: mark.name.clone(),
                color: mark.color,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::{FrameRate, Marker, Project};

    #[test]
    fn only_the_marks_near_the_view_should_be_answered() {
        let mut project = Project::new("Show", FrameRate::Fps25);
        let timeline = &mut project.timelines[0];
        for (id, at) in [("a", 10), ("b", 1_000), ("c", 50_000)] {
            timeline.markers.push(Marker {
                id: id.into(),
                at,
                name: id.into(),
                color: None,
            });
        }
        let (marks, controls) = of(timeline);
        assert!(controls.is_empty());
        let shown = visible(&marks, None, 1_000.0, 1_000.0, 1.0);
        assert_eq!(
            shown.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["b"]
        );
    }
}
