//! Where About and Help send people. The pages open in the system browser.

use xhape_app::diagnostics::crash::{Crash, Culprit};

pub const DOCS_URL: &str = "https://xhape.app/docs/";
/// The form of `.github/ISSUE_TEMPLATE/problem.yml`; its fields are filled in by their ids.
const PROBLEM_FORM: &str = "problem.yml";
/// Most characters of the cause of a crash put in an address, which GitHub limits.
const CAUSE: usize = 2000;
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
        "issues" => Some(problem_url(None)),
        "notes" if !version.is_empty() => Some(release_url(version)),
        _ => None,
    }
}

/// The form to report a problem, with what Xhape knows filled in: the version, the system and how it crashed.
pub fn problem_url(crash: Option<&Crash>) -> String {
    let system = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    let mut fields = vec![
        ("template", PROBLEM_FORM.to_owned()),
        ("version", env!("CARGO_PKG_VERSION").to_owned()),
        ("system", system),
    ];
    if let Some(crash) = crash {
        let title = match &crash.culprit {
            Culprit::Driver(part) | Culprit::Ffmpeg(part) => format!("Crash in {part}"),
            Culprit::Xhape | Culprit::Unknown => "Xhape closed unexpectedly".to_owned(),
        };
        fields.push(("title", title));
        fields.push(("cause", crash.text.chars().take(CAUSE).collect()));
    }
    url::Url::parse_with_params(ISSUES_URL, fields)
        .map_or_else(|_| ISSUES_URL.to_owned(), String::from)
}

/// Opens `name` in the browser.
pub fn open(name: &str, version: &str) {
    match address(name, version) {
        Some(url) => browse(&url),
        None => log::warn!("there is no link {name:?}"),
    }
}

/// Opens the form to report `crash` in the browser.
pub fn report(crash: &Crash) {
    browse(&problem_url(Some(crash)));
}

fn browse(url: &str) {
    if let Err(err) = open::that_detached(url) {
        log::warn!("could not open {url}: {err}");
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

    #[test]
    fn a_crash_should_fill_in_fields_that_the_form_has() {
        let form = include_str!("../../../.github/ISSUE_TEMPLATE/problem.yml");
        let crash = Crash {
            culprit: Culprit::Ffmpeg("avcodec-62.dll".into()),
            text: "Xhape 1.2.3\nat avcodec-62.dll+0x10 & more".repeat(200),
        };
        let url = url::Url::parse(&problem_url(Some(&crash))).unwrap();
        for (field, value) in url.query_pairs() {
            match &*field {
                "template" => assert_eq!(value, "problem.yml"),
                "title" => assert_eq!(value, "Crash in avcodec-62.dll"),
                id => assert!(form.contains(&format!("id: {id}\n")), "no field {id}"),
            }
        }
        assert_eq!(url.query_pairs().count(), 5);
        assert!(url.as_str().len() < 8000, "{}", url.as_str().len());
    }
}
