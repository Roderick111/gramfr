use std::{borrow::Cow, sync::LazyLock};

use regex::{Captures, Regex};
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use crate::GrammalecteOptions;

use super::{
    MappedText, dictionary_readings,
    pattern::{Pattern, group},
};

pub(super) struct Context<'a> {
    pub text: &'a MappedText<'a>,
    pub captures: &'a Captures<'a>,
    pub memo: bool,
    pub options: &'a GrammalecteOptions,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Value {
    Literal {
        value: String,
    },
    Group {
        index: usize,
    },
    Context {
        before: bool,
        index: usize,
        original: bool,
    },
    Neighbor {
        after: bool,
        index: usize,
    },
    Concat {
        left: Box<Self>,
        right: Box<Self>,
    },
    Slice {
        value: Box<Self>,
        start: Option<isize>,
        end: Option<isize>,
    },
    Case {
        value: Box<Self>,
        method: Case,
    },
    Replace {
        value: Box<Self>,
        old: String,
        new: String,
    },
    StripEnd {
        value: Box<Self>,
        chars: Option<String>,
    },
    Inclusive {
        value: Box<Self>,
    },
    Number {
        value: Box<Self>,
        unit: bool,
    },
    Standard {
        value: Box<Self>,
    },
    UndoLigature {
        value: Box<Self>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Case {
    Upper,
    Lower,
    Capitalize,
}

fn slice(value: &str, start: Option<isize>, end: Option<isize>) -> &str {
    let length = value.chars().count() as isize;
    let byte = |index: isize| {
        let index = if index < 0 { length + index } else { index }.clamp(0, length);
        value
            .char_indices()
            .nth(index as usize)
            .map_or(value.len(), |(offset, _)| offset)
    };
    let start = byte(start.unwrap_or(0));
    &value[start..byte(end.unwrap_or(length)).max(start)]
}

pub(super) fn capitalize(value: &str) -> String {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    first
        .to_uppercase()
        .chain(chars.flat_map(char::to_lowercase))
        .collect()
}

impl Value {
    pub(super) fn render<'a>(&'a self, context: &'a Context<'_>) -> Option<Cow<'a, str>> {
        Some(match self {
            Self::Literal { value } => Cow::Borrowed(value),
            Self::Group { index } => Cow::Borrowed(group(context.captures, *index)?.as_str()),
            Self::Context {
                before,
                index,
                original,
            } => {
                let matched = group(context.captures, *index)?;
                let byte = if *before {
                    matched.start()
                } else {
                    matched.end()
                };
                let (text, byte) = if *original {
                    let scalar = context.text.scalar_at(byte)?;
                    (
                        context.text.original,
                        context.text.source[scalar] - context.text.source[0],
                    )
                } else {
                    (context.text.working.as_str(), byte)
                };
                Cow::Borrowed(if *before {
                    &text[..byte]
                } else {
                    &text[byte..]
                })
            }
            Self::Neighbor { after, index } => {
                let matched = group(context.captures, *index)?;
                static NEXT: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"^ +([\w-]+)").unwrap());
                static PREVIOUS: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"([\w-]+) +$").unwrap());
                let captures = if *after {
                    NEXT.captures(&context.text.working[matched.end()..])
                } else {
                    PREVIOUS.captures(&context.text.working[..matched.start()])
                };
                Cow::Borrowed(
                    captures
                        .and_then(|caps| caps.get(1))
                        .map_or("", |matched| matched.as_str()),
                )
            }
            Self::Concat { left, right } => {
                let mut value = left.render(context)?.into_owned();
                value.push_str(&right.render(context)?);
                Cow::Owned(value)
            }
            Self::Slice { value, start, end } => {
                Cow::Owned(slice(&value.render(context)?, *start, *end).to_owned())
            }
            Self::Case { value, method } => {
                let value = value.render(context)?;
                Cow::Owned(match method {
                    Case::Upper => value.to_uppercase(),
                    Case::Lower => value.to_lowercase(),
                    Case::Capitalize => capitalize(&value),
                })
            }
            Self::Replace { value, old, new } => {
                Cow::Owned(value.render(context)?.replace(old, new))
            }
            Self::StripEnd { value, chars } => {
                let value = value.render(context)?;
                Cow::Owned(
                    chars
                        .as_ref()
                        .map_or_else(
                            || value.trim_end(),
                            |chars| value.trim_end_matches(|ch| chars.contains(ch)),
                        )
                        .to_owned(),
                )
            }
            Self::Inclusive { value } => Cow::Owned(
                value
                    .render(context)?
                    .replace(['(', ')', '.', '•', '–', '—', '/'], "·")
                    .replace("èr·", "er·")
                    .replace("ÈR·", "ER·"),
            ),
            Self::Number { value, unit } => {
                Cow::Owned(format_number(&value.render(context)?, *unit))
            }
            Self::Standard { value } => Cow::Owned(format_standard(&value.render(context)?)),
            Self::UndoLigature { value } => Cow::Owned(value.render(context)?.nfkc().collect()),
        })
    }
}

