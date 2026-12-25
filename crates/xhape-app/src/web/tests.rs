use serde_json::Value;
use xhape_engine::cues::CueKind;
use xhape_project::VjOp;
use xhape_web::{CameraOffer, CameraRefused, Show};

use super::*;
use crate::testing::{drop_video, edit, project, vj_app};

fn part(scene: &xhape_web::Scene, name: &str) -> Value {
    let (_, json) = scene.parts.iter().find(|(key, _)| *key == name).unwrap();
    serde_json::from_str(json).unwrap()
}

#[test]
fn the_grid_should_follow_the_show_and_what_plays() {
    let (_dir, app) = vj_app();
    let clip = drop_video(&app, "tone.mp4");
    let show = scene::AppShow::new(&app);
    let scene = show.scene();
    assert_eq!(scene.mode, Some(Mode::Vj));
    let grid = part(&scene, "grid");
    let bottom = grid["rows"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(bottom["number"], 1);
    let cells = bottom["clips"].as_array().unwrap();
    assert!(cells.iter().any(|cell| cell["id"] == clip.as_str()));
    assert_eq!(part(&scene, "air")["playing"], serde_json::json!([]));

    let layer = project(&app).vj.layers[0].id.clone();
    edit(
        &app,
        VjOp::LayerVolume {
            layer: layer.clone(),
            value: 0.25,
        },
    );
    app.vj_launch(&clip).unwrap();
    let scene = show.scene();
    assert_eq!(part(&scene, "levels")[&layer]["audio"], 0.25);
    assert_eq!(part(&scene, "air")["playing"][0]["clip"], clip.as_str());
}

#[test]
fn a_clip_should_have_a_picture_whose_mark_changes_with_it() {
    let (_dir, app) = vj_app();
    let video = drop_video(&app, "tone.mp4");
    let show = scene::AppShow::new(&app);
    let mark = |clip: &str| {
        let grid = part(&show.scene(), "grid");
        let rows = grid["rows"].as_array().unwrap().clone();
        rows.iter()
            .flat_map(|row| row["clips"].as_array().unwrap().clone())
            .find(|cell| cell["id"] == clip)
            .unwrap()["picture"]
            .clone()
    };
    let first = mark(&video);
    let picture = show.picture(&video).unwrap();
    assert!(picture.starts_with(&[0xff, 0xd8]));
    edit(
        &app,
        VjOp::ClipThumbnail {
            clip: video.clone(),
            at: Some(0.5),
        },
    );
    assert_ne!(mark(&video), first);
    assert!(show.picture("none").is_none());
}

#[test]
fn a_group_should_be_a_row_over_its_layers() {
    let (_dir, app) = vj_app();
    let layers: Vec<String> = project(&app)
        .vj
        .layers
        .iter()
        .map(|l| l.id.clone())
        .collect();
    let group_layers = |layers: &[String]| {
        edit(
            &app,
            VjOp::GroupLayers {
                layers: layers.to_vec(),
            },
        );
    };
    group_layers(&layers[..2]);
    let outer = project(&app).vj.groups[0].id.clone();
    group_layers(&layers[..1]);
    let vj = project(&app).vj;
    let inner = vj.groups.iter().find(|g| g.id != outer).unwrap().id.clone();
    edit(
        &app,
        VjOp::GroupMaster {
            group: outer.clone(),
            value: 0.5,
        },
    );

    let scene = scene::AppShow::new(&app).scene();

    let grid = part(&scene, "grid");
    let rows: Vec<(&str, Value)> = grid["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["id"].as_str().unwrap(), row["within"].clone()))
        .collect();
    let end = &rows[rows.len() - 4..];
    let expected = [
        (outer.as_str(), serde_json::json!([])),
        (layers[1].as_str(), serde_json::json!([outer])),
        (inner.as_str(), serde_json::json!([outer])),
        (layers[0].as_str(), serde_json::json!([outer, inner])),
    ];
    assert_eq!(end, expected);
    assert_eq!(part(&scene, "levels")[&outer]["master"], 0.5);
}

#[test]
fn a_timeline_with_nothing_prepared_should_not_be_ready() {
    let dir = tempfile::TempDir::new().unwrap();
    let app = Arc::new(App::new(crate::Paths {
        data: dir.path().join("data"),
        logs: dir.path().join("logs"),
        cache: dir.path().join("cache"),
    }));
    let show = scene::AppShow::new(&app);
    assert_eq!(show.scene(), xhape_web::Scene::default());
    app.project_new("Tour".into(), xhape_project::FrameRate::Fps25, None)
        .unwrap();
    let scene = show.scene();
    assert_eq!(scene.mode, Some(Mode::Cue));
    let expected = serde_json::json!({ "ready": false, "project": "Tour" });
    assert_eq!(part(&scene, "show"), expected);
}

#[test]
fn the_preferences_should_be_kept_and_the_server_follow_them() {
    let (_dir, app) = vj_app();
    app.web_start();
    assert_eq!(app.web_view().state, LinkState::Off, "off until asked for");
    let port = {
        let free = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        free.local_addr().unwrap().port()
    };
    let on = WebPrefs {
        enabled: true,
        port,
        interface: None,
    };
    app.web_set(on.clone()).unwrap();
    assert_eq!(app.web_view().state, LinkState::Listening(port.to_string()));
    assert_eq!(load(&app.web_file()).prefs, on);
    assert!(app.web_set(WebPrefs { port: 80, ..on }).is_err());
    app.web_set(WebPrefs::default()).unwrap();
    assert_eq!(app.web_view().state, LinkState::Off);
}

/// The words the pages use for what the engine names: a kind of cue without one would be drawn as nothing.
#[test]
fn every_kind_of_cue_should_have_words_in_the_pages() {
    let words = include_str!("../../../xhape-web/pages/words.js");
    for kind in [
        CueKind::Operator,
        CueKind::Audio,
        CueKind::Note,
        CueKind::Midi,
        CueKind::Osc,
        CueKind::Dmx,
        CueKind::Video,
    ] {
        assert!(words.contains(&format!("\"kind.{}\"", kind.key())));
    }
}

#[test]
fn a_camera_should_be_only_for_a_vj_show() {
    let offer = || CameraOffer {
        device: "d".into(),
        name: "Phone".into(),
        local: Ipv4Addr::LOCALHOST,
        offer: "nonsense".into(),
        may_go_on: Box::new(|| true),
    };
    let (_dir, app) = vj_app();
    let show = scene::AppShow::new(&app);
    assert_eq!(show.camera(offer()), Err(CameraRefused::Failed));
    app.project_new("Cues".into(), xhape_project::FrameRate::Fps25, None)
        .unwrap();
    assert_eq!(show.camera(offer()), Err(CameraRefused::Show));
}

#[test]
#[cfg(unix)]
fn the_private_keys_should_be_only_for_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, app) = vj_app();
    let made = app.web_certificates().unwrap();
    let file = app.paths().data.join(KEYS_NAME);
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(Arc::ptr_eq(&made, &app.web_certificates().unwrap()));
}
