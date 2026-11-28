use std::{collections::HashMap, sync::LazyLock};

use serde::Deserialize;

use crate::morphology::{analyze, decode_suffix};

#[derive(Deserialize)]
struct Inflections {
    verbs: HashMap<String, usize>,
    derived_nouns: HashMap<String, Vec<String>>,
    phonetic_groups: Vec<Vec<String>>,
    phonetic_ids: HashMap<String, usize>,
    phonetic_readings: HashMap<String, Vec<String>>,
    tags: Vec<[usize; 10]>,
    patterns: HashMap<String, Vec<HashMap<String, String>>>,
    plurals: HashMap<String, Vec<String>>,
    feminine: HashMap<String, [Vec<String>; 2]>,
}

static DATA: LazyLock<Inflections> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../data/grammalecte-inflections.json"))
        .expect("embedded inflection tables are valid")
});

const TENSES: [&str; 10] = [
    ":P", ":Q", ":Ip", ":Iq", ":Is", ":If", ":K", ":Sp", ":Sq", ":E",
];

fn form(lemma: &str, tense: &str, person: &str) -> Option<String> {
    let entry = DATA.verbs.get(lemma)?;
    if tense == ":Y" {
        return Some(lemma.to_owned());
    }
    let index = TENSES.iter().position(|&item| item == tense)?;
    let pattern = &DATA.patterns[tense][DATA.tags[*entry][index]];
    let suffix = pattern.get(person)?;
    (!suffix.is_empty()).then(|| decode_suffix(lemma, suffix))
}

fn lemmas(word: &str) -> Vec<String> {
    let mut stems = Vec::new();
    for reading in analyze(word) {
        if !stems.contains(&reading.lemma) {
            stems.push(reading.lemma);
        }
    }
    stems
}

pub(super) fn unique(results: impl IntoIterator<Item = String>) -> String {
    let mut seen = Vec::new();
    for result in results {
        for value in result.split('|').filter(|value| !value.is_empty()) {
            if !seen.iter().any(|entry| entry == value) {
                seen.push(value.to_owned());
            }
        }
    }
    seen.join("|")
}

pub(super) fn infinitive(word: &str) -> String {
    unique(
        lemmas(word)
            .into_iter()
            .filter(|lemma| DATA.verbs.contains_key(lemma)),
    )
}

fn split_verb(word: &str) -> (&str, &str) {
    let Some(mut split) = word.rfind('-') else {
        return (word, "");
    };
    if let Some((_, pronoun)) = word[..split].rsplit_once('-')
        && matches!(
            pronoun,
            "t" | "le" | "la" | "les" | "nous" | "vous" | "leur" | "lui"
        )
    {
        split -= pronoun.len() + 1;
    }
    word.split_at(split)
}

fn attach_suffix(verb: String, suffix: &str) -> String {
    if (suffix.starts_with("-t-") || suffix.starts_with("-T-"))
        && verb.ends_with(['t', 'd', 'T', 'D'])
    {
        return verb + &suffix[2..];
    }
    if verb.ends_with(['e', 'a', 'c', 'E', 'A', 'C']) {
        match suffix.to_lowercase().as_str() {
            "-en" | "-y" => return verb + "s" + suffix,
            "-il" | "-iel" | "-elle" | "-on" => return verb + "-t" + suffix,
            _ => {}
        }
    }
    verb + suffix
}

