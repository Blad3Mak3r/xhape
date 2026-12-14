//! A text of the Advanced Output: its own, or the words of a key of `src/i18n` with the values it takes. The screen
//! asks the words of each key (`ui/words.slint`); a key that has none answers itself.

/// A value of a text with values: a number or name, the words of a key, or another text.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Text(String),
    Key(&'static str),
    Word(Box<Word>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Word {
    Raw(String),
    Key(&'static str),
    Args(&'static str, Vec<Arg>),
    /// Words joined by commas, then how many more there are (`Grid, Ids +2`); the summary of a menu of switches.
    List(Vec<Word>, usize),
}

impl Word {
    pub fn raw(text: impl Into<String>) -> Self {
        Self::Raw(text.into())
    }

    pub fn args(key: &'static str, args: Vec<Arg>) -> Self {
        Self::Args(key, args)
    }

    /// The words of what is on, the first two and how many more; `none` when nothing is.
    pub fn summary(on: Vec<Word>, none: Word) -> Self {
        match on.len() {
            0 => none,
            n => Self::List(on.into_iter().take(2).collect(), n.saturating_sub(2)),
        }
    }

    /// A key that takes one number or name.
    pub fn with(key: &'static str, value: impl ToString) -> Self {
        Self::Args(key, vec![Arg::Text(value.to_string())])
    }

    /// Every key it asks the words of, with how many values the key takes.
    pub fn keys(&self) -> Vec<(&'static str, usize)> {
        match self {
            Self::Raw(_) => Vec::new(),
            Self::Key(key) => vec![(key, 0)],
            Self::Args(key, args) => {
                let mut found = vec![(*key, args.len())];
                for arg in args {
                    match arg {
                        Arg::Text(_) => {}
                        Arg::Key(key) => found.push((key, 0)),
                        Arg::Word(word) => found.extend(word.keys()),
                    }
                }
                found
            }
            Self::List(words, _) => words.iter().flat_map(Self::keys).collect(),
        }
    }

    /// The text, asking `say` for the words of a key and `with` for those of a key that takes values.
    pub fn text(
        &self,
        say: &dyn Fn(&str) -> String,
        with: &dyn Fn(&str, &[String]) -> String,
    ) -> String {
        match self {
            Self::Raw(text) => text.clone(),
            Self::Key(key) => say(key),
            Self::Args(key, args) => {
                let values: Vec<String> = args
                    .iter()
                    .map(|arg| match arg {
                        Arg::Text(text) => text.clone(),
                        Arg::Key(key) => say(key),
                        Arg::Word(word) => word.text(say, with),
                    })
                    .collect();
                with(key, &values)
            }
            Self::List(words, more) => {
                let shown: Vec<String> = words.iter().map(|word| word.text(say, with)).collect();
                match more {
                    0 => shown.join(", "),
                    more => format!("{} +{more}", shown.join(", ")),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_with_values_takes_the_words_of_the_values_that_are_keys() {
        let word = Word::args(
            "setup.video.cornerAxis.x",
            vec![Arg::Key("setup.video.cornerName.topLeft")],
        );
        let say = |key: &str| format!("<{key}>");
        let with = |key: &str, values: &[String]| format!("{key}({})", values.join(","));
        assert_eq!(
            word.text(&say, &with),
            "setup.video.cornerAxis.x(<setup.video.cornerName.topLeft>)"
        );
        assert_eq!(
            word.keys(),
            [
                ("setup.video.cornerAxis.x", 1),
                ("setup.video.cornerName.topLeft", 0)
            ]
        );
    }

    #[test]
    fn a_summary_names_two_and_counts_the_rest() {
        let say = |key: &str| key.to_owned();
        let with = |key: &str, _: &[String]| key.to_owned();
        let name = |keys: &[&'static str]| {
            Word::summary(
                keys.iter().map(|k| Word::Key(k)).collect(),
                Word::Key("none"),
            )
        };
        assert_eq!(name(&[]).text(&say, &with), "none");
        assert_eq!(name(&["a", "b"]).text(&say, &with), "a, b");
        assert_eq!(name(&["a", "b", "c", "d"]).text(&say, &with), "a, b +2");
        assert_eq!(name(&["a", "b", "c"]).keys(), [("a", 0), ("b", 0)]);
    }
}
