//! There is no Spout on this system.

use std::sync::{Arc, Mutex, mpsc};

use crate::Frame;

pub fn sources() -> Vec<String> {
    Vec::new()
}

pub fn receive(_: String, _: mpsc::Receiver<()>, _: Arc<Mutex<Option<Frame>>>) {}

/// Never made here.
pub enum Sender {}

impl Sender {
    pub fn new(_: &str) -> Option<Self> {
        None
    }

    pub fn video(&mut self, _: (u32, u32), _: &[u8]) -> bool {
        match *self {}
    }
}
