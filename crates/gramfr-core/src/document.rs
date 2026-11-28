use std::{borrow::Cow, sync::LazyLock};

use regex::Regex;

use crate::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Word,
    Number,
    Space,
    Newline,
    Protected,
    Other,
}

pub(crate) struct Token<'a> {
    pub kind: Kind,
    pub span: Span,
    pub text: &'a str,
    pub normalized: Cow<'a, str>,
}

pub(crate) struct Document<'a> {
    pub source: &'a str,
    pub tokens: Vec<Token<'a>>,
}

impl<'a> Document<'a> {
    pub fn new(source: &'a str) -> Self {
        static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
                r"(?P<protected>(?i:https?://|www\.)[^\s<>«»]*[^\s<>«».;,!?():\[\]]",
                r"|[\w.%+-]+@[\w.-]+\.[\p{L}]{2,})",
                r"|(?P<number>\p{Nd}+(?:[.,]\p{Nd}+)+(?:[eE][+-]?\p{Nd}+)?)",
                r"|(?P<word>[\p{L}\p{N}][\p{L}\p{M}\p{N}]*",
                r"(?:['’ʼ‐‑·-][\p{L}\p{N}][\p{L}\p{M}\p{N}]*)*)",
                r"|(?P<space>[ \t\u{a0}\u{202f}]+)",
                r"|(?P<newline>\r\n|[\r\n\u{2028}\u{2029}])",
                r"|(?P<other>(?s:.))",
            ))
            .expect("token patterns are valid")
        });
        let tokens = TOKEN
            .captures_iter(source)
            .map(|captures| {
                let matched = captures.get(0).expect("each capture has a whole match");
                let text = matched.as_str();
                let kind = if captures.name("protected").is_some() {
                    Kind::Protected
                } else if captures.name("number").is_some()
                    || captures.name("word").is_some() && text.starts_with(char::is_numeric)
                {
                    Kind::Number
                } else if captures.name("word").is_some() {
                    Kind::Word
                } else if captures.name("space").is_some() {
                    Kind::Space
                } else if captures.name("newline").is_some() {
                    Kind::Newline
                } else {
                    Kind::Other
                };
                let normalized = if kind == Kind::Word {
                    let word = normalize(text);
                    if word.contains(char::is_uppercase) {
                        Cow::Owned(word.to_lowercase())
                    } else {
                        word
                    }
                } else {
                    Cow::Borrowed(text)
                };
                Token {
                    kind,
                    span: Span::new(matched.start(), matched.end()),
                    text,
                    normalized,
                }
            })
            .collect();
        Self { source, tokens }
    }

    pub fn word_groups(&self) -> impl Iterator<Item = Vec<&Token<'a>>> {
        self.tokens
            .split(|token| !matches!(token.kind, Kind::Word | Kind::Space))
            .map(|group| {
                group
                    .iter()
                    .filter(|t| t.kind == Kind::Word)
                    .collect::<Vec<_>>()
            })
            .filter(|group| !group.is_empty())
    }
}

pub(crate) fn normalize(text: &str) -> Cow<'_, str> {
    use unicode_normalization::UnicodeNormalization;

    if text.is_ascii() {
        return Cow::Borrowed(text);
    }
    let normalized: String = text
        .nfc()
        .map(|ch| match ch {
            '’' | 'ʼ' => '\'',
            '‐' | '‑' => '-',
            _ => ch,
        })
        .collect();
    if normalized == text {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(normalized)
    }
}

pub(crate) fn match_case(source: &str, replacement: &str) -> String {
    if source.chars().filter(|c| c.is_alphabetic()).count() > 1
        && !source.contains(char::is_lowercase)
    {
        return replacement.to_uppercase();
    }
    if source.starts_with(char::is_uppercase) {
        let mut chars = replacement.chars();
        if let Some(first) = chars.next() {
            return first.to_uppercase().chain(chars).collect();
        }
    }
    replacement.to_owned()
}
