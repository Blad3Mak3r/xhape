//! One machine settings window shared by both editors. Hardware queries run on a worker.
use crate::advanced::Host;
use crate::{MenuEntry, PreferenceRow, PreferencesWindow as Window, Theme, Words, editor};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Model, ModelRc, SharedString};
use std::sync::{Arc, Mutex};
use xhape_app::control::bindings;
use xhape_app::{
    App,
    control::{ControlPrefs, ControlView, LinkState},
    graphics,
    preferences::{AnalysisSource, Change, Locale, Microphone, Preferences, UNASSIGNED},
    web::{Mode, Role, WebView},
};
use xhape_engine::control::{Feedback, TriggerKind};
use xhape_engine::network::{self, NetworkInterface};

mod web;

/// The place of the web remote in [`PAGES`].
pub(crate) const WEB_PAGE: i32 = 4;
const PAGES: [&str; 10] = [
    "audio", "sync", "inputs", "control", "web", "network", "video", "keys", "voices", "general",
];

#[derive(Default, Clone)]
struct Data {
    project_name: String,
    prefs: Preferences,
    snapshot_folder: String,
    recordings_folder: String,
    control: ControlPrefs,
    links: [LinkState; 3],
    networks: Vec<NetworkInterface>,
    /// What the NDI runtime of this computer says of itself, when there is one.
    ndi: Option<String>,
    web: Option<WebView>,
    /// The mode whose roles the devices are given.
    web_mode: Option<Mode>,
    buses: Vec<(String, String)>,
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
        self.web_mode = Some(app.web_mode());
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
    fn draw(&self, w: &Window) {
        let page = PAGES
            .get(w.get_page() as usize)
            .copied()
            .unwrap_or("project");
        w.global::<crate::ProjectOutputs>()
            .set_active(page == "project");
        w.global::<crate::ProjectOutputs>()
            .set_project_name(self.project_name.as_str().into());
        let p = &self.prefs;
        let t = |key: &str| label(w, key);
        let pages = PAGES.map(t);
        w.set_pages(ModelRc::from(pages.as_slice()));
        w.set_hint(t(&format!("{page}Hint")));
        w.set_shortcuts(page == "keys");
        w.set_voices(page == "voices");
        let web = self.web.as_ref().filter(|_| page == "web");
        web::draw_address(w, web.and_then(|web| web.url.as_deref()));
        let mut rows = vec![];
        let toggle = |id: &str, title: SharedString, on: bool| {
            select(
                id,
                title,
                vec![t("off"), t("on")],
                Some(usize::from(on)),
                Default::default(),
            )
        };
        let field = |id: &str, title: SharedString, value: String| PreferenceRow {
            id: id.into(),
            label: title,
            value: value.into(),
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
        match page {
            "project" => {}
            "audio" => {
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
                rows[0].group = t("audioGroup");
                if let Some(gain) = self.gain {
                    let mut row = field("gain", t("gain"), gain.to_string());
                    row.signal.kind = "level".into();
                    row.signal.id = "gain".into();
                    rows.push(row);
                }
                let fixed = [
                    ("audio", "main", &p.audio),
                    ("preview", "preview", &p.preview),
                    ("operator", "operator", &p.operator),
                    ("metronome", "click", &p.metronome),
                ];
                let buses = self.buses.iter().map(|(id, name)| {
                    (
                        format!("bus:{id}"),
                        SharedString::from(name.as_str()),
                        p.audio_routes.get(id),
                    )
                });
                for (id, title, route) in fixed
                    .into_iter()
                    .map(|(id, key, r)| (id.to_string(), t(key), r.as_ref()))
                    .chain(buses)
                {
                    rows.push(devices(&id, title, route.map(|a| a.device_name.as_str())));
                    if let Some(a) = route
                        && self.channel_count(&a.device_name) > 0
                    {
                        rows.push(channel(
                            &format!("{id}.channels"),
                            &a.device_name,
                            a.channels
                                .iter()
                                .map(u16::to_string)
                                .collect::<Vec<_>>()
                                .join("-"),
                            false,
                        ));
                    }
                }
            }
            "sync" => {
                rows.push(ports(
                    "mtcin",
                    t("mtcin"),
                    &self.ports,
                    p.mtc_in.as_deref().map(|n| (n, 0)),
                ));
                rows.push(ports(
                    "clock",
                    t("clock"),
                    &self.midi,
                    p.midi_clock
                        .as_ref()
                        .map(|r| (r.port_name.as_str(), r.port_index)),
                ));
                rows[1].signal = crate::ProjectRoute {
                    kind: "clock".into(),
                    host: "clock".into(),
                    id: if self.midi_clock {
                        "clock".into()
                    } else {
                        Default::default()
                    },
                    ..Default::default()
                };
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
                        rows.push(field(
                            &format!("ltc.{slot}.offset"),
                            t("latency"),
                            r.offset_ms.unwrap_or_default().to_string(),
                        ));
                    }
                    let mut level = field(
                        &format!("level.{slot}"),
                        word(w, "out.ltcLevel"),
                        signal
                            .level
                            .unwrap_or(xhape_project::DEFAULT_LTC_LEVEL)
                            .to_string(),
                    );
                    level.signal = signal_row("LTC", Some(slot));
                    level.signal.kind = "level".into();
                    rows.push(level);
                }
                rows.push(add_signal(w, "LTC"));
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
                    rows.push(port);
                    if let Some(r) = route {
                        rows.push(field(
                            &format!("mtc.{slot}.offset"),
                            t("latency"),
                            r.offset_ms.unwrap_or_default().to_string(),
                        ));
                    }
                }
                rows.push(add_signal(w, "MTC"));
            }
            "inputs" => {
                let source = p.analysis.clone().unwrap_or_default();
                let analysis = match &source {
                    AnalysisSource::Input {
                        driver,
                        device,
                        channel,
                    } => Some(Microphone {
                        driver: driver.clone(),
                        device: device.clone(),
                        channel: *channel,
                    }),
                    _ => None,
                };
                for (id, mic) in [
                    ("mic", p.microphone.as_ref()),
                    ("ltcin", p.ltc_in.as_ref()),
                    ("analysis", analysis.as_ref()),
                ] {
                    let mut items = vec![t("off")];
                    if id == "analysis" {
                        items.push(t("grid"));
                    }
                    let current = match mic {
                        Some(m) => self
                            .inputs
                            .iter()
                            .position(|x| x == m)
                            .map(|i| i + items.len()),
                        None => Some(usize::from(
                            id == "analysis" && source == AnalysisSource::Grid,
                        )),
                    };
                    items.extend(
                        self.inputs
                            .iter()
                            .map(|i| format!("{} · {}", i.device, i.channel).into()),
                    );
                    rows.push(select(id, t(id), items, current, t("missing")));
                }
            }
            "control" => {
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
                    let trigger = bindings::trigger_label(b.trigger);
                    rows.push(select(
                        &format!("{prefix}.action"),
                        trigger.as_str().into(),
                        actions(),
                        Some(current),
                        Default::default(),
                    ));
                    if let Some(value) = bindings::value(b.action) {
                        rows.push(field(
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
                            rows.push(field(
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
                    rows.push(PreferenceRow {
                        id: format!("{prefix}.remove").into(),
                        label: trigger.into(),
                        command: t("remove"),
                        ..Default::default()
                    });
                }
                rows.push(toggle("osc", "OSC".into(), c.osc.enabled));
                rows.push(field("port", t("port"), c.osc.port.to_string()));
                rows.push(toggle("oscnet", t("oscNetwork"), c.osc.from_network()));
                rows.push(toggle("tcp", "OSC · TCP".into(), c.osc.tcp_enabled));
                rows.push(toggle("artnet", "DMX · Art-Net".into(), c.artnet.enabled));
                rows.push(field(
                    "universe",
                    t("universe"),
                    c.artnet.universe.map(|v| v.to_string()).unwrap_or_default(),
                ));
            }
            "web" => web::rows(self, w, &mut rows),
            "network" => {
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
                rows.push(row);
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
            "video" => {
                let mut size = field(
                    "composition",
                    t("size"),
                    self.composition
                        .map(|c| format!("{} × {}", c.width, c.height))
                        .unwrap_or_default(),
                );
                size.detail = t("sizeHelp");
                size.signal.kind = "level".into();
                size.signal.id = "composition".into();
                rows.push(size);
                rows.push(PreferenceRow {
                    id: "advanced".into(),
                    label: word(w, "vj.menu.output"),
                    command: word(w, "vj.menu.advancedOutput"),
                    ..Default::default()
                });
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
            "voices" => {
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
            }
            "keys" => {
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
            _ => {
                rows.push(toggle("reopen", t("reopen"), p.reopen_last.unwrap_or(true)));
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
                "metronome" => "prefs.clickHelp",
                "mtcin" => "prefs.mtcHelp",
                "clock" => "prefs.clockHelp",
                "ltcin" => "prefs.ltcHelp",
                "analysis" => "prefs.analysisHelp",
                "mic" => "prefs.micHelp",
                _ => continue,
            };
            row.detail = word(w, help);
        }
        if page == "control" {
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

fn add_signal(w: &Window, kind: &str) -> PreferenceRow {
    let key = kind.to_lowercase();
    PreferenceRow {
        id: format!("add.{key}").into(),
        label: word(w, &format!("setup.{key}.add")),
        detail: word(w, &format!("setup.{key}.intro")),
        signal: signal_row(kind, None),
        ..Default::default()
    }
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
    fn read_outputs(&mut self, out: xhape_project::ShowOutputs) {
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
        self.drivers = app
            .devices_list_hosts()
            .into_iter()
            .map(|d| d.name)
            .collect();
        let driver = self.prefs.driver.clone();
        if let Some(doc) = app.project_document().map_err(|e| e.to_string())? {
            self.project_name = doc.project.name.clone();
            self.read_outputs(doc.project.output);
        }
        let audio = app.devices_list_audio(driver.as_deref());
        self.default_channels = audio
            .iter()
            .find(|a| a.is_default)
            .map_or(2, |a| a.output_channels);
        self.audio = audio
            .into_iter()
            .map(|d| (d.name, d.output_channels))
            .collect();
        self.midi = app
            .devices_list_midi()
            .unwrap_or_default()
            .into_iter()
            .map(|d| d.name)
            .collect();
        self.set_control(app.control_view());
        self.networks = network::interfaces().unwrap_or_else(|err| {
            log::warn!("the network interfaces cannot be listed: {err}");
            Vec::new()
        });
        self.ndi = xhape_app::ndi::version();
        self.scan_web(app);
        self.inputs.clear();
        for device in app.voice_inputs(driver.clone()).unwrap_or_default() {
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
            "midi" | "feedback" | "osc" | "oscnet" | "tcp" | "port" | "artnet" | "universe" => {
                let mut c = self.control.clone();
                match id {
                    "midi" => {
                        let port = selected(&self.ports);
                        c.midi.enabled = port.is_some();
                        c.midi.port_index = port.as_ref().map_or(0, |p| p.0);
                        c.midi.port_name = port.map(|p| p.1);
                    }
                    "feedback" => c.midi.feedback = on,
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
                    } else if let Some((id, _, index)) = edit {
                        w.set_notice(match id.as_str() {
                            "test-voice" | "list-voices" => Default::default(),
                            "save-key" => word(
                                &w,
                                if index == 1 {
                                    "voice.keySession"
                                } else {
                                    "voice.keySaved"
                                },
                            ),
                            "delete-key" => word(&w, "voice.keyMissing"),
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
        });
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
    let data = Arc::new(Mutex::new(Data::default()));
    let output = w.global::<crate::ProjectOutputs>();
    output.set_available(editor.is_some() || vj.is_some());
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
                if let Some(editor) = editor {
                    editor.draw_outputs(&w);
                }
                let mut state = shared.lock().unwrap();
                if let Ok(Some(doc)) = backend.project_document() {
                    state.read_outputs(doc.project.output);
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
    let rename_data = data.clone();
    let rename_weak = w.as_weak();
    let rename_backend = app.clone();
    output.on_rename(move |name| {
        let Some(w) = rename_weak.upgrade() else {
            return;
        };
        let result = if let Some(cue) = rename_owner.as_ref().and_then(|e| e.upgrade()) {
            cue.rename_project(&name)
        } else if let Some(vj) = rename_vj.as_ref().and_then(|e| e.upgrade()) {
            vj.rename_project(&name)
        } else {
            return;
        };
        let mut state = rename_data.lock().unwrap();
        if let Ok(Some(doc)) = rename_backend.project_document() {
            state.project_name = doc.project.name;
        }
        state.draw(&w);
        w.set_failed(result.is_err());
        w.set_notice(match result {
            Ok(()) => label(&w, "saveProject"),
            Err(err) => crate::errors::told(&w.global::<Words>(), &err).into(),
        });
    });
    let shared = data.clone();
    let weak = w.as_weak();
    let learning = app.clone();
    w.on_navigate(move |page| {
        if let Some(w) = weak.upgrade() {
            learning.control_learn(false);
            w.set_learning(false);
            w.set_page(page);
            if page == PAGES.len() as i32
                && let Some(editor) = editor.as_ref().and_then(|e| e.upgrade())
            {
                editor.draw_outputs(&w);
                w.set_notice(label(&w, "saveProject"));
            } else {
                w.set_notice(Default::default());
            }
            w.invoke_captured();
            w.set_failed(false);
            let mut state = shared.lock().unwrap();
            state.filter.clear();
            state.draw(&w);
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
                state.web_mode = Some(mode);
                if PAGES.get(w.get_page() as usize) == Some(&"web") {
                    state.draw(&w);
                }
            });
        });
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
            let value = if index == -3 {
                let dialog = rfd::FileDialog::new().set_directory(text.as_str());
                let dialog = w
                    .window()
                    .with_winit_window(|native| dialog.clone().set_parent(native))
                    .unwrap_or(dialog);
                #[cfg(target_os = "linux")]
                crate::windowing::set_gtk_picker_open(w.window(), true);
                let folder = dialog.pick_folder();
                #[cfg(target_os = "linux")]
                crate::windowing::set_gtk_picker_open(w.window(), false);
                let Some(folder) = folder else {
                    return;
                };
                folder.to_string_lossy().into_owned()
            } else {
                text.to_string()
            };
            update(
                &w,
                app.clone(),
                shared.clone(),
                Some((id.to_string(), value, index)),
            );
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
        assert_eq!(PAGES[WEB_PAGE as usize], "web");
        state.web = Some(WebView {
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
        for (page, id) in PAGES.iter().enumerate() {
            w.set_page(page as i32);
            state.draw(&w);
            assert!(!w.get_hint().starts_with("prefs."), "{id}");
            assert!(w.get_rows().row_count() > 0);
            for row in w.get_rows().iter() {
                assert!(!row.label.is_empty());
                assert!(!row.label.starts_with("shortcuts."), "{}", row.label);
                assert!(!row.label.starts_with("prefs."), "{}", row.label);
            }
            assert_eq!(w.get_web_url().is_empty(), *id != "web");
            if *id == "web" {
                let phone = w.get_rows().row_data(3).unwrap();
                assert_eq!(phone.current, 2, "operator, of the roles of a CUE show");
                assert!(phone.detail.contains("iOS") && phone.detail.contains("192.168.1.20"));
                assert!(!phone.ban.is_empty());
                assert_eq!(w.get_rows().row_data(4).unwrap().options.row_count(), 0);
            }
            if *id == "audio" {
                assert!(
                    w.get_rows()
                        .iter()
                        .any(|r| r.id == "gain" && r.value == "-6")
                );
            }
            if *id == "control" {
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
            if *id == "video" {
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
            if *id == "network" {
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
            }
            if *id == "sync" {
                assert!(w.get_rows().iter().any(|r| r.id == "ltc.7"));
                assert!(
                    !w.get_rows()
                        .iter()
                        .any(|r| r.id == "mtc.7" || r.id == "ltc.1")
                );
                assert!(w.get_rows().iter().any(|r| r.id == "add.mtc"));
            }
            if *id == "keys" {
                state.filter = "open preferences".into();
                state.draw(&w);
                assert!(w.get_rows().iter().any(|r| r.id == "key.setup"));
            }
        }
    }
}
