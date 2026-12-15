//! The view model of the VJ screen (plan item V1): what the composition bar, the decks, the layer headers and
//! the crossfader show of the show and of what the grid plays, and what a typed or tapped value means. Nothing
//! in this module knows Slint; the screen only draws what it gets and says what the user did.

pub mod advanced;
pub mod bar;
pub mod cells;
pub mod folders;
pub mod grid;
pub mod inspector;
pub mod layout;
pub mod library;
pub mod map;
pub mod mapfile;
pub mod output;
pub mod presets;
pub mod sketch;
pub mod status;

/// A name the show may leave to the screen: its own, or its number (`vj.layer.default`, `vj.deck.default`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Name {
    Own(String),
    /// From 1.
    Numbered(usize),
}

impl Name {
    /// The text, with `numbered` making the words of a number.
    pub fn text(&self, numbered: impl FnOnce(usize) -> String) -> String {
        match self {
            Self::Own(name) => name.clone(),
            Self::Numbered(n) => numbered(*n),
        }
    }

    pub(crate) fn of(own: Option<&String>, number: usize) -> Self {
        own.map_or(Self::Numbered(number), |name| Self::Own(name.clone()))
    }
}
