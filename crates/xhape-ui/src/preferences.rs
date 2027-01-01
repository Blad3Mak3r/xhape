//! One machine settings window shared by both editors. Hardware queries run on a worker.
use crate::advanced::Host;
use crate::{
    MenuEntry, PreferencePage, PreferenceRow, PreferencesWindow as Window, Theme, Words, editor,
};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use xhape_app::control::bindings;
use xhape_app::vj_view::inspector::dmx_uses;
use xhape_app::{
    App,
    control::{ControlPrefs, ControlView, LinkState},
    graphics,
    preferences::{AnalysisSource, Change, Locale, Microphone, Preferences, UNASSIGNED},
    web::{Mode, Role, WebView},
};
use xhape_core::FrameRate;
use xhape_engine::artnet::DmxView;
use xhape_engine::control::{Feedback, TriggerKind};
use xhape_engine::network::{self, NetworkInterface};
use xhape_project::Autosave;

mod web;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Project,
    Device,
    Buses,
    Metronome,
    Voice,
    Analysis,
    Video,
    Ltc,
    Mtc,
    Clock,
    Osc,
    Dmx,
    Midi,
    OscIn,
    Artnet,
    Web,
    TimecodeIn,
    General,
    Keys,
    Capture,
    Graphics,
    Ndi,
}

/// The groups of the page list, in order.
const GROUPS: [&str; 6] = ["show", "audio", "inputs", "outputs", "remote", "app"];

/// Every page: the key of its words, its group and the only kind of show that has a use for it.
const PAGES: [(Page, &str, &str, Option<Mode>); 22] = [
    (Page::Project, "project", "show", None),
    (Page::Device, "device", "audio", None),
    (Page::Buses, "buses", "audio", Some(Mode::Cue)),
    (Page::Metronome, "metronome", "audio", Some(Mode::Cue)),
    (Page::Voice, "voice", "audio", Some(Mode::Cue)),
    (Page::Analysis, "analysis", "inputs", Some(Mode::Vj)),
    (Page::TimecodeIn, "timecode", "inputs", Some(Mode::Vj)),
    (Page::Video, "video", "outputs", None),
    (Page::Ltc, "ltc", "outputs", None),
    (Page::Mtc, "mtc", "outputs", None),
    (Page::Clock, "clock", "outputs", None),
    (Page::Osc, "osc", "outputs", Some(Mode::Cue)),
    (Page::Dmx, "dmx", "outputs", None),
    (Page::Midi, "midi", "remote", None),
    (Page::OscIn, "oscin", "remote", None),
    (Page::Artnet, "artnet", "remote", Some(Mode::Vj)),
    (Page::Web, "web", "remote", None),
    (Page::General, "general", "app", None),
    (Page::Keys, "keys", "app", None),
    (Page::Capture, "capture", "app", Some(Mode::Vj)),
    (Page::Graphics, "graphics", "app", None),
    (Page::Ndi, "ndi", "app", None),
];

impl Page {
    /// Its place in [`PAGES`], which is how the window names it.
    pub(crate) fn index(self) -> i32 {
        PAGES.iter().position(|(page, ..)| *page == self).unwrap() as i32
    }

    fn at(index: i32) -> (Self, &'static str, &'static str) {
        let (page, key, group, _) = PAGES[(index.max(0) as usize).min(PAGES.len() - 1)];
        (page, key, group)
    }
}

/// The bit of `group` in the window's `folded`.
fn fold_bit(group: &str) -> i32 {
    1 << GROUPS.iter().position(|name| *name == group).unwrap()
}

/// Draws the page list: the groups and, under the open ones, the pages a show of `mode` has.
fn draw_pages(w: &Window, mode: Mode) {
    let (_, chosen, chosen_group) = Page::at(w.get_page());
    let mut list: Vec<PreferencePage> = Vec::new();
    let listed = |group: &str, only: Option<Mode>, name: &str| {
        group == name && only.is_none_or(|only| only == mode)
    };
    for name in GROUPS {
        if !PAGES.iter().any(|p| listed(p.2, p.3, name)) {
            continue;
        }
        let open = w.get_folded() & fold_bit(name) == 0;
        let head = list.len() as i32;
        list.push(PreferencePage {
            label: label(w, &format!("group.{name}")),
            group: true,
            open,
            head,
            chosen: !open && name == chosen_group,
            page: fold_bit(name),
        });
        let pages = PAGES.iter().enumerate();
        list.extend(
            pages
                .filter(|(_, (_, _, group, only))| open && listed(group, *only, name))
                .map(|(i, (_, key, ..))| PreferencePage {
                    label: label(w, &format!("page.{key}")),
                    head,
                    chosen: *key == chosen,
                    page: i as i32,
                    ..Default::default()
                }),
        );
    }
    let at = list.iter().position(|row| row.chosen).unwrap_or_default();
    w.set_chosen_row(at as i32);
    w.set_pages(ModelRc::from(list.as_slice()));
}

/// The rates in the order the list shows them.
const RATES: [FrameRate; 4] = [
    FrameRate::Fps24,
    FrameRate::Fps25,
    FrameRate::Fps2997Drop,
    FrameRate::Fps30,
];

#[derive(Default, Clone)]
struct Data {
    project_name: String,
    /// The name of the active timeline and its timecode.
    clock: Option<(String, xhape_project::TimecodeSettings)>,
    autosave: Autosave,
    /// Whether the project keeps a voice of its own; `None` when no track would use it.
    keeps_voice: Option<bool>,
    prefs: Preferences,
    snapshot_folder: String,
    recordings_folder: String,
    control: ControlPrefs,
    links: [LinkState; 3],
    networks: Vec<NetworkInterface>,
    /// What the NDI runtime of this computer says of itself, when there is one.
    ndi: Option<String>,
    web: Option<WebView>,
    /// The kind of show that is open, which says what pages there are and whose roles the devices are given.
    mode: Option<Mode>,
    buses: Vec<(String, String)>,
    osc: Vec<xhape_project::OscDestination>,
    dmx: Vec<xhape_project::DmxDestination>,
    ltc: Vec<xhape_project::LtcSignal>,
    mtc: Vec<xhape_project::MtcSignal>,
    midi_clock: bool,
    gain: Option<f32>,
    composition: Option<xhape_project::mapping::Composition>,
    default_channels: u16,
    drivers: Vec<String>,
    audio: Vec<(String, u16)>,
    midi: Vec<String>,
    inputs: Vec<Microphone>,
    ports: Vec<String>,
    latency: u32,
    d3d12: bool,
    filter: String,
    voices: Vec<(String, String)>,
    /// The state of the provider key and the size of the audio cache, once the Voice page was opened.
    voice: Option<VoiceFacts>,
}

#[derive(Clone)]
struct VoiceFacts {
    /// The key of its message.
    key: String,
    cache: String,
}

fn word(w: &Window, key: &str) -> SharedString {
    w.global::<Words>().invoke_label(key.into())
}
fn label(w: &Window, key: &str) -> SharedString {
    word(w, &format!("prefs.{key}"))
}

fn select(
    id: &str,
    title: SharedString,
    items: Vec<SharedString>,
    index: Option<usize>,
    fallback: SharedString,
) -> PreferenceRow {
    let entries = items
        .into_iter()
        .map(|label| MenuEntry {
            label,
            ..Default::default()
        })
        .collect::<Vec<_>>();
    PreferenceRow {
        id: id.into(),
        label: title,
        options: ModelRc::from(entries.as_slice()),
        current: index.map_or(-1, |i| i as i32),
        value: fallback,
        ..Default::default()
    }
}

fn toggle(id: &str, title: SharedString, on: bool) -> PreferenceRow {
    PreferenceRow {
        id: id.into(),
        label: title,
        toggle: true,
        current: i32::from(on),
        ..Default::default()
    }
}

fn midi_ports(names: &[String]) -> Vec<(usize, &str)> {
    names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            (
                names[..i].iter().filter(|n| *n == name).count(),
                name.as_str(),
            )
        })
        .collect()
}

fn channels(count: u16, mono: bool) -> Vec<String> {
    let mut values: Vec<_> = (1..=count).map(|n| n.to_string()).collect();
    if !mono {
        values.extend((1..count).map(|n| format!("{n}-{}", n + 1)));
    }
    values
}

impl Data {
    fn set_control(&mut self, view: ControlView) {
        self.links = [view.midi, view.osc, view.artnet];
        self.ports = view.inputs.into_iter().map(|p| p.name).collect();
        self.control = view.prefs;
    }

    fn scan_web(&mut self, app: &Arc<App>) {
        self.web = Some(app.web_view());
        self.mode = Some(app.web_mode());
    }

    fn channel_count(&self, name: &str) -> u16 {
        if name.is_empty() {
            return self.default_channels;
        }
        self.audio
            .iter()
            .find(|(n, _)| n == name)
            .map_or(0, |(_, n)| *n)
    }

    /// The channels of the audio inputs to choose from, after `first`.
    fn inputs(
        &self,
        w: &Window,
        id: &str,
        first: &[&str],
        current: Option<usize>,
    ) -> PreferenceRow {
        let mut items: Vec<_> = first.iter().map(|key| label(w, key)).collect();
        items.extend(
            self.inputs
                .iter()
                .map(|i| format!("{} · {}", i.device, i.channel).into()),
        );
        select(id, label(w, id), items, current, label(w, "missing"))
    }

    fn input(&self, w: &Window, id: &str, chosen: Option<&Microphone>) -> PreferenceRow {
        let current = match chosen {
            None => Some(0),
            Some(m) => self.inputs.iter().position(|x| x == m).map(|i| i + 1),
        };
        self.inputs(w, id, &["off"], current)
    }

