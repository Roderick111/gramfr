//! French Graphspell validation and ranked suggestions.

mod distance;

use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use regex::Regex;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use super::{GRAPH, analyze};
use crate::Span;

#[derive(Deserialize)]
struct Data {
    neighbors: HashMap<char, String>,
    single: HashMap<char, Vec<String>>,
    pair: HashMap<String, Vec<String>>,
    final_single: HashMap<char, Vec<String>>,
    final_pair: HashMap<String, Vec<String>>,
    distance: HashMap<char, HashMap<char, u32>>,
    vowels: String,
    consonants: String,
    bigrams: HashSet<String>,
    suggestions: HashMap<String, String>,
    normalization: HashMap<char, String>,
    simplification: HashMap<char, String>,
    exponents: HashMap<char, String>,
    prefix: String,
    suffix: String,
    tokenizer: String,
}

static DATA: LazyLock<Data> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../data/graphspell-spelling.json"))
        .expect("embedded spelling data is valid")
});

fn translate(word: &str, table: &HashMap<char, String>) -> String {
    let mut result = String::with_capacity(word.len());
    for ch in word.chars() {
        match table.get(&ch) {
            Some(replacement) => result.push_str(replacement),
            None => result.push(ch),
        }
    }
    result
}

fn normalize(word: &str) -> String {
    translate(word, &DATA.normalization).nfc().collect()
}

fn simplify(word: &str) -> Vec<char> {
    let letters: Vec<_> = translate(&word.to_lowercase(), &DATA.simplification)
        .chars()
        .collect();
    let simplified: String = letters
        .iter()
        .enumerate()
        .filter(|&(index, ch)| {
            letters.get(index + 1) != Some(ch) || *ch == 'e' && letters.get(index + 2) != Some(ch)
        })
        .map(|(_, &ch)| ch)
        .collect();
    simplified
        .replace("eau", "o")
        .replace("au", "o")
        .replace("ai", "éi")
        .replace("ei", "é")
        .replace("ph", "f")
        .chars()
        .collect()
}

fn is_upper(word: &str) -> bool {
    word.contains(char::is_uppercase) && !word.contains(char::is_lowercase)
}

fn is_title(word: &str) -> bool {
    let mut previous_cased = false;
    let mut cased = false;
    for ch in word.chars() {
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

fn initial_uppercase(word: &str) -> String {
    let mut letters = word.chars();
    letters
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(letters)
        .collect()
}

fn is_word(word: &str) -> bool {
    let Some(first) = word.chars().next() else {
        return true;
    };
    let has = |text| GRAPH.word_node(text).is_some();
    if has(word) {
        return true;
    }
    if first.is_uppercase() {
        let lower = word.to_lowercase();
        if is_title(word) || first.len_utf8() == word.len() {
            return has(&lower);
        }
        if is_upper(word) {
            return has(&lower) || has(&initial_uppercase(&lower));
        }
        let first_lower: String = first.to_lowercase().collect();
        return has(&format!("{first_lower}{}", &word[first.len_utf8()..]));
    }
    first.is_numeric()
}

pub fn contains(word: &str) -> bool {
    let word = normalize(word);
    is_word(&word)
        || if word.contains('-') {
            word.matches('-').count() > 4 || word.split('-').all(is_word)
        } else {
            word.contains(['.', '·'])
        }
}

pub(crate) fn tokens(source: &str) -> impl Iterator<Item = (&'static str, &str, Span)> {
    static TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&DATA.tokenizer).expect("French tokenizer is valid"));
    TOKEN.captures_iter(source).filter_map(|captures| {
        let (kind, value) = TOKEN
            .capture_names()
            .zip(captures.iter())
            .find_map(|(kind, value)| kind.zip(value))?;
        Some((kind, value.as_str(), Span::new(value.start(), value.end())))
    })
}

/// Return each unknown token's one-based token index, source text and byte span.
pub fn misspelled(source: &str) -> impl Iterator<Item = (usize, &str, Span)> {
    tokens(source)
        .enumerate()
        .filter_map(|(index, (kind, word, span))| {
            (kind == "WORD" && !contains(word)).then_some((index + 1, word, span))
        })
}

