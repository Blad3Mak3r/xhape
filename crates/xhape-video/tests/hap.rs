//! Converts the fixtures to HAP and reads the copies back as Xhape reads any video. Skipped where
//! FFmpeg was built without HAP.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use xhape_video::{
    VideoError, VideoFile, convert_to_hap, convert_to_hap_scaled, hap_available, hap_bytes,
    hap_size,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn convert(name: &str) -> (tempfile::TempDir, PathBuf, Vec<(u64, u64)>) {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("copy.mov");
    let mut seen = Vec::new();
    convert_to_hap(
        &fixture(name),
        &dst,
        &mut |done, total| seen.push((done, total)),
        &AtomicBool::new(false),
    )
    .unwrap();
    (dir, dst, seen)
}

#[test]
fn a_hap_copy_should_hold_the_same_frames_at_the_same_rate() {
    if !hap_available() {
        return;
    }
    for name in ["gray25.mp4", "gray2997.mp4", "gray25.webm"] {
        let (_dir, dst, seen) = convert(name);
        assert_eq!(seen.last(), Some(&(50, 50)), "{name}");
        let mut source = VideoFile::open(&fixture(name)).unwrap();
        let mut copy = VideoFile::open(&dst).unwrap();
        let (a, b) = (source.info().clone(), copy.info().clone());
        assert_eq!(b.codec, "hap", "{name}");
        assert_eq!(
            (b.width, b.height, b.rate, b.frames),
            (a.width, a.height, a.rate, a.frames),
            "{name}"
        );
        assert!(!b.alpha && !b.has_audio, "{name}");
        // Out of order, as a seek: HAP's textures move a level by a step or two at most.
        for index in [49, 0, 24, 13, 1] {
            let (x, y) = (
                source.frame(index).unwrap().rgba()[0],
                copy.frame(index).unwrap().rgba()[0],
            );
            assert!(x.abs_diff(y) <= 3, "{name} frame {index}: {x} vs {y}");
        }
    }
}

#[test]
fn an_image_sequence_should_become_a_video_of_one_picture_a_frame() {
    let dir = tempfile::tempdir().unwrap();
    let picture = |name: &str| dir.path().join(name);
    for name in ["shot_9.png", "shot_10.png", "shot_0011.png", "other_1.png"] {
        std::fs::copy(fixture("still.png"), picture(name)).unwrap();
    }
    std::fs::copy(fixture("still.jpg"), picture("shot_12.jpg")).unwrap();
    let pictures = xhape_video::image_sequence(&picture("shot_10.png")).unwrap();
    assert_eq!(
        pictures,
        ["shot_9.png", "shot_10.png", "shot_0011.png"].map(picture)
    );
    assert_eq!(
        xhape_video::sequence_name(&pictures[0]).as_deref(),
        Some("shot")
    );
    assert!(xhape_video::image_sequence(&picture("other_1.png")).is_none());
    if !hap_available() {
        return;
    }
    let dst = picture("shot.mov");
    let rate = xhape_video::Rate::new(30_000, 1_001);
    xhape_video::convert_sequence_to_hap(
        &pictures,
        rate,
        &dst,
        &mut |_, _| (),
        &AtomicBool::new(false),
    )
    .unwrap();
    let mut copy = VideoFile::open(&dst).unwrap();
    assert_eq!((copy.info().frames, copy.info().rate), (3, rate));
    assert!(copy.frame(2).unwrap().rgba()[0].abs_diff(0x80) <= 3);
}

#[test]
fn a_transparent_video_should_become_hap_alpha() {
    if !hap_available() {
        return;
    }
    let (_dir, dst, _) = convert("alpha25.webm");
    let mut copy = VideoFile::open(&dst).unwrap();
    assert!(copy.info().alpha);
    let frame = copy.frame(4).unwrap();
    assert!(frame.alpha);
    let pixel = |x: usize| &frame.rgba[x * 4..x * 4 + 4];
    assert!(pixel(5)[0] > 240 && pixel(5)[3] == 255, "{:?}", pixel(5));
    assert_eq!(pixel(50)[3], 0);
}

#[test]
fn a_hap_copy_should_keep_the_sound() {
    if !hap_available() {
        return;
    }
    for name in ["tone.mp4", "tone.webm"] {
        let (_dir, dst, _) = convert(name);
        assert!(VideoFile::open(&dst).unwrap().info().has_audio, "{name}");
        let wav = xhape_video::audio_wav(&dst).unwrap().unwrap();
        let original = xhape_video::audio_wav(&fixture(name)).unwrap().unwrap();
        // The same samples: PCM keeps what the mixer heard from the source.
        assert_eq!(wav.len(), original.len(), "{name}");
        assert_eq!(wav, original, "{name}");
    }
}

#[test]
fn a_cancelled_conversion_should_leave_nothing_behind() {
    if !hap_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("copy.mov");
    let result = convert_to_hap(
        &fixture("gray25.mp4"),
        &dst,
        &mut |_, _| {},
        &AtomicBool::new(true),
    );
    assert!(matches!(result, Err(VideoError::Cancelled)));
    assert!(!dst.exists());
}

#[test]
fn a_scaled_copy_should_shrink_to_the_height_asked_and_never_grow() {
    assert_eq!(hap_size(3840, 2160, Some(1080)), (1920, 1080));
    assert_eq!(hap_size(1921, 1081, Some(540)), (960, 540));
    assert_eq!(hap_size(3840, 2160, None), (3840, 2160));
    // A picture shorter than the limit keeps its size, rounded up to a multiple of 4.
    assert_eq!(hap_size(30, 18, Some(1080)), (32, 20));
    // HAP is 4 bits a pixel and HAP Alpha 8; a quarter of the pixels is a quarter of the bytes.
    assert_eq!(
        hap_bytes(3840, 2160, 300, false, None),
        3840 * 2160 * 300 / 2
    );
    assert_eq!(
        hap_bytes(3840, 2160, 300, false, Some(1080)) * 4,
        hap_bytes(3840, 2160, 300, false, None)
    );
    assert_eq!(hap_bytes(64, 36, 10, true, None), 64 * 36 * 10);
}

#[test]
fn a_copy_scaled_down_should_have_the_smaller_size_and_the_same_frames() {
    if !hap_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("small.mov");
    convert_to_hap_scaled(
        &fixture("gray25.mp4"),
        &dst,
        Some(20),
        &mut |_, _| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    let info = VideoFile::open(&dst).unwrap().info().clone();
    assert_eq!((info.width, info.height, info.frames), (36, 20, 50));
}

#[test]
fn a_hap_copy_should_be_read_as_textures_and_match_ffmpeg() {
    if !hap_available() {
        return;
    }
    // HAP (DXT1) and HAP Alpha (DXT5).
    for (name, texture) in [("gray25.mp4", "dxt1"), ("alpha25.webm", "dxt5")] {
        let (_dir, dst, _) = convert(name);
        let mut reference = VideoFile::open(&dst).unwrap();
        let mut direct = VideoFile::open_accelerated(&dst).unwrap();
        assert_eq!(
            direct.decoding(),
            xhape_video::Decoding::Texture(texture),
            "{name}"
        );
        let last = direct.info().frames - 1;
        for index in [last, 0, last / 2, 1] {
            let want = reference.frame(index).unwrap();
            let got = direct.frame(index).unwrap();
            assert!(
                got.rgba.is_empty() && got.texture.is_some(),
                "{name} {index}"
            );
            assert_eq!(got.rgba(), &want.rgba[..], "{name} frame {index}");
        }
    }
}
