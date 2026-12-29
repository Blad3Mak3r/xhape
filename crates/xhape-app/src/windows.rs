//! Which window comes next. The platform creates and closes the windows; what decides which one,
//! and what the editor opens with, is here: the file the system asked Xhape to open, the recovery
//! records, and the route (with its query) of the editor.

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use xhape_project::ProjectMode;

use crate::App;
use crate::session::ProjectRevision;
use crate::voice::VoiceTransition;

/// The project file the OS asked Xhape to open, kept until the launcher is done.
#[derive(Default)]
pub struct PendingOpen(Mutex<Option<PathBuf>>);

impl PendingOpen {
    /// Reads the file from the command line, where Linux and Windows pass it.
    pub fn set_from_args(&self, args: impl IntoIterator<Item = OsString>) {
        if let Some(path) = project_arg(args) {
            self.set(path);
        }
    }

    /// macOS hands the file over in an event instead of the command line.
    pub fn set(&self, path: PathBuf) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(path);
    }

    /// Forgets the file, once a window has opened it.
    pub fn take(&self) -> Option<PathBuf> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The window that replaces the launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterLauncher {
    Welcome,
    /// The editor, at this route.
    Editor(String),
}

/// A recovery record's original project being opened. The claim on the record is held until this
/// is dropped; [`App::window_original_opened`] consumes it once the editor is up.
pub struct OriginalOpening {
    /// The route of the editor.
    pub url: String,
    original: PathBuf,
    id: String,
    _lease: File,
}

/// The first argument that is an existing `.xhape` file.
fn project_arg(args: impl IntoIterator<Item = OsString>) -> Option<PathBuf> {
    args.into_iter()
        .map(PathBuf::from)
        .find(|path| xhape_project::is_project_path(path) && path.is_file())
}

/// Percent-encodes everything but unreserved characters, for a path in a query string.
fn encode_component(path: &Path) -> String {
    use std::fmt::Write;

    path.to_string_lossy()
        .bytes()
        .fold(String::new(), |mut out, byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                out.push(char::from(byte));
            } else {
                let _ = write!(out, "%{byte:02X}");
            }
            out
        })
}

/// A template id is a file name the backend made (letters, digits, dashes), so it needs no escaping.
fn is_template_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn editor_url(path: Option<&Path>, mode: ProjectMode, template: Option<&str>) -> String {
    let route = match mode {
        ProjectMode::Timeline => "/cue",
        ProjectMode::Vj => "/vj",
    };
    if let Some(path) = path {
        return format!("{route}?open={}", encode_component(path));
    }
    match template.filter(|id| mode == ProjectMode::Vj && is_template_id(id)) {
        Some(id) => format!("{route}?template={id}"),
        None => route.to_owned(),
    }
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
}

/// The kind of show in `path`. The normal project open still reports an unreadable or malformed
/// file to the editor.
fn opening_mode(path: &Path) -> ProjectMode {
    xhape_project::read_meta(path).map_or(ProjectMode::default(), |meta| meta.mode)
}

impl App {
    /// The file the system asked Xhape to open.
    pub fn pending_open(&self) -> &PendingOpen {
        &self.pending_open
    }

    /// Whether the open project is a VJ show, the only one the graph editor and the advanced
    /// output belong to.
    pub fn project_is_vj(&self) -> bool {
        self.session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_vj()
    }

    fn session_editor_url(&self) -> String {
        let mode = if self.project_is_vj() {
            ProjectMode::Vj
        } else {
            ProjectMode::Timeline
        };
        editor_url(None, mode, None)
    }

    /// The window that replaces the launcher: the welcome window, or straight the editor when the
    /// OS asked Xhape to open a file and neither a recovery nor a crash to tell of is waiting.
    pub fn window_after_launcher(&self) -> Result<AfterLauncher, String> {
        let recoveries = xhape_project::recovery::list(self.recovery_dir());
        // Even an unreadable record is offered for discard. Failure to read the directory is nonfatal.
        if recoveries.is_ok_and(|entries| !entries.is_empty()) {
            return Ok(AfterLauncher::Welcome);
        }
        Ok(match self.launch_target() {
            Some((path, _)) => {
                let url = editor_url(Some(&path), opening_mode(&path), None);
                self.pending_open().set(path);
                AfterLauncher::Editor(url)
            }
            None => AfterLauncher::Welcome,
        })
    }

    /// The project Xhape opens by itself at launch and its name: the file the system asked for, or
    /// else the project used last when the preference is on. `None` when recovery records are
    /// waiting (the welcome window offers them), when the last session was interrupted (it says so, and what was open may
    /// be what failed) or nothing readable is there.
    pub fn launch_target(&self) -> Option<(PathBuf, String)> {
        if crate::diagnostics::crash::last().is_some() {
            return None;
        }
        let recoveries = xhape_project::recovery::list(self.recovery_dir());
        if recoveries.is_ok_and(|entries| !entries.is_empty()) {
            return None;
        }
        if let Some(path) = self.pending_open().path() {
            let name =
                xhape_project::read_meta(&path).map_or_else(|_| file_stem(&path), |m| m.name);
            return Some((path, name));
        }
        let wanted = self
            .preferences_get()
            .map_or(true, |prefs| prefs.reopen_last.unwrap_or(true));
        if !wanted {
            return None;
        }
        self.recents_list()
            .into_iter()
            .next()
            .and_then(|show| show.meta.map(|meta| (show.path, meta.name)))
    }