    fn analysis(&self, w: &Window) -> PreferenceRow {
        let current = match self.prefs.analysis.clone().unwrap_or_default() {
            AnalysisSource::Off => Some(0),
            AnalysisSource::Grid => Some(1),
            AnalysisSource::Input {
                driver,
                device,
                channel,
            } => {
                let mic = Microphone {
                    driver,
                    device,
                    channel,
                };
                self.inputs.iter().position(|x| *x == mic).map(|i| i + 2)
            }
        };
        self.inputs(w, "analysis", &["off", "grid"], current)
    }

    fn draw(&self, w: &Window) {
        let (page, key, _) = Page::at(w.get_page());
        let p = &self.prefs;
        let t = |key: &str| label(w, key);
        draw_pages(w, self.mode.unwrap_or(Mode::Cue));
        w.set_heading(t(&match page {
            // Their names in the list lean on that of the group.
            Page::Device
            | Page::Ltc
            | Page::Mtc
            | Page::Osc
            | Page::Dmx
            | Page::Midi
            | Page::OscIn
            | Page::Artnet
            | Page::TimecodeIn => format!("title.{key}"),
            _ => format!("page.{key}"),
        }));
        w.set_hint(match page {
            Page::Ltc | Page::Mtc => word(w, &format!("setup.{key}.intro")),
            Page::Dmx if self.mode == Some(Mode::Vj) => t("dmxVjHint"),
            _ => t(&format!("{key}Hint")),
        });
        w.set_in_project(matches!(page, Page::Project | Page::Osc | Page::Video));
        w.set_shortcuts(page == Page::Keys);
        w.set_voices(page == Page::Voice);
        w.set_key_status(match &self.voice {
            Some(voice) => word(w, &voice.key),
            None => Default::default(),
        });
        w.set_web_page(page == Page::Web);
        w.set_dmx_page(page == Page::Artnet && matches!(self.links[2], LinkState::Listening(_)));
        let web = self.web.as_ref().filter(|_| page == Page::Web);
        web::draw_address(w, web);
        let mut rows = vec![];
        let field = |id: &str, title: SharedString, value: String| PreferenceRow {
            id: id.into(),
            label: title,
            value: value.into(),
            ..Default::default()
        };
        let number = |id: &str, title: SharedString, value: String| PreferenceRow {
            short: true,
            ..field(id, title, value)
        };
        // A value of the project, edited through its undo history instead of saved on this computer.
        let owned = |row: PreferenceRow, signal: &crate::ProjectRoute| PreferenceRow {
            project: true,
            signal: signal.clone(),
            ..row
        };
        let add = |title: SharedString, signal: crate::ProjectRoute| PreferenceRow {
            add: true,
            label: title,
            signal,
            ..Default::default()
        };
        let devices = |id: &str, title: SharedString, name: Option<&str>| {
            let mut items = vec![t("off"), t("default")];
            items.extend(self.audio.iter().map(|(n, _)| n.as_str().into()));
            let current = match name {
                None => Some(0),
                Some("") => Some(1),
                Some(n) => self.audio.iter().position(|(a, _)| a == n).map(|i| i + 2),
            };
            select(
                id,
                title,
                items,
                current,
                format!("{} · {}", name.unwrap_or_default(), t("missing")).into(),
            )
        };
        let channel = |id: &str, name: &str, current: String, mono: bool| {
            let count = self.channel_count(name);
            let options = channels(count, mono);
            let chosen = options.iter().position(|s| s == &current);
            select(
                id,
                t("channels"),
                options.into_iter().map(Into::into).collect(),
                chosen,
                current.into(),
            )
        };
        let ports =
            |id: &str, title: SharedString, names: &[String], selected: Option<(&str, usize)>| {
                let list = midi_ports(names);
                let mut items = vec![t("off")];
                items.extend(list.iter().map(|(i, n)| {
                    if *i == 0 {
                        SharedString::from(*n)
                    } else {
                        format!("{n} · {}", i + 1).into()
                    }
                }));
                let index = match selected {
                    None => Some(0),
                    Some((name, i)) => list.iter().position(|v| *v == (i, name)).map(|i| i + 1),
                };
                select(
                    id,
                    title,
                    items,
                    index,
                    format!("{} · {}", selected.map_or("", |s| s.0), t("missing")).into(),
                )
            };
        let audio_route = |rows: &mut Vec<PreferenceRow>,
                           id: &str,
                           title: SharedString,
                           route: Option<&xhape_project::AudioOutput>| {
            rows.push(devices(id, title, route.map(|a| a.device_name.as_str())));
            if let Some(a) = route
                && self.channel_count(&a.device_name) > 0
            {
                let chosen: Vec<_> = a.channels.iter().map(u16::to_string).collect();
                let id = format!("{id}.channels");
                rows.push(channel(&id, &a.device_name, chosen.join("-"), false));
            }
        };
        match page {
            Page::Project => self.project_rows(w, &mut rows),
            Page::Device => {
                let mut drivers = vec![t("default")];
                drivers.extend(
                    self.drivers
                        .iter()
                        .map(|name| SharedString::from(name.as_str())),
                );
                let current = match &p.driver {
                    None => Some(0),
                    Some(name) => self.drivers.iter().position(|n| n == name).map(|i| i + 1),
                };
                rows.push(select(
                    "driver",
                    word(w, "out.driver"),
                    drivers,
                    current,
                    t("missing"),
                ));
                audio_route(&mut rows, "audio", t("main"), p.audio.as_ref());
                if self.mode != Some(Mode::Vj) {
                    audio_route(&mut rows, "preview", t("preview"), p.preview.as_ref());
                }
            }
            Page::Buses => {
                for (id, name) in &self.buses {
                    let signal = route("bus", id, name);
                    let mut title = owned(field("name", t("name"), name.clone()), &signal);
                    title.group = name.as_str().into();
                    title.remove = id.as_str().into();
                    rows.push(title);
                    let place = p.audio_routes.get(id);
                    audio_route(&mut rows, &format!("bus:{id}"), t("device"), place);
                }
                let taken: Vec<_> = self.buses.iter().map(|(_, name)| name.as_str()).collect();
                rows.push(add(
                    t("addBus"),
                    route("bus", "", &free_name(&t("newBus"), &taken)),
                ));
            }
            Page::Metronome => {
                let signal = crate::ProjectRoute {
                    host: "click".into(),
                    ..route("signal", "", "")
                };
                rows.push(owned(
                    toggle("click", t("sendClick"), self.gain.is_some()),
                    &signal,
                ));
                rows[0].group = t("inProject");
                if let Some(gain) = self.gain {
                    rows.push(owned(
                        number("gain", t("gain"), gain.to_string()),
                        &route("level", "gain", ""),
                    ));
                }
                let first = rows.len();
                audio_route(&mut rows, "metronome", t("device"), p.metronome.as_ref());
                rows[first].group = t("inComputer");
            }
            Page::TimecodeIn => {
                rows.push(self.input(w, "ltcin", p.ltc_in.as_ref()));
                rows.push(ports(
                    "mtcin",
                    t("mtcin"),
                    &self.ports,
                    p.mtc_in.as_deref().map(|n| (n, 0)),
                ));
            }
            Page::Clock => {
                rows.push(owned(
                    toggle("clock", t("sendClock"), self.midi_clock),
                    &crate::ProjectRoute {
                        host: "clock".into(),
                        ..route("clock", "", "")
                    },
                ));
                rows[0].group = t("inProject");
                rows.push(ports(
                    "clock",
                    word(w, "out.mtcPort"),
                    &self.midi,
                    p.midi_clock
                        .as_ref()
                        .map(|r| (r.port_name.as_str(), r.port_index)),
                ));
                rows[1].group = t("inComputer");
            }
            Page::Ltc => {
                for signal in &self.ltc {
                    let slot = signal.slot;
                    let route = p.ltc.get(&slot);
                    let mut device = devices(
                        &format!("ltc.{slot}"),
                        word(w, "out.ltcDevice"),
                        route.map(|r| r.device_name.as_str()),
                    );
                    device.group = format!("LTC {slot}").into();
                    device.signal = signal_row("LTC", Some(slot));
                    device.remove = device.signal.id.clone();
                    rows.push(device);
                    if let Some(r) = route {
                        if self.channel_count(&r.device_name) > 0 {
                            rows.push(channel(
                                &format!("ltc.{slot}.channels"),
                                &r.device_name,
                                r.channel.to_string(),
                                true,
                            ));
                        }
                        rows.push(number(
                            &format!("ltc.{slot}.offset"),
                            t("latency"),
                            r.offset_ms.unwrap_or_default().to_string(),
                        ));
                    }
                    let level = number(
                        &format!("level.{slot}"),
                        word(w, "out.ltcLevel"),
                        signal
                            .level
                            .unwrap_or(xhape_project::DEFAULT_LTC_LEVEL)
                            .to_string(),
                    );
                    let mut signal = signal_row("LTC", Some(slot));
                    signal.kind = "level".into();
                    let mut level = owned(level, &signal);
                    level.detail = t("projectLevel");
                    rows.push(level);
                }
                rows.push(add(word(w, "setup.ltc.add"), signal_row("LTC", None)));
            }
            Page::Mtc => {
                for signal in &self.mtc {
                    let slot = signal.slot;
                    let route = p.mtc.get(&slot);
                    let mut port = ports(
                        &format!("mtc.{slot}"),
                        word(w, "out.mtcPort"),
                        &self.midi,
                        route.map(|r| (r.port_name.as_str(), r.port_index)),
                    );
                    port.group = format!("MTC {slot}").into();
                    port.signal = signal_row("MTC", Some(slot));
                    port.remove = port.signal.id.clone();
                    rows.push(port);
                    if let Some(r) = route {
                        rows.push(number(
                            &format!("mtc.{slot}.offset"),
                            t("latency"),
                            r.offset_ms.unwrap_or_default().to_string(),
                        ));
                    }
                }
                rows.push(add(word(w, "setup.mtc.add"), signal_row("MTC", None)));
            }
            Page::Osc => {
                for target in &self.osc {
                    let signal = crate::ProjectRoute {
                        host: target.host.as_str().into(),
                        number: target.port.to_string().into(),
                        ..route("osc", &target.id, &target.name)
                    };
                    let mut name = field("name", t("name"), target.name.clone());
                    name.group = target.name.as_str().into();
                    name.remove = signal.id.clone();
                    let port = number("number", t("port"), target.port.to_string());
                    for row in [name, field("host", t("host"), target.host.clone()), port] {
                        rows.push(owned(row, &signal));
                    }
                }
                let taken: Vec<_> = self.osc.iter().map(|d| d.name.as_str()).collect();
                rows.push(add(
                    t("addOsc"),
                    crate::ProjectRoute {
                        host: "127.0.0.1".into(),
                        number: "8000".into(),
                        ..route("osc", "", &free_name("OSC", &taken))
                    },
                ));
            }
            Page::Dmx => {
                // The screens of a VJ show hold their own destinations.
                if self.mode != Some(Mode::Vj) {
                    for target in &self.dmx {
                        let sacn = target.protocol == xhape_project::DmxProtocol::Sacn;
                        let signal = crate::ProjectRoute {
                            host: target.host.as_str().into(),
                            sacn,
                            ..route("dmx", &target.id, &target.name)
                        };
                        let mut name = field("name", t("name"), target.name.clone());
                        name.group = target.name.as_str().into();
                        name.remove = signal.id.clone();
                        let protocol = select(
                            "sacn",
                            t("protocol"),
                            vec!["Art-Net".into(), "sACN".into()],
                            Some(usize::from(sacn)),
                            Default::default(),
                        );
                        let host = field("host", t("host"), target.host.clone());
                        for row in [name, protocol, host] {
                            rows.push(owned(row, &signal));
                        }
                    }
                    let taken: Vec<_> = self.dmx.iter().map(|d| d.name.as_str()).collect();
                    rows.push(add(
                        t("addDmx"),
                        crate::ProjectRoute {
                            host: "127.0.0.1".into(),
                            ..route("dmx", "", &free_name("DMX", &taken))
                        },
                    ));
                }
                let chosen = p.lighting_network.as_ref();
                let place = |i: &NetworkInterface| format!("{} · {}", i.name, i.address);
                let mut items = vec![t("automatic")];
                items.extend(self.networks.iter().map(|i| place(i).into()));
                let mut row = select(
                    "lightnet",
                    t("lightnet"),
                    items,
                    chosen.map_or(Some(0), |c| {
                        network::position(c, &self.networks).map(|i| i + 1)
                    }),
                    chosen.map(place).unwrap_or_default().into(),
                );
                row.fault = row.current < 0;
                row.detail = t(if row.fault {
                    "lightnetGone"
                } else {
                    "lightnetHelp"
                });
                row.group = t("inComputer");
                rows.push(row);
            }
            Page::Analysis => rows.push(self.analysis(w)),
            Page::Midi => {
                let c = &self.control;
                rows.push(ports(
                    "midi",
                    t("midi"),
                    &self.ports,
                    c.midi
                        .port_name
                        .as_deref()
                        .filter(|_| c.midi.enabled)
                        .map(|n| (n, c.midi.port_index)),
                ));
                if c.midi.enabled {
                    rows.push(toggle("feedback", t("feedback"), c.midi.feedback));
                }
                let mut own = toggle("virtual-port", t("virtualPort"), c.virtual_port);
                own.detail = t("virtualPortHelp");
                rows.push(own);
                let actions = || {
                    bindings::ACTIONS
                        .iter()
                        .map(|(key, _)| word(w, &format!("setup.control.action.{key}")))
                        .collect()
                };
                let mut target = select(
                    "new-action",
                    t("newAction"),
                    actions(),
                    Some(w.get_learn_action() as usize),
                    Default::default(),
                );
                target.group = t("bindings");
                rows.push(target);
                if matches!(self.links[0], LinkState::Listening(_)) || w.get_learning() {
                    rows.push(PreferenceRow {
                        id: "learn".into(),
                        label: if w.get_learning() {
                            word(w, "setup.control.learning")
                        } else {
                            t("midi")
                        },
                        command: word(
                            w,
                            if w.get_learning() {
                                "setup.control.cancel"
                            } else {
                                "setup.control.learn"
                            },
                        ),
                        ..Default::default()
                    });
                } else {
                    rows.last_mut().unwrap().detail = word(w, "setup.control.learn.needsPort");
                }
                for (i, b) in c.midi.bindings.iter().enumerate() {
                    let prefix = format!("binding.{i}");
                    let current = bindings::action_index(b.action);
                    let mut action = select(
                        &format!("{prefix}.action"),
                        t("action"),
                        actions(),
                        Some(current),
                        Default::default(),
                    );
                    action.group = bindings::trigger_label(b.trigger).into();
                    action.remove = format!("{prefix}.remove").into();
                    rows.push(action);
                    if let Some(value) = bindings::value(b.action) {
                        rows.push(number(
                            &format!("{prefix}.value"),
                            word(
                                w,
                                &format!("setup.control.value.{}", bindings::ACTIONS[current].0),
                            ),
                            value,
                        ));
                    }
                    if c.midi.feedback && b.trigger.kind != TriggerKind::Program {
                        let feedback = b.feedback.unwrap_or_else(|| {
                            Feedback::preset(c.midi.port_name.as_deref().unwrap_or_default())
                        });
                        for (key, n) in [("on", feedback.on), ("off", feedback.off)] {
                            rows.push(number(
                                &format!("{prefix}.{key}"),
                                word(w, &format!("setup.control.feedback.{key}")),
                                n.to_string(),
                            ));
                        }
                        if b.feedback.is_some() {
                            rows.push(PreferenceRow {
                                id: format!("{prefix}.reset").into(),
                                label: t("feedback"),
                                command: word(w, "shortcuts.reset"),
                                ..Default::default()
                            });
                        }
                    }
                }
            }
            Page::OscIn => {
                let c = &self.control;
                rows.push(toggle("osc", t("oscOn"), c.osc.enabled));
                rows.push(number("port", t("port"), c.osc.port.to_string()));
                rows.push(toggle("oscnet", t("oscNetwork"), c.osc.from_network()));
                rows.push(toggle("tcp", t("oscTcp"), c.osc.tcp_enabled));
            }
            Page::Artnet => {
                let c = &self.control;
                rows.push(toggle("artnet", t("artnetOn"), c.artnet.enabled));
                rows.push(number(
                    "universe",
                    t("universe"),
                    c.artnet.universe.map(|v| v.to_string()).unwrap_or_default(),
                ));
            }
            Page::Web => web::rows(self, w, &mut rows),
            Page::Ndi => {
                let mut addresses = field("ndi", t("ndi"), p.ndi_addresses.clone());
                addresses.detail = t("ndiHelp");
                rows.push(addresses);
                rows.push(PreferenceRow {
                    id: "ndiget".into(),
                    label: t("ndiRuntime"),
                    detail: match &self.ndi {
                        Some(version) => version.into(),
                        None => t("ndiMissing"),
                    },
                    command: t("ndiGet"),
                    ..Default::default()
                });
                rows.push(PreferenceRow {
                    id: "ndisite".into(),
                    label: "NDI®".into(),
                    detail: xhape_app::ndi::TRADEMARK.into(),
                    command: "ndi.video".into(),
                    ..Default::default()
                });
            }
            Page::Video => {
                let mut size = number(
                    "composition",
                    t("size"),
                    self.composition
                        .map(|c| format!("{} × {}", c.width, c.height))
                        .unwrap_or_default(),
                );
                size.detail = t("sizeHelp");
                rows.push(owned(size, &route("level", "composition", "")));
                rows.push(PreferenceRow {
                    id: "advanced".into(),
                    label: word(w, "vj.menu.output"),
                    command: word(w, "vj.menu.advancedOutput"),
                    ..Default::default()
                });
            }
            Page::Capture => {
                for (id, dir, default, intro) in [
                    (
                        "snap",
                        &p.snapshot_dir,
                        &self.snapshot_folder,
                        "setup.snapshots.intro",
                    ),
                    (
                        "rec",
                        &p.recordings_dir,
                        &self.recordings_folder,
                        "setup.recordings.intro",
                    ),
                ] {
                    rows.push(PreferenceRow {
                        id: id.into(),
                        label: t(id),
                        folder: true,
                        modified: dir.is_some(),
                        value: dir.as_deref().unwrap_or(default).into(),
                        detail: word(w, intro),
                        ..Default::default()
                    });
                }
                rows.push(toggle("add", t("add"), p.snapshot_media));
            }
            Page::Graphics => {
                if graphics::state().d3d12_decode_configurable {
                    rows.push(toggle("d3d12", t("d3d12"), self.d3d12));
                }
                rows.push(select(
                    "frames",
                    t("frames"),
                    vec!["1".into(), "2".into()],
                    Some(self.latency.saturating_sub(1) as usize),
                    Default::default(),
                ));
            }
            Page::Voice => {
                let mut options = vec![word(w, "voice.none")];
                options.extend(
                    self.voices
                        .iter()
                        .map(|(_, name)| SharedString::from(name.as_str())),
                );
                let chosen = match &p.voice {
                    None => Some(0),
                    Some(id) => self
                        .voices
                        .iter()
                        .position(|(key, _)| key == id)
                        .map(|i| i + 1),
                };
                rows.push(select(
                    "voice",
                    word(w, "voice.scope.xhape"),
                    options,
                    chosen,
                    p.voice.clone().unwrap_or_default().into(),
                ));
                audio_route(&mut rows, "operator", t("operator"), p.operator.as_ref());
                rows.push(self.input(w, "mic", p.microphone.as_ref()));
                if let Some(voice) = &self.voice {
                    rows.push(PreferenceRow {
                        id: "clear-cache".into(),
                        group: word(w, "voice.section.cache"),
                        label: w
                            .global::<Words>()
                            .invoke_label1("voice.cacheSize".into(), voice.cache.as_str().into()),
                        detail: word(w, "voice.cacheNote"),
                        command: word(w, "voice.clearCache"),
                        ..Default::default()
                    });
                }
            }
            Page::Keys => {
                let mut group = "";
                for a in &p.keymap {
                    let title = word(w, &format!("shortcuts.action.{}", a.id));
                    let value = if a.keys.is_empty() {
                        word(w, "shortcuts.none")
                    } else {
                        a.keys
                            .iter()
                            .map(|key| editor::spell(key, cfg!(target_os = "macos")))
                            .collect::<Vec<_>>()
                            .join(" / ")
                            .into()
                    };
                    if !format!("{title} {value}")
                        .to_lowercase()
                        .contains(&self.filter)
                    {
                        continue;
                    }
                    let heading = if group != a.group {
                        group = a.group;
                        word(w, &format!("shortcuts.group.{group}"))
                    } else {
                        Default::default()
                    };
                    rows.push(PreferenceRow {
                        id: format!("key.{}", a.id).into(),
                        label: title,
                        value,
                        shortcut: true,
                        modified: p.shortcuts.contains_key(a.id),
                        group: heading,
                        ..Default::default()
                    });
                }
            }
            Page::General => {
                rows.push(toggle("reopen", t("reopen"), p.reopen_last.unwrap_or(true)));
                rows.push(toggle("updates", t("updates"), p.check_updates));
                let mut row = select(
                    "language",
                    t("language"),
                    vec!["English".into(), "Español".into()],
                    Some(usize::from(matches!(p.locale, Some(Locale::Es)))),
                    Default::default(),
                );
                // The flags go with the names, as they did in the web UI.
                let flagged =
                    [("English", "gb"), ("Español", "es")].map(|(label, flag)| MenuEntry {
                        label: label.into(),
                        flag: flag.into(),
                        ..Default::default()
                    });
                row.options = ModelRc::from(flagged.as_slice());
                rows.push(row);
            }
        }
        for row in &mut rows {
            let help = match row.id.as_str() {
                "driver" => "setup.audio.driverNote",
                "audio" => "setup.audio.note",
                "preview" => "setup.audio.previewNote",
                "operator" => "prefs.operatorHelp",
                "mtcin" => "prefs.mtcHelp",
                "ltcin" => "prefs.ltcHelp",
                "mic" => "prefs.micHelp",
                "updates" => "prefs.updatesHelp",
                _ => continue,
            };
            row.detail = word(w, help);
        }
        if matches!(page, Page::Midi | Page::OscIn | Page::Artnet) {
            for (id, link) in ["midi", "osc", "artnet"].into_iter().zip(&self.links) {
                if let Some(row) = rows.iter_mut().find(|r| r.id == id) {
                    row.detail = match link {
                        LinkState::Off => Default::default(),
                        LinkState::Listening(port) => format!("{} · {port}", t("listening")).into(),
                        LinkState::Missing => t("missing"),
                        LinkState::Error(reason) => reason.as_str().into(),
                    };
                    row.fault = matches!(link, LinkState::Error(_) | LinkState::Missing);
                }
            }
        }
        w.set_rows(ModelRc::from(rows.as_slice()));
    }
}

