use std::{collections::HashMap, sync::LazyLock};

use serde::{Deserialize, Serialize};

use crate::document::{match_case, normalize};

pub(crate) mod spelling;

/// One lexical reading of a French word, with Grammalecte morphology tags.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Analysis {
    pub lemma: String,
    pub tags: &'static str,
}

#[derive(Deserialize)]
struct Metadata {
    characters: u32,
    arc_bytes: u32,
    values: Vec<String>,
}

struct Graph {
    characters: HashMap<char, u32>,
    values: Vec<String>,
    character_count: u32,
    value_mask: u32,
    final_node: u32,
    last_arc: u32,
}

const ARCS: &[[u8; 4]] = {
    let (arcs, remainder) = include_bytes!("../data/graphspell-arcs.bin").as_chunks();
    assert!(remainder.is_empty());
    arcs
};

static GRAPH: LazyLock<Graph> = LazyLock::new(|| {
    let data: Metadata = serde_json::from_str(include_str!("../data/graphspell-values.json"))
        .expect("embedded Graphspell metadata is valid");
    let width = data.arc_bytes * 8;
    let characters = (1..=data.characters)
        .map(|index| {
            let mut chars = data.values[index as usize].chars();
            let character = chars.next().expect("nonempty character arc");
            assert!(chars.next().is_none(), "one character per arc");
            (character, index)
        })
        .collect();
    Graph {
        characters,
        values: data.values,
        character_count: data.characters,
        value_mask: (1 << (width - 3)) - 1,
        final_node: 1 << (width - 1),
        last_arc: 1 << (width - 2),
    }
});

impl Graph {
    fn arcs(&self, start: usize) -> impl Iterator<Item = (u32, usize)> + '_ {
        let mut position = Some(start);
        std::iter::from_fn(move || {
            let current = position?;
            let value = u32::from_le_bytes(ARCS[current]);
            let target = u32::from_le_bytes(ARCS[current + 1]) as usize;
            position = (value & self.last_arc == 0).then_some(current + 2);
            Some((value & self.value_mask, target))
        })
    }

    fn word_node(&self, word: &str) -> Option<usize> {
        let mut node = 0;
        for letter in word.chars() {
            let id = self.characters.get(&letter)?;
            node = self.arcs(node).find(|(value, _)| value == id)?.1;
        }
        (u32::from_le_bytes(ARCS[node]) & self.final_node != 0).then_some(node)
    }

    fn readings(&self, word: &str) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.word_node(word)
            .into_iter()
            .flat_map(|node| self.arcs(node))
            .filter(|(arc, _)| *arc > self.character_count)
            .flat_map(move |(suffix, target)| {
                self.arcs(target).map(move |(tags, _)| {
                    (
                        self.values[suffix as usize].as_str(),
                        self.values[tags as usize].as_str(),
                    )
                })
            })
    }
}

pub(crate) fn decode_suffix(word: &str, code: &str) -> String {
    let mut chars = code.chars();
    let count = chars.next().expect("suffix includes a strip count") as usize - '0' as usize;
    let byte = if count == 0 {
        word.len()
    } else {
        word.char_indices()
            .rev()
            .nth(count - 1)
            .map_or(0, |(offset, _)| offset)
    };
    format!("{}{}", &word[..byte], chars.as_str())
}

/// Analyze a word using the embedded French Graphspell dictionary.
pub fn analyze(word: &str) -> Vec<Analysis> {
    let word = normalize(word).replace('\'', "’");
    let mut result = Vec::new();
    let mut append = |form: &str| {
        for (suffix, tags) in GRAPH.readings(form) {
            let reading = Analysis {
                lemma: decode_suffix(form, suffix),
                tags,
            };
            if !result.contains(&reading) {
                result.push(reading);
            }
        }
    };
    append(&word);
    if word.starts_with(char::is_uppercase) {
        let lower = word.to_lowercase();
        append(&lower);
        if !word.contains(char::is_lowercase) {
            append(&match_case("A", &lower));
        }
    }
    result
}

pub(crate) fn dictionary_contains(word: &str) -> bool {
    let word = normalize(word).replace('\'', "’");
    GRAPH.word_node(&word).is_some()
        || word.starts_with(char::is_uppercase)
            && (GRAPH.word_node(&word.to_lowercase()).is_some()
                || !word.contains(char::is_lowercase)
                    && GRAPH
                        .word_node(&match_case("A", &word.to_lowercase()))
                        .is_some())
        || word.starts_with(char::is_numeric)
}

pub(crate) fn tags(word: &str) -> impl Iterator<Item = &'static str> {
    GRAPH.readings(word).map(|(_, tags)| tags)
}

pub(crate) fn has_tag(reading: &str, tag: &str) -> bool {
    reading
        .split([':', ';', '#', '/', '~', '='])
        .any(|part| part == tag)
}