pub(super) fn conjugate(word: &str, mut person: &str, compound: bool) -> String {
    let (word, suffix) = if compound {
        split_verb(word)
    } else {
        (word, "")
    };
    let analyses = analyze(word);
    let mut suggestions = Vec::new();
    for lemma in lemmas(word) {
        let mut tenses = Vec::new();
        for reading in analyses.iter().filter(|reading| reading.lemma == lemma) {
            for tag in reading
                .tags
                .split([';', '#', '/', '~', '='])
                .next()
                .unwrap_or("")
                .split(':')
            {
                let additions: &[&str] = match tag {
                    "Y" | "Q" => &[":Ip", ":Iq", ":Is"],
                    "P" => &[":Ip"],
                    "Ip" => &[":Ip"],
                    "Iq" => &[":Iq"],
                    "Is" => &[":Is"],
                    "If" => &[":If"],
                    "Sp" => &[":Sp"],
                    "Sq" => &[":Sq"],
                    "K" => &[":K"],
                    _ => &[],
                };
                for &tense in additions {
                    if !tenses.contains(&tense) {
                        tenses.push(tense);
                    }
                }
                if !additions.is_empty() {
                    break;
                }
            }
        }
        for tense in tenses {
            if person == ":1ś" && form(&lemma, tense, person).is_none() {
                person = ":1s";
            }
            if let Some(inflected) = form(&lemma, tense, person) {
                suggestions.push(attach_suffix(inflected, suffix));
            }
        }
    }
    unique(suggestions)
}

pub(super) fn conjugate_from(lemma: &str, word: &str, person: Option<&str>) -> String {
    let mut suggestions = Vec::new();
    for reading in analyze(word) {
        let tags: Vec<_> = reading
            .tags
            .split([';', '#', '/', '~', '='])
            .next()
            .unwrap_or_default()
            .split(':')
            .filter(|tag| !tag.is_empty())
            .map(|tag| format!(":{tag}"))
            .collect();
        for tense in tags.iter().filter(|tag| {
            matches!(
                tag.as_str(),
                ":Y" | ":P" | ":Ip" | ":Iq" | ":Is" | ":If" | ":Sp" | ":Sq" | ":K"
            )
        }) {
            if let Some(person) = person.filter(|person| !person.is_empty()) {
                suggestions.extend(form(lemma, tense, person));
            } else {
                for tag in &tags {
                    if matches!(
                        tag.as_str(),
                        ":Y" | ":P" | ":1s" | ":2s" | ":3s" | ":1p" | ":2p" | ":3p"
                    ) {
                        suggestions.extend(form(lemma, tense, tag));
                    }
                }
            }
        }
    }
    unique(suggestions)
}

pub(super) fn tense(word: &str, tense: &str, person: &str) -> String {
    unique(
        lemmas(word)
            .iter()
            .filter_map(|lemma| form(lemma, tense, person)),
    )
}

pub(super) fn imperative(word: &str, compound: bool) -> String {
    let (word, suffix) = if compound {
        split_verb(word)
    } else {
        (word, "")
    };
    let stems = lemmas(word);
    unique(
        stems
            .iter()
            .flat_map(|lemma| {
                [":2s", ":1p", ":2p"]
                    .into_iter()
                    .filter_map(|person| form(lemma, ":E", person))
            })
            .map(|verb| attach_suffix(verb, suffix)),
    )
}

pub(super) fn participle(word: &str, pattern: Option<&str>) -> String {
    let stems = lemmas(word);
    unique(stems.iter().flat_map(|lemma| {
        let genders: &[&str] = match pattern {
            None | Some("") => &[":m:s", ":m:p", ":f:s", ":f:p"],
            Some(":s") => &[":m:s", ":f:s"],
            Some(":p") => &[":m:p", ":f:p"],
            Some(":m:p") => &[":m:p"],
            Some(":f:s") => &[":f:s"],
            Some(":f:p") => &[":f:p"],
            _ => &[":m:s"],
        };
        genders.iter().filter_map(|gender| {
            let fallback = match pattern {
                Some(":m:p" | ":f:s" | ":f:p") => true,
                Some(":p") => *gender == ":m:p",
                _ => false,
            };
            form(lemma, ":Q", gender)
                .or_else(|| fallback.then(|| form(lemma, ":Q", ":m:s")).flatten())
        })
    }))
}

