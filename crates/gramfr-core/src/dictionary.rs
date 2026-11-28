use std::{borrow::Cow, collections::HashMap, sync::LazyLock};

use regex::Regex;

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::document::{match_case, normalize};

struct Entry {
    attributes: u8,
    prefixes: u32,
}

struct Prefix {
    add: &'static str,
    strip: &'static str,
    condition: Regex,
    flag: u32,
}

const KEEP_CASE: u8 = 1;
const NO_SUGGEST: u8 = 2;
const MAX_WORD_CHARS: usize = 48;
const LETTERS: &str = "etaionsrludcmpévqfbghjàxèyêzçôîâùûœïëüäöæÿ'";

const WORDS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/words.bin"));
const INDEX: &[[u8; 8]] = {
    let (rows, remainder) = include_bytes!(concat!(env!("OUT_DIR"), "/index.bin")).as_chunks();
    assert!(remainder.is_empty());
    rows
};

static PREFIXES: LazyLock<[Vec<Prefix>; 256]> = LazyLock::new(|| {
    let mut index: [Vec<Prefix>; 256] = std::array::from_fn(|_| Vec::new());
    for line in include_str!(concat!(env!("OUT_DIR"), "/prefixes.txt")).lines() {
        let mut fields = line.split('\t');
        let add = fields.next().expect("addition exists");
        let strip = fields.next().expect("strip exists");
        let pattern = fields.next().expect("condition exists");
        let flag = u32::from_str_radix(fields.next().expect("flag exists"), 16)
            .expect("valid prefix flag");
        index[add.as_bytes()[0] as usize].push(Prefix {
            add,
            strip,
            condition: Regex::new(pattern).expect("valid prefix condition"),
            flag,
        });
    }
    index
});

fn lookup(word: &str) -> Option<Entry> {
    let position = INDEX
        .binary_search_by(|row| {
            let offset = u32::from_le_bytes(row[..4].try_into().expect("word offset")) as usize;
            let start = offset + 1;
            let end = start + usize::from(WORDS[offset]);
            WORDS[start..end].cmp(word.as_bytes())
        })
        .ok()?;
    let data = u32::from_le_bytes(INDEX[position][4..].try_into().expect("word metadata"));
    Some(Entry {
        attributes: (data & 3) as u8,
        prefixes: data >> 2,
    })
}

fn attributes(word: &str) -> Option<u8> {
    if let Some(entry) = lookup(word) {
        return Some(entry.attributes);
    }
    let first = *word.as_bytes().first()?;
    PREFIXES[first as usize]
        .iter()
        .filter_map(|prefix| {
            let stem = word.strip_prefix(prefix.add)?;
            let root = if prefix.strip.is_empty() {
                Cow::Borrowed(stem)
            } else {
                Cow::Owned(format!("{}{stem}", prefix.strip))
            };
            let entry = lookup(&root)?;
            (entry.prefixes & prefix.flag != 0 && prefix.condition.is_match(&root))
                .then_some(entry.attributes)
        })
        .reduce(|left, right| left & right)
}

fn exact_or_case_variant(word: &str) -> bool {
    if attributes(word).is_some() {
        return true;
    }
    if !word.starts_with(char::is_uppercase) {
        return false;
    }
    let lowercase = word.to_lowercase();
    if word != lowercase && attributes(&lowercase).is_some_and(|flags| flags & KEEP_CASE == 0) {
        return true;
    }
    !word.contains(char::is_lowercase) && attributes(&match_case("A", &lowercase)).is_some()
}

pub(crate) fn contains(word: &str) -> bool {
    let word = normalize(word);
    if exact_or_case_variant(&word) {
        return true;
    }
    // Hunspell's BREAK directive permits independently valid words around
    // these separators when the entire compound is absent from the dictionary.
    if !word.contains(['-', '·']) {
        return false;
    }
    word.split(['-', '·'])
        .all(|part| !part.is_empty() && exact_or_case_variant(part))
}

fn unaccented(word: &str) -> String {
    word.nfd().filter(|&c| !is_combining_mark(c)).collect()
}

fn replacements() -> impl Iterator<Item = (&'static str, &'static str)> {
    include_str!("../data/fr_FR.aff")
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            if fields.next()? != "REP" {
                return None;
            }
            Some((fields.next()?, fields.next()?))
        })
}

fn replace_at(word: &str, start: usize, end: usize, replacement: &str) -> String {
    let mut candidate = String::with_capacity(word.len() - (end - start) + replacement.len());
    candidate.push_str(&word[..start]);
    candidate.push_str(replacement);
    candidate.push_str(&word[end..]);
    candidate
}

pub(crate) fn suggest(word: &str) -> Vec<String> {
    if word.is_empty()
        || word.chars().take(MAX_WORD_CHARS + 1).count() > MAX_WORD_CHARS
        || contains(word)
    {
        return Vec::new();
    }

    let normalized = normalize(word).to_lowercase();
    let plain = unaccented(&normalized);
    let mut candidates: HashMap<String, u8> = HashMap::new();
    let mut add = |candidate: String, cost| {
        if candidate != normalized
            && attributes(&candidate).is_some_and(|flags| flags & NO_SUGGEST == 0)
        {
            let cost = if unaccented(&candidate) == plain {
                0
            } else {
                cost
            };
            candidates
                .entry(candidate)
                .and_modify(|old| *old = (*old).min(cost))
                .or_insert(cost);
        }
    };

    for (pattern, replacement) in replacements() {
        let start_only = pattern.starts_with('^');
        let end_only = pattern.ends_with('$');
        let pattern = pattern.trim_start_matches('^').trim_end_matches('$');
        for (start, matched) in normalized.match_indices(pattern) {
            let end = start + matched.len();
            if (!start_only || start == 0) && (!end_only || end == normalized.len()) {
                add(replace_at(&normalized, start, end, replacement), 1);
            }
        }
    }

    let offsets: Vec<_> = normalized
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(normalized.len()))
        .collect();
    for pair in offsets.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        add(replace_at(&normalized, start, end, ""), 2);
        for letter in LETTERS.chars() {
            add(
                replace_at(&normalized, start, end, letter.encode_utf8(&mut [0; 4])),
                3,
            );
        }
    }
    for triple in offsets.windows(3) {
        let (a, b, c) = (triple[0], triple[1], triple[2]);
        let swap = [&normalized[b..c], &normalized[a..b]].concat();
        add(replace_at(&normalized, a, c, &swap), 1);
    }
    for offset in offsets {
        for letter in LETTERS.chars() {
            add(
                replace_at(&normalized, offset, offset, letter.encode_utf8(&mut [0; 4])),
                4,
            );
        }
    }

    let mut ranked: Vec<_> = candidates.into_iter().collect();
    ranked.sort_unstable_by(|left, right| (left.1, &left.0).cmp(&(right.1, &right.0)));
    ranked
        .into_iter()
        .take(5)
        .map(|(candidate, _)| match_case(word, &candidate).replace('\'', "’"))
        .collect()
}
