use crate::{
    Diagnostic, Rule, Span,
    document::{Document, Kind},
};

use super::emit;

pub(super) fn apostrophe(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    for word in document
        .tokens
        .iter()
        .filter(|word| word.kind == Kind::Word)
    {
        for (offset, ch) in word
            .text
            .char_indices()
            .filter(|&(_, ch)| matches!(ch, '\'' | 'ʼ'))
        {
            let start = word.span.start + offset;
            emit(
                diagnostics,
                rule,
                Span::new(start, start + ch.len_utf8()),
                "Utilisez une apostrophe typographique (’).",
                vec!["’".to_owned()],
            );
        }
    }
}

pub(super) fn spacing(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    // Inspect gaps between substantive tokens. Newlines isolate layout from prose.
    for line in document.tokens.split(|token| token.kind == Kind::Newline) {
        let mut tokens = line.iter().filter(|token| token.kind != Kind::Space);
        let Some(mut left) = tokens.next() else {
            continue;
        };
        for right in tokens {
            let span = Span::new(left.span.end, right.span.start);
            let actual = &document.source[span.start..span.end];
            let nonbreaking = if actual == "\u{a0}" {
                actual
            } else {
                "\u{202f}"
            };
            let desired = match (left.text, right.text) {
                ("?" | "!", "!" | "?") => "",
                (".", ".") => actual,
                ("«", _) | (_, "»") => nonbreaking,
                (_, "%") if left.kind == Kind::Number => "\u{a0}",
                (_, ",") | (_, ".") | (_, "…" | ")" | "]" | "}") | ("(" | "[" | "{", _) => "",
                (_, ":") => "\u{a0}",
                (_, ";" | "?" | "!") => nonbreaking,
                (_, _)
                    if actual.contains("  ")
                        && right.kind == Kind::Word
                        && left.kind == Kind::Word =>
                {
                    " "
                }
                ("," | ";" | ":" | "!" | "?", _)
                    if actual.is_empty() && right.kind == Kind::Word =>
                {
                    " "
                }
                _ => actual,
            };
            if actual != desired {
                emit(
                    diagnostics,
                    rule,
                    span,
                    "Corrigez l’espacement.",
                    vec![desired.to_owned()],
                );
            }
            left = right;
        }
    }
}

pub(super) fn ellipsis(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    let mut tokens = document
        .tokens
        .iter()
        .filter(|token| token.kind != Kind::Space)
        .peekable();
    while let Some(first) = tokens.next() {
        if first.text != "." {
            continue;
        }
        let mut count = 1;
        let mut end = first.span.end;
        while tokens.peek().is_some_and(|next| next.text == ".") {
            end = tokens.next().expect("peeked token exists").span.end;
            count += 1;
        }
        if count == 3 {
            emit(
                diagnostics,
                rule,
                Span::new(first.span.start, end),
                rule.description,
                vec!["…".to_owned()],
            );
        }
    }
}
