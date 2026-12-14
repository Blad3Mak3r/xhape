//! The language of the UI, from the preferences' locale.

use xhape_app::preferences::Locale;

/// Selects the bundled catalogue of `locale`. No locale is English, the source language, as in the
/// web UI. Needs a component to exist already.
pub fn select(locale: Option<Locale>) {
    let language = match locale {
        Some(Locale::Es) => "es",
        Some(Locale::En) | None => "en",
    };
    if let Err(err) = slint::select_bundled_translation(language) {
        log::warn!("the UI language {language} was not selected: {err}");
    }
}