pub(super) fn mode(word: &str, mode: &str, subject: &str) -> String {
    let single = [mode];
    let tenses = match mode {
        ":I" => &[":Ip", ":Iq", ":Is", ":If"][..],
        ":S" => &[":Sp", ":Sq"][..],
        mode if mode.starts_with(":I") || mode.starts_with(":S") => &single,
        _ => return String::new(),
    };
    let person = match subject.to_lowercase().as_str() {
        "je" | "j’" => ":1s",
        "tu" => ":2s",
        "il" | "on" | "elle" | "iel" => ":3s",
        "nous" => ":1p",
        "vous" => ":2p",
        "ils" | "elles" | "iels" => ":3p",
        _ => subject,
    };
    let stems = lemmas(word);
    let extra = match word {
        "es" => Some("aies"),
        "aies" => Some("es"),
        "est" => Some("ait"),
        "ait" => Some("est"),
        _ => None,
    };
    unique(
        stems
            .iter()
            .flat_map(|lemma| tenses.iter().filter_map(|tense| form(lemma, tense, person)))
            .chain(extra.map(str::to_owned)),
    )
}

pub(super) fn nominal(word: &str, plural: bool, keep_if_missing: bool) -> String {
    let mut forms = Vec::new();
    let mut add = |value: String| {
        if crate::morphology::dictionary_contains(&value) {
            forms.push(value);
        }
    };
    if plural {
        for (ending, tail, replacement) in [
            ("al", "l", "ux"),
            ("ail", "il", "ux"),
            ("AL", "L", "UX"),
            ("AIL", "IL", "UX"),
        ] {
            if let Some(root) = word.strip_suffix(ending)
                && !root.is_empty()
                && let Some(stem) = word.strip_suffix(tail)
            {
                add(format!("{stem}{replacement}"));
            }
        }
        let lower = word.ends_with(char::is_lowercase);
        for ending in if lower { ['s', 'x'] } else { ['S', 'X'] } {
            add(format!("{word}{ending}"));
        }
        if let Some(code) = DATA.plurals.get(word) {
            forms.extend(code.iter().map(|suffix| decode_suffix(word, suffix)));
        }
    } else {
        for (ending, replacements) in [("ux", ["l", "il"]), ("UX", ["L", "IL"])] {
            if let Some(stem) = word.strip_suffix(ending) {
                for replacement in replacements {
                    add(format!("{stem}{replacement}"));
                }
            }
        }
        if let Some(stem) = word.strip_suffix(['s', 'x', 'S', 'X']) {
            add(stem.to_owned());
        }
    }
    if forms.is_empty() && keep_if_missing && (!plural || word.ends_with(['s', 'x', 'S', 'X'])) {
        forms.push(word.to_owned());
    }
    unique(forms)
}

pub(super) fn gender(word: &str, feminine: bool, plural: bool, phonetic: bool) -> String {
    let target_gender = if feminine { ":f" } else { ":m" };
    let target_number = if plural { ":p" } else { ":s" };
    let mut suggestions = Vec::new();
    for reading in analyze(word) {
        let stem = &reading.lemma;
        if reading.tags.contains(":V") {
            let person = format!("{target_gender}{target_number}");
            if !feminine && !plural && form(stem, ":Q", ":f:s").is_none() {
                continue;
            }
            if let Some(form) = form(stem, ":Q", &person) {
                suggestions.push(form);
            } else if !feminine
                && plural
                && let Some(form) = form(stem, ":Q", ":m:s")
                && form.ends_with('s')
            {
                suggestions.push(form);
            }
        } else if reading.tags.contains(target_gender) || reading.tags.contains(":e") {
            suggestions.push(nominal(word, plural, !plural));
        } else if let Some(codes) = DATA.feminine.get(stem) {
            if feminine {
                suggestions.extend(
                    codes[usize::from(plural)]
                        .iter()
                        .map(|code| decode_suffix(stem, code)),
                );
            } else if plural {
                suggestions.push(nominal(stem, true, true));
            } else {
                suggestions.push(stem.to_owned());
            }
        }
    }
    if phonetic {
        static MASCULINE_SINGULAR: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(":m:[si]").unwrap());
        static MASCULINE_PLURAL: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(":m:[pi]").unwrap());
        static FEMININE_SINGULAR: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(":f:[si]").unwrap());
        static FEMININE_PLURAL: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(":f:[pi]").unwrap());
        let pattern = match (feminine, plural) {
            (false, false) => &*MASCULINE_SINGULAR,
            (false, true) => &*MASCULINE_PLURAL,
            (true, false) => &*FEMININE_SINGULAR,
            (true, true) => &*FEMININE_PLURAL,
        };
        suggestions.extend(similar_words(word, |reading| pattern.is_match(reading)).cloned());
    }
    unique(suggestions)
}

