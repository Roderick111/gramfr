use std::sync::OnceLock;

use regex::{Captures, Regex};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(transparent)]
struct Matcher {
    pattern: String,
    #[serde(skip)]
    regex: OnceLock<Regex>,
}

impl Matcher {
    fn regex(&self) -> &Regex {
        self.regex.get_or_init(|| {
            Regex::new(&self.pattern).unwrap_or_else(|error| {
                panic!("invalid exported regex {:?}: {error}", self.pattern)
            })
        })
    }
}

#[derive(Deserialize)]
pub(super) struct Pattern {
    pattern: Matcher,
    assertions: Vec<Assertion>,
    references: Vec<Reference>,
}

#[derive(Deserialize)]
struct Assertion {
    capture: String,
    pattern: Matcher,
    before: bool,
    positive: bool,
    width: Option<usize>,
}

#[derive(Deserialize)]
struct Reference {
    capture: String,
    group: String,
    ignore_case: bool,
}

impl Pattern {
    fn accepts(&self, captures: &Captures<'_>, text: &str) -> bool {
        self.assertions.iter().all(|assertion| {
            let Some(mark) = captures.name(&assertion.capture) else {
                return true;
            };
            let context = if assertion.before {
                let end = mark.start();
                let width = assertion.width.expect("lookbehind has fixed width");
                let start = if width == 0 {
                    end
                } else {
                    text[..end]
                        .char_indices()
                        .rev()
                        .nth(width - 1)
                        .map_or(0, |(index, _)| index)
                };
                &text[start..end]
            } else {
                &text[mark.end()..]
            };
            assertion.pattern.regex().is_match(context) == assertion.positive
        }) && self.references.iter().all(|reference| {
            let Some(actual) = captures.name(&reference.capture) else {
                return true;
            };
            captures.name(&reference.group).is_some_and(|expected| {
                actual.as_str() == expected.as_str()
                    || reference.ignore_case
                        && actual.as_str().to_lowercase() == expected.as_str().to_lowercase()
            })
        })
    }

    pub(super) fn captures<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Captures<'a>> + 'a {
        let mut at = 0;
        std::iter::from_fn(move || {
            while at <= text.len() {
                let captures = self.pattern.regex().captures_at(text, at)?;
                let whole = captures.get(0).expect("regex has a whole match");
                let accepted = self.accepts(&captures, text);
                let retry = !accepted && !self.references.is_empty();
                at = if retry || whole.is_empty() {
                    whole.start()
                        + text[whole.start()..]
                            .chars()
                            .next()
                            .map_or(1, char::len_utf8)
                } else {
                    whole.end()
                };
                if accepted {
                    return Some(captures);
                }
            }
            None
        })
    }

    pub(super) fn is_match(&self, text: &str) -> bool {
        if self.assertions.is_empty() && self.references.is_empty() {
            self.pattern.regex().is_match(text)
        } else {
            self.captures(text).next().is_some()
        }
    }
}

pub(super) fn group<'a>(captures: &'a Captures<'a>, index: usize) -> Option<regex::Match<'a>> {
    if index == 0 {
        captures.get(0)
    } else {
        captures.name(&format!("g{index}"))
    }
}