/// Shows what the Art-Net input hears. It runs many times a second, so it only touches what changed.
fn draw_dmx(w: &Window, levels: &VecModel<i32>, view: Option<DmxView>) {
    let Some(view) = view else {
        w.set_dmx_universes(Default::default());
        return;
    };
    let names = view.universes.iter().map(|universe| universe.to_string());
    if !w
        .get_dmx_universes()
        .iter()
        .map(|e| e.label)
        .eq(names.clone())
    {
        let entries: Vec<_> = names
            .map(|name| MenuEntry {
                label: name.into(),
                ..Default::default()
            })
            .collect();
        w.set_dmx_universes(ModelRc::from(entries.as_slice()));
    }
    let current = view.universes.iter().position(|u| *u == view.universe);
    w.set_dmx_current(current.map_or(-1, |at| at as i32));
    w.set_dmx_sender(view.sender.to_string().into());
    w.set_dmx_packets(view.packets.to_string().into());
    w.set_dmx_silent(view.silent);
    if levels.row_count() != view.values.len() {
        levels.set_vec(view.values.into_iter().map(i32::from).collect::<Vec<_>>());
        return;
    }
    for (at, value) in view.values.into_iter().map(i32::from).enumerate() {
        if levels.row_data(at) != Some(value) {
            levels.set_row_data(at, value);
        }
    }
}

