use regex::Regex;
use std::{
    collections::HashMap,
    env, fs,
    io::{self, BufReader, BufWriter, Write},
    path::PathBuf,
};

struct Affix<'a> {
    strip: &'a str,
    add: &'a str,
    continuation: &'a str,
    condition: Regex,
}

#[derive(Default)]
struct Group<'a> {
    combine: bool,
    rules: Vec<Affix<'a>>,
}

type Groups<'a> = HashMap<&'a str, Group<'a>>;

fn flags(value: &str) -> impl Iterator<Item = &str> {
    assert!(value.is_ascii() && value.len().is_multiple_of(2));
    (0..value.len()).step_by(2).map(|i| &value[i..i + 2])
}

fn empty_if_zero(value: &str) -> &str {
    if value == "0" { "" } else { value }
}

fn parse_affixes(input: &str) -> (Groups<'_>, Groups<'_>) {
    let (mut prefixes, mut suffixes) = (Groups::new(), Groups::new());
    for line in input.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        let groups = match fields.first().copied() {
            Some("PFX") => &mut prefixes,
            Some("SFX") => &mut suffixes,
            _ => continue,
        };
        match fields.as_slice() {
            [_, flag, combine, count] => {
                let count = count.parse().expect("invalid affix count");
                let group = Group {
                    combine: *combine == "Y",
                    rules: Vec::with_capacity(count),
                };
                assert!(groups.insert(flag, group).is_none());
            }
            [side, flag, strip, add, condition, ..] => {
                let (add, continuation) = add.split_once('/').unwrap_or((add, ""));
                let pattern = if *condition == "." {
                    String::new()
                } else if *side == "PFX" {
                    format!("^{condition}")
                } else {
                    format!("{condition}$")
                };
                groups
                    .get_mut(flag)
                    .expect("missing affix header")
                    .rules
                    .push(Affix {
                        strip: empty_if_zero(strip),
                        add: empty_if_zero(add),
                        continuation,
                        condition: Regex::new(&pattern).expect("invalid affix condition"),
                    });
            }
            _ => panic!("invalid affix row: {line}"),
        }
    }
    (prefixes, suffixes)
}

const KEEP_CASE: u8 = 1;
const NO_SUGGEST: u8 = 2;

struct Word {
    attributes: u8,
    prefixes: u32,
}

fn record(words: &mut HashMap<String, Word>, word: String, attributes: u8, prefixes: u32) {
    words
        .entry(word)
        .and_modify(|existing| {
            existing.attributes &= attributes;
            existing.prefixes |= prefixes;
        })
        .or_insert(Word {
            attributes,
            prefixes,
        });
}

