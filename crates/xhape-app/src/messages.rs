//! What an error is told as. The backend writes its errors in English for the log; a window asks here for the words
//! of one, so that the user reads it in the language of the app. The log keeps the text as it came.

use crate::vj_view::inspector::Word;

/// A piece of an error the user can meet, the key of its words, and whether those words take what follows the piece.
/// The first that is found wins, so a longer piece goes before a shorter one it holds.
const SAID: &[(&str, &str, bool)] = &[
    // The project and its file.
    ("no project is open", "error.noProject", false),
    (
        "the project has never been saved",
        "error.neverSaved",
        false,
    ),
    (
        "the project changed during the save",
        "error.changedSaving",
        false,
    ),
    ("the save was cancelled", "error.cancelled", false),
    ("project format version", "error.newerProject", false),
    ("not a project file", "error.notProject", false),
    ("not a file", "error.notProject", false),
    ("archive has no project.json", "error.notProject", false),
    ("project.json has no timeline", "error.notProject", false),
    ("invalid project.json", "error.notProject", false),
    ("invalid archive", "error.notProject", false),
    ("formatVersion", "error.notProject", false),
    ("incompatible value at ", "error.value", true),
    ("media file is missing: ", "error.missingMedia", true),
    (
        "embedded media is still being unpacked: ",
        "error.extracting",
        true,
    ),
    ("too large to open", "error.tooBig", false),
    ("graph file is too large", "error.tooBig", false),
    ("not a LUT file", "error.notLut", false),
    ("too many LUTs", "error.tooManyLuts", false),
    ("not a mappings file", "error.notMappings", false),
    ("the template is not valid", "error.badPreset", false),
    ("the preset library is not valid", "error.badPreset", false),
    ("an effect is not valid", "error.badPreset", false),
    // What was typed.
    ("a position is a number", "field.numberInvalid", false),
    ("a tempo is a number", "field.numberInvalid", false),
    ("a level is a number", "field.numberInvalid", false),
    ("a transition is in seconds", "field.numberInvalid", false),
    ("is made of numbers", "field.numberInvalid", false),
    ("must be a number", "field.numberInvalid", false),
    ("not a number", "field.numberInvalid", false),
    ("video tempo is out of range", "error.outOfRange", false),
    ("invalid gain", "error.outOfRange", false),
    ("invalid output level", "error.outOfRange", false),
    ("latency must be between", "error.latency", false),
    ("not a timecode", "field.timecodeInvalid", false),
    ("tap at least twice", "error.tapTwice", false),
    (
        "audio output names must be nonempty",
        "error.needsName",
        false,
    ),
    (
        "audio output names must be unique",
        "error.nameTaken",
        false,
    ),
    ("a layout has that name", "error.nameTaken", false),
    ("needs some text", "error.needsName", false),
    ("needs a name", "error.needsName", false),
    ("name is empty or too long", "error.needsName", false),
    ("invalid track name", "error.needsName", false),
    ("dialogue is too long", "error.tooLong", false),
    // What the show lets be done.
    ("a project needs a timeline", "error.lastOne", false),
    ("the grid needs a layer", "error.lastOne", false),
    ("the grid needs a deck", "error.lastOne", false),
    ("a deck needs a column", "error.lastOne", false),
    ("a group needs a layer", "error.lastOne", false),
    ("the main screen stays", "error.lastOne", false),
    ("a mask keeps three points", "error.maskPoints", false),
    ("is not in the deck shown", "error.gone", false),
    ("media is not in the library", "error.gone", false),
    ("the source or mask layer is no longer", "error.gone", false),
    (
        "the layer has no empty cell in this deck",
        "error.noEmptyCell",
        false,
    ),
    ("no clip plays on", "error.noClipPlays", false),
    (
        "a group cannot go inside itself",
        "error.groupInside",
        false,
    ),
    (
        "only works on the composition",
        "error.compositionOnly",
        false,
    ),
    ("cannot be modulated", "error.notModulated", false),
    ("no room for another point", "error.tooMany", false),
    ("there is a point there already", "error.pointTaken", false),
    (
        "the cut must fall inside the clip",
        "error.cutInside",
        false,
    ),
    ("too many", "error.tooMany", false),
    // Sound, video and the devices.
    ("the file has no audio track", "error.noSound", false),
    ("the file has no sound", "error.noSound", false),
    ("could not read this audio file", "error.unreadable", false),
    ("the file has no video stream", "error.noPicture", false),
    (
        "the video stream has no frame rate",
        "error.unreadable",
        false,
    ),
    ("packet is invalid", "error.unreadable", false),
    ("the SVG could not be read", "error.unreadable", false),
    ("FFmpeg cannot write HAP", "error.noHap", false),
    ("FFmpeg: ", "error.unreadable", false),
    ("a video is being converted", "error.converting", false),
    ("the conversion was cancelled", "error.cancelled", false),
    ("audio device not found: ", "error.audio.gone", true),
    (
        "the audio device does not answer",
        "error.audio.silent",
        false,
    ),
    (
        "the MIDI service does not answer",
        "error.midi.silent",
        false,
    ),
    ("no default audio output", "error.audio.none", false),
    (" Hz", "error.audio.format", false),
    ("stop microphone recording", "error.recordingVoice", false),
    (
        "the system audio service is not running",
        "error.audio.service",
        false,
    ),
    ("the output is not running", "error.audio.stopped", false),
    ("the MIDI port is not connected", "error.midi.gone", false),
    ("MIDI is unavailable", "error.midi.none", false),
    ("microphone is unavailable", "error.microphone", false),
    ("microphone disconnected", "error.microphone", false),
    ("a recording is already running", "error.recording", false),
    ("no recording is running", "error.notRecording", false),
    ("stop the show first", "error.stopShow", false),
    ("the window cannot be drawn on", "error.graphics", false),
    ("graphics adapter", "error.graphics", false),
    ("graphics device", "error.graphics", false),
    ("the window did not answer", "error.graphics", false),
];

