//! The map mode of the VJ screen (plan item V7): which control waits for a source, what each mappable control
//! says about its mappings (a word and a source), and what Escape does. Nothing in this module knows Slint; the
//! screen asks about a control by what it is (`kind` and the id of what it acts on) and draws the answer.

use std::collections::HashMap;

use xhape_project::keymap::ActionView;
use xhape_project::vj::Vj;
use xhape_project::vj_mapping::{Mapping, MidiKind, Source, Target};

use super::Name;
use super::grid::clip_label;

/// The words of the screen: one for a key, one for a key with a value.
pub type Say<'a> = &'a dyn Fn(&str) -> String;
pub type Say1<'a> = &'a dyn Fn(&str, &str) -> String;

/// The target a control is, from its kind (the serde name of the target) and the id of the layer, group, clip,
/// column or deck it acts on (empty for the controls of the composition). `None` for what that does not name.
pub fn target_of(kind: &str, id: &str) -> Option<Target> {
    let mut value = serde_json::json!({ "kind": kind });
    let field = ["layer", "group", "clip", "column", "deck"]
        .into_iter()
        .find(|field| kind.starts_with(field));
    if let (Some(field), false) = (field, id.is_empty()) {
        value[field] = id.into();
    }
    serde_json::from_value(value).ok()
}

/// What a control shows in map mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Free,
    Mapped,
    /// The control waits for a source.
    Learning,
}

/// What Escape did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Escaped {
    /// Map mode is off: Escape means something else.
    Nothing,
    /// The wait for a source was left.
    Learn,
    /// Map mode was left.
    Mode,
}

/// The sources of every target of the show, in the order the mappings are kept.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Marks {
    by_target: HashMap<Target, Vec<Source>>,
}

impl Marks {
    pub fn of(mappings: &[Mapping]) -> Self {
        let mut by_target: HashMap<Target, Vec<Source>> = HashMap::new();
        for mapping in mappings {
            by_target
                .entry(mapping.target.clone())
                .or_default()
                .push(mapping.source.clone());
        }
        Self { by_target }
    }

    pub fn sources(&self, target: &Target) -> &[Source] {
        self.by_target.get(target).map_or(&[], Vec::as_slice)
    }
}

/// Whether any mapping is driven by a key of the keyboard.
pub fn uses_keys(mappings: &[Mapping]) -> bool {
    mappings
        .iter()
        .any(|mapping| matches!(mapping.source, Source::Key { .. }))
}

/// The keys of the shortcuts that turn map mode on and off (the defaults of `vj_shortcuts.json`; the source is learned
/// from whatever is heard, so all four do the same).
pub fn map_keys() -> Vec<ActionView> {
    [
        ("mapKeys", "Mod+Shift+K"),
        ("mapMidi", "Mod+Shift+M"),
        ("mapOsc", "Mod+Shift+O"),
        ("mapDmx", "Mod+Shift+X"),
    ]
    .into_iter()
    .map(|(id, key)| ActionView {
        id,
        group: "vj",
        keys: vec![key.to_owned()],
        defaults: vec![key.to_owned()],
        locked: false,
        edit_only: false,
    })
    .collect()
}

/// What the screen is doing about mapping.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct MapMode {
    pub on: bool,
    /// The target waiting for a control, an OSC message, a DMX channel or a key.
    pub learn: Option<Target>,
    /// The source of the last mapping learned.
    pub learned: Option<Source>,
    /// The key that was refused because the app uses it, until the next try.
    pub refused: Option<Source>,
}

impl MapMode {
    /// Turns the mode on or off; `true` when that changed it. Leaving it drops what was being learned.
    pub fn set(&mut self, on: bool) -> bool {
        if on == self.on {
            return false;
        }
        *self = Self {
            on,
            ..Self::default()
        };
        true
    }

    /// Escape leaves the wait for a source first, then the mode.
    pub fn escape(&mut self) -> Escaped {
        if !self.on {
            Escaped::Nothing
        } else if self.learn.take().is_some() {
            Escaped::Learn
        } else {
            self.set(false);
            Escaped::Mode
        }
    }