/// How often the DMX viewer reads the mappings again: they can be learned while it is open.
const DMX_USES: Duration = Duration::from_secs(1);

/// Shows what each channel of `universe` drives in `project`.
fn draw_dmx_uses(w: &Window, project: &xhape_project::Project, universe: u16) {
    let words = w.global::<Words>();
    let plain = |key: &str| words.invoke_label(key.into()).to_string();
    let with = |key: &str, value: &str| words.invoke_label1(key.into(), value.into()).to_string();
    let mut uses =
        vec![SharedString::default(); usize::from(xhape_project::vj_mapping::DMX_CHANNELS)];
    let driven = dmx_uses(&project.vj, &project.videos, universe);
    w.set_dmx_mapped(!driven.is_empty());
    for (channel, targets) in driven {
        let said: Vec<_> = targets.iter().map(|t| t.text(&plain, &with)).collect();
        if let Some(slot) = uses.get_mut(usize::from(channel).wrapping_sub(1)) {
            *slot = said.join("\n").into();
        }
    }
    // A new model would close the tip under the pointer.
    if !w.get_dmx_uses().iter().eq(uses.iter().cloned()) {
        w.set_dmx_uses(ModelRc::from(uses.as_slice()));
    }
}

fn signal_row(kind: &str, slot: Option<u32>) -> crate::ProjectRoute {
    crate::ProjectRoute {
        kind: "signal".into(),
        name: kind.into(),
        id: slot
            .map(|n| format!("{}:{n}", kind.to_lowercase()).into())
            .unwrap_or_default(),
        ..Default::default()
    }
}

fn route(kind: &str, id: &str, name: &str) -> crate::ProjectRoute {
    crate::ProjectRoute {
        kind: kind.into(),
        id: id.into(),
        name: name.into(),
        ..Default::default()
    }
}

/// `base` with the first number that no other name has.
fn free_name(base: &str, taken: &[&str]) -> String {
    (1..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken.iter().any(|t| t.eq_ignore_ascii_case(name)))
        .unwrap()
}

pub(crate) fn timecode_op(
    row: &crate::ProjectRoute,
    remove: bool,
) -> Option<xhape_project::SignalOp> {
    use xhape_project::SignalOp;
    if row.id == "gain" {
        return Some(SignalOp::SetMetronomeGain {
            text: row.number.to_string(),
        });
    }
    if row.kind == "clock" {
        return Some(SignalOp::SetMidiClock { enabled: !remove });
    }
    if row.kind == "signal" && row.id.is_empty() && !remove {
        return match row.name.as_str() {
            "LTC" => Some(SignalOp::AddLtc),
            "MTC" => Some(SignalOp::AddMtc),
            _ => None,
        };
    }
    let (kind, slot) = row.id.split_once(':')?;
    let slot = slot.parse().ok()?;
    match (kind, remove, row.kind.as_str()) {
        ("ltc", true, "signal") => Some(SignalOp::RemoveLtc { slot }),
        ("mtc", true, "signal") => Some(SignalOp::RemoveMtc { slot }),
        ("ltc", false, "level") => Some(SignalOp::SetLtcLevel {
            slot,
            text: row.number.to_string(),
        }),
        _ => None,
    }
}

impl Data {
    /// What the open project says of itself.
    fn read_project(&mut self, app: &App) -> Result<(), String> {
        let Some(doc) = app.project_document().map_err(|e| e.to_string())? else {
            return Ok(());
        };
        self.clock = app
            .active_timeline(&doc.project)
            .ok()
            .map(|timeline| (timeline.name.clone(), timeline.timecode.clone()));
        self.autosave = doc.project.autosave;
        let kept = doc.project.voice.is_some();
        self.keeps_voice =
            (kept || xhape_project::operator::inherits_voice(&doc.project)).then_some(kept);
        self.project_name = doc.project.name;
        self.read_outputs(doc.project.output);
        Ok(())
    }

    fn project_rows(&self, w: &Window, rows: &mut Vec<PreferenceRow>) {
        let show = |row: PreferenceRow| PreferenceRow {
            project: true,
            signal: route("show", "", ""),
            ..row
        };
        rows.push(show(PreferenceRow {
            id: "project-name".into(),
            label: label(w, "projectName"),
            value: self.project_name.as_str().into(),
            ..Default::default()
        }));
        if let Some((name, timecode)) = &self.clock {
            let rates = RATES.map(|rate| word(w, crate::editor::rate_key(rate)));
            let at = RATES.iter().position(|rate| *rate == timecode.frame_rate);
            let mut rate = show(select(
                "rate",
                word(w, "project.frameRate"),
                rates.into(),
                at,
                Default::default(),
            ));
            // The clock of a VJ show has no name; a timeline is named, as there can be others.
            rate.group = match (self.mode, name.as_str()) {
                (Some(Mode::Vj), _) => word(w, "vj.menu.timecode"),
                (_, "") => word(w, "timeline.default"),
                (_, name) => name.into(),
            };
            rate.detail = word(w, "project.frameRateNote");
            rows.push(rate);
            rows.push(show(PreferenceRow {
                id: "start".into(),
                label: word(w, "project.start"),
                value: crate::editor::readout(timecode.start, timecode.frame_rate).into(),
                short: true,
                ..Default::default()
            }));
        }
        let mut enabled = show(toggle(
            "autosave",
            word(w, "autosave.enabled"),
            self.autosave.enabled,
        ));
        enabled.group = word(w, "autosave.group");
        enabled.detail = word(w, "autosave.note");
        rows.push(enabled);
        if self.autosave.enabled {
            let seconds = Autosave::INTERVALS.map(|n| {
                w.global::<Words>()
                    .invoke_label1("autosave.seconds".into(), n.to_string().into())
            });
            let at = Autosave::INTERVALS
                .iter()
                .position(|n| *n == self.autosave.interval_seconds);
            rows.push(show(select(
                "interval",
                word(w, "autosave.interval"),
                seconds.into(),
                at,
                Default::default(),
            )));
        }
        if let Some(kept) = self.keeps_voice {
            let mut voice = show(toggle("keep-voice", word(w, "voice.freeze"), kept));
            voice.group = label(w, "page.voice");
            voice.detail = word(w, "voice.freezeNote");
            rows.push(voice);
        }
    }

