//! Whether the desktop asks for less motion, on Linux. The UI toolkit asks Windows by itself.

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

/// Where a desktop keeps it: the setting of all of them, GNOME's switch (also that of the desktops with its settings) and
/// KDE's animation speed.
const SETTINGS: [(&str, &str); 3] = [
    ("org.freedesktop.appearance", "reduced-motion"),
    ("org.gnome.desktop.interface", "enable-animations"),
    ("org.kde.kdeglobals.KDE", "AnimationDurationFactor"),
];

/// Calls `tell` with what the desktop asks for, now and after each change, on a thread of its own. A desktop without the
/// settings portal asks for nothing.
pub fn watch(tell: impl Fn(bool) + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("xhape-motion".into())
        .spawn(move || {
            if let Err(err) = follow(tell) {
                log::info!("reduced motion: the desktop does not say: {err}");
            }
        });
    if let Err(err) = spawned {
        log::warn!("reduced motion: {err}");
    }
}

fn follow(tell: impl Fn(bool)) -> zbus::Result<()> {
    let bus = Connection::session()?;
    let portal = Proxy::new(
        &bus,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )?;
    // Before the first reading, so that no change is lost in between.
    let changes = portal.receive_signal("SettingChanged")?;
    let mut last = read(&portal);
    if last {
        log::info!("reduced motion: the desktop asks for it");
    }
    tell(last);
    for change in changes {
        let body = change.body();
        let Ok((space, key, _)) = body.deserialize::<(&str, &str, Value)>() else {
            continue;
        };
        if !SETTINGS.contains(&(space, key)) {
            continue;
        }
        let now = read(&portal);
        if now != last {
            last = now;
            tell(now);
        }
    }
    Ok(())
}

fn read(portal: &Proxy) -> bool {
    SETTINGS.iter().any(|setting| {
        // `Read` and not `ReadOne`, which the portals of older systems lack.
        portal
            .call::<_, _, OwnedValue>("Read", setting)
            .is_ok_and(|value| asks_for_less(&value))
    })
}

/// Whether a value of [`SETTINGS`] asks for less motion; the type tells which one it is.
fn asks_for_less(value: &Value) -> bool {
    match value {
        Value::Value(inner) => asks_for_less(inner),
        Value::U32(reduced) => *reduced == 1,
        Value::Bool(animations) => !animations,
        Value::Str(factor) => factor.trim().parse() == Ok(0.0),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_desktop_asks_for_less_motion_in_its_own_way() {
        for (value, less) in [
            (Value::U32(1), true),
            (Value::U32(0), false),
            (Value::Bool(false), true),
            (Value::Bool(true), false),
            (Value::from("0"), true),
            (Value::from("0.5"), false),
            (Value::from(""), false),
        ] {
            assert_eq!(asks_for_less(&value), less, "{value:?}");
            let wrapped = Value::Value(Box::new(value));
            assert_eq!(asks_for_less(&wrapped), less, "{wrapped:?}");
        }
    }
}