fn split(word: &str) -> (String, &str, &str) {
    static PREFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&DATA.prefix).expect("valid elided prefix"));
    static SUFFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("^{}", DATA.suffix)).expect("valid compound suffix"));
    let mut root = word;
    let mut prefix = String::new();
    let mut suffix = "";
    if let Some(capture) = PREFIX.captures(root) {
        prefix = format!("{}’", &capture[1]);
        root = capture.get(2).expect("elided root").as_str();
    }
    if let Some(capture) = SUFFIX.captures(root) {
        root = capture.get(1).expect("compound root").as_str();
        suffix = capture.get(2).expect("compound suffix").as_str();
    }
    (prefix, root, suffix)
}

fn valid_suggestion(word: &str) -> bool {
    if word.ends_with(['è', 'È']) {
        return false;
    }
    let Some((prefix, rest)) = word.split_once('’') else {
        return true;
    };
    let pattern = match prefix.to_lowercase().as_str() {
        "d" => r":[YNAW]",
        "n" | "m" | "t" | "s" => r":V",
        "j" => r":(?:Y|[123][sp])",
        "c" => r":3[sp]",
        _ => return true,
    };
    static VERB_FILTERS: LazyLock<HashMap<&'static str, Regex>> = LazyLock::new(|| {
        [r":[YNAW]", r":V", r":(?:Y|[123][sp])", r":3[sp]"]
            .into_iter()
            .map(|pattern| (pattern, Regex::new(pattern).unwrap()))
            .collect()
    });
    analyze(rest)
        .iter()
        .any(|reading| VERB_FILTERS[pattern].is_match(reading.tags))
}

pub fn suggest(word: &str) -> Vec<String> {
    const LIMIT: usize = 10;
    if word.is_empty() || word.chars().take(65).count() > 64 {
        return Vec::new();
    }
    if let Some(suggestions) = DATA.suggestions.get(word) {
        return suggestions
            .split('|')
            .take(LIMIT)
            .map(str::to_owned)
            .collect();
    }
    if is_title(word)
        && let Some(suggestions) = DATA.suggestions.get(&word.to_lowercase())
    {
        return suggestions
            .split('|')
            .take(LIMIT)
            .map(initial_uppercase)
            .collect();
    }
    let normalized = normalize(word.trim_end_matches('.'));
    let (prefix, root, suffix) = split(&normalized);
    let len = root.chars().count();
    let mut search = Search {
        original: root.chars().collect(),
        simplified: simplify(root),
        seen: HashSet::new(),
        ranked: Vec::new(),
        distance_limit: (len / 3 + 1) as i32,
        best_distance: usize::MAX,
    };
    let mut letters = Vec::with_capacity(len);
    for ch in root.chars() {
        if !letters.ends_with(&[ch, ch]) || ch == '\n' {
            letters.push(ch);
        }
    }
    if let Some(first_digit) = letters.iter().position(|ch| ch.is_ascii_digit())
        && first_digit > 0
        && letters[first_digit - 1].is_alphabetic()
        && letters[first_digit..].iter().all(char::is_ascii_digit)
    {
        let (head, tail) = letters.split_at(first_digit);
        search.add(&format!(
            "{}\u{a0}{}",
            head.iter().collect::<String>(),
            translate(&tail.iter().collect::<String>(), &DATA.exponents)
        ));
    }
    if let Some((left, right)) = root.split_once('’')
        && is_word(left)
        && is_word(right)
    {
        search.add(&format!("{left} {right}"));
    }
    let mut candidate = String::with_capacity(root.len() + 8);
    search.walk(0, &letters, &mut candidate, 0, Edits::default());
    search.walk(
        0,
        &letters,
        &mut candidate,
        0,
        Edits {
            swap: (len / 3).max(1),
            delete: len / 5,
            replace: (len.saturating_sub(5) / 4).max(1),
            insert: (len / 4).max(1),
            ..Edits::default()
        },
    );
    search
        .ranked
        .sort_unstable_by(|left, right| left.1.total_cmp(&right.1).then(left.0.cmp(&right.0)));
    let mut seen = HashSet::new();
    search
        .ranked
        .into_iter()
        .take(LIMIT)
        .filter_map(|(candidate, _)| {
            let candidate = if is_upper(root) {
                candidate.to_uppercase()
            } else if root.starts_with(char::is_uppercase) {
                initial_uppercase(&candidate)
            } else {
                candidate
            };
            let whole = format!("{prefix}{candidate}{suffix}");
            (valid_suggestion(&whole) && seen.insert(whole.clone())).then_some(whole)
        })
        .collect()
}

