//! Keep the recorder and review controls reachable even if the timeline selection moves.
use super::{Row, Say, Shape};
use crate::voice::jobs::RecoverableJob;
use xhape_project::operator::RecordingOrigin;

#[derive(Debug, Clone, PartialEq)]
pub enum Take {
    Record(String),
    Stop,
    Cancel,
    Listen(String),
    Silence,
    Attach { id: String, recover: bool },
    Discard(String),
    List(String),
    Retry,
    Close,
}

#[derive(Debug, Clone)]
pub enum Takes {
    Working,
    Recording { duration: String, peak: f32 },
    Review(String),
    Retained(Vec<RecoverableJob>),
    Unsaved,
}

type Actions = Vec<(String, Take)>;

impl Takes {
    pub fn retained(order: &str, mut jobs: Vec<RecoverableJob>) -> Self {
        jobs.retain(|job| job.order_id == order);
        jobs.sort_by_key(|job| std::cmp::Reverse(job.created_millis));
        Self::Retained(jobs)
    }

    /// Reopen only the result just persisted, even if the user moved to a different order.
    pub fn retry(app: &crate::App, project: xhape_project::Project) -> crate::voice::Result<Self> {
        let saved = app.voice_retry_save()?;
        let mut jobs = app.voice_jobs(project)?;
        jobs.retain(|job| job.id == saved);
        Ok(Self::Retained(jobs))
    }

    pub fn meter(duration: &str, peak: f32, say: Say) -> [Row; 2] {
        let time = Row::new(Shape::Fact, "elapsed", say("voice.recordingActive", &[]))
            .value(say("voice.duration", &[duration]));
        let mut meter = Row::new(Shape::Progress, "peak", say("voice.inputLevel", &[]));
        meter.current = (peak.clamp(0., 1.) * 100.).round() as i32;
        [time, meter]
    }

    pub(super) fn rows(&self, stopped: bool, say: Say) -> (Vec<Row>, Actions) {
        let mut rows = Vec::new();
        let mut actions = Vec::new();
        let mut button = |key: &str, label: &str, action, enabled| {
            if enabled {
                actions.push((key.to_owned(), action));
            }
            Row::new(Shape::Button, key, say(label, &[])).disabled(!enabled)
        };
        match self {
            Self::Working => rows.push(Row::new(
                Shape::Note,
                "",
                say("voice.preparingRecording", &[]),
            )),
            Self::Recording { duration, peak } => {
                rows.extend(Self::meter(duration, *peak, say));
                rows.push(button("stop", "voice.stopRecording", Take::Stop, true));
                rows.push(button("cancel", "voice.cancelTake", Take::Cancel, true));
            }
            Self::Review(id) => {
                rows.push(Row::new(Shape::Note, "", say("voice.takeReady", &[])));
                rows.push(button(
                    "listen",
                    "voice.listenTake",
                    Take::Listen(id.clone()),
                    stopped,
                ));
                rows.push(button("silence", "voice.stopListen", Take::Silence, true));
                rows.push(button(
                    "use",
                    "voice.useTake",
                    Take::Attach {
                        id: id.clone(),
                        recover: false,
                    },
                    stopped,
                ));
                rows.push(button(
                    "discard",
                    "voice.cancelTake",
                    Take::Discard(id.clone()),
                    true,
                ));
                rows.push(button("close", "voice.keepTake", Take::Close, true));
            }
            Self::Retained(jobs) => {
                rows.push(Row::new(Shape::Title, "", say("voice.recovered", &[])));
                rows.push(Row::new(
                    Shape::Note,
                    "",
                    say(
                        if jobs.is_empty() {
                            "voice.noTakes"
                        } else {
                            "voice.recoveredNote"
                        },
                        &[],
                    ),
                ));
                rows.push(button("close", "voice.backToOrder", Take::Close, true));
                if !jobs.is_empty() {
                    rows.push(button("silence", "voice.stopListen", Take::Silence, true));
                }
                for job in jobs {
                    let source = match job.origin {
                        RecordingOrigin::Recorded => say("voice.recorded", &[]),
                        RecordingOrigin::Imported => {
                            let label = say("voice.imported", &[]);
                            match &job.voice_name {
                                Some(name) => format!("{label} · {name}"),
                                None => label,
                            }
                        }
                        RecordingOrigin::Generated => {
                            job.voice_name.clone().unwrap_or_else(|| job.voice.clone())
                        }
                    };
                    rows.push(Row::new(
                        Shape::Title,
                        "",
                        format!("{} · {}", source, say("voice.duration", &[&job.duration])),
                    ));
                    if let Some(date) =
                        chrono::DateTime::from_timestamp_millis(job.created_millis as i64)
                    {
                        rows.push(Row::new(
                            Shape::Note,
                            "",
                            date.with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M:%S")
                                .to_string(),
                        ));
                    }
                    rows.push(Row::new(Shape::Note, "", job.dialogue.clone()));
                    if !job.matching {
                        rows.push(Row::new(
                            Shape::Warning,
                            "",
                            say("voice.recoveredDifferent", &[]),
                        ));
                    }
                    rows.push(button(
                        &format!("listen.{}", job.id),
                        "voice.listen",
                        Take::Listen(job.id.clone()),
                        stopped,
                    ));
                    rows.push(button(
                        &format!("use.{}", job.id),
                        "voice.useRecovered",
                        Take::Attach {
                            id: job.id.clone(),
                            recover: true,
                        },
                        stopped && job.can_attach,
                    ));
                }
            }
            Self::Unsaved => {
                rows.push(Row::new(
                    Shape::Warning,
                    "",
                    say("voice.unsavedResult", &[]),
                ));
                rows.push(button("retry", "voice.retrySave", Take::Retry, true));
            }
        }
        (rows, actions)
    }
}
