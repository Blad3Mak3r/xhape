//! Where About and Help send people. The pages open in the system browser.

pub const DOCS_URL: &str = "https://xhape.app/docs/";
pub const PRIVACY_URL: &str = "https://xhape.app/privacy";
pub const REPO_URL: &str = "https://github.com/Blad3Mak3r/xhape";
pub const ISSUES_URL: &str = "https://github.com/Blad3Mak3r/xhape/issues/new";

/// NDI asks to be linked to wherever it is used.
pub const NDI_URL: &str = "https://ndi.video/";

/// The GitHub Release of a version, whose notes say what it changes.
pub fn release_url(version: &str) -> String {
    format!("{REPO_URL}/releases/tag/v{version}")
}

/// The address of the link `name` of the About window; `version` is the release an update found.
pub fn address(name: &str, version: &str) -> Option<String> {
    match name {
        "docs" => Some(DOCS_URL.into()),
        "privacy" => Some(PRIVACY_URL.into()),
        "repo" => Some(REPO_URL.into()),
        "ndi" => Some(NDI_URL.into()),
        "ndi-runtime" => Some(xhape_app::ndi::RUNTIME_URL.into()),
        "issues" => Some(ISSUES_URL.into()),
        "notes" if !version.is_empty() => Some(release_url(version)),
        _ => None,
    }
}

/// Opens `name` in the browser.
pub fn open(name: &str, version: &str) {
    match address(name, version) {
        Some(url) => {
            if let Err(err) = open::that_detached(&url) {
                log::warn!("could not open {url}: {err}");
            }
        }
        None => log::warn!("there is no link {name:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_should_link_to_its_notes() {
        assert_eq!(
            address("notes", "1.2.3").as_deref(),
            Some("https://github.com/Blad3Mak3r/xhape/releases/tag/v1.2.3")
        );
        assert_eq!(address("notes", ""), None);
        assert_eq!(address("nothing", ""), None);
    }
}
