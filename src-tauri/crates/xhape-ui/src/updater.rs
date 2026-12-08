//! The updater of the Slint shell: none yet.

use xhape_app::update::{UpdateInfo, Updater};

/// Reports that there is never a newer release, until the updater of the shell lands (K2).
pub struct StubUpdater;

impl Updater for StubUpdater {
    fn check(&self) -> Result<Option<UpdateInfo>, String> {
        Ok(None)
    }

    fn install(&self, _progress: &mut dyn FnMut(usize, Option<u64>)) -> Result<(), String> {
        Err("updates arrive with K2".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_should_find_no_update() {
        assert_eq!(StubUpdater.check(), Ok(None));
    }
}
