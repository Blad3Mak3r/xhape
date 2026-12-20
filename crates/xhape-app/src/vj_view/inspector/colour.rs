//! The faders of a colour: under a colour row, a button opens a fader for each channel (red, green, blue, hue,
//! saturation and value), each of which a mapping can drive. A colour that follows a master has no faders of its own:
//! a note says to map the master. What a fader moves, and how, is the backend's (`xhape_project::vj_mapping`).

use std::collections::HashSet;
use std::rc::Rc;

use xhape_project::vj_mapping::{Channel, ColourOwner, Target, channel_of, with_channel};

use super::{Button, Control, Do, Number, Row, Setter, Word};

/// What a channel is called, for the label of its fader and its tag.
fn word(channel: Channel) -> Word {
    Word::key(format!("vj.colour.{}", channel.name()))
}

/// The id of the button that opens the faders of the colour row `id`.
pub(super) fn key(id: &str) -> String {
    format!("{id}/faders")
}

/// The rows under the colour row `id` whose colour is `hex` (`#rrggbb`) and set by `set`: the button, and the faders
/// when it is open. `master` is the name of the master the colour follows, if it does.
pub(super) fn rows(
    id: &str,
    owner: &ColourOwner,
    hex: &str,
    master: Option<&str>,
    set: &Setter<String>,
    open: &HashSet<String>,
) -> Vec<Row> {
    if let Some(name) = master {
        return vec![
            Row::note(
                format!("{id}/via-master"),
                Word::with("vj.colour.viaMaster", name),
            )
            .deep(),
        ];
    }
    let shown = open.contains(&key(id));
    let button = Button::text("", Word::key("vj.colour.faders"), Do::Fold(key(id))).on(shown);
    let mut out = vec![Row::new(key(id), Word::raw(""), Control::Buttons(vec![button])).deep()];
    if !shown {
        return out;
    }
    for channel in Channel::ALL {
        let set = Rc::clone(set);
        let current = hex.to_owned();
        let mut number = Number::new(
            word(channel),
            f64::from(channel_of(hex, channel).unwrap_or(0.0)),
            (0.0, 1.0),
            0.0,
            move |value| {
                let next = with_channel(&current, channel, value as f32)?;
                set(next)
            },
        );
        match channel {
            Channel::Red | Channel::Green | Channel::Blue => {
                number.shown = 255.0;
                number.decimals = 0;
            }
            Channel::Hue => {
                number.shown = 360.0;
                number.unit = "°".into();
                number.decimals = 0;
            }
            Channel::Saturation | Channel::Value => {
                number.shown = 100.0;
                number.unit = "%".into();
                number.decimals = 0;
            }
        }
        number.map = Some(Target::Colour {
            owner: owner.clone(),
            channel,
        });
        out.push(
            Row::numbers(
                format!("{id}/fader/{}", channel.name()),
                word(channel),
                vec![number],
            )
            .deep(),
        );
    }
    out
}
