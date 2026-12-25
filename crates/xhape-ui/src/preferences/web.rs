//! The Web remote page: the switch, the address to open and the devices, each with its role.
use super::*;
use slint::{Image, Rgb8Pixel, SharedPixelBuffer};
use xhape_app::web::{Access, Device, Kind, System, qr};

/// Draws the address and its QR code, or takes them off. The one by name goes first, as it does not change; the other is
/// for a device that does not find names.
pub(super) fn draw_address(w: &Window, web: Option<&WebView>) {
    let by_address = web.and_then(|web| web.url.as_deref()).unwrap_or_default();
    let by_name = web.and_then(|web| web.name_url.as_deref());
    let (url, other) = by_name.map_or((by_address, ""), |name| (name, by_address));
    w.set_web_other_url(other.into());
    if w.get_web_url() == url {
        return;
    }
    w.set_web_qr(url_code(url).unwrap_or_default());
    w.set_web_url(url.into());
}

fn url_code(url: &str) -> Option<Image> {
    let (side, dark) = qr(url).filter(|_| !url.is_empty())?;
    let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(side as u32, side as u32);
    for (pixel, dark) in pixels.make_mut_slice().iter_mut().zip(dark) {
        *pixel = if dark { [0; 3] } else { [255; 3] }.into();
    }
    Some(Image::from_rgb8(pixels))
}

fn role_key(role: Role) -> &'static str {
    match role {
        Role::None => "web.role.none",
        Role::Camera => "web.role.camera",
        Role::Viewer => "web.role.viewer",
        Role::Launcher => "web.role.launcher",
        Role::Operator => "web.role.operator",
    }
}

/// The names of the systems are the same in every language.
fn system(w: &Window, system: System) -> SharedString {
    match system {
        System::Windows => "Windows".into(),
        System::Linux => "Linux".into(),
        System::Macos => "macOS".into(),
        System::Android => "Android".into(),
        System::Ios => "iOS".into(),
        System::Ipados => "iPadOS".into(),
        System::Unknown => label(w, "web.system.unknown"),
    }
}

/// What is known of a device, on one line.
fn about(w: &Window, device: &Device) -> String {
    let kind = label(
        w,
        match device.kind {
            Kind::Computer => "web.kind.computer",
            Kind::Tablet => "web.kind.tablet",
            Kind::Phone => "web.kind.phone",
        },
    );
    let mac = match device.mac {
        Some(mac) if mac.is_private() => format!("MAC {mac} ({})", label(w, "web.private")),
        Some(mac) => format!("MAC {mac}"),
        None => "MAC —".into(),
    };
    let mut parts = vec![
        system(w, device.system).to_string(),
        kind.into(),
        device.ip.to_string(),
        mac,
    ];
    match device.access {
        Access::Pending => {
            let code = w
                .global::<Words>()
                .invoke_label1("prefs.web.code".into(), device.code.as_str().into());
            parts.insert(0, code.into());
        }
        Access::Approved => {
            let here = if device.online > 0 {
                "web.connected"
            } else {
                "web.away"
            };
            parts.insert(0, label(w, here).into());
        }
        Access::Banned => {}
    }
    parts.join(" · ")
}

