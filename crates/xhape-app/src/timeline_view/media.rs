//! CUE media preparation runs on the editor worker. Only the JPEG decoder belongs to the UI.
use super::lanes::{AudioMedia, Media, VideoMedia};
use super::tiles::{Peaks, Strip};
use crate::{
    App,
    progress::Stage,
    video::{VideoThumbs, files::audio_key},
};
use std::sync::Arc;
use xhape_audio::{Decoded, ENGINE_RATE, PEAKS_PER_SECOND, peaks};
use xhape_project::{Project, VideoAsset};

impl Media {
    pub fn load(
        app: &App,
        project: &Project,
        decode_strip: impl Fn(&VideoThumbs, &[u8]) -> Option<Strip>,
    ) -> Self {
        let mut media = Media::default();
        for asset in &project.assets {
            let info = match app.audio_analyze(asset) {
                Ok(preview) => AudioMedia {
                    seconds: Some(preview.duration_seconds),
                    peaks: Some(Arc::new(Peaks {
                        per_second: preview.peaks_per_second,
                        values: preview.peaks,
                    })),
                    offline: false,
                },
                Err(err) => {
                    log::warn!("the audio {} is offline: {err}", asset.name);
                    AudioMedia {
                        offline: true,
                        ..AudioMedia::default()
                    }
                }
            };
            media.audio.insert(asset.id.clone(), info);
        }
        for asset in &project.videos {
            let info = match app.video_probe(asset) {
                Ok(probe) => {
                    let strip = app
                        .video_thumbnails_jpeg(asset)
                        .ok()
                        .and_then(|(meta, jpeg)| decode_strip(&meta, &jpeg));
                    if !probe.still {
                        match video_wave(app, asset, probe.seconds()) {
                            Ok(Some(sound)) => {
                                media.audio.insert(audio_key(&asset.id), sound);
                            }
                            Ok(None) => {}
                            Err(err) => {
                                log::warn!("could not read the sound of {}: {err}", asset.name)
                            }
                        }
                    }
                    VideoMedia {
                        frames: probe.frames,
                        rate: (probe.rate_num, probe.rate_den),
                        width: probe.width,
                        height: probe.height,
                        codec: probe.codec,
                        strip: strip.map(Arc::new),
                        offline: false,
                    }
                }
                Err(err) => {
                    log::warn!("the video {} is offline: {err}", asset.name);
                    VideoMedia {
                        offline: true,
                        ..VideoMedia::default()
                    }
                }
            };
            media.video.insert(asset.id.clone(), info);
        }
        media
    }
}