fn format_number(number: &str, unit: bool) -> String {
    let length = number.chars().count();
    if length < 4 {
        return number.to_owned();
    }
    let group = |number: &str, size| {
        let length = number.chars().count();
        let mut result = String::new();
        for (index, ch) in number.chars().enumerate() {
            if index != 0 && (length - index).is_multiple_of(size) {
                result.push('\u{a0}');
            }
            result.push(ch);
        }
        result
    };
    if let Some((whole, fraction)) = number.split_once(',') {
        return format!("{},{fraction}", group(whole, 3));
    }
    let mut result = vec![group(number, 3)];
    if !unit {
        if number.chars().all(|ch| matches!(ch, '0' | '1')) {
            result.push(group(number, 4));
        }
        if length == 10 {
            if number.starts_with('0') {
                result.push(group(number, 2));
                if ["047", "048", "049"]
                    .iter()
                    .any(|prefix| number.starts_with(prefix))
                {
                    result.push(format!(
                        "{} {} {} {}",
                        slice(number, None, Some(4)),
                        slice(number, Some(4), Some(6)),
                        slice(number, Some(6), Some(8)),
                        slice(number, Some(8), None)
                    ));
                }
                result.push(format!(
                    "{} {} {} {}",
                    slice(number, None, Some(3)),
                    slice(number, Some(3), Some(6)),
                    slice(number, Some(6), Some(8)),
                    slice(number, Some(8), None)
                ));
            }
            result.push(format!(
                "{} {}-{}",
                slice(number, None, Some(4)),
                slice(number, Some(4), Some(7)),
                slice(number, Some(7), None)
            ));
        } else if length == 9 && number.starts_with('0') {
            result.push(format!(
                "{} {} {} {}",
                slice(number, None, Some(3)),
                slice(number, Some(3), Some(5)),
                slice(number, Some(5), Some(7)),
                slice(number, Some(7), None)
            ));
            result.push(format!(
                "{} {} {} {}",
                slice(number, None, Some(2)),
                slice(number, Some(2), Some(5)),
                slice(number, Some(5), Some(7)),
                slice(number, Some(7), None)
            ));
        }
    }
    result.join("|")
}

