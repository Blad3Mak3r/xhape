//! Exercise the file operations used by both native editors without opening a device.
use std::{fs, path::Path};
use xhape_app::{
    App, Paths,
    export::{LtcOptions, SheetScope},
    preferences::Change,
    timeline_view::edit::Request,
    video::snapshot,
};
use xhape_engine::cue_sheet::SheetLabels;
use xhape_project::{FrameRate, ProjectMode};

fn app(root: &Path) -> App {
    App::new(Paths {
        data: root.join("data"),
        logs: root.join("logs"),
        cache: root.join("cache"),
    })
}

#[test]
fn the_active_timeline_drives_wav_and_sheet_exports() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    let project = app
        .project_new("Show".into(), FrameRate::Fps25, None)
        .unwrap()
        .project;
    let add_note = |project, name: &str, at| {
        app.timeline_edit(
            project,
            Request::AddNote {
                track: None,
                at,
                track_name: name.into(),
            },
        )
        .unwrap()
        .project
    };
    let project = add_note(project, "Opening", 100);
    let project = app.timeline_add(project, "Encore").unwrap().project;
    let project = add_note(project, "Lights & sound", 25);

    let wav = dir.path().join("encore.wav");
    let options = LtcOptions::from_selection(0, 0, "2").unwrap();
    let frames = app
        .ltc_export(&project, &wav, Some(options), |_| {})
        .unwrap();
    assert_eq!(frames, 25);
    let bytes = fs::read(wav).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[24..28], &44_100u32.to_le_bytes());
    assert_eq!(&bytes[34..36], &16u16.to_le_bytes());
    assert_eq!(bytes.len(), 44 + 3 * 44_100 * 2);

    let labels = SheetLabels::default();
    let csv = dir.path().join("encore.csv");
    app.cue_sheet_export(&project, SheetScope::Active, &labels, &csv)
        .unwrap();
    let active = fs::read_to_string(csv).unwrap();
    assert!(active.contains("Lights & sound"));
    assert!(!active.contains("Opening"));

    let html = dir.path().join("show.HTML");
    app.cue_sheet_export(&project, SheetScope::All, &labels, &html)
        .unwrap();
    let all = fs::read_to_string(html).unwrap();
    assert!(all.contains("Opening") && all.contains("Lights &amp; sound"));
}

#[test]
fn capture_folders_survive_restart_and_reset_independently() {
    let root = tempfile::tempdir().unwrap();
    let shots = root.path().join("My shots");
    let recordings = root.path().join("My recordings");
    {
        let app = app(root.path());
        app.preferences_change(Change::RecordingsDir {
            dir: Some(recordings.display().to_string()),
        })
        .unwrap();
        app.preferences_change(Change::SnapshotDir {
            dir: Some(shots.display().to_string()),
        })
        .unwrap();
    }
    let app = app(root.path());
    let saved = app.preferences_get().unwrap();
    assert_eq!(saved.recordings_folder(app.paths()), recordings);
    assert_eq!(saved.snapshot_folder(app.paths()), shots);
    let reset = app
        .preferences_change(Change::RecordingsDir { dir: None })
        .unwrap();
    assert!(reset.recordings_dir.is_none());
    assert_eq!(reset.snapshot_folder(app.paths()), shots);
    let reset = app
        .preferences_change(Change::SnapshotDir {
            dir: Some(" ".into()),
        })
        .unwrap();
    assert!(reset.snapshot_dir.is_none());
}

#[test]
fn a_moved_snapshot_can_be_found_collected_and_reopened_without_the_original() {
    let root = tempfile::tempdir().unwrap();
    let app = app(root.path());
    let project = app
        .project_new("Show".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
        .unwrap()
        .project;
    let shot = snapshot::save(
        &root.path().join("shots"),
        "take",
        &[255; 16 * 16 * 4],
        16,
        16,
    )
    .unwrap();
    // A save prunes unused media unless it is a favorite. Use the snapshot in a VJ clip.
    let layer = project.vj.layers[0].id.clone();
    let project = app
        .project_import_vj_video(project, &shot, &layer, None)
        .unwrap()
        .project;
    let path = root.path().join("show.xhape");
    let project = app.project_save(project, path.clone()).unwrap();
    let media = app.media_list(&project);
    assert_eq!((media.items.len(), media.missing), (1, 0));
    assert_eq!(media.items[0].uses, 1);
    let moved = root.path().join("moved");
    fs::create_dir(&moved).unwrap();
    let image = moved.join(shot.file_name().unwrap());
    fs::rename(shot, &image).unwrap();
    assert_eq!(app.media_list(&project).missing, 1);
    let found = app.media_search_folder(project, &moved).unwrap();
    assert_eq!((found.found, found.missing), (1, 0));
    let collected = app.media_collect(found.state.project).unwrap();
    assert_eq!((collected.copied, collected.skipped), (1, 0));
    app.project_save(collected.state.project, path.clone())
        .unwrap();
    app.project_close().unwrap();
    let original = fs::read(&image).unwrap();
    fs::remove_file(image).unwrap();
    let reopened = app.project_open(path).unwrap();
    let media = app.media_list(&reopened.project);
    assert_eq!((media.items.len(), media.missing), (1, 0));
    assert_eq!(
        fs::read(media.items[0].path.as_ref().unwrap()).unwrap(),
        original
    );
}
