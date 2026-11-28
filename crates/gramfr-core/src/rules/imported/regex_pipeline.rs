mod expressions;
mod pattern;

use std::{borrow::Cow, collections::BTreeMap, sync::LazyLock};

use regex::{Captures, Regex};
use serde::Deserialize;

use super::{Configuration, Errors, dictionary_readings, save_error};
use crate::{
    Category, Diagnostic, GrammalecteOptions, Rule, Span,
    document::{Document, Kind, match_case},
};

use expressions::{Context, Predicate, Value, capitalize};
use pattern::{Pattern, group};

#[derive(Deserialize)]
struct Program {
    options: BTreeMap<String, bool>,
    paragraph: Vec<RegexRule>,
    sentence: Vec<RegexRule>,
    sentence_late: Vec<RegexRule>,
}

static PROGRAM: LazyLock<Program> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../data/grammalecte-regex.json"))
        .expect("embedded regex program is valid")
});

pub(crate) fn default_options() -> impl Iterator<Item = (&'static str, bool)> {
    PROGRAM
        .options
        .iter()
        .map(|(name, &enabled)| (name.as_str(), enabled))
}

pub(crate) fn default_option(name: &str) -> Option<bool> {
    PROGRAM.options.get(name).copied()
}

pub(super) fn has_late_rules(options: &GrammalecteOptions) -> bool {
    PROGRAM
        .sentence_late
        .iter()
        .any(|rule| options.enabled(&rule.option))
}

#[derive(Deserialize)]
struct RegexRule {
    id: String,
    option: String,
    category: Category,
    priority: u8,
    case: bool,
    pattern: Pattern,
    actions: Vec<Action>,
}

impl RegexRule {
    fn rule(&'static self) -> Option<Rule> {
        let message = self.actions.iter().find_map(|action| match action {
            Action::Report { message, .. } => Some(message.as_str()),
            _ => None,
        })?;
        Some(Rule {
            id: &self.id,
            category: self.category,
            description: message,
        })
    }
}

pub(super) fn rules() -> impl Iterator<Item = Rule> {
    PROGRAM
        .paragraph
        .iter()
        .chain(&PROGRAM.sentence)
        .chain(&PROGRAM.sentence_late)
        .filter_map(RegexRule::rule)
}

pub(super) fn replaces_builtin(imported: &Diagnostic, builtin: &Diagnostic) -> bool {
    static IDS: LazyLock<std::collections::BTreeSet<&'static str>> =
        LazyLock::new(|| rules().map(|rule| rule.id).collect());
    if imported.category != builtin.category || !IDS.contains(imported.rule_id) {
        return false;
    }
    let outer = imported.span;
    let inner = builtin.span;
    if outer.start > inner.start
        || inner.end > outer.end
        || (inner.start == inner.end && inner.start == outer.end)
    {
        return false;
    }
    match builtin.rule_id {
        "repetition" => imported.rule_id == "doublon",
        "spacing" => {
            imported.rule_id.starts_with("esp_")
                || imported.rule_id.starts_with("nbsp_")
                || imported.rule_id.starts_with("typo_espace_")
        }
        "apostrophe" => {
            imported.rule_id.starts_with("apostrophe_")
                || imported.rule_id.starts_with("typo_apostrophe_")
        }
        "ellipsis" => imported.rule_id.starts_with("typo_points_"),
        _ => false,
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Action {
    Report {
        test: Option<Predicate>,
        group: usize,
        template: String,
        dynamic: Option<Value>,
        message: String,
    },
    Rewrite {
        test: Option<Predicate>,
        group: usize,
        template: String,
        dynamic: Option<Value>,
    },
    Gate {
        test: Option<Predicate>,
    },
    Memo {
        test: Option<Predicate>,
    },
    UnknownMemo,
}

fn expand(template: &str, captures: &Captures<'_>) -> String {
    static REFERENCES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\([0-9]+)").unwrap());
    REFERENCES
        .replace_all(template, |reference: &Captures<'_>| {
            reference[1]
                .parse()
                .ok()
                .and_then(|index| group(captures, index))
                .map_or("", |matched| matched.as_str())
        })
        .into_owned()
}

#[derive(Deserialize)]
struct Substitution {
    pattern: Pattern,
    replacement: String,
}

/// Apply the pinned Grammalecte formatter defaults to each line.
pub fn format_grammalecte(source: &str) -> String {
    static FORMATTER: LazyLock<Vec<Substitution>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../data/grammalecte-format.json"))
            .expect("embedded Grammalecte formatter is valid")
    });

    let mut formatted = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        let (body, ending) = line.strip_suffix("\r\n").map_or_else(
            || {
                line.strip_suffix('\n')
                    .map_or((line, ""), |body| (body, "\n"))
            },
            |body| (body, "\r\n"),
        );
        let mut current = Cow::Borrowed(body);
        for rule in &*FORMATTER {
            let mut captures = rule.pattern.captures(&current).peekable();
            if captures.peek().is_none() {
                continue;
            }
            let mut next = String::with_capacity(current.len());
            let mut start = 0;
            for capture in captures {
                let matched = capture.get(0).expect("whole match");
                next.push_str(&current[start..matched.start()]);
                next.push_str(&expand(&rule.replacement, &capture));
                start = matched.end();
            }
            next.push_str(&current[start..]);
            current = Cow::Owned(next);
        }
        formatted.push_str(&current);
        formatted.push_str(ending);
    }
    formatted
}

