//! What is picked in the Advanced Output: slices and masks, and the points of the one that is alone.

/// What a surface is: a slice of the picture or a mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Slice,
    Mask,
}

/// A slice or a mask, by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Surface {
    pub kind: Kind,
    pub id: String,
}

impl Surface {
    pub fn slice(id: &str) -> Self {
        Self {
            kind: Kind::Slice,
            id: id.into(),
        }
    }

    pub fn mask(id: &str) -> Self {
        Self {
            kind: Kind::Mask,
            id: id.into(),
        }
    }
}

/// The surfaces picked, and the points of the single one that are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub surfaces: Vec<Surface>,
    pub points: Vec<usize>,
}

impl Selection {
    pub fn has(&self, surface: &Surface) -> bool {
        self.surfaces.contains(surface)
    }

    /// The surface picked when it is the only one.
    pub fn single(&self) -> Option<&Surface> {
        match self.surfaces.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }

    /// A click on a surface: it alone, or with `extend` added to or taken out of the group. A press that may start a
    /// drag of a group (`keep_group`) leaves the group as it is when the surface is in it.
    pub fn pick_surface(&self, surface: &Surface, extend: bool, keep_group: bool) -> Self {
        let picked = self.has(surface);
        if extend {
            let surfaces = if picked {
                self.surfaces
                    .iter()
                    .filter(|item| *item != surface)
                    .cloned()
                    .collect()
            } else {
                let mut all = self.surfaces.clone();
                all.push(surface.clone());
                all
            };
            return Self {
                surfaces,
                points: Vec::new(),
            };
        }
        Self {
            surfaces: if picked && keep_group {
                self.surfaces.clone()
            } else {
                vec![surface.clone()]
            },
            points: Vec::new(),
        }
    }

    /// A click on a point of `surface`: it alone, or with `extend` added to or taken out of the points. Pressing a
    /// point that is picked keeps all of them, so they can be dragged together.
    pub fn pick_point(&self, surface: &Surface, point: usize, extend: bool) -> Self {
        let points = if self.single() == Some(surface) {
            self.points.clone()
        } else {
            Vec::new()
        };
        let picked = points.contains(&point);
        let points = if extend {
            if picked {
                points.into_iter().filter(|p| *p != point).collect()
            } else {
                let mut all = points;
                all.push(point);
                all
            }
        } else if picked {
            points
        } else {
            vec![point]
        };
        Self {
            surfaces: vec![surface.clone()],
            points,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_keeps_a_mixed_selection_and_shift_toggles_one_surface_at_a_time() {
        let (slice, mask) = (Surface::slice("slice"), Surface::mask("mask"));
        let initial = Selection::default().pick_surface(&slice, false, false);
        let group = initial.pick_surface(&mask, true, false);
        assert_eq!(group.surfaces, [slice.clone(), mask.clone()]);
        assert_eq!(group.pick_surface(&slice, false, true), group);
        assert_eq!(group.pick_surface(&mask, true, false), initial);
        // Without the keep, a click on a member picks it alone.
        assert_eq!(group.pick_surface(&slice, false, false), initial);
    }

    #[test]
    fn points_stay_within_one_surface_and_dragging_a_picked_point_keeps_the_subset() {
        let (slice, mask) = (Surface::slice("slice"), Surface::mask("mask"));
        let point = Selection::default().pick_point(&slice, 0, false);
        let subset = point.pick_point(&slice, 2, true);
        assert_eq!(subset.points, [0, 2]);
        assert_eq!(subset.pick_point(&slice, 2, false), subset);
        assert_eq!(subset.pick_point(&slice, 2, true), point);
        assert_eq!(
            subset.pick_point(&mask, 1, true),
            Selection {
                surfaces: vec![mask],
                points: vec![1]
            }
        );
    }
}
