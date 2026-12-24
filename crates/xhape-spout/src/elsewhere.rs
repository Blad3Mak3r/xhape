//! There is no Spout on this system.

use std::sync::{Arc, Mutex, mpsc};

use xhape_core::SharedTarget;

use crate::{Frame, Target};

pub fn sources() -> Vec<String> {
    Vec::new()
}

pub fn receive(_: String, _: mpsc::Receiver<()>, _: Arc<Mutex<Option<Frame>>>) {}

/// Never made here.
pub enum Sender {}

impl Sender {
    pub fn new(_: &str, _: Option<u64>) -> Option<Self> {
        None
    }

    pub fn target(&mut self, _: (u32, u32), _: u64) -> Target {
        match *self {}
    }

    pub fn share(&mut self, _: &SharedTarget) -> bool {
        match *self {}
    }

    pub fn video(&mut self, _: (u32, u32), _: &[u8]) -> bool {
        match *self {}
    }
}
