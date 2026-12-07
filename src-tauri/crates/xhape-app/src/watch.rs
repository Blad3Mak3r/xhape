//! The part of the state watches that knows no toolkit: what was sent last.

/// Remembers what was sent last, so that a state that did not change is not sent again.
pub struct Changes<T>(Option<T>);

impl<T> Default for Changes<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: PartialEq + Clone> Changes<T> {
    /// `state` when it is the first or differs from the last one given.
    pub fn next(&mut self, state: T) -> Option<T> {
        if self.0.as_ref() == Some(&state) {
            return None;
        }
        self.0 = Some(state.clone());
        Some(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_should_send_the_first_state() {
        assert_eq!(Changes::default().next(1), Some(1));
    }

    #[test]
    fn changes_should_not_repeat_a_state_that_did_not_change() {
        let mut changes = Changes::default();
        changes.next(1);
        assert_eq!(changes.next(1), None);
        assert_eq!(changes.next(2), Some(2));
        assert_eq!(changes.next(2), None);
        assert_eq!(changes.next(1), Some(1));
    }
}