pub(super) struct MappedText<'a> {
    pub working: String,
    original: &'a str,
    source: Vec<usize>,
    offsets: Vec<usize>,
}

fn offsets(text: &str) -> Vec<usize> {
    text.char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect()
}

impl<'a> MappedText<'a> {
    fn new(original: &'a str, offset: usize) -> Self {
        let offsets = offsets(original);
        let source = offsets.iter().map(|index| offset + index).collect();
        Self {
            working: original.to_owned(),
            original,
            source,
            offsets,
        }
    }

    pub(super) fn scalar_at(&self, byte: usize) -> Option<usize> {
        self.offsets.binary_search(&byte).ok()
    }

    pub(super) fn sync_working(&mut self, working: &[char]) {
        self.working.clear();
        self.working.extend(working);
        self.offsets = offsets(&self.working);
    }

    pub(super) fn source_span(&self, span: Span) -> Span {
        Span::new(
            self.source[self.scalar_at(span.start).expect("start is char boundary")],
            self.source[self.scalar_at(span.end).expect("end is char boundary")],
        )
    }

    pub(super) fn window(&self, span: Span, doc: &'a str) -> Self {
        let start = self.scalar_at(span.start).expect("start is char boundary");
        let end = self.scalar_at(span.end).expect("end is char boundary");
        let source = self.source[start..=end].to_vec();
        let working = self.working[span.start..span.end].to_owned();
        let original = &doc[source[0]..source[end - start]];
        let offsets = offsets(&working);
        Self {
            working,
            original,
            source,
            offsets,
        }
    }

    fn normalize(&mut self) {
        static MASKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@{2,}").unwrap());
        self.working = self
            .working
            .chars()
            .map(|ch| match ch {
                '\u{a0}' | '\u{202f}' => ' ',
                '\'' => '’',
                '‐' | '‑' => '-',
                _ => ch,
            })
            .collect();
        self.working = MASKS
            .replace_all(&self.working, |captures: &Captures<'_>| {
                " ".repeat(captures[0].len())
            })
            .into_owned();
        self.offsets = offsets(&self.working);
    }
}

pub(super) fn paragraphs(document: &Document<'_>) -> impl Iterator<Item = Span> {
    let mut start = 0;
    document
        .tokens
        .iter()
        .filter(|token| token.kind == Kind::Newline)
        .map(move |token| {
            let span = Span::new(start, token.span.start);
            start = token.span.end;
            span
        })
        .chain(std::iter::once_with(move || {
            let start = document
                .tokens
                .iter()
                .rev()
                .find(|token| token.kind == Kind::Newline)
                .map_or(0, |token| token.span.end);
            Span::new(start, document.source.len())
        }))
}

pub(super) fn sentence_boundaries(source: &str) -> impl Iterator<Item = Span> {
    static DELIMITER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"[.?!…]+[»”’)]?[   ]+[»”’]?|[:;][   ]+"#).expect("valid sentence delimiter")
    });
    let ends = DELIMITER
        .find_iter(source)
        .filter(|matched| {
            matched.as_str().starts_with([':', ';'])
                || source[matched.end()..]
                    .trim_start_matches(|ch| "«\"“‘–—   ".contains(ch))
                    .starts_with(|ch| "ABCDEFGHIJKLMNOPQRSTUVWXYZÀÂÉÈÊÎÔÇ".contains(ch))
        })
        .map(|matched| matched.end())
        .chain(std::iter::once(source.len()));
    let mut start = 0;
    ends.map(move |end| Span::new(std::mem::replace(&mut start, end), end))
}

pub(super) fn paragraph<'a>(
    doc: &'a Document<'a>,
    span: Span,
    config: &Configuration<'_>,
    errors: &mut Errors,
) -> MappedText<'a> {
    let mut text = MappedText::new(&doc.source[span.start..span.end], span.start);
    if !text.working.trim().is_empty() {
        run(&mut text, PROGRAM.paragraph.iter(), doc, config, errors);
        text.normalize();
    }
    text
}

pub(super) fn sentence(
    text: &mut MappedText<'_>,
    doc: &Document<'_>,
    config: &Configuration<'_>,
    errors: &mut Errors,
    late: bool,
) {
    let rules = if late {
        &PROGRAM.sentence_late
    } else {
        &PROGRAM.sentence
    };
    debug_assert!(rules.iter().all(|rule| {
        !rule
            .actions
            .iter()
            .any(|action| matches!(action, Action::Rewrite { .. }))
    }));
    run(text, rules.iter(), doc, config, errors);
}

