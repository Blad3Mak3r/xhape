//! The font family of the brand mark. The app's own typeface, Xhape Display, is bundled by `ui/app.slint` and set in
//! `Theme.font-ui` and `Theme.font-measure`. The logo keeps the lettering it had: the CSS names a stack
//! (`--font-ui`); Slint takes one family name, so the first family of it the machine has is chosen once at
//! start-up for `Theme.font-brand`. The generic ones (`system-ui`) cannot be named and are left to Slint's
//! `sans-serif`.

use std::sync::OnceLock;

/// `--font-ui` without its generic families.
const UI: &[&str] = &["Segoe UI", "Roboto", "Helvetica Neue", "Arial"];

/// The first of `stack` that `has`, or `fallback`.
fn pick(stack: &[&str], has: impl Fn(&str) -> bool, fallback: &str) -> String {
    stack
        .iter()
        .copied()
        .find(|name| has(name))
        .unwrap_or(fallback)
        .to_owned()
}

/// The system UI family of this machine, looked up once.
pub fn fonts() -> &'static str {
    static FONT: OnceLock<String> = OnceLock::new();
    FONT.get_or_init(|| {
        let families: Vec<String> = xhape_text::families().into_iter().map(|f| f.name).collect();
        pick(
            UI,
            |name| families.iter().any(|family| family == name),
            "sans-serif",
        )
    })
}

/// Gives a window the brand family of this machine. Each window has its own `Theme`, so each needs it.
#[macro_export]
macro_rules! apply_theme {
    ($window:expr) => {{
        $window
            .global::<$crate::Theme>()
            .set_font_brand($crate::theme::fonts().into());
    }};
}

#[cfg(test)]
mod tests {
    use super::pick;

    #[test]
    fn pick_should_take_the_first_family_the_machine_has() {
        let has = |name: &str| name == "Roboto" || name == "Arial";
        assert_eq!(pick(super::UI, has, "sans-serif"), "Roboto");
        assert_eq!(pick(super::UI, |_| false, "sans-serif"), "sans-serif");
    }

    #[test]
    fn the_brand_mark_should_not_use_xhape_display() {
        let brand = include_str!("../ui/brand.slint");
        assert!(brand.contains("font-family: Theme.font-brand;"));
        assert!(!brand.contains("Xhape Display") && !brand.contains("Theme.font-ui"));
        assert!(!super::UI.contains(&"Xhape Display"));
        assert_ne!(super::fonts(), "Xhape Display");
    }
}
