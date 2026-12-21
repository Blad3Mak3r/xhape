//! The faders of a colour: a colour field of an effect or a generator, or a master colour, has a fader for each of
//! its channels (red, green, blue, hue, saturation and value), each 0 to 1, that a source can drive. A field that
//! follows a master is driven through the master, as every field that follows it is.

use super::*;
use crate::generator::rgb;
use crate::vj::followed;

/// A channel of a colour, as a fader of 0 to 1 moves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Channel {
    Red,
    Green,
    Blue,
    /// 0 to 1 is the turn of the colour wheel, 0 to 360 degrees.
    Hue,
    Saturation,
    Value,
}

impl Channel {
    /// Every channel, in the order the faders are listed.
    pub const ALL: [Self; 6] = [
        Self::Red,
        Self::Green,
        Self::Blue,
        Self::Hue,
        Self::Saturation,
        Self::Value,
    ];

    /// The name the channel has in the text of a target.
    pub fn name(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Value => "value",
        }
    }
}

/// Which colour a fader moves.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "of", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ColourOwner {
    /// A master colour.
    Master { master: String },
    /// A colour setting of an effect (`colour`).
    Effect { effect: String, param: String },
    /// A colour setting of a generator clip (`colour`, `from`, `to`...).
    Generator { clip: String, name: String },
}

impl ColourOwner {
    /// The text the colour is held as: `#rrggbb`, or the reference to a master.
    fn text(&self, vj: &Vj) -> Option<String> {
        match self {
            Self::Master { master } => vj.master(master).map(|m| m.colour.clone()),
            Self::Effect { effect, param } => {
                let kind = serde_json::to_value(&vj.find_effect(effect)?.kind).ok()?;
                Some(kind.get(param)?.as_str()?.to_owned())
            }
            Self::Generator { clip, name } => {
                let (_, clip) = vj.find_clip(clip)?;
                let generator = serde_json::to_value(clip.generator.as_ref()?).ok()?;
                Some(generator.get(name)?.as_str()?.to_owned())
            }
        }
    }

    /// The master the colour follows, if it does.
    pub fn followed<'a>(&self, vj: &'a Vj) -> Option<&'a str> {
        let text = self.text(vj)?;
        let id = followed(&text)?;
        vj.master_colours
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.id.as_str())
    }

    /// Whether what it names is in the grid and is a colour.
    pub fn exists(&self, vj: &Vj) -> bool {
        self.text(vj)
            .is_some_and(|text| rgb(vj.colour_of(&text)).is_some())
    }

    /// The edit that gives the colour the text `colour`.
    fn set(&self, vj: &Vj, colour: String) -> Option<VjOp> {
        match self {
            Self::Master { master } => Some(VjOp::MasterColourSet {
                id: master.clone(),
                colour,
            }),
            Self::Effect { effect, param } => {
                let mut kind = serde_json::to_value(&vj.find_effect(effect)?.kind).ok()?;
                *kind.get_mut(param)? = colour.into();
                Some(VjOp::EffectParams {
                    effect: effect.clone(),
                    kind: serde_json::from_value(kind).ok()?,
                })
            }
            Self::Generator { clip, name } => {
                let (_, found) = vj.find_clip(clip)?;
                let mut generator = serde_json::to_value(found.generator.as_ref()?).ok()?;
                *generator.get_mut(name)? = colour.into();
                Some(VjOp::ClipGenerator {
                    clip: clip.clone(),
                    generator: serde_json::from_value(generator).ok()?,
                })
            }
        }
    }
}

/// `(hue 0 to 1, saturation, value)` of an `[r, g, b]` colour.
fn hsv(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb;
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    let hue = if delta == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    [hue / 6.0, if max == 0.0 { 0.0 } else { delta / max }, max]
}

fn from_hsv([hue, saturation, value]: [f32; 3]) -> [f32; 3] {
    let h = hue.rem_euclid(1.0) * 6.0;
    let channel = |n: f32| {
        let k = (n + h).rem_euclid(6.0);
        value - value * saturation * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [channel(5.0), channel(3.0), channel(1.0)]
}

fn hex_of([r, g, b]: [f32; 3]) -> String {
    let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

/// The value of `channel` in `colour` (`#rrggbb`), 0 to 1.
pub fn channel_of(colour: &str, channel: Channel) -> Option<f32> {
    let [r, g, b] = rgb(colour)?.map(|c| f32::from(c) / 255.0);
    let [h, s, v] = hsv([r, g, b]);
    Some(match channel {
        Channel::Red => r,
        Channel::Green => g,
        Channel::Blue => b,
        Channel::Hue => h,
        Channel::Saturation => s,
        Channel::Value => v,
    })
}

/// `colour` (`#rrggbb`) with `channel` at `value` (0 to 1) and the others as they are.
pub fn with_channel(colour: &str, channel: Channel, value: f32) -> Option<String> {
    let value = value.clamp(0.0, 1.0);
    let [r, g, b] = rgb(colour)?.map(|c| f32::from(c) / 255.0);
    let mut rgb = [r, g, b];
    match channel {
        Channel::Red => rgb[0] = value,
        Channel::Green => rgb[1] = value,
        Channel::Blue => rgb[2] = value,
        Channel::Hue | Channel::Saturation | Channel::Value => {
            let mut hsv = hsv(rgb);
            let at = match channel {
                Channel::Hue => 0,
                Channel::Saturation => 1,
                _ => 2,
            };
            hsv[at] = value;
            rgb = from_hsv(hsv);
        }
    }
    Some(hex_of(rgb))
}

/// The edit that puts `channel` of the colour at `value`; a colour that follows a master moves the master.
pub fn value_op(vj: &Vj, owner: &ColourOwner, channel: Channel, value: f32) -> Option<VjOp> {
    if !value.is_finite() {
        return None;
    }
    let text = owner.text(vj)?;
    let next = with_channel(vj.colour_of(&text), channel, value)?;
    match owner.followed(vj) {
        Some(id) => ColourOwner::Master { master: id.into() }.set(vj, next),
        None => owner.set(vj, next),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_should_move_alone_and_read_back() {
        assert_eq!(
            with_channel("#000000", Channel::Red, 1.0).as_deref(),
            Some("#ff0000")
        );
        assert_eq!(
            with_channel("#ff0000", Channel::Blue, 1.0).as_deref(),
            Some("#ff00ff")
        );
        assert_eq!(
            with_channel("#ff0000", Channel::Hue, 1.0 / 3.0).as_deref(),
            Some("#00ff00")
        );
        assert_eq!(
            with_channel("#ff0000", Channel::Saturation, 0.0).as_deref(),
            Some("#ffffff")
        );
        assert_eq!(
            with_channel("#ff0000", Channel::Value, 0.0).as_deref(),
            Some("#000000")
        );
        assert_eq!(channel_of("#00ff00", Channel::Hue), Some(1.0 / 3.0));
        assert_eq!(channel_of("#808080", Channel::Saturation), Some(0.0));
        assert!(with_channel("red", Channel::Red, 1.0).is_none());
    }
}