fn protected(doc: &Document<'_>, span: Span) -> bool {
    let index = doc
        .tokens
        .partition_point(|token| token.span.end <= span.start);
    doc.tokens[index..]
        .iter()
        .take_while(|token| token.span.start < span.end)
        .any(|token| token.kind == Kind::Protected)
}

fn run(
    text: &mut MappedText<'_>,
    rules: impl Iterator<Item = &'static RegexRule>,
    doc: &Document<'_>,
    config: &Configuration<'_>,
    errors: &mut Errors,
) {
    for rule in rules {
        if !config.options.enabled(&rule.option) {
            continue;
        }
        let metadata = rule.rule();
        let reports_enabled = metadata.is_some_and(config.enabled);
        if !reports_enabled
            && !rule
                .actions
                .iter()
                .any(|action| matches!(action, Action::Rewrite { .. }))
        {
            continue;
        }
        let mut edits = Vec::new();
        for captures in rule.pattern.captures(&text.working) {
            let mut memo = false;
            for action in &rule.actions {
                let context = Context {
                    text,
                    captures: &captures,
                    memo,
                    options: config.options,
                };
                let test = match action {
                    Action::Report { test, .. }
                    | Action::Rewrite { test, .. }
                    | Action::Gate { test }
                    | Action::Memo { test } => test,
                    Action::UnknownMemo => {
                        memo = false;
                        continue;
                    }
                };
                memo = test
                    .as_ref()
                    .map_or(Some(true), |test| test.evaluate(&context))
                    .unwrap_or(false);
                if !memo {
                    if matches!(action, Action::Gate { .. }) {
                        break;
                    }
                    continue;
                }
                match action {
                    Action::Report {
                        group: index,
                        template,
                        dynamic,
                        message,
                        ..
                    } if reports_enabled => {
                        let Some(selected) = group(&captures, *index) else {
                            continue;
                        };
                        let span = text.source_span(Span::new(selected.start(), selected.end()));
                        if protected(doc, span) {
                            continue;
                        }
                        let suggestions = if template == "_" {
                            Vec::new()
                        } else {
                            let replacement = if let Some(dynamic) = dynamic {
                                let Some(value) = dynamic.render(&context) else {
                                    continue;
                                };
                                value.into_owned()
                            } else {
                                expand(template, &captures)
                            };
                            if replacement.is_empty() && dynamic.is_some() {
                                Vec::new()
                            } else {
                                replacement
                                    .split('|')
                                    .map(|value| {
                                        if rule.case {
                                            match_case(selected.as_str(), value)
                                        } else {
                                            value.to_owned()
                                        }
                                    })
                                    .collect()
                            }
                        };
                        let metadata = metadata.expect("report rule metadata");
                        save_error(
                            errors,
                            rule.priority,
                            Diagnostic {
                                rule_id: metadata.id,
                                category: metadata.category,
                                span,
                                message: if message.contains('\\') {
                                    Cow::Owned(expand(message, &captures))
                                } else {
                                    Cow::Borrowed(message)
                                },
                                suggestions,
                            },
                        );
                    }
                    Action::Rewrite {
                        group: index,
                        template,
                        dynamic,
                        ..
                    } => {
                        let Some(selected) = group(&captures, *index) else {
                            continue;
                        };
                        let length = selected.as_str().chars().count();
                        let replacement = match template.as_str() {
                            "*" => " ".repeat(length),
                            "_" => "_".repeat(length),
                            "@" => "@".repeat(length),
                            _ => {
                                let value = if let Some(dynamic) = dynamic {
                                    let Some(value) = dynamic.render(&context) else {
                                        continue;
                                    };
                                    if rule.case
                                        && selected.as_str().starts_with(char::is_uppercase)
                                    {
                                        capitalize(&value)
                                    } else {
                                        value.into_owned()
                                    }
                                } else {
                                    expand(template, &captures)
                                };
                                value
                                    .chars()
                                    .chain(std::iter::repeat(' '))
                                    .take(length)
                                    .collect()
                            }
                        };
                        edits.push((selected.start(), selected.end(), replacement));
                    }
                    _ => {}
                }
            }
        }
        if !edits.is_empty() {
            // Capture byte indices describe the text at the start of this rule.
            edits.sort_by_key(|&(start, _, _)| start);
            let mut before = text.working.len();
            for (start, end, replacement) in edits.into_iter().rev() {
                if end <= before {
                    text.working.replace_range(start..end, &replacement);
                    before = start;
                }
            }
            text.offsets = offsets(&text.working);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentence_boundaries_include_closing_quotes_and_following_space() {
        let source = "« Tu viens ? » « Oui. » Voici la suite : une phrase.";
        let parts: Vec<_> = sentence_boundaries(source)
            .map(|span| &source[span.start..span.end])
            .collect();
        assert_eq!(
            parts,
            [
                "« Tu viens ? »",
                " « Oui. »",
                " Voici la suite : ",
                "une phrase."
            ]
        );
    }
}
