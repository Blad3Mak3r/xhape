//! What a device is, from what its browser says. It is a label for the operator, never a reason to let it in: a browser
//! can say anything.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum System {
    Windows,
    Linux,
    Macos,
    Android,
    Ios,
    Ipados,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    #[default]
    Computer,
    Tablet,
    Phone,
}

/// Reads the `User-Agent`. `touches` is how many fingers the screen takes at once: an iPad says it is a Mac, and no Mac
/// has a touch screen.
pub fn detect(agent: &str, touches: u32) -> (System, Kind) {
    let has = |word: &str| agent.contains(word);
    if has("iPhone") || has("iPod") {
        (System::Ios, Kind::Phone)
    } else if has("iPad") || (has("Macintosh") && touches > 1) {
        (System::Ipados, Kind::Tablet)
    } else if has("Android") {
        let kind = if has("Mobile") {
            Kind::Phone
        } else {
            Kind::Tablet
        };
        (System::Android, kind)
    } else if has("Windows") {
        (System::Windows, Kind::Computer)
    } else if has("Macintosh") {
        (System::Macos, Kind::Computer)
    } else if has("Linux") || has("X11") {
        (System::Linux, Kind::Computer)
    } else {
        (System::Unknown, Kind::Computer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_should_tell_every_system_and_kind() {
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15";
        let cases = [
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) Mobile/15E148",
                5,
                (System::Ios, Kind::Phone),
            ),
            (mac, 5, (System::Ipados, Kind::Tablet)),
            (mac, 0, (System::Macos, Kind::Computer)),
            (
                "Mozilla/5.0 (Linux; Android 10; K) Chrome/140.0.0.0 Mobile Safari/537.36",
                5,
                (System::Android, Kind::Phone),
            ),
            (
                "Mozilla/5.0 (Linux; Android 10; K) Chrome/140.0.0.0 Safari/537.36",
                5,
                (System::Android, Kind::Tablet),
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
                10,
                (System::Windows, Kind::Computer),
            ),
            (
                "Mozilla/5.0 (X11; Linux x86_64; rv:140.0)",
                0,
                (System::Linux, Kind::Computer),
            ),
            ("", 0, (System::Unknown, Kind::Computer)),
        ];
        for (agent, touches, expected) in cases {
            assert_eq!(detect(agent, touches), expected, "{agent}");
        }
    }
}
