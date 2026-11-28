//! Offline French grammar, spelling and typography. All offsets are UTF-8 bytes.

mod dictionary;
mod document;
mod morphology;
mod rules;

use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

use document::Document;

pub use morphology::spelling::{
    contains as graphspell_contains, misspelled as graphspell_misspellings,
    suggest as graphspell_suggestions,
};
pub use morphology::{Analysis, analyze};
pub use rules::imported::format_grammalecte;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub(crate) const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Grammar,
    Spelling,
    Typography,
    Style,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Rule {
    pub id: &'static str,
    pub category: Category,
    pub description: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub rule_id: &'static str,
    pub category: Category,
    pub span: Span,
    pub message: Cow<'static, str>,
    pub suggestions: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct GrammalecteOptions {
    overrides: BTreeMap<String, bool>,
}

impl GrammalecteOptions {
    /// Return the available options and their pinned Python defaults.
    pub fn defaults() -> impl Iterator<Item = (&'static str, bool)> {
        rules::imported::default_options()
    }

    pub fn set(&mut self, name: &str, enabled: bool) -> bool {
        if rules::imported::default_option(name).is_none() {
            return false;
        }
        self.overrides.insert(name.to_owned(), enabled);
        true
    }

    pub(crate) fn enabled(&self, name: &str) -> bool {
        name.is_empty()
            || self
                .overrides
                .get(name)
                .copied()
                .or_else(|| rules::imported::default_option(name))
                .unwrap_or(false)
    }
}

#[derive(Clone, Debug)]
pub struct Checker {
    pub spelling: bool,
    pub typography: bool,
    pub style: bool,
    pub disabled_rules: BTreeSet<String>,
}

impl Default for Checker {
    fn default() -> Self {
        Self {
            spelling: true,
            typography: true,
            style: true,
            disabled_rules: BTreeSet::new(),
        }
    }
}

impl Checker {
    pub fn check(&self, source: &str) -> Vec<Diagnostic> {
        self.run(source, |_| true)
    }

    /// Check using the pinned Grammalecte rule pipeline and Graphspell dictionary.
    pub fn check_grammalecte(&self, source: &str, spelling_suggestions: bool) -> Vec<Diagnostic> {
        self.check_with_options(source, spelling_suggestions, &GrammalecteOptions::default())
    }

    pub fn check_with_options(
        &self,
        source: &str,
        spelling_suggestions: bool,
        options: &GrammalecteOptions,
    ) -> Vec<Diagnostic> {
        let document = Document::new(source);
        let mut diagnostics = Vec::new();
        rules::imported::check(
            &document,
            |rule| self.enabled(rule),
            options,
            &mut diagnostics,
            true,
        );
        if self.spelling && !self.disabled_rules.contains("spelling") {
            diagnostics.extend(
                graphspell_misspellings(source).map(|(_, word, span)| Diagnostic {
                    rule_id: "spelling",
                    category: Category::Spelling,
                    span,
                    message: Cow::Borrowed("Mot inconnu du dictionnaire français."),
                    suggestions: if spelling_suggestions {
                        graphspell_suggestions(word)
                    } else {
                        Vec::new()
                    },
                }),
            );
        }
        diagnostics.sort_by_key(|lint| (lint.span, lint.rule_id));
        diagnostics
    }

    fn enabled(&self, rule: Rule) -> bool {
        let enabled = match rule.category {
            Category::Grammar => true,
            Category::Spelling => self.spelling,
            Category::Typography => self.typography,
            Category::Style => self.style,
        };
        enabled && !self.disabled_rules.contains(rule.id)
    }

    fn run(&self, source: &str, include: impl Fn(Category) -> bool) -> Vec<Diagnostic> {
        let document = Document::new(source);
        let mut diagnostics = Vec::new();
        let enabled = |rule: Rule| include(rule.category) && self.enabled(rule);
        for linter in rules::LINTERS {
            if enabled(linter.rule) {
                (linter.check)(&document, linter.rule, &mut diagnostics);
            }
        }
        if include(Category::Grammar) || self.style && include(Category::Style) {
            rules::imported::check(
                &document,
                enabled,
                &GrammalecteOptions::default(),
                &mut diagnostics,
                false,
            );
        }
        diagnostics.sort_by_key(|lint| (lint.span, lint.rule_id));
        diagnostics
    }

    /// Apply typography edits in source order.
    pub fn format(&self, source: &str) -> String {
        let diagnostics = self.run(source, |category| category == Category::Typography);
        let mut formatted = String::with_capacity(source.len());
        let mut end = 0;
        for diagnostic in diagnostics {
            let span = diagnostic.span;
            if span.start < end {
                continue;
            }
            if let Some(replacement) = diagnostic.suggestions.first() {
                formatted.push_str(&source[end..span.start]);
                formatted.push_str(replacement);
                end = span.end;
            }
        }
        formatted.push_str(&source[end..]);
        formatted
    }
}

pub fn rules() -> impl Iterator<Item = Rule> {
    rules::LINTERS
        .iter()
        .map(|linter| linter.rule)
        .chain(rules::imported::rules())
}

pub fn is_spelled_correctly(word: &str) -> bool {
    dictionary::contains(word)
}

pub fn spelling_suggestions(word: &str) -> Vec<String> {
    dictionary::suggest(word)
}