#[derive(Clone, Copy, Default)]
struct Edits {
    swap: usize,
    delete: usize,
    replace: usize,
    insert: usize,
    distance: i32,
    changed: bool,
}

struct Search {
    original: Vec<char>,
    simplified: Vec<char>,
    seen: HashSet<String>,
    ranked: Vec<(String, f64)>,
    distance_limit: i32,
    best_distance: usize,
}

fn final_node(node: usize) -> bool {
    u32::from_le_bytes(super::ARCS[node]) & GRAPH.final_node != 0
}

fn character_arcs(node: usize) -> impl Iterator<Item = (char, usize)> {
    GRAPH.arcs(node).filter_map(|(value, target)| {
        if value > GRAPH.character_count {
            return None;
        }
        GRAPH.values[value as usize]
            .chars()
            .next()
            .map(|ch| (ch, target))
    })
}

fn acceptable_pair(first: Option<char>, second: Option<char>) -> bool {
    first.zip(second).is_none_or(|(first, second)| {
        let mut bytes = [0u8; 8];
        let offset = first.encode_utf8(&mut bytes).len();
        let end = offset + second.encode_utf8(&mut bytes[offset..]).len();
        DATA.bigrams
            .contains(std::str::from_utf8(&bytes[..end]).expect("encoded pair"))
    })
}

impl Search {
    fn add(&mut self, candidate: &str) {
        if !self.seen.insert(candidate.to_owned()) {
            return;
        }
        let similarity_distance = distance::sift4(&self.simplified, &simplify(candidate));
        self.best_distance = self.best_distance.min(similarity_distance);
        if similarity_distance <= self.best_distance + 1 {
            let letters: Vec<_> = candidate.chars().collect();
            let score = distance::jaro_winkler(&self.original, &letters)
                .min((similarity_distance + 1) as f64);
            self.ranked.push((candidate.to_owned(), score));
            if self.ranked.len() > 60 {
                self.distance_limit = -1;
            }
        }
        self.distance_limit = self.distance_limit.min(self.best_distance as i32 + 1);
    }

    fn tails(&mut self, node: usize, candidate: &mut String, depth: usize) -> bool {
        let mut found = false;
        let length = candidate.len();
        for (letter, target) in character_arcs(node) {
            candidate.push(letter);
            if final_node(target) {
                self.add(candidate);
                found = true;
            }
            if depth > 0 && !found {
                found = self.tails(target, candidate, depth - 1);
            }
            candidate.truncate(length);
        }
        found
    }