    fn read_voice(&mut self, app: &App, clear: bool) {
        self.voice = Some(VoiceFacts {
            key: app.voice_key_status(),
            cache: app.voice_cache(clear),
        });
    }

    fn read_outputs(&mut self, out: xhape_project::ShowOutputs) {
        self.osc = out.osc;
        self.dmx = out.dmx;
        self.buses = out.audio.into_iter().map(|b| (b.id, b.name)).collect();
        self.ltc = out.ltc;
        self.mtc = out.mtc;
        self.midi_clock = out.midi_clock;
        self.gain = out.metronome.map(|m| m.gain_db);
        self.composition = out.composition;
    }
    fn scan(&mut self, app: &Arc<App>) -> Result<(), String> {
        self.prefs = app.preferences_get()?;
        let defaults = Preferences::default();
        self.snapshot_folder = defaults.snapshot_folder(app.paths()).display().to_string();
        self.recordings_folder = defaults
            .recordings_folder(app.paths())
            .display()
            .to_string();
        let driver = self.prefs.driver.clone();
        self.read_project(app)?;
        // At once: a driver or a service that does not answer is waited for, and the others must not add to it.
        let (hosts, audio, midi, control, inputs) = std::thread::scope(|scope| {
            let hosts = scope.spawn(|| app.devices_list_hosts());
            let audio = scope.spawn(|| app.devices_list_audio(driver.as_deref()));
            let midi = scope.spawn(|| app.devices_list_midi().unwrap_or_default());
            let inputs = scope.spawn(|| app.voice_inputs(driver.clone()).unwrap_or_default());
            let control = app.control_view();
            (
                hosts.join().unwrap_or_default(),
                audio.join().unwrap_or_default(),
                midi.join().unwrap_or_default(),
                control,
                inputs.join().unwrap_or_default(),
            )
        });
        self.drivers = hosts.into_iter().map(|d| d.name).collect();
        self.default_channels = audio
            .iter()
            .find(|a| a.is_default)
            .map_or(2, |a| a.output_channels);
        self.audio = audio
            .into_iter()
            .map(|d| (d.name, d.output_channels))
            .collect();
        self.midi = midi.into_iter().map(|d| d.name).collect();
        self.set_control(control);
        self.networks = network::interfaces().unwrap_or_else(|err| {
            log::warn!("the network interfaces cannot be listed: {err}");
            Vec::new()
        });
        self.ndi = xhape_app::ndi::version();
        self.scan_web(app);
        self.inputs.clear();
        for device in inputs {
            for channel in device.channels {
                self.inputs.push(Microphone {
                    driver: driver.clone(),
                    device: device.name.clone(),
                    channel,
                });
            }
        }
        let saved = graphics::state().saved;
        self.latency = saved.output_frame_latency;
        self.d3d12 = saved.d3d12_decode;
        if self.voice.is_some() {
            self.read_voice(app, false);
        }
        Ok(())
    }

    fn apply(&mut self, app: &Arc<App>, id: &str, text: String, index: i32) -> Result<(), String> {
        let selected = |names: &[String]| {
            midi_ports(names)
                .get((index - 1) as usize)
                .map(|(i, name)| (*i, name.to_string()))
        };
        let on = index == 1;
        let dir = || (!text.is_empty()).then(|| text.clone());
        let change = match id {
            "save-key" | "delete-key" => {
                if id == "save-key" {
                    app.voice_key_set(text, on)
                } else {
                    app.voice_key_delete()
                }
                .map_err(|e| e.message_key())?;
                self.voices.clear();
                self.read_voice(app, false);
                return Ok(());
            }
            "voice-facts" | "clear-cache" => {
                self.read_voice(app, id == "clear-cache");
                return Ok(());
            }
            "test-voice" => return app.voice_test_output(None).map_err(|e| e.message_key()),
            "list-voices" => {
                self.voices = app
                    .voice_list()
                    .map_err(|e| e.message_key())?
                    .into_iter()
                    .map(|v| (v.voice_id, v.name))
                    .collect();
                return Ok(());
            }
            "voice" => Change::Voice {
                voice: self.voices.get((index - 1) as usize).map(|v| v.0.clone()),
            },
            "language" => Change::Locale {
                locale: if on { Locale::Es } else { Locale::En },
                only_if_unset: false,
            },
            "snap" => Change::SnapshotDir { dir: dir() },
            "rec" => Change::RecordingsDir { dir: dir() },
            "add" => Change::SnapshotMedia { on },
            "reopen" => Change::ReopenLast { on },
            "updates" => Change::CheckUpdates { on },
            "frames" => {
                let mut prefs = graphics::state().saved;
                prefs.output_frame_latency = index as u32 + 1;
                self.latency = graphics::set(prefs)?.saved.output_frame_latency;
                return Ok(());
            }
            "d3d12" => {
                let mut prefs = graphics::state().saved;
                prefs.d3d12_decode = on;
                self.d3d12 = graphics::set(prefs)?.saved.d3d12_decode;
                return Ok(());
            }
            "mic" if index == 0 => Change::ClearMicrophone,
            "mic" => Change::Microphone {
                microphone: self
                    .inputs
                    .get((index - 1) as usize)
                    .cloned()
                    .ok_or("prefs.invalid")?,
            },
            "ltcin" => Change::LtcIn {
                input: self.inputs.get((index - 1) as usize).cloned(),
            },
            "analysis" => Change::Analysis {
                source: Some(match index {
                    0 => AnalysisSource::Off,
                    1 => AnalysisSource::Grid,
                    _ => {
                        let m = self
                            .inputs
                            .get((index - 2) as usize)
                            .ok_or("prefs.invalid")?;
                        AnalysisSource::Input {
                            driver: m.driver.clone(),
                            device: m.device.clone(),
                            channel: m.channel,
                        }
                    }
                }),
            },
            "lightnet" => Change::LightingNetwork {
                interface: match index {
                    0 => None,
                    _ => Some(
                        self.networks
                            .get((index - 1) as usize)
                            .cloned()
                            .ok_or("prefs.invalid")?,
                    ),
                },
            },
            _ if id.starts_with("web") => {
                web::apply(self, app, id, &text, index)?;
                self.scan_web(app);
                return Ok(());
            }
            "ndi" => Change::NdiAddresses { text },
            "ndiget" => {
                crate::links::open("ndi-runtime", "");
                return Ok(());
            }
            "ndisite" => {
                crate::links::open("ndi", "");
                return Ok(());
            }
            "mtcin" => Change::MtcIn {
                port: self.ports.get((index - 1) as usize).cloned(),
            },
            "clock" => {
                let (index, port) = selected(&self.midi).unwrap_or_default();
                Change::MidiClock {
                    port: Some(port),
                    index,
                }
            }
            "midi" | "feedback" | "virtual-port" | "osc" | "oscnet" | "tcp" | "port" | "artnet"
            | "universe" => {
                let mut c = self.control.clone();
                match id {
                    "midi" => {
                        let port = selected(&self.ports);
                        c.midi.enabled = port.is_some();
                        c.midi.port_index = port.as_ref().map_or(0, |p| p.0);
                        c.midi.port_name = port.map(|p| p.1);
                    }
                    "feedback" => c.midi.feedback = on,
                    "virtual-port" => c.virtual_port = on,
                    "osc" => c.osc.enabled = on,
                    "oscnet" => c.osc.set_from_network(on),
                    "tcp" => c.osc.tcp_enabled = on,
                    "port" => {
                        c.osc.port = text
                            .trim()
                            .parse()
                            .ok()
                            .filter(|n| *n > 0)
                            .ok_or("prefs.invalid")?
                    }
                    "artnet" => c.artnet.enabled = on,
                    _ => {
                        c.artnet.universe = if text.trim().is_empty() {
                            None
                        } else {
                            Some(
                                text.trim()
                                    .parse()
                                    .ok()
                                    .filter(|n| *n <= 32767)
                                    .ok_or("prefs.invalid")?,
                            )
                        }
                    }
                }
                self.set_control(app.control_set(c));
                return Ok(());
            }
            _ if id.starts_with("binding.") => {
                let (slot, field) = id[8..].split_once('.').ok_or("prefs.invalid")?;
                let mut c = self.control.clone();
                c.midi.edit_binding(
                    slot.parse().map_err(|_| "prefs.invalid")?,
                    field,
                    &text,
                    index,
                )?;
                self.set_control(app.control_set(c));
                return Ok(());
            }
            "" => Change::ShortcutReset { action: None },
            _ if id.starts_with("key.") => {
                let action = id[4..].to_string();
                if index == -2 {
                    Change::ShortcutReset {
                        action: Some(action),
                    }
                } else {
                    Change::Shortcut { action, key: dir() }
                }
            }
            _ => {
                if xhape_app::transport::is_playing(app.output())
                    || app.show_lock_get()
                    || xhape_app::transport::show_reader(app.output())
                        .is_some_and(|reader| reader.show().is_some())
                {
                    return Err("prefs.stop".into());
                }
                let bus = id
                    .strip_prefix("bus:")
                    .map(|v| v.strip_suffix(".channels").unwrap_or(v));
                let mut parts = id.split('.');
                let kind = parts.next().unwrap_or_default();
                let slot = if matches!(kind, "ltc" | "mtc") {
                    parts
                        .next()
                        .and_then(|n| n.parse().ok())
                        .ok_or("prefs.invalid")?
                } else {
                    0
                };
                let (field, value) = match parts.next() {
                    _ if kind == "driver" => (
                        "driver",
                        self.drivers
                            .get((index - 1) as usize)
                            .cloned()
                            .unwrap_or_default(),
                    ),
                    Some("offset") => ("offset", text),
                    Some("channels") => {
                        let p = &self.prefs;
                        let route = match kind {
                            "preview" => &p.preview,
                            "operator" => &p.operator,
                            "metronome" => &p.metronome,
                            _ => &p.audio,
                        };
                        let name = if let Some(bus) = bus {
                            p.audio_routes.get(bus).map(|a| &a.device_name)
                        } else if kind == "ltc" {
                            p.ltc.get(&slot).map(|a| &a.device_name)
                        } else {
                            route.as_ref().map(|a| &a.device_name)
                        }
                        .ok_or("prefs.invalid")?;
                        let count = self.channel_count(name);
                        (
                            if kind == "ltc" { "channel" } else { "channels" },
                            channels(count, kind == "ltc")
                                .get(index as usize)
                                .cloned()
                                .ok_or("prefs.invalid")?,
                        )
                    }
                    _ if kind == "mtc" => (
                        "port",
                        selected(&self.midi).map_or_else(
                            || UNASSIGNED.to_string(),
                            |(i, name)| format!("{i}|{name}"),
                        ),
                    ),
                    _ => (
                        "device",
                        match index {
                            0 => UNASSIGNED.to_string(),
                            1 => String::new(),
                            _ => self
                                .audio
                                .get((index - 2) as usize)
                                .ok_or("prefs.invalid")?
                                .0
                                .clone(),
                        },
                    ),
                };
                if let Some(bus) = bus {
                    Change::AudioRoute {
                        id: bus.into(),
                        field: field.into(),
                        text: value,
                    }
                } else {
                    Change::Route {
                        kind: kind.into(),
                        slot,
                        field: field.into(),
                        text: value,
                    }
                }
            }
        };
        let saved = app.preferences_change(change)?;
        if self.prefs.microphone != saved.microphone {
            crate::shell::on_editor(|editor| editor.sync_voice_panel());
        }
        if !self.prefs.same_routing(&saved) {
            crate::shell::on_editor(|editor| editor.reopen_output());
            crate::shell::on_vj(|editor| editor.routes_changed());
        } else if self.prefs.lighting_network != saved.lighting_network
            && !xhape_app::transport::is_playing(app.output())
        {
            // The lights that are on follow by themselves; this tries those that could not be reached.
            crate::shell::on_editor(|editor| editor.reopen_output());
        }
        self.prefs = saved;
        if id == "driver" {
            self.scan(app)?;
        }
        Ok(())
    }
}

