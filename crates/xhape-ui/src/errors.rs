//! The words an error is shown with.

use crate::Words;

/// The words for `error`, in the language of the window whose `words` they are. What it said goes to the log.
pub(crate) fn told(words: &Words<'_>, error: &str) -> String {
    let told = xhape_app::messages::explain(error).text(
        &|key| words.invoke_label(key.into()).to_string(),
        &|key, value| words.invoke_label1(key.into(), value.into()).to_string(),
    );
    if told != error {
        log::warn!("told as \"{told}\": {error}");
    }
    told
}