    /// A click on a control: wait for its source.
    pub fn pick(&mut self, target: Target) {
        self.learn = Some(target);
        self.learned = None;
        self.refused = None;
    }

    /// The backend learned `source` for the target that waited.
    pub fn heard(&mut self, source: Source) {
        self.learn = None;
        self.learned = Some(source);
        self.refused = None;
    }

    /// The backend refused a key the app uses: the wait goes on.
    pub fn refuse(&mut self, source: Source) {
        self.refused = Some(source);
    }

    pub fn state(&self, marks: &Marks, target: &Target) -> State {
        if self.learn.as_ref() == Some(target) {
            State::Learning
        } else if marks.sources(target).is_empty() {
            State::Free
        } else {
            State::Mapped
        }
    }

    /// The tag of a control: LEARN while it waits, else its first source (a short form when `wide` is false), and
    /// how many more it has.
    pub fn tag(&self, marks: &Marks, target: &Target, wide: bool, say: Say) -> String {
        let sources = marks.sources(target);
        match (self.state(marks, target), sources.first()) {
            (State::Learning, _) => say("vj.map.learn"),
            (_, Some(first)) => {
                let label = source_label(first);
                let more = sources.len() - 1;
                let shown = if wide { label } else { short_source(&label) };
                if more > 0 {
                    format!("{shown} +{more}")
                } else {
                    shown
                }
            }
            _ => String::new(),
        }
    }

    /// The line of the bar: a refused key, what is waited for, or how to start.
    pub fn status(&self, vj: &Vj, say: Say, with: Say1) -> String {
        if let Some(refused) = &self.refused {
            let label = source_label(refused);
            return with(
                "vj.map.keyTaken",
                label.strip_prefix("Key ").unwrap_or(&label),
            );
        }
        match &self.learn {
            Some(target) => with("vj.map.waitingFor", &target_label(target, vj, say, with)),
            None => say("vj.map.hint"),
        }
    }
}

/// `60` is `C4`.
fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!(
        "{}{}",
        NAMES[usize::from(note % 12)],
        i16::from(note / 12) - 1
    )
}

/// The name of a key from its `KeyboardEvent.code`, whatever the layout: `KeyQ` is Q, `Digit1` is 1.
pub fn key_name(code: &str) -> String {
    if let Some(letter) = code.strip_prefix("Key").filter(|rest| rest.len() == 1) {
        return letter.to_owned();
    }
    if let Some(digit) = code.strip_prefix("Digit").filter(|rest| rest.len() == 1) {
        return digit.to_owned();
    }
    if let Some(pad) = code.strip_prefix("Numpad") {
        return format!("Num {pad}");
    }
    let code = code.strip_prefix("Arrow").unwrap_or(code);
    let mut spelled = String::new();
    let mut last: Option<char> = None;
    for c in code.chars() {
        if last.is_some_and(|l| l.is_ascii_lowercase()) && c.is_ascii_uppercase() {
            spelled.push(' ');
        }
        spelled.push(c);
        last = Some(c);
    }
    spelled
}

/// A source as a controller's manual would write it, so not translated.
pub fn source_label(source: &Source) -> String {
    match source {
        Source::Osc { address } => address.clone(),
        Source::Artnet {
            universe,
            channel,
            fine,
        } => match fine {
            Some(fine) => format!("DMX {universe}:{channel}/{fine}"),
            None => format!("DMX {universe}:{channel}"),
        },
        Source::Key {
            code,
            ctrl,
            alt,
            shift,
            meta,
        } => {
            let mut parts: Vec<String> = [
                (*ctrl, "Ctrl"),
                (*alt, "Alt"),
                (*shift, "Shift"),
                (*meta, "Meta"),
            ]
            .into_iter()
            .filter(|(down, _)| *down)
            .map(|(_, name)| name.to_owned())
            .collect();
            parts.push(key_name(code));
            format!("Key {}", parts.join("+"))
        }
        Source::Midi {
            channel,
            kind,
            number,
            ..
        } => match kind {
            MidiKind::Note => format!("Note {} · ch {channel}", note_name(*number)),
            MidiKind::Cc => format!("CC {number} · ch {channel}"),
            MidiKind::PitchBend => format!("Pitch bend · ch {channel}"),
        },
    }
}

