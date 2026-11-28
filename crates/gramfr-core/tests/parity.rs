use gramfr_core::{Checker, Span};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::PathBuf,
};

fn fixture(input: &str) -> (String, Vec<Span>) {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut rest = input;
    while let Some((before, after)) = rest.split_once("{{") {
        let (error, tail) = after
            .split_once("}}")
            .expect("fixture marks a complete span");
        text.push_str(before);
        let start = text.len();
        text.push_str(error);
        spans.push(Span {
            start,
            end: text.len(),
        });
        rest = tail;
    }
    text.push_str(rest);
    (text, spans)
}

#[test]
fn fixture_offsets_use_utf8_bytes() {
    let (text, spans) = fixture("Été, {{une}} {{maisson}}.");
    assert_eq!(text, "Été, une maisson.");
    assert_eq!(
        spans
            .iter()
            .map(|span| &text[span.start..span.end])
            .collect::<Vec<_>>(),
        ["une", "maisson"]
    );
}

#[test]
#[ignore = "requires a local Grammalecte source checkout"]
fn upstream_corpus() {
    let path = env::var_os("GRAMMALECTE_RULES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../upstream/grammalecte/gc_lang/fr/rules.grx")
        });
    let source =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let checker = Checker {
        spelling: false,
        ..Checker::default()
    };
    let mut unexpected = BTreeMap::<&str, usize>::new();
    let mut clean = 0;
    let mut clean_exact = 0;
    let mut marked = 0;
    let mut marked_exact = 0;
    let mut expected_spans = 0;
    let mut matched_spans = 0;
    let mut suggestion_cases = 0;
    let mut suggestion_matches = 0;
    let mut option_cases = 0;

    for line in source.lines().filter_map(|line| line.strip_prefix("TEST:")) {
        let line = line.trim();
        if line.starts_with("__")
            && line.split_whitespace().next().is_some_and(|tag| {
                tag.strip_prefix("__")
                    .and_then(|tag| tag.strip_suffix("__"))
                    .is_some_and(|tag| {
                        !tag.is_empty() && tag.chars().all(|ch| ch.is_ascii_alphanumeric())
                    })
            })
        {
            option_cases += 1;
            continue;
        }
        let (input, suggestions) =
            line.split_once("->>")
                .map_or((line, None), |(input, expected)| {
                    let expected = expected.trim();
                    let expected = expected
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .unwrap_or(expected);
                    (input.trim(), Some(expected))
                });
        let (text, expected) = fixture(input);
        let results = checker.check(&text);
        let reported: BTreeSet<_> = results.iter().map(|diagnostic| diagnostic.span).collect();
        let expected_set: BTreeSet<_> = expected.iter().copied().collect();
        let exact = expected_set == reported;
        if expected.is_empty() {
            clean += 1;
            clean_exact += usize::from(exact);
            for result in &results {
                *unexpected.entry(result.rule_id).or_default() += 1;
            }
        } else {
            marked += 1;
            marked_exact += usize::from(exact);
            expected_spans += expected_set.len();
            matched_spans += expected_set.intersection(&reported).count();
        }
        if let Some(suggestions) = suggestions {
            suggestion_cases += 1;
            let wanted: Vec<_> = suggestions.split("|||").collect();
            if exact
                && wanted.len() == expected.len()
                && wanted.iter().zip(&expected).all(|(want, span)| {
                    let want: BTreeSet<_> = want.split('|').collect();
                    results.iter().any(|diagnostic| {
                        diagnostic.span == *span
                            && (diagnostic
                                .suggestions
                                .iter()
                                .map(String::as_str)
                                .collect::<BTreeSet<_>>()
                                == want
                                || (want == BTreeSet::from([""])
                                    && diagnostic.suggestions.is_empty()))
                    })
                })
            {
                suggestion_matches += 1;
            }
        }
    }
    assert!(
        clean > 0 && marked > 0,
        "corpus contains both clean and marked fixtures"
    );
    println!("Clean fixtures: {clean_exact}/{clean}");
    println!("Marked fixtures with exact spans: {marked_exact}/{marked}");
    println!("Expected spans found: {matched_spans}/{expected_spans}");
    println!("Fixtures with exact spans and suggestions: {suggestion_matches}/{suggestion_cases}");
    println!("Option-specific fixtures skipped: {option_cases}");
    let mut unexpected: Vec<_> = unexpected.into_iter().collect();
    unexpected.sort_by_key(|&(id, count)| (std::cmp::Reverse(count), id));
    println!(
        "Most reported rules in clean fixtures: {:?}",
        &unexpected[..unexpected.len().min(5)]
    );
}