    fn walk(
        &mut self,
        node: usize,
        remaining: &[char],
        candidate: &mut String,
        written: usize,
        edits: Edits,
    ) {
        if final_node(node) {
            if remaining.is_empty() {
                self.add(candidate);
                self.tails(node, candidate, 2);
                return;
            }
            if written + remaining.len() == self.original.len()
                && self.original[..written]
                    .iter()
                    .copied()
                    .flat_map(char::to_lowercase)
                    .eq(candidate.chars().flat_map(char::to_lowercase))
            {
                let tail: String = remaining.iter().collect();
                if is_word(&tail) {
                    if matches!(
                        candidate.to_lowercase().as_str(),
                        "l" | "d"
                            | "n"
                            | "m"
                            | "t"
                            | "s"
                            | "c"
                            | "j"
                            | "qu"
                            | "lorsqu"
                            | "puisqu"
                            | "quoiqu"
                            | "jusqu"
                            | "quelqu"
                    ) && DATA.vowels.contains(remaining[0])
                    {
                        self.add(&format!("{candidate}’{tail}"));
                    }
                    if written > 1 && remaining.len() > 1
                        || "aày".contains(candidate.as_str())
                        || "aày".contains(&tail)
                    {
                        self.add(&format!("{candidate} {tail}"));
                    }
                }
            }
        }
        if edits.distance > self.distance_limit {
            return;
        }
        let next = remaining.first().copied();
        let following = remaining.get(1).copied();
        let after_first = remaining.get(1..).unwrap_or_default();
        let length = candidate.len();
        let changed = Edits {
            distance: edits.distance + 1,
            changed: true,
            ..edits
        };
        for (letter, target) in character_arcs(node) {
            candidate.push(letter);
            if next.is_some_and(|next| {
                DATA.neighbors
                    .get(&next)
                    .map_or(next == letter, |set| set.contains(letter))
            }) {
                self.walk(
                    target,
                    after_first,
                    candidate,
                    written + 1,
                    Edits {
                        changed: false,
                        ..edits
                    },
                );
            } else if !edits.changed {
                if edits.replace > 0 && acceptable_pair(Some(letter), following) {
                    self.walk(
                        target,
                        after_first,
                        candidate,
                        written + 1,
                        Edits {
                            replace: edits.replace - 1,
                            ..changed
                        },
                    );
                }
                if edits.insert > 0 {
                    self.walk(
                        target,
                        remaining,
                        candidate,
                        written + 1,
                        Edits {
                            insert: edits.insert - 1,
                            ..changed
                        },
                    );
                }
            }
            candidate.truncate(length);
        }
        if edits.changed {
            return;
        }
        let previous = candidate.chars().next_back();
        let phonetic = Edits {
            changed: true,
            ..edits
        };
        match remaining {
            [first, second, tail @ ..] => {
                if first == second {
                    self.walk(node, after_first, candidate, written, edits);
                } else if acceptable_pair(previous, Some(*second)) {
                    if edits.swap > 0 && acceptable_pair(Some(*second), Some(*first)) {
                        let mut swapped = vec![*second, *first];
                        swapped.extend_from_slice(tail);
                        self.walk(
                            node,
                            &swapped,
                            candidate,
                            written,
                            Edits {
                                swap: edits.swap - 1,
                                ..changed
                            },
                        );
                    }
                    if edits.delete > 0 {
                        self.walk(
                            node,
                            after_first,
                            candidate,
                            written,
                            Edits {
                                delete: edits.delete - 1,
                                ..changed
                            },
                        );
                    }
                }
                if (!DATA.consonants.contains(*first)
                    || !(DATA.consonants.contains(*second)
                        || previous.is_some_and(|ch| DATA.consonants.contains(ch))))
                    && let Some(replacements) = DATA.single.get(first)
                {
                    self.substitute(node, replacements, after_first, candidate, written, changed);
                }
                let pair: String = [*first, *second].into_iter().collect();
                if let Some(replacements) = DATA.pair.get(&pair) {
                    self.substitute(node, replacements, tail, candidate, written, phonetic);
                }
                if tail.is_empty()
                    && let Some(replacements) = DATA.final_pair.get(&pair)
                {
                    self.substitute(node, replacements, tail, candidate, written, phonetic);
                }
            }
            [last] => {
                self.walk(node, &[], candidate, written, phonetic);
                if let Some(replacements) = DATA.final_single.get(last) {
                    self.substitute(node, replacements, &[], candidate, written, phonetic);
                }
            }
            [] => {}
        }
    }

    fn substitute(
        &mut self,
        node: usize,
        replacements: &[String],
        suffix: &[char],
        candidate: &mut String,
        written: usize,
        edits: Edits,
    ) {
        for replacement in replacements {
            let letters: Vec<_> = replacement.chars().chain(suffix.iter().copied()).collect();
            self.walk(node, &letters, candidate, written, edits);
        }
    }
}
