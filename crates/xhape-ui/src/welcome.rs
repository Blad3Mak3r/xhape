//! What the welcome window lists, from what `xhape_app` answers: the rows of its models.

use slint::{ModelRc, SharedString, VecModel};
use xhape_app::diagnostics::crash::{Crash, Culprit};
use xhape_app::recents::RecentShow;
use xhape_project::vj_presets::TemplateInfo;
use xhape_project::{FrameRate, ProjectMode, recovery::Summary};

use crate::{CrashKind, RecentRow, RecoveryRow, TemplateRow, WelcomeWindow};

/// Tells of the session that was interrupted, and what failed.
pub fn set_crash(window: &WelcomeWindow, crash: &Crash) {
    let (kind, part) = match &crash.culprit {
        Culprit::Driver(part) => (CrashKind::Driver, part.as_str()),
        Culprit::Ffmpeg(part) => (CrashKind::Ffmpeg, part.as_str()),
        Culprit::Xhape => (CrashKind::Xhape, ""),
        Culprit::Unknown => (CrashKind::Unknown, ""),
    };
    window.set_crash_kind(kind);
    window.set_crash_part(part.into());
}

/// Up to three initials from the whitespace- and camelCase-delimited words of a show's name.
pub fn initials(name: &str) -> String {
    let mut words: Vec<char> = Vec::new();
    let mut previous: Option<char> = None;
    let mut start = true;
    for c in name.trim().chars() {
        if c.is_whitespace() {
            start = true;
        } else {
            let camel = previous.is_some_and(|p| p.is_lowercase()) && c.is_uppercase();
            if start || camel {
                words.push(c);
            }
            start = false;
        }
        previous = Some(c);
    }
    words
        .into_iter()
        .take(3)
        .flat_map(char::to_uppercase)
        .collect()
}

/// How long ago `opened_at` was, as the unit the row words (0 now, 1 minutes, 2 hours, 3 days) and its count.
pub fn age(opened_at: u64, now: u64) -> (i32, i32) {
    let seconds = now.saturating_sub(opened_at);
    let count = |size: u64| i32::try_from(seconds / size).unwrap_or(i32::MAX);
    match seconds {
        86_400.. => (3, count(86_400)),
        3_600.. => (2, count(3_600)),
        60.. => (1, count(60)),
        _ => (0, 0),
    }
}

fn rate_index(rate: FrameRate) -> i32 {
    match rate {
        FrameRate::Fps24 => 0,
        FrameRate::Fps25 => 1,
        FrameRate::Fps2997Drop => 2,
        FrameRate::Fps30 => 3,
    }
}

fn count(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// The row of a recent show.
pub fn recent_row(show: &RecentShow, now: u64) -> RecentRow {
    let path = show.path.display().to_string();
    let file = show
        .path
        .file_name()
        .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
    let name = show.meta.as_ref().map_or(file, |meta| meta.name.clone());
    let (age_unit, age) = age(show.opened_at, now);
    let mut row = RecentRow {
        path: path.into(),
        initials: initials(&name).into(),
        name: name.into(),
        vj: false,
        state: match (&show.meta, show.exists) {
            (Some(_), _) => 0,
            (None, true) => 1,
            (None, false) => 2,
        },
        rate: 0,
        tracks: 0,
        layers: 0,
        decks: 0,
        clips: 0,
        age_unit,
        age,
    };
    if let Some(meta) = &show.meta {
        row.vj = meta.mode == ProjectMode::Vj;
        row.rate = rate_index(meta.frame_rate);
        row.tracks = count(meta.track_count);
        row.layers = count(meta.layer_count);
        row.decks = count(meta.deck_count);
        row.clips = count(meta.clip_count);
    }
    row
}

pub fn recent_model(shows: &[RecentShow], now: u64) -> ModelRc<RecentRow> {
    ModelRc::new(VecModel::from_iter(
        shows.iter().map(|show| recent_row(show, now)),
    ))
}

/// The row of a recovery copy: the day and minute it was saved, as the record words it.
pub fn recovery_row(summary: &Summary) -> RecoveryRow {
    RecoveryRow {
        id: summary.id.clone().into(),
        name: summary.name.clone().unwrap_or_default().into(),
        path: summary
            .path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default()
            .into(),
        saved_at: summary
            .saved_at
            .as_deref()
            .map(|at| at.get(..16).unwrap_or(at).replace('T', " "))
            .unwrap_or_default()
            .into(),
        readable: summary.readable,
    }
}

pub fn recovery_model(summaries: &[Summary]) -> ModelRc<RecoveryRow> {
    ModelRc::new(VecModel::from_iter(summaries.iter().map(recovery_row)))
}

pub fn template_model(templates: &[TemplateInfo]) -> ModelRc<TemplateRow> {
    ModelRc::new(VecModel::from_iter(templates.iter().map(|template| {
        TemplateRow {
            id: SharedString::from(&template.id),
            name: SharedString::from(&template.name),
            layers: count(template.layers),
            columns: count(template.columns),
        }
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_should_take_the_first_letters_of_up_to_three_words() {
        assert_eq!(initials("Opening night"), "ON");
        assert_eq!(initials("  summer tour 2026 final "), "ST2");
        assert_eq!(initials("OpeningNight"), "ON");
        assert_eq!(initials("ABC"), "A");
        assert_eq!(initials(""), "");
    }

    #[test]
    fn age_should_use_the_largest_whole_unit() {
        assert_eq!(age(1_000, 1_030), (0, 0));
        assert_eq!(age(1_000, 1_000 + 61), (1, 1));
        assert_eq!(age(1_000, 1_000 + 2 * 3_600 + 5), (2, 2));
        assert_eq!(age(1_000, 1_000 + 3 * 86_400), (3, 3));
        // A clock set back is "now", not a negative age.
        assert_eq!(age(2_000, 1_000), (0, 0));
    }
}
