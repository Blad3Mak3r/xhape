//! The tools of the Advanced Output's middle: what it shows, how a drag moves things and what helps place them.

/// What the middle shows: the composition the slices are cut from, a screen they are placed on, or an LED fixture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stage {
    #[default]
    Input,
    Output,
    Fixtures,
}

impl Stage {
    pub const ALL: [Self; 3] = [Self::Input, Self::Output, Self::Fixtures];

    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn from_index(index: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(index).ok()?).copied()
    }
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
    Linked,
    Leds,
}

impl Switch {
    pub const ALL: [Self; 5] = [
        Self::Grid,
        Self::Snap,
        Self::Guides,
        Self::Linked,
        Self::Leds,
    ];

    pub fn from_index(index: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(index).ok()?).copied()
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
    /// A slice corner dragged alone takes the corners that share its edges along their axis.
    pub linked: bool,
    /// The slices sent to LEDs show each one in the colour it is sent (the input stage).
    pub leds: bool,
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
            linked: true,
            leds: true,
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
            Switch::Linked => &mut self.linked,
            Switch::Leds => &mut self.leds,
        };
        *flag = !*flag;
    }

    pub fn is_on(&self, switch: Switch) -> bool {
        match switch {
            Switch::Grid => self.grid,
            Switch::Snap => self.snap,
            Switch::Guides => self.guides,
            Switch::Linked => self.linked,
            Switch::Leds => self.leds,
        }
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
    fn a_switch_is_found_by_its_place() {
        assert_eq!(Switch::from_index(1), Some(Switch::Snap));
        assert_eq!(Switch::from_index(3), Some(Switch::Linked));
        assert_eq!(Switch::from_index(5), None);
        assert_eq!(Mode::from_index(2), Some(Mode::Rotate));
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