fn update(w: &Window, app: Arc<App>, data: Arc<Mutex<Data>>, edit: Option<(String, String, i32)>) {
    if w.get_busy() {
        return;
    }
    w.set_busy(true);
    w.set_failed(false);
    w.set_notice(Default::default());
    let weak = w.as_weak();
    let mut next = data.lock().unwrap().clone();
    std::thread::spawn(move || {
        let result = if let Some((id, text, index)) = &edit {
            next.apply(&app, id, text.clone(), *index)
        } else {
            next.scan(&app)
        };
        let _ = weak.upgrade_in_event_loop(move |w| {
            w.set_busy(false);
            let mut state = data.lock().unwrap();
            match result {
                Ok(()) => {
                    next.filter = state.filter.clone();
                    *state = next;
                    if state.prefs.warning.is_some() {
                        w.set_failed(true);
                        w.set_notice(label(&w, "readWarning"));
                    } else if let Some((id, ..)) = edit {
                        w.set_notice(match id.as_str() {
                            "test-voice" | "list-voices" | "save-key" | "delete-key"
                            | "voice-facts" | "clear-cache" => Default::default(),
                            _ => label(&w, "saved"),
                        });
                    }
                }
                Err(error) => {
                    w.set_failed(true);
                    w.set_notice(crate::errors::told(&w.global::<Words>(), &error).into());
                }
            }
            state.draw(&w);
            drop(state);
            read_voice(&w, app, data);
        });
    });
}

/// Reads what the Voice page says of the key and the cache the first time it is shown: the system may ask to unlock
/// its secure store, so not before.
fn read_voice(w: &Window, app: Arc<App>, data: Arc<Mutex<Data>>) {
    if w.get_page() == Page::Voice.index() && data.lock().unwrap().voice.is_none() {
        let edit = ("voice-facts".to_owned(), String::new(), 0);
        update(w, app, data, Some(edit));
    }
}

/// Changes the value `id` of the Project page: to `text`, or to the option at `index`.
fn set_project<H: Host>(
    editor: &std::rc::Rc<H>,
    id: &str,
    text: &str,
    index: i32,
) -> Result<(), String> {
    let at = usize::try_from(index).unwrap_or_default();
    let saved = editor.project().autosave;
    match id {
        "rate" => editor.retime(RATES.get(at).copied(), ""),
        "start" => editor.retime(None, text),
        "keep-voice" => editor.keep_voice(index == 1),
        "autosave" => editor.autosave(Autosave {
            enabled: index == 1,
            ..saved
        }),
        _ => editor.autosave(Autosave {
            interval_seconds: *Autosave::INTERVALS.get(at).ok_or("prefs.invalid")?,
            ..saved
        }),
    }
}

/// Shows the project as it is after an edit of the Project page, and says how it went.
fn project_changed(w: &Window, app: &App, data: &Mutex<Data>, result: Result<(), String>) {
    let mut state = data.lock().unwrap();
    if let Err(err) = state.read_project(app) {
        log::warn!("the project was not read: {err}");
    }
    state.draw(w);
    w.set_failed(result.is_err());
    w.set_notice(match result {
        Ok(()) => label(w, "saveProject"),
        Err(err) => crate::errors::told(&w.global::<Words>(), &err).into(),
    });
}