fn format_standard(value: &str) -> String {
    static STANDARD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^NF[  -]?(C|E|P|Q|S|X|Z|EN(?:[  -]ISO)?)[  -]?([0-9]+(?:[/‑-][0-9]+)?)")
            .unwrap()
    });
    STANDARD.captures(value).map_or_else(String::new, |caps| {
        format!(
            "NF {} {}",
            caps[1].to_uppercase().replace([' ', '-'], " "),
            caps[2].replace(['/', '-'], "‑")
        )
    })
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Predicate {
    All {
        items: Vec<Self>,
    },
    Any {
        items: Vec<Self>,
    },
    Not {
        item: Box<Self>,
    },
    Memo,
    Option {
        name: String,
    },
    Equal {
        left: Value,
        right: Value,
    },
    Length {
        value: Value,
        count: usize,
        comparison: Comparison,
    },
    Search {
        value: Value,
        pattern: Pattern,
    },
    Valid {
        value: Value,
    },
    Unit {
        value: Value,
    },
    Date {
        day: Value,
        month: Value,
        year: Value,
    },
    Morph {
        value: Value,
        positive: Pattern,
        negative: Option<Pattern>,
    },
    Test {
        value: Value,
        method: Test,
        argument: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Comparison {
    Equal,
    Greater,
    Less,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Test {
    Isdigit,
    Isupper,
    Isalpha,
    Istitle,
    Startswith,
    Endswith,
}

impl Predicate {
    pub(super) fn evaluate(&self, context: &Context<'_>) -> Option<bool> {
        Some(match self {
            Self::All { items } => {
                for item in items {
                    if !item.evaluate(context)? {
                        return Some(false);
                    }
                }
                true
            }
            Self::Any { items } => {
                for item in items {
                    if item.evaluate(context)? {
                        return Some(true);
                    }
                }
                false
            }
            Self::Not { item } => !item.evaluate(context)?,
            Self::Memo => context.memo,
            Self::Option { name } => context.options.enabled(name),
            Self::Equal { left, right } => left.render(context)? == right.render(context)?,
            Self::Length {
                value,
                count,
                comparison,
            } => {
                let length = value.render(context)?.chars().count();
                match comparison {
                    Comparison::Equal => length == *count,
                    Comparison::Greater => length > *count,
                    Comparison::Less => length < *count,
                }
            }
            Self::Search { value, pattern } => pattern.is_match(&value.render(context)?),
            Self::Valid { value } => {
                crate::morphology::dictionary_contains(&value.render(context)?)
            }
            Self::Unit { value } => {
                let value = value.render(context)?;
                let len = value.chars().count();
                let mut chars = value.chars();
                let starts_lowercase = chars.next().is_some_and(char::is_lowercase);
                value.contains(|ch| "µ/⁰¹²³⁴⁵⁶⁷⁸⁹Ωℓ·".contains(ch))
                    || (2..16).contains(&len)
                        && starts_lowercase
                        && (!chars.as_str().contains(char::is_lowercase)
                            || chars.as_str().contains(|ch: char| ch.is_ascii_digit())
                            || chars.as_str().contains(char::is_uppercase))
            }
            Self::Date { day, month, year } => {
                let day: u32 = day.render(context)?.parse().ok()?;
                let month: usize = month.render(context)?.parse().ok()?;
                let year: u32 = year.render(context)?.parse().ok()?;
                let leap = year.is_multiple_of(4)
                    && (!year.is_multiple_of(100) || year.is_multiple_of(400));
                let days = [
                    0,
                    31,
                    28 + u32::from(leap),
                    31,
                    30,
                    31,
                    30,
                    31,
                    31,
                    30,
                    31,
                    30,
                    31,
                ];
                (1..=9999).contains(&year)
                    && day > 0
                    && days.get(month).is_some_and(|&last| day <= last)
            }
            Self::Morph {
                value,
                positive,
                negative,
            } => {
                let readings = dictionary_readings(&value.render(context)?);
                readings.iter().any(|reading| positive.is_match(reading))
                    && !negative.as_ref().is_some_and(|negative| {
                        readings.iter().any(|reading| negative.is_match(reading))
                    })
            }
            Self::Test {
                value,
                method,
                argument,
            } => {
                let value = value.render(context)?;
                match method {
                    Test::Isdigit => !value.is_empty() && value.chars().all(char::is_numeric),
                    Test::Isupper => {
                        value.contains(char::is_uppercase) && !value.contains(char::is_lowercase)
                    }
                    Test::Isalpha => !value.is_empty() && value.chars().all(char::is_alphabetic),
                    Test::Istitle => {
                        capitalize(&value) == value && value.contains(char::is_uppercase)
                    }
                    Test::Startswith => value.starts_with(argument),
                    Test::Endswith => value.ends_with(argument),
                }
            }
        })
    }
}
