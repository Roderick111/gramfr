use std::{borrow::Cow, sync::OnceLock};

use regex::Regex;
use serde::Deserialize;

use super::{GraphToken, SentenceText, calendar, dictionary_readings, inflections};
use crate::{GrammalecteOptions, document::match_case};

#[derive(Deserialize)]
#[serde(transparent)]
pub(super) struct Pattern {
    source: String,
    #[serde(skip)]
    compiled: OnceLock<Regex>,
}

impl Pattern {
    fn compiled(&self) -> &Regex {
        self.compiled
            .get_or_init(|| Regex::new(&self.source).expect("exported condition regex is valid"))
    }

    pub(super) fn matches(&self, value: &str) -> bool {
        self.compiled().is_match(value)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.source.is_empty()
    }

    pub(super) fn replace(&self, value: &str, replacement: &str, use_regex: bool) -> String {
        if use_regex {
            self.compiled()
                .replace_all(value, regex::NoExpand(replacement))
                .into_owned()
        } else {
            value.replace(&self.source, replacement)
        }
    }
}

pub(super) fn morphology_matches(
    readings: &[String],
    positive: &Pattern,
    negative: &Pattern,
) -> bool {
    if readings.is_empty() {
        return false;
    }
    if negative.source == "*" {
        return readings.iter().all(|reading| positive.matches(reading));
    }
    (negative.is_empty() || !readings.iter().any(|reading| negative.matches(reading)))
        && readings.iter().any(|reading| positive.matches(reading))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Anchor {
    First,
    Last,
}

#[derive(Deserialize)]
pub(super) struct TokenRef {
    anchor: Anchor,
    offset: isize,
    clamp: bool,
}

pub(super) struct Context<'a, 'source> {
    pub tokens: &'a [GraphToken<'source>],
    pub source: &'source str,
    pub sentence: &'a SentenceText<'source>,
    pub first: usize,
    pub last: usize,
    pub memo: bool,
    pub options: &'a GrammalecteOptions,
}