/// A short tag for a source, for a box too small for its whole name.
fn short_source(label: &str) -> String {
    let head = label.split(" · ").next().unwrap_or(label);
    if head.starts_with('/') {
        "OSC".to_owned()
    } else if head.starts_with("DMX ") {
        head.to_owned()
    } else if let Some(key) = head.strip_prefix("Key ") {
        key.to_owned()
    } else {
        head.replace("Note ", "N").replace("Pitch bend", "PB")
    }
}

/// What a target is called in the bar: where it is, then what of it.
pub fn target_label(target: &Target, vj: &Vj, say: Say, with: Say1) -> String {
    let layer_name = |id: &str| {
        let at = vj.layers.iter().position(|l| l.id == id)?;
        Some(
            Name::of(vj.layers[at].name.as_ref(), at + 1)
                .text(|n| with("vj.layer.default", &n.to_string())),
        )
    };
    let group_name = |id: &str| {
        let at = vj.groups.iter().position(|g| g.id == id)?;
        Some(
            Name::of(vj.groups[at].name.as_ref(), at + 1)
                .text(|n| with("vj.group.default", &n.to_string())),
        )
    };
    let kind = serde_json::to_value(target)
        .ok()
        .and_then(|value| value["kind"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let what = say(&format!("vj.map.target.{kind}"));
    let of = |name: Option<String>| format!("{} · {what}", name.unwrap_or_else(|| "?".to_owned()));
    match target {
        Target::ClipLaunch { clip } => match vj.find_clip(clip) {
            Some((layer, found)) => {
                let name = clip_label(found, &[], &vj.graphs).text(say);
                match layer_name(&layer.id) {
                    Some(layer) => format!("{layer} · {name}"),
                    None => name,
                }
            }
            None => "?".to_owned(),
        },
        Target::ColumnLaunch { column } => {
            let columns: Vec<_> = vj.decks.iter().flat_map(|deck| &deck.columns).collect();
            let at = columns.iter().position(|c| &c.id == column);
            let name = at.map(|at| {
                columns[at]
                    .name
                    .clone()
                    .unwrap_or_else(|| (at + 1).to_string())
            });
            format!("{what} {}", name.unwrap_or_else(|| "1".to_owned()))
        }
        Target::DeckSelect { deck } => {
            let at = vj.decks.iter().position(|d| &d.id == deck);
            let name = at.map(|at| {
                vj.decks[at]
                    .name
                    .clone()
                    .unwrap_or_else(|| (at + 1).to_string())
            });
            format!("{what} {}", name.unwrap_or_else(|| "1".to_owned()))
        }
        Target::LayerStop { layer }
        | Target::LayerAutopilot { layer }
        | Target::LayerBypass { layer }
        | Target::LayerSolo { layer }
        | Target::LayerMaster { layer }
        | Target::LayerVolume { layer }
        | Target::LayerOpacity { layer }
        | Target::LayerTransition { layer } => of(layer_name(layer)),
        Target::GroupBypass { group }
        | Target::GroupSolo { group }
        | Target::GroupMaster { group }
        | Target::GroupOpacity { group } => of(group_name(group)),
        _ => what,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_project::{Project, ProjectMode, VjOp};

    fn key(code: &str) -> Source {
        Source::Key {
            code: code.into(),
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
        }
    }

    fn mapping(source: Source, target: Target) -> Mapping {
        serde_json::from_value(serde_json::json!({
            "id": "m", "source": source, "target": target, "min": 0.0, "max": 1.0,
        }))
        .unwrap()
    }

    fn say(key: &str) -> String {
        key.to_owned()
    }

    fn with(key: &str, value: &str) -> String {
        format!("{key}({value})")
    }

    fn show() -> Project {
        let mut project = Project::new("Show", xhape_core::FrameRate::Fps25);
        project.mode = ProjectMode::Vj;
        let mut n = 0;
        project.vj = Vj::starting(&mut || {
            n += 1;
            format!("g{n}")
        });
        project
    }

    #[test]
    fn a_control_should_name_its_target_by_kind_and_id() {
        assert_eq!(
            target_of("layerBypass", "l1"),
            Some(Target::LayerBypass { layer: "l1".into() })
        );
        assert_eq!(
            target_of("clipLaunch", "c"),
            Some(Target::ClipLaunch { clip: "c".into() })
        );
        assert_eq!(target_of("crossfader", ""), Some(Target::Crossfader));
        assert_eq!(target_of("deckNext", ""), Some(Target::DeckNext));
        assert_eq!(target_of("layerBypass", ""), None);
        assert_eq!(target_of("nonsense", ""), None);
    }

    #[test]
    fn sources_should_be_written_as_a_controller_would() {
        let midi = |kind, number| Source::Midi {
            port: None,
            channel: 1,
            kind,
            number,
        };
        assert_eq!(source_label(&midi(MidiKind::Cc, 7)), "CC 7 · ch 1");
        assert_eq!(source_label(&midi(MidiKind::Note, 60)), "Note C4 · ch 1");
        assert_eq!(source_label(&midi(MidiKind::Note, 36)), "Note C2 · ch 1");
        assert_eq!(
            source_label(&midi(MidiKind::PitchBend, 0)),
            "Pitch bend · ch 1"
        );
        assert_eq!(
            source_label(&Source::Osc {
                address: "/a/b".into()
            }),
            "/a/b"
        );
        let dmx = |fine| Source::Artnet {
            universe: 0,
            channel: 12,
            fine,
        };
        assert_eq!(source_label(&dmx(None)), "DMX 0:12");
        assert_eq!(source_label(&dmx(Some(13))), "DMX 0:12/13");
        assert_eq!(source_label(&key("KeyQ")), "Key Q");
        let chord = Source::Key {
            code: "KeyK".into(),
            ctrl: true,
            alt: true,
            shift: true,
            meta: true,
        };
        assert_eq!(source_label(&chord), "Key Ctrl+Alt+Shift+Meta+K");
    }

    #[test]
    fn keys_should_be_named_by_their_place() {
        assert_eq!(key_name("KeyQ"), "Q");
        assert_eq!(key_name("Digit1"), "1");
        assert_eq!(key_name("Numpad5"), "Num 5");
        assert_eq!(key_name("ArrowLeft"), "Left");
        assert_eq!(key_name("PageUp"), "Page Up");
        assert_eq!(key_name("F5"), "F5");
    }

    #[test]
    fn a_short_tag_should_keep_only_what_tells_the_source() {
        assert_eq!(short_source("Key Ctrl+K"), "Ctrl+K");
        assert_eq!(short_source("/layer/1"), "OSC");
        assert_eq!(short_source("DMX 0:12"), "DMX 0:12");
        assert_eq!(short_source("Note C4 · ch 1"), "NC4");
        assert_eq!(short_source("CC 7 · ch 1"), "CC 7");
        assert_eq!(short_source("Pitch bend · ch 2"), "PB");
    }

    #[test]
    fn a_control_should_be_free_mapped_or_learning() {
        let target = Target::LayerSolo { layer: "l".into() };
        let other = Target::LayerBypass { layer: "l".into() };
        let marks = Marks::of(&[
            mapping(key("KeyQ"), target.clone()),
            mapping(key("KeyW"), target.clone()),
        ]);
        let mut mode = MapMode::default();
        assert_eq!(mode.state(&marks, &target), State::Mapped);
        assert_eq!(mode.state(&marks, &other), State::Free);
        mode.pick(other.clone());
        assert_eq!(mode.state(&marks, &other), State::Learning);
        assert_eq!(mode.tag(&marks, &other, true, &say), "vj.map.learn");
        assert_eq!(mode.tag(&marks, &target, true, &say), "Key Q +1");
        assert_eq!(mode.tag(&marks, &target, false, &say), "Q +1");
        let free = Target::Blackout;
        assert_eq!(mode.tag(&marks, &free, true, &say), "");
    }

    #[test]
    fn a_show_should_say_whether_a_key_drives_something() {
        let target = Target::Blackout;
        let osc = Source::Osc {
            address: "/x".into(),
        };
        assert!(!uses_keys(&[mapping(osc, target.clone())]));
        assert!(uses_keys(&[mapping(key("KeyB"), target)]));
    }

    #[test]
    fn the_map_shortcuts_should_be_the_ones_the_backend_keeps_for_the_app() {
        for action in map_keys() {
            let (code, ctrl, shift) = match action.keys[0].as_str() {
                "Mod+Shift+K" => ("KeyK", true, true),
                "Mod+Shift+M" => ("KeyM", true, true),
                "Mod+Shift+O" => ("KeyO", true, true),
                _ => ("KeyX", true, true),
            };
            let source = Source::Key {
                code: code.into(),
                ctrl,
                alt: false,
                shift,
                meta: false,
            };
            assert!(source.is_app_shortcut(), "{}", action.id);
        }
    }

    #[test]
    fn escape_should_leave_the_wait_then_the_mode() {
        let mut mode = MapMode::default();
        assert_eq!(mode.escape(), Escaped::Nothing);
        assert!(mode.set(true));
        assert!(!mode.set(true));
        mode.pick(Target::Crossfader);
        assert_eq!(mode.escape(), Escaped::Learn);
        assert!(mode.on && mode.learn.is_none());
        assert_eq!(mode.escape(), Escaped::Mode);
        assert!(!mode.on);
    }

    #[test]
    fn leaving_the_mode_should_forget_what_was_learned() {
        let mut mode = MapMode::default();
        mode.set(true);
        mode.pick(Target::Crossfader);
        mode.refuse(key("KeyS"));
        assert!(mode.learn.is_some() && mode.refused.is_some());
        mode.heard(key("KeyQ"));
        assert!(mode.learn.is_none() && mode.refused.is_none() && mode.learned.is_some());
        mode.set(false);
        assert_eq!(mode, MapMode::default());
    }

    #[test]
    fn the_bar_should_say_what_it_waits_for() {
        let project = show();
        let mut mode = MapMode::default();
        assert_eq!(mode.status(&project.vj, &say, &with), "vj.map.hint");
        let layer = project.vj.layers[0].id.clone();
        mode.pick(Target::LayerBypass { layer });
        assert_eq!(
            mode.status(&project.vj, &say, &with),
            "vj.map.waitingFor(vj.layer.default(1) · vj.map.target.layerBypass)"
        );
        mode.refuse(Source::Key {
            code: "KeyS".into(),
            ctrl: true,
            alt: false,
            shift: false,
            meta: false,
        });
        assert_eq!(
            mode.status(&project.vj, &say, &with),
            "vj.map.keyTaken(Ctrl+S)"
        );
    }

    #[test]
    fn a_clip_should_be_named_by_its_layer_and_itself() {
        use xhape_project::vj::{DropAt, DropSource, Generator};
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let column = project.vj.columns().next().unwrap().id.clone();
        let mut n = 0;
        xhape_project::vj::apply(
            &mut project,
            VjOp::DropClips {
                sources: vec![DropSource::Generator {
                    generator: Generator::Bars,
                }],
                layer,
                at: DropAt::Cell { column },
            },
            || {
                n += 1;
                format!("n{n}")
            },
        )
        .unwrap();
        let clip = project.vj.layers[0].clips[0].id.clone();
        let label = target_label(&Target::ClipLaunch { clip }, &project.vj, &say, &with);
        assert_eq!(label, "vj.layer.default(1) · vj.generator.bars");
    }
}
