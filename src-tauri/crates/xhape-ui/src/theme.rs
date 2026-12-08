//! The font families of `Theme`. The CSS names stacks (`--font-ui`, `--font-measure`); Slint takes
//! one family name, so the first family of each stack the machine has is chosen once at start-up. The
//! generic ones (`system-ui`, `ui-monospace`) cannot be named, so they are left to the fallback:
//! Slint's `sans-serif` and `monospace`. No font is bundled; one of the stack is on every OS.

use std::sync::OnceLock;

/// `--font-ui` without its generic families.
const UI: &[&str] = &["Segoe UI", "Roboto", "Helvetica Neue", "Arial"];
/// `--font-measure` without its generic families.
const MEASURE: &[&str] = &[
    "SF Mono",
    "Cascadia Mono",
    "Roboto Mono",
    "Menlo",
    "Consolas",
];

/// The first of `stack` that `has`, or `fallback`.
fn pick(stack: &[&str], has: impl Fn(&str) -> bool, fallback: &str) -> String {
    stack
        .iter()
        .copied()
        .find(|name| has(name))
        .unwrap_or(fallback)
        .to_owned()
}

/// The UI and measure families of this machine, looked up once.
pub fn fonts() -> &'static (String, String) {
    static FONTS: OnceLock<(String, String)> = OnceLock::new();
    FONTS.get_or_init(|| {
        let families: Vec<String> = xhape_text::families().into_iter().map(|f| f.name).collect();
        let has = |name: &str| families.iter().any(|family| family == name);
        (pick(UI, has, "sans-serif"), pick(MEASURE, has, "monospace"))
    })
}

/// Gives a window the fonts of this machine. Each window has its own `Theme`, so each needs it.
#[macro_export]
macro_rules! apply_theme {
    ($window:expr) => {{
        let (ui, measure) = $crate::theme::fonts();
        let theme = $window.global::<$crate::Theme>();
        theme.set_font_ui(ui.into());
        theme.set_font_measure(measure.into());
    }};
}

#[cfg(test)]
mod tests {
    use super::pick;

    #[test]
    fn pick_should_take_the_first_family_the_machine_has() {
        let has = |name: &str| name == "Roboto" || name == "Arial";
        assert_eq!(pick(super::UI, has, "sans-serif"), "Roboto");
        assert_eq!(pick(super::MEASURE, has, "monospace"), "monospace");
    }
}