impl TokenRef {
    pub(super) fn resolve(&self, context: &Context<'_, '_>) -> Option<usize> {
        let anchor = match self.anchor {
            Anchor::First => context.first,
            Anchor::Last => context.last,
        };
        let raw = isize::try_from(anchor).ok()?.checked_add(self.offset)?;
        let length = isize::try_from(context.tokens.len()).ok()?;
        let index = if self.clamp {
            raw.clamp(0, length - 1)
        } else if raw < 0 {
            raw + length
        } else {
            raw
        };
        usize::try_from(index)
            .ok()
            .filter(|&index| index < context.tokens.len())
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Text {
    Literal {
        value: String,
    },
    Token {
        token: TokenRef,
    },
    Concat {
        parts: Vec<Self>,
    },
    Replace {
        value: Box<Self>,
        old: String,
        new: String,
    },
    Lower {
        value: Box<Self>,
    },
    Capitalize {
        value: Box<Self>,
    },
    Slice {
        value: Box<Self>,
        start: Option<isize>,
        end: Option<isize>,
    },
    Infinitive {
        value: Box<Self>,
    },
    Conjugate {
        value: Box<Self>,
        person: Box<Self>,
        compound: bool,
    },
    ConjugateFrom {
        lemma: Box<Self>,
        value: Box<Self>,
        person: Option<Box<Self>>,
    },
    Suggestions {
        parts: Vec<Self>,
    },
    Weekday {
        day: Box<Self>,
        month: Box<Self>,
        year: Box<Self>,
    },
    Tense {
        value: Box<Self>,
        tense: Box<Self>,
        person: Box<Self>,
    },
    Imperative {
        value: Box<Self>,
        compound: bool,
    },
    Participle {
        value: Box<Self>,
        pattern: Option<Box<Self>>,
    },
    Mode {
        value: Box<Self>,
        mode: Box<Self>,
        subject: Box<Self>,
    },
    Nominal {
        value: Box<Self>,
        plural: bool,
        keep: bool,
    },
    Gender {
        value: Box<Self>,
        feminine: bool,
        plural: bool,
        #[serde(default)]
        phonetic: bool,
        phonetic_value: Option<Box<Self>>,
    },
    Agree {
        destination: TokenRef,
        reference: TokenRef,
    },
    AgreeWord {
        value: Box<Self>,
        reference: Box<Self>,
    },
    SwitchGender {
        value: Box<Self>,
        plural: Option<bool>,
    },
    SwitchNumber {
        value: Box<Self>,
    },
    Demonstrative {
        value: Box<Self>,
    },
    Article {
        value: Box<Self>,
    },
    Similar {
        value: Box<Self>,
        pattern: Pattern,
        substitute: bool,
        compound: bool,
    },
}

impl Text {
    pub(super) fn render<'a>(&'a self, context: &'a Context<'_, '_>) -> Option<Cow<'a, str>> {
        Some(match self {
            Self::Literal { value } => Cow::Borrowed(value),
            Self::Token { token } => Cow::Borrowed(&context.tokens[token.resolve(context)?].value),
            Self::Concat { parts } => {
                let mut result = String::new();
                for text in parts {
                    result.push_str(&text.render(context)?);
                }
                Cow::Owned(result)
            }
            Self::Replace { value, old, new } => {
                Cow::Owned(value.render(context)?.replace(old, new))
            }
            Self::Lower { value } => Cow::Owned(value.render(context)?.to_lowercase()),
            Self::Capitalize { value } => {
                let value = value.render(context)?;
                Cow::Owned(match_case("Aa", &value.to_lowercase()))
            }
            Self::Slice { value, start, end } => {
                Cow::Owned(slice(&value.render(context)?, *start, *end).to_owned())
            }
            Self::Infinitive { value } => {
                Cow::Owned(inflections::infinitive(&value.render(context)?))
            }
            Self::Conjugate {
                value,
                person,
                compound,
            } => Cow::Owned(inflections::conjugate(
                &value.render(context)?,
                &person.render(context)?,
                *compound,
            )),
            Self::ConjugateFrom {
                lemma,
                value,
                person,
            } => {
                let person = match person {
                    Some(person) => Some(person.render(context)?),
                    None => None,
                };
                Cow::Owned(inflections::conjugate_from(
                    &lemma.render(context)?,
                    &value.render(context)?,
                    person.as_deref(),
                ))
            }
            Self::Suggestions { parts } => {
                let parts: Option<Vec<_>> = parts
                    .iter()
                    .map(|part| part.render(context).map(Cow::into_owned))
                    .collect();
                let [primary, extra] = parts?.try_into().ok()?;
                let mut suggestions: Vec<_> = primary
                    .split('|')
                    .filter(|value| !value.is_empty())
                    .collect();
                if !extra.is_empty() && !suggestions.contains(&extra.as_str()) {
                    suggestions.push(&extra);
                }
                Cow::Owned(suggestions.join("|"))
            }
            Self::Weekday { day, month, year } => Cow::Borrowed(
                calendar::weekday(
                    &day.render(context)?,
                    &month.render(context)?,
                    &year.render(context)?,
                )
                .unwrap_or(""),
            ),
            Self::Tense {
                value,
                tense,
                person,
            } => Cow::Owned(inflections::tense(
                &value.render(context)?,
                &tense.render(context)?,
                &person.render(context)?,
            )),
            Self::Imperative { value, compound } => {
                Cow::Owned(inflections::imperative(&value.render(context)?, *compound))
            }
            Self::Participle { value, pattern } => {
                let pattern = match pattern {
                    Some(pattern) => Some(pattern.render(context)?),
                    None => None,
                };
                Cow::Owned(inflections::participle(
                    &value.render(context)?,
                    pattern.as_deref(),
                ))
            }
            Self::Mode {
                value,
                mode,
                subject,
            } => Cow::Owned(inflections::mode(
                &value.render(context)?,
                &mode.render(context)?,
                &subject.render(context)?,
            )),
            Self::Nominal {
                value,
                plural,
                keep,
            } => Cow::Owned(inflections::nominal(
                &value.render(context)?,
                *plural,
                *keep,
            )),
            Self::Gender {
                value,
                feminine,
                plural,
                phonetic,
                phonetic_value,
            } => {
                let phonetic = match phonetic_value {
                    Some(argument) => !argument.render(context)?.is_empty(),
                    None => *phonetic,
                };
                Cow::Owned(inflections::gender(
                    &value.render(context)?,
                    *feminine,
                    *plural,
                    phonetic,
                ))
            }
            Self::Agree {
                destination,
                reference,
            } => {
                let value = context.tokens[destination.resolve(context)?].value.as_ref();
                context.tokens[reference.resolve(context)?]
                    .with_morphology(|readings| agree_suggestion(value, readings))
            }
            Self::AgreeWord { value, reference } => Cow::Owned(
                agree_suggestion(
                    &value.render(context)?,
                    &dictionary_readings(&reference.render(context)?),
                )
                .into_owned(),
            ),
            Self::SwitchGender { value, plural } => {
                Cow::Owned(inflections::switch_gender(&value.render(context)?, *plural))
            }
            Self::SwitchNumber { value } => {
                Cow::Owned(inflections::switch_number(&value.render(context)?))
            }
            Self::Demonstrative { value } => {
                let value = value.render(context)?;
                let first = value.chars().next().and_then(|ch| ch.to_lowercase().next());
                Cow::Borrowed(match first {
                    Some(ch) if "aeéèêiouyâîï".contains(ch) => "cet",
                    Some('h') => "ce|cet",
                    _ => "ce",
                })
            }
            Self::Article { value } => Cow::Borrowed(
                if crate::analyze(&value.render(context)?)
                    .iter()
                    .any(|reading| reading.tags.contains(":p"))
                {
                    "les|la"
                } else {
                    "la"
                },
            ),
            Self::Similar {
                value,
                pattern,
                substitute,
                compound,
            } => Cow::Owned(inflections::similar(
                &value.render(context)?,
                |reading| pattern.is_empty() || pattern.matches(reading),
                *substitute,
                *compound,
            )),
        })
    }
}

pub(super) fn slice(value: &str, start: Option<isize>, end: Option<isize>) -> &str {
    let length = value.chars().count() as isize;
    let offset = |position: isize| {
        let bounded = if position < 0 {
            position + length
        } else {
            position
        }
        .clamp(0, length);
        value
            .char_indices()
            .nth(bounded as usize)
            .map_or(value.len(), |(index, _)| index)
    };
    let start = offset(start.unwrap_or(0));
    let end = offset(end.unwrap_or(length)).max(start);
    &value[start..end]
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum MorphMode {
    Token,
    Dictionary,
    Verb,
    Multi,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Position {
    On,
    Before,
    After,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StringTest {
    Isupper,
    Islower,
    Istitle,
    Isdigit,
    Startswith,
    Endswith,
    Regex,
}

fn is_title(value: &str) -> bool {
    let mut cased = false;
    let mut previous_cased = false;
    for ch in value.chars() {
        if ch.is_uppercase() {
            if previous_cased {
                return false;
            }
            cased = true;
            previous_cased = true;
        } else if ch.is_lowercase() {
            if !previous_cased {
                return false;
            }
        } else {
            previous_cased = false;
        }
    }
    cased
}

fn verb_part(value: &str) -> &str {
    static COMPOUND: OnceLock<Regex> = OnceLock::new();
    let Some(last_hyphen) = value.rfind('-') else {
        return slice(value, None, Some(-1));
    };
    if let Some((verb, _)) = value.split_once("-t-") {
        return verb;
    }
    let compound = COMPOUND.get_or_init(|| {
        Regex::new(r"-l(?:es?|a)-(?:[mt]oi|nous|leur)$|(?:[nv]ous|lui|leur)-en$")
            .expect("compound verb pattern is valid")
    });
    if let Some((verb, _)) = value[..last_hyphen].rsplit_once('-')
        && compound.is_match(value)
    {
        return verb;
    }
    &value[..last_hyphen]
}

fn gender_number(readings: &[String]) -> (char, char) {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    let pattern =
        PATTERN.get_or_init(|| Regex::new(r":[mfe]:[spi]").expect("valid agreement pattern"));
    let (mut gender, mut number) = (' ', ' ');
    for reading in readings {
        if let Some(result) = pattern.find(reading) {
            let bytes = result.as_str().as_bytes();
            let (next_gender, next_number) = (char::from(bytes[1]), char::from(bytes[3]));
            gender = if gender == ' ' || gender == next_gender {
                next_gender
            } else {
                'e'
            };
            number = if number == ' ' || number == next_number {
                next_number
            } else {
                'i'
            };
        }
    }
    (gender, number)
}

fn agree_suggestion<'a>(value: &'a str, readings: &[String]) -> Cow<'a, str> {
    match gender_number(readings) {
        (gender @ ('m' | 'f'), number) => Cow::Owned(inflections::gender(
            value,
            gender == 'f',
            number == 'p',
            false,
        )),
        ('e', 's') => Cow::Owned(inflections::nominal(value, false, true)),
        ('e', 'p') => Cow::Owned(inflections::nominal(value, true, false)),
        ('e', _) => Cow::Borrowed(value),
        _ => Cow::Borrowed(""),
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Condition {
    All {
        items: Vec<Self>,
    },
    Any {
        items: Vec<Self>,
    },
    Not {
        item: Box<Self>,
    },
    Constant {
        value: bool,
    },
    Memo,
    Option {
        name: String,
    },
    Date {
        weekday: Option<Box<Text>>,
        day: Box<Text>,
        month: Box<Text>,
        year: Box<Text>,
    },
    Equal {
        left: Text,
        right: Text,
    },
    Value {
        token: TokenRef,
        values: String,
        start: Option<isize>,
        end: Option<isize>,
    },
    Morph {
        token: TokenRef,
        mode: MorphMode,
        positive: Pattern,
        negative: Pattern,
        start: Option<isize>,
        end: Option<isize>,
    },
    MorphPair {
        left: TokenRef,
        right: TokenRef,
        separator: String,
        positive: Pattern,
        negative: Pattern,
        store: bool,
    },
    Analyse {
        value: Text,
        positive: Pattern,
        negative: Pattern,
    },
    HasGender {
        value: Text,
        feminine: bool,
    },
    Look {
        token: TokenRef,
        before: bool,
        original: bool,
        pattern: Pattern,
    },
    Space {
        left: TokenRef,
        right: TokenRef,
        minimum: isize,
        maximum: Option<isize>,
    },
    Tag {
        token: TokenRef,
        tag: String,
        position: Position,
    },

    Agreement {
        left: TokenRef,
        right: TokenRef,
        need_adjective: bool,
    },
    Apposition {
        left: Text,
        right: Text,
    },
    Meta {
        token: TokenRef,
        token_type: String,
    },
    TextTest {
        value: Text,
        test: StringTest,
        pattern: Pattern,
    },
    LengthAbove {
        value: Text,
        minimum: usize,
    },
    HasSimilar {
        value: Text,
        pattern: Pattern,
    },
    Valid {
        value: Text,
    },
}

impl Condition {
    pub(super) fn evaluate(&self, context: &Context<'_, '_>) -> Option<bool> {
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
            Self::Constant { value } => *value,
            Self::Memo => context.memo,
            Self::Option { name } => context.options.enabled(name),
            Self::Date {
                weekday,
                day,
                month,
                year,
            } => {
                let actual = calendar::weekday(
                    &day.render(context)?,
                    &month.render(context)?,
                    &year.render(context)?,
                );
                if let Some(weekday) = weekday {
                    let expected = weekday.render(context)?.to_lowercase();
                    actual.is_none_or(|actual| actual == expected)
                } else {
                    actual.is_some()
                }
            }
            Self::Equal { left, right } => left.render(context)? == right.render(context)?,
            Self::Value {
                token,
                values,
                start,
                end,
            } => {
                let value = context.tokens[token.resolve(context)?].value.as_ref();
                let selected = if start.is_some() {
                    slice(value, *start, *end)
                } else {
                    value
                };
                if selected.is_empty() {
                    return Some(values.contains("||"));
                }
                let alternatives = values.split('|');
                alternatives
                    .clone()
                    .any(|alternative| alternative == selected)
                    || value.starts_with(char::is_uppercase) && {
                        let lower = selected.to_lowercase();
                        let title = match_case("A", &lower);
                        alternatives.into_iter().any(|alternative| {
                            alternative == lower
                                || !value.contains(char::is_lowercase) && alternative == title
                        })
                    }
            }
            Self::Morph {
                token,
                mode,
                positive,
                negative,
                start,
                end,
            } => {
                let token = &context.tokens[token.resolve(context)?];
                if matches!(mode, MorphMode::Multi) {
                    return Some(morphology_matches(token.multi_readings, positive, negative));
                }
                let value = match mode {
                    MorphMode::Verb => verb_part(&token.value),
                    _ if start.is_some() => slice(&token.value, *start, *end),
                    _ => &token.value,
                };
                if !matches!(mode, MorphMode::Dictionary)
                    && (token.override_morph.borrow().is_some() || value == token.value)
                {
                    token.with_morphology(|readings| {
                        morphology_matches(readings, positive, negative)
                    })
                } else {
                    morphology_matches(&dictionary_readings(value), positive, negative)
                }
            }
            Self::MorphPair {
                left,
                right,
                separator,
                positive,
                negative,
                store,
            } => {
                let left = &context.tokens[left.resolve(context)?];
                let right = &context.tokens[right.resolve(context)?];
                let readings =
                    dictionary_readings(&format!("{}{separator}{}", left.value, right.value));
                let matched = morphology_matches(&readings, positive, negative);
                if matched && *store {
                    left.set_morphology(readings);
                }
                matched
            }
            Self::Analyse {
                value,
                positive,
                negative,
            } => morphology_matches(
                &dictionary_readings(&value.render(context)?),
                positive,
                negative,
            ),
            Self::HasGender { value, feminine } => {
                inflections::has_gender(&value.render(context)?, *feminine)
            }
            Self::Look {
                token,
                before,
                original,
                pattern,
            } => {
                let token = &context.tokens[token.resolve(context)?];
                let sentence = context.sentence;
                if *original {
                    let range = if *before {
                        sentence.span.start..token.span.start
                    } else {
                        token.span.end..sentence.span.end
                    };
                    pattern.matches(context.source.get(range)?)
                } else {
                    let chars = if *before {
                        &sentence.working[..token.work_span.start]
                    } else {
                        &sentence.working[token.work_span.end..]
                    };
                    pattern.matches(&chars.iter().collect::<String>())
                }
            }
            Self::Space {
                left,
                right,
                minimum,
                maximum,
            } => {
                let left = context.tokens[left.resolve(context)?].span.end;
                let right = context.tokens[right.resolve(context)?].span.start;
                let gap = if right >= left {
                    context.source.get(left..right)?.chars().count() as isize
                } else {
                    -(context.source.get(right..left)?.chars().count() as isize)
                };
                gap >= *minimum && maximum.is_none_or(|maximum| gap <= maximum)
            }
            Self::Tag {
                token,
                tag,
                position,
            } => {
                let index = token.resolve(context)?;
                let tokens = match position {
                    Position::On => &context.tokens[index..=index],
                    Position::Before => &context.tokens[..index],
                    Position::After => &context.tokens[index + 1..],
                };
                tokens.iter().any(|token| token.tags.contains(tag.as_str()))
            }
            Self::Agreement {
                left,
                right,
                need_adjective,
            } => {
                let left = &context.tokens[left.resolve(context)?];
                let right = &context.tokens[right.resolve(context)?];
                left.with_morphology(|left| {
                    right.with_morphology(|right| {
                        if left.is_empty() || right.is_empty() {
                            true
                        } else if *need_adjective
                            && !right.iter().any(|entry| entry.contains(":A"))
                            && !left
                                .iter()
                                .any(|entry| entry.contains(":A") || entry.contains(":B"))
                        {
                            false
                        } else {
                            let (left_gender, left_number) = gender_number(left);
                            let (right_gender, right_number) = gender_number(right);
                            (left_gender == 'e'
                                || right_gender == 'e'
                                || left_gender == right_gender)
                                && (left_number == 'i'
                                    || right_number == 'i'
                                    || left_number == right_number)
                        }
                    })
                })
            }
            Self::Apposition { left, right } => {
                let right_word = right.render(context)?;
                if right_word.chars().count() < 2 {
                    true
                } else {
                    let right = dictionary_readings(&right_word);
                    !right.iter().any(|entry| entry.contains(":A"))
                        && right.iter().any(|entry| entry.contains(":N"))
                        && dictionary_readings(&left.render(context)?)
                            .iter()
                            .any(|entry| {
                                entry.contains(":Q")
                                    || entry.match_indices(":N").any(|(index, value)| {
                                        !entry[index + value.len()..].starts_with(":A")
                                    })
                            })
                }
            }
            Self::Meta { token, token_type } => {
                context.tokens[token.resolve(context)?].kind == token_type
            }
            Self::TextTest {
                value,
                test,
                pattern,
            } => {
                let value = value.render(context)?;
                match test {
                    StringTest::Isupper => {
                        value.contains(char::is_uppercase) && !value.contains(char::is_lowercase)
                    }
                    StringTest::Islower => {
                        value.contains(char::is_lowercase) && !value.contains(char::is_uppercase)
                    }
                    StringTest::Istitle => is_title(&value),
                    StringTest::Isdigit => !value.is_empty() && value.chars().all(char::is_numeric),
                    StringTest::Startswith => value.starts_with(&pattern.source),
                    StringTest::Endswith => value.ends_with(&pattern.source),
                    StringTest::Regex => pattern.matches(&value),
                }
            }
            Self::LengthAbove { value, minimum } => {
                value.render(context)?.chars().nth(*minimum).is_some()
            }
            Self::HasSimilar { value, pattern } => {
                inflections::has_similar(&value.render(context)?, |reading| {
                    pattern.is_empty() || pattern.matches(reading)
                })
            }
            Self::Valid { value } => {
                crate::morphology::dictionary_contains(&value.render(context)?)
            }
        })
    }
}