pub(super) fn rows(data: &Data, w: &Window, rows: &mut Vec<PreferenceRow>) {
    let t = |key: &str| label(w, key);
    let prefs = data
        .web
        .as_ref()
        .map(|web| web.prefs.clone())
        .unwrap_or_default();
    let state = data.web.as_ref().map(|web| &web.state);
    let mut on = toggle("web", t("web.on"), prefs.enabled);
    on.fault = matches!(state, Some(LinkState::Missing | LinkState::Error(_)));
    on.detail = t(match state {
        Some(LinkState::Missing) => "web.gone",
        Some(LinkState::Error(_)) => "web.failed",
        _ => "web.onHelp",
    });
    rows.push(on);
    rows.push(PreferenceRow {
        id: "web.port".into(),
        short: true,
        label: t("web.port"),
        value: prefs.port.to_string().into(),
        ..Default::default()
    });
    let networks = data.web.as_ref().map_or(&[][..], |web| &web.interfaces);
    let place = |i: &NetworkInterface| format!("{} · {}", i.name, i.address);
    let mut items = vec![t("web.all")];
    items.extend(networks.iter().map(|i| place(i).into()));
    let chosen = prefs.interface.as_ref();
    rows.push(select(
        "web.network",
        t("web.network"),
        items,
        chosen.map_or(Some(0), |c| network::position(c, networks).map(|i| i + 1)),
        chosen.map(place).unwrap_or_default().into(),
    ));

    let mode = data.mode.unwrap_or(Mode::Cue);
    let roles = mode.roles();
    let mut group = None;
    for device in data.web.iter().flat_map(|web| &web.devices) {
        let id = format!("web.device.{}", device.id);
        let names = |roles: &[Role]| roles.iter().map(|role| t(role_key(*role))).collect();
        let mut row = match device.access {
            Access::Pending => PreferenceRow {
                command: t("web.refuse"),
                ban: t("web.ban"),
                ..select(
                    &id,
                    Default::default(),
                    names(&roles[1..]),
                    None,
                    t("web.letIn"),
                )
            },
            Access::Approved => PreferenceRow {
                command: t("web.logOut"),
                ban: t("web.ban"),
                ..select(
                    &id,
                    Default::default(),
                    names(roles),
                    roles.iter().position(|role| *role == device.role(mode)),
                    Default::default(),
                )
            },
            Access::Banned => PreferenceRow {
                id: id.into(),
                command: t("web.unban"),
                ..Default::default()
            },
        };
        row.label = device.name.as_str().into();
        row.detail = about(w, device).into();
        if group != Some(device.access) {
            group = Some(device.access);
            row.group = t(match device.access {
                Access::Pending => "web.waiting",
                Access::Approved => "web.devices",
                Access::Banned => "web.banned",
            });
        }
        rows.push(row);
    }
    if group.is_some() {
        // Which roles these are, where they are first given.
        let note = t(match mode {
            Mode::Cue => "web.rolesCue",
            Mode::Vj => "web.rolesVj",
        });
        let first = rows.iter_mut().find(|row| !row.group.is_empty());
        if let Some(row) = first.filter(|row| row.options.row_count() > 0) {
            row.detail = format!("{}\n{note}", row.detail).into();
        }
    }
}

/// Does what was picked, typed or pressed in the row `id`.
pub(super) fn apply(
    data: &Data,
    app: &Arc<App>,
    id: &str,
    text: &str,
    index: i32,
) -> Result<(), String> {
    let web = data.web.as_ref().ok_or("prefs.invalid")?;
    let mut prefs = web.prefs.clone();
    match id {
        "web" => prefs.enabled = index == 1,
        "web.port" => prefs.port = text.trim().parse().map_err(|_| "prefs.web.portInvalid")?,
        "web.network" => {
            prefs.interface = match index {
                0 => None,
                _ => Some(
                    web.interfaces
                        .get((index - 1) as usize)
                        .cloned()
                        .ok_or("prefs.invalid")?,
                ),
            }
        }
        _ => {
            let id = id.strip_prefix("web.device.").ok_or("prefs.invalid")?;
            let device = web.devices.iter().find(|device| device.id == id);
            let waits = device.ok_or("prefs.invalid")?.access == Access::Pending;
            match index {
                -4 => app.web_ban(id),
                -1 => app.web_forget(id),
                _ => {
                    let roles = data.mode.unwrap_or(Mode::Cue).roles();
                    // "No access" is not offered to one that waits.
                    let at = index as usize + usize::from(waits);
                    let role = *roles.get(at).ok_or("prefs.invalid")?;
                    if waits {
                        app.web_approve(id, role);
                    } else {
                        app.web_role(id, role);
                    }
                }
            }
            return Ok(());
        }
    }
    app.web_set(prefs)
}