/// Read one second at a time so long films do not require a second full PCM buffer.
/// A whole second contains an integral number of the audio renderer’s 10 ms peak windows.
fn video_wave(app: &App, asset: &VideoAsset, seconds: f64) -> Result<Option<AudioMedia>, String> {
    let mut stage = Stage::start(app, &asset.id, "sound");
    let path = app
        .video_probes()
        .file(&app.session, asset)
        .map_err(|e| e.to_string())?;
    let Some(mut reader) = xhape_video::AudioReader::open(&path).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let rate = u64::from(ENGINE_RATE);
    let video_frames = (seconds * f64::from(ENGINE_RATE)).ceil() as u64;
    let frames = match (reader.frames(), video_frames) {
        (0, n) | (n, 0) => n,
        (audio, video) => audio.min(video),
    };
    let mut values = Vec::new();
    let mut from = 0;
    while from < frames {
        let count = (frames - from).min(rate);
        let samples = reader
            .read(from, count as usize)
            .map_err(|e| e.to_string())?;
        values.extend(peaks(&Decoded {
            samples,
            source_rate: ENGINE_RATE,
        }));
        from += count;
        stage.report(from as f32 / frames as f32);
    }
    Ok((!values.is_empty()).then(|| AudioMedia {
        seconds: Some(frames as f64 / f64::from(ENGINE_RATE)),
        peaks: Some(Arc::new(Peaks {
            per_second: PEAKS_PER_SECOND,
            values,
        })),
        offline: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Paths,
        timeline_view::{
            lanes::{Lanes, View, Words},
            tiles::{TileReq, draw_wave},
        },
    };
    use std::{collections::HashMap, path::Path};
    use xhape_project::{FrameRate, TrackKind, VideoClipOp};

    #[test]
    fn cue_import_draws_wav_and_embedded_audio_but_leaves_silent_video_full_height() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(Paths {
            data: dir.path().join("data"),
            cache: dir.path().join("cache"),
            logs: dir.path().join("logs"),
        });
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let project = app
            .project_new("Waves".into(), FrameRate::Fps25, None)
            .unwrap()
            .project;
        let mut project = app
            .project_drop_timeline(project, &[root.join("assets/operator-test.wav")], None, 0)
            .unwrap()
            .state
            .project;
        for file in ["tone.mp4", "gray25.mp4"] {
            project = app
                .project_import_video(
                    project,
                    &root.join("../xhape-video/tests/fixtures").join(file),
                    0,
                )
                .unwrap()
                .project;
        }
        let id = project.timelines[0]
            .tracks
            .iter()
            .find_map(|track| match &track.kind {
                TrackKind::Video { clips } if clips[0].asset == project.videos[0].id => {
                    Some(clips[0].id.clone())
                }
                _ => None,
            })
            .unwrap();
        project = app
            .video_clip_edit(project, &id, VideoClipOp::TrimStart, 2)
            .unwrap()
            .project;
        project = app
            .video_clip_edit(project, &id, VideoClipOp::Split, 12)
            .unwrap()
            .project;
        // The real JPEG is decoded in Slint. Only the strip's presence affects lane layout.
        let media = Media::load(&app, &project, |meta, jpeg| {
            assert!(!jpeg.is_empty() && meta.count > 0);
            Some(Strip {
                tile_w: 1,
                tile_h: 1,
                count: 1,
                seconds: 1.,
                rgba: vec![0; 4],
            })
        });
        let lanes = Lanes::build(
            &project.timelines[0],
            &HashMap::new(),
            &HashMap::new(),
            &media,
            &Words {
                say: &str::to_owned,
            },
        );
        assert_eq!(lanes.lanes.len(), 3);
        assert_eq!(project.assets.len(), 1);
        let mut slots = Vec::new();
        let mut offsets = Vec::new();
        let mut wav_seen = false;
        let mut silent_seen = false;
        let view = View {
            px: 8.,
            scroll_x: 0.,
            scroll_y: 0.,
            width: 1000.,
            height: 500.,
            scale: 1,
        };
        for lane in &lanes.lanes {
            lanes.fill(lane, &view, &media, &mut slots);
            for slot in slots.iter().filter(|s| s.shown) {
                if let Some(thumbs) = &slot.thumbs {
                    if thumbs.req.asset() == project.videos[1].id {
                        silent_seen = true;
                        assert!(slot.wave.is_none());
                        assert_eq!(thumbs.req.size().1, 106);
                        continue;
                    }
                    assert_eq!(thumbs.req.size().1, 64);
                }
                let wave = slot.wave.as_ref().unwrap();
                let TileReq::Wave { start_seconds, .. } = &wave.req else {
                    panic!()
                };
                if slot.thumbs.is_some() {
                    assert_eq!(wave.y, 64.);
                    assert_eq!(wave.req.size().1, 42);
                    offsets.push(f64::from_bits(*start_seconds));
                } else {
                    wav_seen = true;
                    assert_eq!(wave.req.asset(), project.assets[0].id);
                    assert_eq!(wave.req.size().1, 106);
                }
                let peaks = media.audio[wave.req.asset()].peaks.as_ref().unwrap();
                assert!(peaks.values.iter().any(|&v| v != 0));
                let tile = draw_wave(peaks, &wave.req);
                assert!(
                    tile.rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .filter(|p| p[3] > 0)
                        .count()
                        > tile.width as usize
                );
            }
            if slots.iter().any(|s| s.thumbs.is_some() && s.wave.is_some()) {
                let zoom = View {
                    px: 160.,
                    scroll_x: 3200.,
                    width: 200.,
                    scale: 2,
                    ..view
                };
                lanes.fill(lane, &zoom, &media, &mut slots);
                let slot = slots.iter().find(|s| s.shown).unwrap();
                let wave = slot.wave.as_ref().unwrap();
                let thumbs = slot.thumbs.as_ref().unwrap();
                assert!(wave.x > 0.);
                assert_eq!(wave.x, thumbs.x);
                assert_eq!(wave.req.size().0, thumbs.req.size().0);
                let TileReq::Wave {
                    start_seconds,
                    px_per_second,
                    ..
                } = &wave.req
                else {
                    panic!()
                };
                assert_eq!(f64::from_bits(*start_seconds), 12. / 25.);
                assert_eq!(f64::from_bits(*px_per_second), 160. * 25.);
                lanes.fill(lane, &View { px: 0.5, ..view }, &media, &mut slots);
                assert!(
                    slots
                        .iter()
                        .filter(|s| s.shown)
                        .all(|s| s.lod && s.wave.is_none() && s.thumbs.is_none())
                );
            }
        }
        assert!(wav_seen && silent_seen);
        assert_eq!(offsets, [2. / 25., 12. / 25.]);
    }
}