    /// Readies the open of the editor, which opens `path` (or the pending file when `use_pending`)
    /// or starts a new show of the kind `mode`, or from the VJ template `template`. Answers the
    /// route of the editor.
    pub fn window_editor_open(
        &self,
        path: Option<PathBuf>,
        use_pending: bool,
        mode: Option<ProjectMode>,
        template: Option<&str>,
    ) -> Result<String, String> {
        // Only a reload of the same editor may restore its document. A new window must honor `path`.
        self.project_close().map_err(|err| err.to_string())?;
        let path = if use_pending {
            self.pending_open().path()
        } else {
            path
        };
        let mode = match &path {
            Some(path) => opening_mode(path),
            None => mode.unwrap_or_default(),
        };
        Ok(editor_url(path.as_deref(), mode, template))
    }

    /// Checks that the editor can be left, and holds the voice transition the caller keeps until
    /// the editor is closed. Leaving the editor closes the project: a locked show stays where it is.
    pub fn window_editor_closing(&self) -> Result<VoiceTransition<'_>, String> {
        self.session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ensure_editable()
            .map_err(|e| match e {
                // The code of a locked show is a message key the window translates.
                xhape_project::ProjectError::Invalid(code) => code,
                other => other.to_string(),
            })?;
        self.voice_transition().map_err(|e| e.to_string())
    }

    /// Closes the project once the window that replaces the editor is up.
    pub fn window_editor_closed(&self) -> Result<(), String> {
        self.window_editor_closed_at(None)
    }

    pub fn window_editor_closed_at(
        &self,
        expected: Option<&ProjectRevision>,
    ) -> Result<(), String> {
        self.close_project_session(expected)
            .map_err(|err| err.to_string())
    }

    /// Restores a recovery record into the session. Answers the route of the editor; when the
    /// editor cannot be opened, call [`Self::recovery_abandon`].
    pub fn window_restore_recovery(&self, id: String) -> Result<String, String> {
        self.recovery_restore(id).map_err(|err| err.to_string())?;
        self.settle_fades();
        Ok(self.session_editor_url())
    }

    /// Opens the project a recovery record was made from, leaving the record for
    /// [`Self::window_original_opened`].
    pub fn window_open_original(&self, id: String) -> Result<OriginalOpening, String> {
        let dir = self.recovery_dir();
        let lease = xhape_project::recovery::claim(dir, &id).map_err(|err| err.to_string())?;
        let original = xhape_project::recovery::read(dir, &id)
            .map_err(|err| err.to_string())?
            .document
            .path
            .ok_or_else(|| {
                xhape_project::ProjectError::Invalid("the project has never been saved".into())
                    .to_string()
            })?;
        let path = original.clone();
        self.recovery_transition(move |s| s.open(&path))
            .map_err(|err| err.to_string())?;
        self.settle_fades();
        self.video_extract_embedded();
        Ok(OriginalOpening {
            url: self.session_editor_url(),
            original,
            id,
            _lease: lease,
        })
    }

    /// The editor is up on the original project: remembers it and drops the record.
    pub fn window_original_opened(&self, opening: OriginalOpening) -> Result<(), String> {
        self.recents_remember(&opening.original);
        xhape_project::recovery::remove(self.recovery_dir(), &opening.id)
            .map_err(|err| err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_arg_should_pick_an_existing_project() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder.xhape");
        std::fs::create_dir(&folder).unwrap();
        for name in ["Show.xhape", "Show.XHAPE"] {
            let show = dir.path().join(name);
            std::fs::write(&show, b"").unwrap();
            let args = [
                "--flag",
                "notes.txt",
                "missing.xhape",
                folder.to_str().unwrap(),
                show.to_str().unwrap(),
            ]
            .map(OsString::from);

            assert_eq!(project_arg(args), Some(show));
        }
    }

    #[test]
    fn encode_component_should_escape_what_a_query_string_cannot_carry() {
        let path = Path::new("/home/ana/My Show & Co/día #1.xhape");

        assert_eq!(
            encode_component(path),
            "%2Fhome%2Fana%2FMy%20Show%20%26%20Co%2Fd%C3%ADa%20%231.xhape"
        );
    }

    #[test]
    fn editor_url_carries_project_intent_through_the_mode_route() {
        assert_eq!(editor_url(None, ProjectMode::Timeline, None), "/cue");
        assert_eq!(
            editor_url(None, ProjectMode::Vj, Some("vj-template")),
            "/vj?template=vj-template"
        );
        assert_eq!(
            editor_url(Some(Path::new("my & show.xhape")), ProjectMode::Vj, None),
            "/vj?open=my%20%26%20show.xhape"
        );
    }

    #[test]
    fn pending_open_should_hold_the_file_until_taken() {
        let dir = tempfile::tempdir().unwrap();
        let show = dir.path().join("Show.xhape");
        std::fs::write(&show, b"").unwrap();
        let pending = PendingOpen::default();

        pending.set_from_args([OsString::from("--flag"), show.clone().into()]);

        assert_eq!(pending.path(), Some(show.clone()));
        assert_eq!(pending.take(), Some(show));
        assert_eq!(pending.path(), None);
    }

    #[test]
    fn launch_target_should_reopen_the_last_project_unless_the_preference_is_off() {
        use crate::preferences::Change;
        use xhape_project::FrameRate;

        let dir = tempfile::tempdir().unwrap();
        let app = App::new(crate::Paths {
            data: dir.path().to_path_buf(),
            logs: dir.path().to_path_buf(),
            cache: dir.path().to_path_buf(),
        });
        assert_eq!(app.launch_target(), None);
        let project = app
            .project_new("Tour".into(), FrameRate::Fps25, None)
            .unwrap()
            .project;
        let path = dir.path().join("tour.xhape");
        app.project_save(project, path.clone()).unwrap();

        assert_eq!(app.launch_target(), Some((path, "Tour".to_owned())));

        app.preferences_change(Change::ReopenLast { on: false })
            .unwrap();
        assert_eq!(app.launch_target(), None);
    }
}
