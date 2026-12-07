//! Progress of the slow steps that follow an import (probing, thumbnails, decoding, tempo), told as
//! [`Event::MediaProgress`] so the clips of an asset can draw a loading bar.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::{App, Event};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaProgress {
    pub asset: String,
    pub stage: &'static str,
    /// 0 to 1, or `None` while the step cannot tell how far it is.
    pub fraction: Option<f32>,
    pub done: bool,
}

/// One step of one asset: announced when it starts, updated by [`Stage::report`] at most ten times
/// a second, and closed when dropped (also when the step fails).
pub struct Stage {
    app: Arc<App>,
    asset: String,
    stage: &'static str,
    last: Instant,
}

impl Stage {
    pub fn start(app: &Arc<App>, asset: &str, stage: &'static str) -> Self {
        let this = Self {
            app: Arc::clone(app),
            asset: asset.to_owned(),
            stage,
            last: Instant::now(),
        };
        this.emit(None, false);
        this
    }

    pub fn report(&mut self, fraction: f32) {
        if self.last.elapsed() >= Duration::from_millis(100) {
            self.last = Instant::now();
            self.emit(Some(fraction), false);
        }
    }

    fn emit(&self, fraction: Option<f32>, done: bool) {
        self.app.events().emit(Event::MediaProgress(MediaProgress {
            asset: self.asset.clone(),
            stage: self.stage,
            fraction,
            done,
        }));
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.emit(None, true);
    }
}