pub fn create(
    app: Arc<App>,
    editor: Option<std::rc::Weak<crate::cue_editor::CueEditor>>,
    vj: Option<std::rc::Weak<crate::vj_editor::VjEditor>>,
) -> Result<Window, slint::PlatformError> {
    let w = Window::new()?;
    let weak = w.as_weak();
    w.on_minimize(move || {
        if let Some(w) = weak.upgrade() {
            w.window().set_minimized(true);
        }
    });
    let weak = w.as_weak();
    w.on_maximize(move || {
        if let Some(w) = weak.upgrade() {
            w.window().set_maximized(!w.window().is_maximized());
        }
    });
    let weak = w.as_weak();
    w.on_drag_window(move || {
        if let Some(w) = weak.upgrade() {
            w.window().with_winit_window(|native| {
                let _ = native.drag_window();
            });
        }
    });
    let (ui, measure) = crate::theme::fonts();
    w.global::<Theme>().set_font_ui(ui.as_str().into());
    w.global::<Theme>()
        .set_font_measure(measure.as_str().into());
    let data = Arc::new(Mutex::new(Data {
        mode: Some(if vj.is_some() { Mode::Vj } else { Mode::Cue }),
        ..Default::default()
    }));
    let mapped = vj.clone();
    let output = w.global::<crate::ProjectOutputs>();
    let owner = editor.clone();
    let backend = app.clone();
    let weak = w.as_weak();
    let shared = data.clone();
    let cue_owner = editor.clone();
    let vj_owner = vj.clone();
    let weak_window = w.as_weak();
    w.on_advanced(move || {
        if let Some(cue) = cue_owner.as_ref().and_then(|e| e.upgrade()) {
            cue.open_advanced();
        } else if let Some(vj) = vj_owner.as_ref().and_then(|e| e.upgrade()) {
            vj.open_advanced();
        }
        if let Some(w) = weak_window.upgrade() {
            w.invoke_done();
        }
    });
    let rename_owner = editor.clone();
    let rename_vj = vj.clone();
    output.on_change(move |row, remove| {
        let Some(w) = weak.upgrade() else { return };
        if w.get_busy() {
            return;
        }
        let editor = owner.as_ref().and_then(|e| e.upgrade());
        let result = if row.id == "composition" {
            if let Some(cue) = &editor {
                cue.composition(&row.number)
            } else if let Some(vj) = vj.as_ref().and_then(|e| e.upgrade()) {
                vj.composition(&row.number)
            } else {
                return;
            }
        } else if let Some(editor) = &editor {
            editor.edit_output(row, remove)
        } else if let Some(vj) = vj.as_ref().and_then(|e| e.upgrade())
            && let Some(op) = timecode_op(&row, remove)
        {
            vj.edit_signal(op)
        } else {
            return;
        };
        match result {
            Ok(()) => {
                let mut state = shared.lock().unwrap();
                if let Err(err) = state.read_project(&backend) {
                    log::warn!("the project was not read: {err}");
                }
                state.draw(&w);
                w.set_failed(false);
                w.set_notice(label(&w, "saveProject"));
            }
            Err(err) => {
                w.set_failed(true);
                w.set_notice(crate::errors::told(&w.global::<Words>(), &err).into());
            }
        }
    });
    let named = app.clone();
    let shared = data.clone();
    let weak = w.as_weak();
    let (cue, vj) = (rename_owner.clone(), rename_vj.clone());
    output.on_rename(move |name| {
        let Some(w) = weak.upgrade() else { return };
        let result = if let Some(cue) = cue.as_ref().and_then(|e| e.upgrade()) {
            cue.rename_project(&name)
        } else if let Some(vj) = vj.as_ref().and_then(|e| e.upgrade()) {
            vj.rename_project(&name)
        } else {
            return;
        };
        project_changed(&w, &named, &shared, result);
    });
    let changed = app.clone();
    let shared = data.clone();
    let weak = w.as_weak();
    output.on_project_changed(move || {
        let Some(w) = weak.upgrade() else { return };
        let mut state = shared.lock().unwrap();
        match state.read_project(&changed) {
            Ok(()) => state.draw(&w),
            Err(err) => log::warn!("the project was not read: {err}"),
        }
    });
    let backend = app.clone();
    let shared = data.clone();
    let weak = w.as_weak();
    output.on_set(move |id, text, index| {
        let Some(w) = weak.upgrade() else { return };
        let result = if let Some(cue) = rename_owner.as_ref().and_then(|e| e.upgrade()) {
            set_project(&cue, &id, &text, index)
        } else if let Some(vj) = rename_vj.as_ref().and_then(|e| e.upgrade()) {
            set_project(&vj, &id, &text, index)
        } else {
            return;
        };
        project_changed(&w, &backend, &shared, result);
    });
    let shared = data.clone();
    let weak = w.as_weak();
    let learning = app.clone();
    w.on_navigate(move |page| {
        if let Some(w) = weak.upgrade() {
            learning.control_learn(false);
            w.set_learning(false);
            w.set_page(page);
            // A page opened from elsewhere shows where it is; Project is only where the window starts.
            if page != Page::Project.index() {
                w.set_folded(w.get_folded() & !fold_bit(Page::at(page).2));
            }
            w.set_notice(Default::default());
            w.invoke_captured();
            w.set_failed(false);
            let mut state = shared.lock().unwrap();
            state.filter.clear();
            state.draw(&w);
            drop(state);
            read_voice(&w, learning.clone(), shared.clone());
        }
    });
    let weak = w.as_weak();
    let shared = data.clone();
    let backend = app.clone();
    if let Ok(prefs) = app.preferences_get() {
        let groups = GROUPS.iter().filter(|name| {
            let mut saved = prefs.folded_groups.iter();
            saved.any(|saved| saved == *name)
        });
        w.set_folded(groups.map(|name| fold_bit(name)).sum());
    }
    // The newest state of the groups, and what makes one thread at a time save it.
    let folds = Arc::new((AtomicI32::new(0), Mutex::new(())));
    w.on_fold(move |bit| {
        if let Some(w) = weak.upgrade() {
            w.set_folded(w.get_folded() ^ bit);
            let (mode, unread) = {
                let state = shared.lock().unwrap();
                (state.mode, state.prefs.warning.is_some())
            };
            draw_pages(&w, mode.unwrap_or(Mode::Cue));
            if unread {
                // Saving would replace a file that could not be read: too much for a fold.
                return;
            }
            folds.0.store(w.get_folded(), Ordering::Release);
            let (folds, backend) = (Arc::clone(&folds), backend.clone());
            std::thread::spawn(move || {
                let _one = folds.1.lock();
                let folded = folds.0.load(Ordering::Acquire);
                let groups = GROUPS.iter().filter(|name| folded & fold_bit(name) != 0);
                let groups = groups.map(ToString::to_string).collect();
                if let Err(err) = backend.preferences_change(Change::FoldedGroups { groups }) {
                    log::warn!("the folded groups of the preferences were not saved: {err}");
                }
            });
        }
    });
    let weak = w.as_weak();
    let shared = data.clone();
    w.on_search(move |text| {
        if let Some(w) = weak.upgrade() {
            let mut state = shared.lock().unwrap();
            state.filter = text.to_lowercase();
            state.draw(&w);
        }
    });
    let weak = w.as_weak();
    let shared = data.clone();
    let backend = app.clone();
    w.on_refresh(move || {
        if let Some(w) = weak.upgrade() {
            backend.control_learn(false);
            w.set_learning(false);
            update(&w, backend.clone(), shared.clone(), None);
        }
    });
    let weak = w.as_weak();
    let shared = data.clone();
    let backend = app.clone();
    w.on_web_changed(move || {
        let (weak, shared, backend) = (weak.clone(), shared.clone(), backend.clone());
        std::thread::spawn(move || {
            let (view, mode) = (backend.web_view(), backend.web_mode());
            let _ = weak.upgrade_in_event_loop(move |w| {
                let mut state = shared.lock().unwrap();
                state.web = Some(view);
                state.mode = Some(mode);
                if w.get_page() == Page::Web.index() {
                    state.draw(&w);
                }
            });
        });
    });
    let levels = std::rc::Rc::new(VecModel::default());
    w.set_dmx_levels(levels.clone().into());
    // The universe whose mappings are shown, and when they were read.
    let drawn = std::cell::Cell::new(None::<(u16, Instant)>);
    let weak = w.as_weak();
    let backend = app.clone();
    w.on_read_dmx(move || {
        // The window is hidden, not dropped, when it is closed.
        if let Some(w) = weak.upgrade().filter(|w| w.window().is_visible()) {
            let view = backend.dmx_view(w.get_dmx_wanted().parse().ok());
            if let Some(universe) = view.as_ref().map(|view| view.universe)
                && let Some(vj) = mapped.as_ref().and_then(|vj| vj.upgrade())
                && drawn
                    .get()
                    .is_none_or(|(of, at)| of != universe || at.elapsed() >= DMX_USES)
            {
                draw_dmx_uses(&w, &vj.project(), universe);
                drawn.set(Some((universe, Instant::now())));
            }
            draw_dmx(&w, &levels, view);
        }
    });
    let weak = w.as_weak();
    let shared = data.clone();
    let stop = app.clone();
    w.on_edit(move |id, text, index| {
        if let Some(w) = weak.upgrade() {
            if w.get_busy() {
                return;
            }
            let learn = id == "learn" && !w.get_learning();
            if learn || w.get_learning() {
                app.control_learn(learn);
                w.set_learning(learn);
            }
            if id == "new-action" || id == "learn" {
                if id == "new-action" {
                    w.set_learn_action(index);
                }
                shared.lock().unwrap().draw(&w);
                return;
            }
            if index == -3 {
                let dialog = rfd::FileDialog::new().set_directory(text.as_str());
                let dialog = w
                    .window()
                    .with_winit_window(|native| dialog.clone().set_parent(native))
                    .unwrap_or(dialog);
                #[cfg(target_os = "linux")]
                crate::windowing::set_gtk_picker_open(w.window(), true);
                w.set_busy(true);
                let (weak, app, shared) = (w.as_weak(), app.clone(), shared.clone());
                std::thread::spawn(move || {
                    let folder = dialog.pick_folder();
                    let _ = weak.upgrade_in_event_loop(move |w| {
                        #[cfg(target_os = "linux")]
                        crate::windowing::set_gtk_picker_open(w.window(), false);
                        w.set_busy(false);
                        if let Some(folder) = folder {
                            let folder = folder.to_string_lossy().into_owned();
                            update(&w, app, shared, Some((id.to_string(), folder, index)));
                        }
                    });
                });
                return;
            }
            let edit = (id.to_string(), text.to_string(), index);
            update(&w, app.clone(), shared.clone(), Some(edit));
        }
    });
    let weak = w.as_weak();
    w.on_bind_key(move |id, text, ctrl, alt, shift, meta| {
        let Some(w) = weak.upgrade() else { return };
        let Some(combo) = editor::combo_of(&text, ctrl, alt, shift, meta) else {
            return;
        };
        w.invoke_captured();
        let conflict = data
            .lock()
            .unwrap()
            .prefs
            .keymap
            .iter()
            .find(|a| Some(a.id) != id.strip_prefix("key.") && a.keys.contains(&combo))
            .map(|a| a.id);
        if let Some(action) = conflict {
            w.set_failed(true);
            w.set_notice(
                format!(
                    "{} “{}”",
                    label(&w, "conflict"),
                    word(&w, &format!("shortcuts.action.{action}"))
                )
                .into(),
            );
        } else {
            w.invoke_edit(id, combo.into(), -1);
        }
    });
    let weak = w.as_weak();
    let close = w.as_weak();
    w.window().on_close_requested(move || {
        if let Some(w) = close.upgrade() {
            w.invoke_done();
        }
        slint::CloseRequestResponse::HideWindow
    });
    w.on_done(move || {
        stop.control_learn(false);
        if let Some(w) = weak.upgrade() {
            w.set_learning(false);
            let _ = w.hide();
        }
    });
    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_indices_count_only_ports_with_the_same_name() {
        let ports = ["Keys", "Pad", "Keys", "Keys"].map(String::from);
        assert_eq!(
            midi_ports(&ports),
            [(0, "Keys"), (0, "Pad"), (1, "Keys"), (2, "Keys")]
        );
    }

    #[test]
    fn mono_and_stereo_choices_stay_on_the_interface() {
        assert_eq!(channels(3, false), ["1", "2", "3", "1-2", "2-3"]);
        assert_eq!(channels(2, true), ["1", "2"]);
        assert!(channels(0, false).is_empty());
    }

    #[test]
    fn timecode_routes_add_remove_and_edit_independently() {
        let mut out = xhape_project::ShowOutputs::default();
        for kind in ["LTC", "LTC", "MTC"] {
            out.edit(timecode_op(&signal_row(kind, None), false).unwrap())
                .unwrap();
        }
        let mut level = signal_row("LTC", Some(2));
        level.kind = "level".into();
        level.number = "0.37".into();
        out.edit(timecode_op(&level, false).unwrap()).unwrap();
        out.edit(timecode_op(&signal_row("LTC", Some(1)), true).unwrap())
            .unwrap();
        assert_eq!(out.ltc.len(), 1);
        assert_eq!(out.ltc[0].slot, 2);
        assert_eq!(out.ltc[0].level, Some(0.37));
        assert_eq!(out.mtc[0].slot, 1);
        out.edit(timecode_op(&signal_row("MTC", Some(1)), true).unwrap())
            .unwrap();
        assert!(out.mtc.is_empty());
    }

    #[test]
    fn the_page_list_folds_and_keeps_the_pages_of_the_other_show_out() {
        i_slint_backend_testing::init_no_event_loop();
        let w = Window::new().unwrap();
        w.set_page(Page::Ltc.index());
        let listed = |mode| {
            draw_pages(&w, mode);
            let rows: Vec<_> = w.get_pages().iter().collect();
            assert!(rows.iter().all(|r| !r.label.starts_with("prefs.")));
            assert_eq!(rows.iter().filter(|r| r.chosen).count(), 1);
            assert!(rows[w.get_chosen_row() as usize].chosen);
            rows
        };
        let has = |rows: &[PreferencePage], page: Page| {
            rows.iter().any(|r| !r.group && r.page == page.index())
        };
        let (cue, vj) = (listed(Mode::Cue), listed(Mode::Vj));
        assert!(has(&cue, Page::Metronome) && !has(&vj, Page::Metronome));
        assert!(has(&vj, Page::Analysis) && !has(&cue, Page::Analysis));

        assert!(has(&vj, Page::Artnet) && !has(&cue, Page::Artnet));
        // Inputs has nothing for a CUE show, and no header.
        let groups = |rows: &[PreferencePage]| rows.iter().filter(|r| r.group).count();
        assert_eq!(
            (groups(&cue), groups(&vj)),
            (GROUPS.len() - 1, GROUPS.len())
        );

        w.set_folded(fold_bit("outputs"));
        let folded = listed(Mode::Cue);
        assert!(!has(&folded, Page::Ltc) && has(&folded, Page::Midi));
        // The header keeps the lamp of the page it hides.
        assert!(folded[w.get_chosen_row() as usize].group);
    }

    #[test]
    fn the_dmx_viewer_should_follow_what_the_input_hears() {
        i_slint_backend_testing::init_no_event_loop();
        let w = Window::new().unwrap();
        let mut state = Data {
            mode: Some(Mode::Vj),
            ..Default::default()
        };
        w.set_page(Page::Artnet.index());
        state.draw(&w);
        assert!(!w.get_dmx_page(), "the input is off");
        state.links[2] = LinkState::Listening("0.0.0.0:6454".into());
        state.draw(&w);
        assert!(w.get_dmx_page());

        let levels = std::rc::Rc::new(VecModel::default());
        w.set_dmx_levels(levels.clone().into());
        let heard = |universe, values: &[u8]| DmxView {
            universes: vec![0, 3],
            universe,
            values: values.to_vec(),
            sender: [10, 0, 0, 9].into(),
            packets: 7,
            silent: false,
        };
        let shown = || w.get_dmx_levels().iter().collect::<Vec<_>>();
        draw_dmx(&w, &levels, Some(heard(3, &[0, 128, 255])));
        assert_eq!((w.get_dmx_current(), shown()), (1, vec![0, 128, 255]));
        assert_eq!(w.get_dmx_sender(), "10.0.0.9");
        draw_dmx(&w, &levels, Some(heard(3, &[0, 129, 255])));
        assert_eq!(shown(), vec![0, 129, 255]);
        draw_dmx(&w, &levels, Some(heard(0, &[5])));
        assert_eq!((w.get_dmx_current(), shown()), (0, vec![5]));
        let mut project = xhape_project::Project::new("Show", FrameRate::Fps25);
        draw_dmx_uses(&w, &project, 3);
        assert!(!w.get_dmx_mapped());
        project.vj.mappings = serde_json::from_value(serde_json::json!([{
            "id": "m", "source": {"type": "artnet", "universe": 3, "channel": 2},
            "target": {"kind": "compositionMaster"}, "min": 0.0, "max": 1.0,
        }]))
        .unwrap();
        draw_dmx_uses(&w, &project, 3);
        assert!(w.get_dmx_mapped());
        let uses: Vec<_> = w.get_dmx_uses().iter().collect();
        assert!(uses[0].is_empty() && uses[1].starts_with("DMX 3:2 → "));
        assert!(!uses[1].contains("vj.map"), "{}", uses[1]);
        draw_dmx(&w, &levels, None);
        assert_eq!(w.get_dmx_universes().row_count(), 0);

        w.set_page(Page::Midi.index());
        state.draw(&w);
        assert!(!w.get_dmx_page());
    }

    #[test]
    fn every_page_has_words_and_keys_can_be_filtered_without_hardware() {
        i_slint_backend_testing::init_no_event_loop();
        let w = Window::new().unwrap();
        let mut state = Data {
            gain: Some(-6.0),
            composition: Some(xhape_project::mapping::Composition {
                width: 1280,
                height: 720,
            }),
            ..Default::default()
        };
        state.recordings_folder = "Videos/Xhape".into();
        state.prefs.snapshot_dir = Some("custom shots".into());
        state.control.midi.feedback = true;
        state.control.midi.assign(
            xhape_engine::control::MidiTrigger {
                kind: TriggerKind::Note,
                channel: 1,
                number: 60,
            },
            xhape_engine::control::ControlAction::StepFrames(-2),
        );
        state.prefs.keymap = xhape_project::keymap::view(&Default::default());
        state.ltc = vec![xhape_project::LtcSignal {
            slot: 7,
            level: None,
        }];
        state.dmx = vec![xhape_project::DmxDestination {
            id: "d".into(),
            name: "Stage".into(),
            protocol: xhape_project::DmxProtocol::Sacn,
            host: "10.0.0.9".into(),
        }];
        state.web = Some(WebView {
            name_url: None,
            prefs: Default::default(),
            state: LinkState::Listening("8090".into()),
            url: Some("http://192.168.1.10:8090".into()),
            interfaces: Vec::new(),
            devices: serde_json::from_value(serde_json::json!([
                {"id": "a", "name": "Phone", "system": "ios", "kind": "phone", "ip": "192.168.1.20",
                 "mac": "A6:00:00:00:00:01", "cue": "operator", "access": "approved", "token": ""},
                {"id": "b", "name": "Old", "ip": "192.168.1.21", "access": "banned", "token": ""},
            ]))
            .unwrap(),
        });
        for (page, _, _, _) in PAGES {
            w.set_page(page.index());
            state.draw(&w);
            assert!(!w.get_hint().starts_with("prefs."), "{page:?}");
            assert!(w.get_rows().row_count() > 0);
            for row in w.get_rows().iter() {
                assert!(!row.label.is_empty());
                assert!(!row.label.starts_with("shortcuts."), "{}", row.label);
                assert!(!row.label.starts_with("prefs."), "{}", row.label);
            }
            assert_eq!(w.get_web_url().is_empty(), page != Page::Web);
            if page == Page::Web {
                let phone = w.get_rows().row_data(3).unwrap();
                assert_eq!(phone.current, 2, "operator, of the roles of a CUE show");
                assert!(phone.detail.contains("iOS") && phone.detail.contains("192.168.1.20"));
                assert!(!phone.ban.is_empty());
                assert_eq!(w.get_rows().row_data(4).unwrap().options.row_count(), 0);
            }
            if page == Page::Metronome {
                assert!(
                    w.get_rows()
                        .iter()
                        .any(|r| r.id == "gain" && r.value == "-6")
                );
            }
            if page == Page::Midi {
                assert!(
                    w.get_rows()
                        .iter()
                        .any(|r| r.id == "binding.0.value" && r.value == "-2")
                );
                assert!(
                    w.get_rows()
                        .iter()
                        .any(|r| r.id == "binding.0.on" && r.value == "127")
                );
            }
            if page == Page::Capture {
                for (id, path, modified) in [
                    ("snap", "custom shots", true),
                    ("rec", "Videos/Xhape", false),
                ] {
                    let row = w.get_rows().iter().find(|row| row.id == id).unwrap();
                    assert!(row.folder);
                    assert_eq!(row.value, path);
                    assert_eq!(row.modified, modified);
                    assert!(!row.detail.is_empty() && !row.detail.starts_with("setup."));
                }
            }
            if page == Page::Dmx {
                let rows: Vec<_> = w.get_rows().iter().collect();
                assert_eq!(rows[0].group, "Stage");
                assert_eq!((rows[1].id.as_str(), rows[1].current), ("sacn", 1));
                assert!(rows[2].project && rows[2].value == "10.0.0.9");
                assert!(rows[3].add && rows[3].signal.name == "DMX 1");
            }
            if page == Page::Video {
                assert!(
                    w.get_rows()
                        .iter()
                        .any(|r| r.id == "composition" && r.value == "1280 × 720")
                );
                assert!(
                    w.get_rows()
                        .iter()
                        .any(|r| r.id == "advanced" && !r.command.is_empty())
                );
            }
            if page == Page::Dmx {
                state.dmx.clear();
                state.mode = Some(Mode::Vj);
                let connected = |last| NetworkInterface {
                    name: format!("Ethernet {last}"),
                    address: [10, 0, 0, last].into(),
                };
                state.networks = vec![connected(1), connected(2)];
                for (chosen, current, fault) in [
                    (None, 0, false),
                    (Some(connected(2)), 2, false),
                    (Some(connected(3)), -1, true),
                ] {
                    state.prefs.lighting_network = chosen;
                    state.draw(&w);
                    let row = w.get_rows().row_data(0).unwrap();
                    assert_eq!((row.current, row.fault), (current, fault));
                    assert_eq!(row.options.row_count(), 3);
                    assert!(!row.detail.starts_with("prefs."));
                    assert_eq!(row.value == "Ethernet 3 · 10.0.0.3", fault);
                }
                state.mode = None;
            }
            if page == Page::Ltc {
                assert!(w.get_rows().iter().any(|r| r.id == "ltc.7"));
                assert!(
                    !w.get_rows()
                        .iter()
                        .any(|r| r.id == "mtc.7" || r.id == "ltc.1")
                );
                assert!(w.get_rows().iter().any(|r| r.add));
            }
            if page == Page::Keys {
                state.filter = "open preferences".into();
                state.draw(&w);
                assert!(w.get_rows().iter().any(|r| r.id == "key.setup"));
            }
        }
    }
}