/// How an error says that what it was asked about is not there any more: an internal id follows, which says nothing
/// to the user.
const GONE: [&str; 3] = ["no ", "there is no ", "unknown "];

/// The words for an error, from its text.
pub fn explain(error: &str) -> Word {
    let text = error
        .replace("invalid project: ", "")
        .replace("I/O error: ", "");
    let text = text.trim();
    if text.is_empty() {
        return Word::raw("");
    }
    // Many errors are already the key of a message, and some carry what it was refused for (`key:20,400`).
    if !text.contains(' ') {
        return Word::key(text.split(':').next().unwrap_or(text));
    }
    if let Some((front, key)) = system_code(text) {
        return about(front, Word::key(key));
    }
    for (piece, key, takes) in SAID {
        if let Some(at) = text.find(piece) {
            let words = if *takes {
                Word::with(*key, &text[at + piece.len()..])
            } else {
                Word::key(*key)
            };
            return about(&text[..at], words);
        }
    }
    if let Some(most) = limit(text) {
        return Word::with("error.limit", most);
    }
    if GONE.iter().any(|start| text.starts_with(start)) {
        return Word::key("error.gone");
    }
    Word::with("error.other", text)
}

/// `words` after the file or device the error names in front of them, if it names one.
fn about(front: &str, words: Word) -> Word {
    match front.strip_suffix(": ") {
        Some(name) if !name.is_empty() => Word::join(vec![Word::raw(name), words], ": "),
        _ => words,
    }
}

/// What the system refused (`…: No such file or directory (os error 2)`): the part before its text, and the key of
/// the words for its code.
fn system_code(text: &str) -> Option<(&str, &'static str)> {
    let (front, code) = text.rsplit_once(" (os error ")?;
    let code: u32 = code.trim_end().strip_suffix(')')?.parse().ok()?;
    let key = match code {
        2 | 3 => "error.file.missing",
        13 | 19 | 30 => "error.file.denied",
        5 if cfg!(windows) => "error.file.denied",
        32 | 33 if cfg!(windows) => "error.file.busy",
        28 | 112 => "error.file.full",
        _ => "error.file.other",
    };
    let front = front.rfind(": ").map_or("", |at| &front[..at + 2]);
    let front = ["could not save ", "could not make the folder "]
        .iter()
        .find_map(|start| front.strip_prefix(start))
        .unwrap_or(front);
    Some((front, key))
}

/// The number of an error of a full list: `a grid has at most 16 layers`.
fn limit(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once("at most ")?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

/// The keys an error can be told with, for the check that each has its words.
pub fn keys() -> impl Iterator<Item = &'static str> {
    SAID.iter().map(|(_, key, _)| *key).chain([
        "error.limit",
        "error.gone",
        "error.other",
        "error.file.missing",
        "error.file.denied",
        "error.file.busy",
        "error.file.full",
        "error.file.other",
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(error: &str) -> String {
        explain(error).text(&str::to_owned, &|key, value| format!("{key}({value})"))
    }

    #[test]
    fn a_key_should_stay_a_key_without_what_wraps_it() {
        assert_eq!(told("show.error.locked"), "show.error.locked");
        assert_eq!(
            told("invalid project: media.error.kind"),
            "media.error.kind"
        );
        assert_eq!(told("tempo.bpm.invalid:20,400"), "tempo.bpm.invalid");
    }

    #[test]
    fn a_known_error_should_keep_the_file_it_names() {
        assert_eq!(
            told("could not read this audio file: end of stream"),
            "error.unreadable"
        );
        assert_eq!(
            told("invalid project: clip 1.mp4: the file has no sound"),
            "clip 1.mp4: error.noSound"
        );
        assert_eq!(
            told("media file is missing: a b.wav"),
            "error.missingMedia(a b.wav)"
        );
    }

    #[test]
    fn a_device_that_does_not_answer_should_be_told_with_and_without_its_name() {
        for name in ["", "Scarlett 2i2"] {
            let error = format!("the audio device does not answer: {name}");
            assert_eq!(told(&error), "error.audio.silent");
        }
    }

    #[test]
    fn what_the_system_refused_should_be_told_by_its_code() {
        assert_eq!(
            told("I/O error: No such file or directory (os error 2)"),
            "error.file.missing"
        );
        assert_eq!(
            told("could not save /my shots/a.png: Permission denied (os error 13)"),
            "/my shots/a.png: error.file.denied"
        );
    }

    #[test]
    fn a_full_list_should_tell_its_limit_and_an_id_should_not_be_shown() {
        assert_eq!(
            told("invalid project: a grid has at most 16 layers"),
            "error.limit(16)"
        );
        assert_eq!(told("no layer 0b8f-11"), "error.gone");
        assert_eq!(told("clip 0b8f is not in the deck shown"), "error.gone");
    }

    #[test]
    fn an_error_nobody_foresaw_should_keep_its_text() {
        assert_eq!(told("a strange thing"), "error.other(a strange thing)");
    }
}
