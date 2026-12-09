//! The tools of the Advanced Output's middle: what it shows, how a drag moves things and what helps place them.

use super::words::Word;

/// What the middle shows: the composition the slices are cut from, or a screen they are placed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stage {
    #[default]
    Input,
    Output,
}

/// What a drag does to the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Move,
    Scale,
    Rotate,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Move, Self::Scale, Self::Rotate];

    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn from_index(index: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(index).ok()?).copied()
    }

    /// The word of the gesture the backend takes.
    pub fn wire(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Scale => "scale",
            Self::Rotate => "rotate",
        }
    }
}

/// A switch of the tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Grid,
    Snap,
    Guides,
}

impl Switch {
    pub const ALL: [Self; 3] = [Self::Grid, Self::Snap, Self::Guides];

    pub fn from_index(index: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(index).ok()?).copied()
    }

    /// The key of its words.
    pub fn key(self) -> &'static str {
        match self {
            Self::Grid => "vj.ao.grid",
            Self::Snap => "vj.ao.snap",
            Self::Guides => "vj.ao.guides",
        }
    }
}

/// A number of the tools, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Number {
    GridWidth,
    GridHeight,
    SnapDistance,
}

impl Number {
    pub const ALL: [Self; 3] = [Self::GridWidth, Self::GridHeight, Self::SnapDistance];

    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn from_index(index: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(index).ok()?).copied()
    }

    /// The most it can be.
    pub fn limit(self) -> u32 {
        match self {
            Self::GridWidth | Self::GridHeight => 16384,
            Self::SnapDistance => 64,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tools {
    pub grid: bool,
    pub snap: bool,
    pub guides: bool,
    pub grid_width: u32,
    pub grid_height: u32,
    pub snap_distance: u32,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            grid: false,
            snap: false,
            guides: true,
            grid_width: 100,
            grid_height: 100,
            snap_distance: 8,
        }
    }
}

impl Tools {
    pub fn flip(&mut self, switch: Switch) {
        let flag = match switch {
            Switch::Grid => &mut self.grid,
            Switch::Snap => &mut self.snap,
            Switch::Guides => &mut self.guides,
        };
        *flag = !*flag;
    }

    pub fn is_on(&self, switch: Switch) -> bool {
        match switch {
            Switch::Grid => self.grid,
            Switch::Snap => self.snap,
            Switch::Guides => self.guides,
        }
    }

    /// What the one menu of the switches shows: each switch with whether it is on, and what the button says.
    pub fn view(&self) -> ([(Word, bool); 3], Word) {
        let rows = Switch::ALL.map(|s| (Word::Key(s.key()), self.is_on(s)));
        let on = rows.iter().filter(|(_, on)| *on).map(|(w, _)| w.clone());
        let summary = Word::summary(on.collect(), Word::Key("setup.video.off"));
        (rows, summary)
    }

    pub fn get(&self, number: Number) -> u32 {
        match number {
            Number::GridWidth => self.grid_width,
            Number::GridHeight => self.grid_height,
            Number::SnapDistance => self.snap_distance,
        }
    }

    /// Takes a typed whole number from 1 to the limit; any other text is refused and the number stays.
    pub fn set(&mut self, number: Number, text: &str) -> bool {
        let Some(value) = text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (1..=number.limit()).contains(v))
        else {
            return false;
        };
        match number {
            Number::GridWidth => self.grid_width = value,
            Number::GridHeight => self.grid_height = value,
            Number::SnapDistance => self.snap_distance = value,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_a_whole_count_within_its_limit() {
        let mut tools = Tools::default();
        assert!(tools.set(Number::GridWidth, " 250 "));
        assert_eq!(tools.grid_width, 250);
        for text in ["0", "-3", "2.5", "x", "16385", ""] {
            assert!(!tools.set(Number::GridWidth, text), "{text}");
        }
        assert_eq!(tools.grid_width, 250);
        assert!(!tools.set(Number::SnapDistance, "65"));
        assert!(tools.set(Number::SnapDistance, "64"));
    }

    #[test]
    fn the_menu_of_switches_says_which_are_on() {
        let mut tools = Tools::default();
        let say = |key: &str| key.to_owned();
        let with = |key: &str, _: &[String]| key.to_owned();
        let (rows, summary) = tools.view();
        assert_eq!(rows[2], (Word::Key("vj.ao.guides"), true));
        assert_eq!(summary.text(&say, &with), "vj.ao.guides");
        tools.flip(Switch::Grid);
        tools.flip(Switch::Snap);
        assert_eq!(
            tools.view().1.text(&say, &with),
            "vj.ao.grid, vj.ao.snap +1"
        );
        tools.flip(Switch::Grid);
        tools.flip(Switch::Snap);
        tools.flip(Switch::Guides);
        assert_eq!(tools.view().1.text(&say, &with), "setup.video.off");
        assert_eq!(Switch::from_index(1), Some(Switch::Snap));
        assert_eq!(Switch::from_index(3), None);
    }

    #[test]
    fn the_switches_flip_and_guides_start_on() {
        let mut tools = Tools::default();
        assert!(tools.guides && !tools.grid && !tools.snap);
        tools.flip(Switch::Grid);
        tools.flip(Switch::Guides);
        assert!(tools.grid && !tools.guides);
    }
}