fn expand(
    dictionary: &str,
    suffixes: &Groups<'_>,
    prefixes: &[(&str, &Group<'_>)],
    prefix_bits: &HashMap<&str, u32>,
) -> HashMap<String, Word> {
    let mut words = HashMap::new();
    let compatible = prefixes
        .iter()
        .filter(|(_, group)| group.combine)
        .fold(0, |bits, (flag, _)| bits | prefix_bits[flag]);
    for line in dictionary.lines().skip(1) {
        let Some(entry) = line.split_whitespace().next() else {
            continue;
        };
        let (root, flag_text) = entry.rsplit_once('/').unwrap_or((entry, ""));
        let mut attributes = 0;
        let mut allowed = 0;
        for flag in flags(flag_text) {
            match flag {
                "||" => attributes |= KEEP_CASE,
                "--" => attributes |= NO_SUGGEST,
                _ if prefix_bits.contains_key(flag) => allowed |= prefix_bits[flag],
                _ => assert!(
                    suffixes.contains_key(flag),
                    "unsupported flag {flag} on {root}"
                ),
            }
        }
        record(&mut words, root.to_owned(), attributes, allowed);
        for group in flags(flag_text).filter_map(|flag| suffixes.get(flag)) {
            let inherited = if group.combine {
                allowed & compatible
            } else {
                0
            };
            for rule in &group.rules {
                if let Some(form) = suffix_form(root, rule) {
                    let allowed = flags(rule.continuation)
                        .fold(inherited, |bits, flag| bits | prefix_bits[flag]);
                    record(&mut words, form, attributes, allowed);
                }
            }
        }
        // Some unit prefixes explicitly add a plural suffix, even though they
        // prohibit independent prefix/suffix combinations.
        for (_, group) in prefixes
            .iter()
            .filter(|(flag, _)| allowed & prefix_bits[flag] != 0)
        {
            for rule in group
                .rules
                .iter()
                .filter(|rule| !rule.continuation.is_empty())
            {
                if !rule.condition.is_match(root) {
                    continue;
                }
                let Some(stem) = root.strip_prefix(rule.strip) else {
                    continue;
                };
                let prefixed = format!("{}{stem}", rule.add);
                for group in flags(rule.continuation).map(|flag| &suffixes[flag]) {
                    for rule in &group.rules {
                        if let Some(form) = suffix_form(&prefixed, rule) {
                            let allowed = flags(rule.continuation)
                                .fold(0, |bits, flag| bits | prefix_bits[flag]);
                            record(&mut words, form, attributes, allowed);
                        }
                    }
                }
            }
        }
    }
    words
}

fn suffix_form(root: &str, rule: &Affix<'_>) -> Option<String> {
    if !rule.condition.is_match(root) {
        return None;
    }
    Some(format!("{}{}", root.strip_suffix(rule.strip)?, rule.add))
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=data/fr_FR.aff");
    println!("cargo:rerun-if-changed=data/fr_FR.dic");
    let (prefixes, suffixes) = parse_affixes(include_str!("data/fr_FR.aff"));
    let mut prefixes: Vec<_> = prefixes
        .iter()
        .map(|(flag, group)| (*flag, group))
        .collect();
    prefixes.sort_unstable_by_key(|(flag, _)| *flag);
    assert!(prefixes.len() <= (u32::BITS - 2) as usize);
    let bits: HashMap<_, _> = prefixes
        .iter()
        .enumerate()
        .map(|(i, (flag, _))| (*flag, 1 << i))
        .collect();
    let mut words: Vec<_> = expand(include_str!("data/fr_FR.dic"), &suffixes, &prefixes, &bits)
        .into_iter()
        .collect();
    words.sort_unstable_by(|left, right| left.0.cmp(&right.0));

    let path = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        const SOURCE: &str = "data/grammalecte-lexical.json";
        println!("cargo:rerun-if-changed={SOURCE}");
        let mut input = BufReader::new(fs::File::open(SOURCE)?);
        let output = fs::File::create(path.join("grammalecte-lexical.json.gz"))?;
        let mut compressed = flate2::write::GzEncoder::new(output, flate2::Compression::best());
        io::copy(&mut input, &mut compressed)?;
        compressed.finish()?;
    }
    // An index row is a little-endian offset and a packed attributes/prefix
    // word. The offset points to a length-prefixed UTF-8 word.
    let mut lexicon = BufWriter::new(fs::File::create(path.join("words.bin"))?);
    let mut index = BufWriter::new(fs::File::create(path.join("index.bin"))?);
    let mut offset = 0_u32;
    for (word, data) in words {
        let length = u8::try_from(word.len()).expect("dictionary word fits in a byte");
        let attributes = (data.prefixes << 2) | u32::from(data.attributes);
        index.write_all(&offset.to_le_bytes())?;
        index.write_all(&attributes.to_le_bytes())?;
        lexicon.write_all(&[length])?;
        lexicon.write_all(word.as_bytes())?;
        offset += 1 + u32::from(length);
    }
    index.flush()?;
    lexicon.flush()?;

    let mut file = BufWriter::new(fs::File::create(path.join("prefixes.txt"))?);
    for (flag, group) in prefixes {
        for rule in &group.rules {
            // Empty identity rules do not add a way to spell a word.
            if !rule.add.is_empty() {
                writeln!(
                    file,
                    "{}\t{}\t{}\t{:x}",
                    rule.add, rule.strip, rule.condition, bits[flag]
                )?;
            }
        }
    }
    file.flush()
}
