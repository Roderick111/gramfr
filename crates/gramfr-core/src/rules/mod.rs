mod grammar;
pub(crate) mod imported;
mod style;
mod typography;

use crate::{
    Category, Diagnostic, Rule, Span, dictionary,
    document::{Document, Kind},
};

pub(super) struct Linter {
    pub rule: Rule,
    pub check: fn(&Document<'_>, Rule, &mut Vec<Diagnostic>),
}

macro_rules! rule {
    ($id:literal, $category:ident, $description:literal, $check:path) => {
        Linter {
            rule: Rule {
                id: $id,
                category: Category::$category,
                description: $description,
            },
            check: $check,
        }
    };
}

pub(super) const LINTERS: &[Linter] = &[
    rule!(
        "spelling",
        Spelling,
        "Mot inconnu du dictionnaire français.",
        spelling
    ),
    rule!(
        "noun-number",
        Grammar,
        "Accord du nom en nombre.",
        grammar::noun_number
    ),
    rule!(
        "determiner",
        Grammar,
        "Accord du déterminant avec le nom.",
        grammar::determiner
    ),
    rule!(
        "adjective",
        Grammar,
        "Accord de l’adjectif avec le nom.",
        grammar::adjective
    ),
    rule!(
        "participle",
        Grammar,
        "Accord du participe passé avec le sujet.",
        grammar::participle
    ),
    rule!(
        "subject-verb",
        Grammar,
        "Accord du sujet et du verbe.",
        grammar::subject_verb
    ),
    rule!(
        "modal-infinitive",
        Grammar,
        "Infinitif après un verbe modal.",
        grammar::modal_infinitive
    ),
    rule!(
        "elision",
        Grammar,
        "Élision devant une voyelle ou un h muet.",
        grammar::elision
    ),
    rule!(
        "word-confusion",
        Grammar,
        "Confusion de mots ou de locutions.",
        grammar::word_confusion
    ),
    rule!(
        "apostrophe",
        Typography,
        "Apostrophe typographique.",
        typography::apostrophe
    ),
    rule!(
        "spacing",
        Typography,
        "Espaces entre les mots et autour de la ponctuation.",
        typography::spacing
    ),
    rule!(
        "ellipsis",
        Typography,
        "Caractère unique pour les points de suspension.",
        typography::ellipsis
    ),
    rule!(
        "repetition",
        Style,
        "Répétition immédiate d’un mot.",
        style::repetition
    ),
    rule!(
        "redundancy",
        Style,
        "Expressions redondantes.",
        style::redundancy
    ),
];

pub(super) fn emit(
    diagnostics: &mut Vec<Diagnostic>,
    rule: Rule,
    span: Span,
    message: &'static str,
    suggestions: Vec<String>,
) {
    diagnostics.push(Diagnostic {
        rule_id: rule.id,
        category: rule.category,
        span,
        message: message.into(),
        suggestions,
    });
}

fn spelling(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    for token in document
        .tokens
        .iter()
        .filter(|token| token.kind == Kind::Word)
    {
        if !dictionary::contains(token.text) {
            emit(
                diagnostics,
                rule,
                token.span,
                rule.description,
                dictionary::suggest(token.text),
            );
        }
    }
}