pub(super) fn has_gender(word: &str, feminine: bool) -> bool {
    let participle = if feminine { ":f:s" } else { ":m:s" };
    lemmas(word)
        .iter()
        .any(|stem| DATA.feminine.contains_key(stem) || form(stem, ":Q", participle).is_some())
        || has_similar(word, |reading| reading.contains(&participle[..2]))
}

pub(super) fn switch_gender(word: &str, plural: Option<bool>) -> String {
    let mut results = Vec::new();
    for reading in analyze(word) {
        let feminine = if reading.tags.contains(":f") {
            false
        } else if reading.tags.contains(":m") {
            true
        } else {
            continue;
        };
        let numbers: &[bool] = match plural {
            Some(true) => &[true],
            Some(false) => &[false],
            None if reading.tags.contains(":s") => &[false],
            None if reading.tags.contains(":p") => &[true],
            None => &[false, true],
        };
        results.extend(
            numbers
                .iter()
                .map(|&plural| gender(word, feminine, plural, false)),
        );
    }
    unique(results)
}

pub(super) fn switch_number(word: &str) -> String {
    unique(analyze(word).into_iter().filter_map(|reading| {
        if reading.tags.contains(":s") {
            Some(nominal(word, true, false))
        } else if reading.tags.contains(":p") {
            Some(nominal(word, false, true))
        } else {
            None
        }
    }))
}

fn phonetic_id(word: &str) -> Option<usize> {
    DATA.phonetic_ids.get(word).copied().or_else(|| {
        (word.starts_with(char::is_uppercase))
            .then(|| DATA.phonetic_ids.get(&word.to_lowercase()).copied())
            .flatten()
    })
}

pub(super) fn phonetic_match(word: &str, pattern: &str) -> bool {
    let (other, require_difference) = pattern
        .strip_suffix('!')
        .map_or((pattern, false), |base| (base, true));
    (!require_difference || word.to_lowercase() != other.to_lowercase())
        && phonetic_id(word).is_some_and(|id| phonetic_id(other) == Some(id))
}

fn similar_words(word: &str, keep: impl Fn(&str) -> bool) -> impl Iterator<Item = &'static String> {
    phonetic_id(word)
        .into_iter()
        .flat_map(|id| &DATA.phonetic_groups[id])
        .filter(move |word| {
            DATA.phonetic_readings
                .get(word.as_str())
                .is_some_and(|readings| readings.iter().any(|reading| keep(reading)))
        })
}

pub(super) fn has_similar(word: &str, keep: impl Fn(&str) -> bool) -> bool {
    similar_words(word, keep).next().is_some()
}

pub(super) fn similar(
    word: &str,
    keep: impl Fn(&str) -> bool,
    substitute: bool,
    compound: bool,
) -> String {
    let (word, suffix) = if compound {
        split_verb(word)
    } else {
        (word, "")
    };
    let mut forms: Vec<_> = similar_words(word, &keep).cloned().collect();
    if forms.is_empty()
        && substitute
        && let Some(reading) = analyze(word)
            .into_iter()
            .find(|reading| reading.tags.contains(":V"))
    {
        let lemma = &reading.lemma;
        let candidates = DATA.derived_nouns.get(lemma).cloned().unwrap_or_else(|| {
            let forms: Vec<_> = [":m:s", ":f:s", ":m:p", ":f:p"]
                .into_iter()
                .filter_map(|gender| form(lemma, ":Q", gender))
                .collect();
            if forms.len() > 1 { forms } else { Vec::new() }
        });
        forms.extend(candidates.into_iter().filter(|candidate| {
            super::dictionary_readings(candidate)
                .iter()
                .any(|reading| keep(reading))
        }));
    }
    unique(forms.into_iter().map(|form| attach_suffix(form, suffix)))
}
