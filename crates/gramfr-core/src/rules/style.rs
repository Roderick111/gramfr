use crate::{
    Diagnostic, Rule, Span,
    document::{Document, match_case},
};

use super::emit;

pub(super) fn repetition(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    for group in document.word_groups() {
        for words in group.windows(2) {
            let [left, right] = words else { unreachable!() };
            let word = left.normalized.as_ref();
            if word != right.normalized
                || matches!(word, "nous" | "vous" | "leur" | "en" | "y" | "que")
            {
                continue;
            }
            emit(
                diagnostics,
                rule,
                Span::new(left.span.end, right.span.end),
                rule.description,
                vec![String::new()],
            );
        }
    }
}

pub(super) fn redundancy(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    for group in document.word_groups() {
        for index in 0..group.len() {
            let tail = &group[index..];
            let [first, second, third, ..] = tail else {
                break;
            };
            let (end, replacement) = match (
                first.normalized.as_ref(),
                second.normalized.as_ref(),
                third.normalized.as_ref(),
            ) {
                ("au", "jour", "d'aujourd'hui") => (third, "aujourd’hui"),
                ("au", "grand", "maximum") => (third, "au maximum"),
                ("après", "avoir", "préalablement") => (third, "après avoir"),
                _ => continue,
            };
            emit(
                diagnostics,
                rule,
                Span::new(first.span.start, end.span.end),
                rule.description,
                vec![match_case(first.text, replacement)],
            );
        }
    }
}
