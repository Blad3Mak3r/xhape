//! A colour in the panel: its swatch opens, under its row, the palette and a fader for each channel (red, green, blue,
//! hue, saturation and value), each of which a mapping can drive. A colour that follows a master has no faders of its own:
//! a note says to map the master. What a fader moves, and how, is the backend's (`xhape_project::vj_mapping`).

use std::collections::HashSet;
use std::rc::Rc;

use xhape_project::vj::{MasterColour, followed};
use xhape_project::vj_mapping::{Channel, ColourOwner, Target, channel_of, with_channel};

use super::{Control, Number, Row, Setter, Word};

/// What a channel is called, for the label of its fader and its tag.
fn word(channel: Channel) -> Word {
    Word::key(format!("vj.colour.{}", channel.name()))
}

/// The key that opens the palette (and the faders) of the colour row `id`.
pub(super) fn key(id: &str) -> String {
    format!("{id}/palette")
}

/// A colour row and, when its swatch has opened it, its palette and its faders. `value` is the colour as the field
/// holds it (`#rrggbb` or a reference to a master) and `set` writes it; `masters` and `can_link` say what it can
/// follow. A colour that follows a master has no faders of its own: a note says to map the master.
pub(super) fn colour_rows(
    id: &str,
    label: Word,
    owner: &ColourOwner,
    value: &str,
    set: &Setter<String>,
    masters: Option<&Rc<Vec<MasterColour>>>,
    open: &HashSet<String>,
) -> Vec<Row> {
    let shown = open.contains(&key(id));
    let control = |value: &str| Control::Colour {
        masters: masters.map_or_else(Rc::default, Rc::clone),
        can_link: masters.is_some(),
        value: value.to_owned(),
        set: Rc::clone(set),
        open: shown,
    };
    let mut out = vec![Row::new(id, label, control(value))];
    if !shown {
        return out;
    }
    out.push(Row::new(key(id), Word::raw(""), control(value)).deep());
    let followed = followed(value)
        .and_then(|master| masters.and_then(|all| all.iter().find(|m| m.id == master)));
    if let Some(master) = followed {
        out.push(
            Row::note(
                format!("{id}/via-master"),
                Word::with("vj.colour.viaMaster", &master.name),
            )
            .deep(),
        );
        return out;
    }
    let hex = value;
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
