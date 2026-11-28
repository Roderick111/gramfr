mod calendar;
mod conditions;
mod inflections;
mod regex_pipeline;
pub use regex_pipeline::format_grammalecte;
pub(crate) use regex_pipeline::{default_option, default_options};

use std::{
    borrow::Cow,
    cell::{OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{LazyLock, OnceLock},
};

use regex::{Captures, Regex};
use serde::Deserialize;
use unicode_normalization::{UnicodeNormalization, is_nfc};

use crate::{
    Category, Diagnostic, GrammalecteOptions, Rule, Span, analyze,
    document::{Document, Kind, match_case, normalize},
};

use conditions::{Condition, Context, Pattern, Text, TokenRef};

#[derive(Deserialize)]
struct Node {
    next: HashMap<String, usize>,
    lemmas: HashMap<String, usize>,
    morph: Vec<Arc>,
    multi: Vec<Arc>,
    values: Vec<Arc>,
    meta: BTreeMap<String, usize>,
    tags: BTreeMap<String, usize>,
    phonetic: BTreeMap<String, usize>,
    jump: Option<usize>,
    groups: Vec<Vec<Step>>,
}

#[derive(Deserialize)]
struct Arc {
    pattern: String,
    regex: bool,
    target: usize,
}

impl Arc {
    fn matches(&self, readings: &[String]) -> bool {
        if readings.is_empty() {
            return false;
        }
        let (positive, negative) = self.pattern.split_once('¬').unwrap_or((&self.pattern, ""));
        let matches = |pattern: &str, reading: &String| {
            if self.regex {
                arc_regex(pattern).is_match(reading)
            } else {
                reading.contains(pattern)
            }
        };
        if negative == "*" {
            return !positive.is_empty()
                && readings.iter().all(|reading| matches(positive, reading));
        }
        (negative.is_empty() || !readings.iter().any(|reading| matches(negative, reading)))
            && (positive.is_empty() || readings.iter().any(|reading| matches(positive, reading)))
    }
}

#[derive(Deserialize)]
struct Action {
    id: String,
    option: String,
    category: Category,
    description: String,
    replacement: String,
    suggestion: Option<Text>,
    start: isize,
    end: isize,
    after_start: bool,
    before_end: bool,
    match_case: bool,
    priority: u8,
}

#[derive(Deserialize)]
struct Step {
    condition: Option<Box<Condition>>,
    #[serde(default)]
    option: String,
    #[serde(default)]
    requires_memo: bool,
    action: Effect,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Effect {
    Report(Box<Action>),
    Gate,
    Memo,
    UnknownMemo,
    UnknownGate,
    Rewrite {
        start: isize,
        end: isize,
        replacement: String,
        computed: Option<Box<Text>>,
        match_case: bool,
    },
    Tag {
        start: isize,
        end: isize,
        value: String,
    },
    Immune {
        start: isize,
        end: isize,
        value: String,
    },
    Select {
        token: TokenRef,
        positive: Pattern,
        negative: Pattern,
    },
    Define {
        token: TokenRef,
        readings: String,
        #[serde(default)]
        append: bool,
    },
    DefineFrom {
        token: TokenRef,
        start: Option<isize>,
        end: Option<isize>,
    },
    RewriteMorphology {
        token: TokenRef,
        pattern: Pattern,
        replacement: String,
        use_regex: bool,
    },
    Multi {
        start: isize,
        end: isize,
        readings: Vec<String>,
    },
    SetMeta {
        token: TokenRef,
        token_type: String,
    },
}

impl Action {
    fn rule(&'static self) -> Rule {
        Rule {
            id: &self.id,
            category: self.category,
            description: &self.description,
        }
    }
}

#[derive(Deserialize)]
struct GraphStage {
    option: String,
    late: bool,
    nodes: Vec<Node>,
}

static GRAPHS: LazyLock<Vec<GraphStage>> =
    LazyLock::new(|| read_graphs().expect("embedded Grammalecte graph is valid"));

#[cfg(not(target_arch = "wasm32"))]
fn read_graphs() -> serde_json::Result<Vec<GraphStage>> {
    serde_json::from_str(include_str!("../../data/grammalecte-lexical.json"))
}

#[cfg(target_arch = "wasm32")]
fn read_graphs() -> serde_json::Result<Vec<GraphStage>> {
    let data = include_bytes!(concat!(env!("OUT_DIR"), "/grammalecte-lexical.json.gz"));
    let reader = std::io::BufReader::new(flate2::read::GzDecoder::new(&data[..]));
    serde_json::from_reader(reader)
}

static MORPH_REGEXES: LazyLock<HashMap<&'static str, OnceLock<Regex>>> = LazyLock::new(|| {
    GRAPHS
        .iter()
        .flat_map(|stage| &stage.nodes)
        .flat_map(|node| node.morph.iter().chain(&node.multi).chain(&node.values))
        .filter(|arc| arc.regex)
        .flat_map(|arc| arc.pattern.split('¬'))
        .filter(|pattern| !pattern.is_empty() && *pattern != "*")
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|pattern| (pattern, OnceLock::new()))
        .collect()
});

fn arc_regex(pattern: &str) -> &Regex {
    MORPH_REGEXES[pattern]
        .get_or_init(|| Regex::new(pattern).expect("imported morphology pattern is valid"))
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    GRAPHS
        .iter()
        .flat_map(|stage| &stage.nodes)
        .flat_map(|node| node.groups.iter().flatten())
        .filter_map(|step| match &step.action {
            Effect::Report(action) => Some(action),
            _ => None,
        })
        .map(|action| (action.id.as_str(), action.rule()))
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .collect()
});

pub(crate) fn rules() -> impl Iterator<Item = Rule> {
    RULES.iter().copied().chain(regex_pipeline::rules())
}

struct GraphToken<'a> {
    value: Cow<'a, str>,
    lower: Option<String>,
    kind: &'static str,
    span: Span,
    work_span: Span,
    readings: OnceCell<Vec<String>>,
    override_morph: RefCell<Option<Vec<String>>>,
    tags: BTreeSet<&'static str>,
    immunity: Option<&'static str>,
    ordinal: usize,
    multi_end: Option<usize>,
    multi_readings: &'static [String],
}

fn dictionary_readings(value: &str) -> Vec<String> {
    analyze(value)
        .into_iter()
        .map(|reading| format!(">{}/{}", reading.lemma, reading.tags))
        .collect()
}

impl<'a> GraphToken<'a> {
    fn new(value: Cow<'a, str>, span: Span, kind: &'static str) -> Self {
        let lower = value
            .starts_with(char::is_uppercase)
            .then(|| value.to_lowercase());
        Self {
            value,
            lower,
            kind,
            span,
            work_span: span,
            readings: OnceCell::new(),
            override_morph: RefCell::new(None),
            tags: BTreeSet::new(),
            immunity: None,
            ordinal: 0,
            multi_end: None,
            multi_readings: &[],
        }
    }

    fn sentinel(value: &'static str, offset: usize) -> Self {
        let token = Self::new(Cow::Borrowed(value), Span::new(offset, offset), "INFO");
        token.set_morphology(vec![value.to_owned()]);
        token
    }

    fn with_morphology<T>(&self, read: impl FnOnce(&[String]) -> T) -> T {
        let selected = self.override_morph.borrow();
        read(
            selected
                .as_deref()
                .unwrap_or_else(|| self.dictionary_morphology()),
        )
    }

    fn set_morphology(&self, readings: Vec<String>) {
        self.override_morph.replace(Some(readings));
    }

    fn dictionary_morphology(&self) -> &[String] {
        self.readings
            .get_or_init(|| dictionary_readings(&self.value))
    }

    fn replace(&mut self, value: String) {
        self.lower = value
            .starts_with(char::is_uppercase)
            .then(|| value.to_lowercase());
        self.value = Cow::Owned(value);
        self.readings.take();
    }

    fn follow(&self, node: &Node, mut emit: impl FnMut(usize, Option<usize>)) -> bool {
        let mut matched = false;
        let mut add = |target, end| {
            matched = true;
            emit(target, end);
        };
        let exact = node.next.get(self.value.as_ref()).copied();
        if let Some(target) = exact {
            add(target, None);
        }
        if let Some(target) = self
            .lower
            .as_ref()
            .and_then(|word| node.next.get(word).copied())
            && Some(target) != exact
        {
            add(target, None);
        }
        if !matches!(self.kind, "INFO" | "PUNC" | "SIGN") {
            for arc in &node.values {
                let (positive, negative) =
                    arc.pattern.split_once('¬').unwrap_or((&arc.pattern, ""));
                if (negative.is_empty() || !arc_regex(negative).is_match(&self.value))
                    && (positive.is_empty() || arc_regex(positive).is_match(&self.value))
                {
                    add(arc.target, None);
                }
            }
        }
        if self.kind.starts_with("WORD") {
            if !node.lemmas.is_empty() {
                // Lemma arcs use dictionary readings. Morphology arcs see disambiguation.
                for reading in self.dictionary_morphology() {
                    if let Some((lemma, _)) =
                        reading.strip_prefix('>').and_then(|s| s.split_once('/'))
                        && let Some(&target) = node.lemmas.get(lemma)
                    {
                        add(target, None);
                    }
                }
            }
            for (similar, &target) in &node.phonetic {
                if inflections::phonetic_match(&self.value, similar) {
                    add(target, None);
                }
            }
            for arc in &node.morph {
                if self.with_morphology(|readings| arc.matches(readings)) {
                    add(arc.target, None);
                }
            }
        }
        if let Some(end) = self.multi_end {
            for arc in &node.multi {
                if arc.matches(self.multi_readings) {
                    add(arc.target, Some(end));
                }
            }
        }
        for tag in &self.tags {
            if let Some(&target) = node.tags.get(*tag) {
                add(target, None);
            }
        }
        for (meta, &target) in &node.meta {
            if meta == "*" || meta == self.kind || (meta.contains('¬') && !meta.contains(self.kind))
            {
                add(target, None);
            }
        }
        matched
    }
}

fn kind(token: &crate::document::Token<'_>) -> &'static str {
    match token.kind {
        Kind::Word => "WORD",
        Kind::Number if token.text.chars().any(char::is_alphabetic) => "WORDORD",
        Kind::Number => "NUM",
        Kind::Protected => "LINK",
        Kind::Other if "[][,.;:!?…«»“”‘’\"(){}·–—¿¡".contains(token.text) => {
            "PUNC"
        }
        Kind::Other if "&%‰€$+±=*/<>⩾⩽#|×¥£¢฿§¬÷@-".contains(token.text) => {
            "SIGN"
        }
        Kind::Other if token.text == "_" => "UNDERSCORE",
        _ => "OTHER",
    }
}

fn graph_tokens<'a>(document: &Document<'a>) -> Vec<Vec<GraphToken<'a>>> {
    let mut sentences = Vec::new();
    for paragraph in regex_pipeline::paragraphs(document) {
        let mut tokens = document
            .tokens
            .iter()
            .skip(
                document
                    .tokens
                    .partition_point(|token| token.span.start < paragraph.start),
            )
            .take_while(|token| token.span.start < paragraph.end)
            .peekable();
        let text = &document.source[paragraph.start..paragraph.end];
        for span in regex_pipeline::sentence_boundaries(text) {
            let start = paragraph.start + span.start;
            let end = paragraph.start + span.end;
            let mut sentence = vec![GraphToken::sentinel("<start>", start)];
            while tokens.peek().is_some_and(|token| token.span.end <= end) {
                let token = tokens.next().expect("peeked a token");
                if token.kind == Kind::Space {
                    continue;
                }
                let normalized = normalize(token.text);
                let value = if normalized.contains('\'') {
                    Cow::Owned(normalized.replace('\'', "’"))
                } else {
                    normalized
                };
                if token.kind == Kind::Word
                    && let Some((prefix, _)) = value.split_once('’')
                    && matches!(
                        prefix.to_lowercase().as_str(),
                        "l" | "d"
                            | "n"
                            | "m"
                            | "t"
                            | "s"
                            | "j"
                            | "c"
                            | "ç"
                            | "lorsqu"
                            | "puisqu"
                            | "jusqu"
                            | "quoiqu"
                            | "qu"
                            | "presqu"
                            | "quelqu"
                    )
                    && let Some((apostrophe, ch)) = token
                        .text
                        .char_indices()
                        .find(|&(_, ch)| matches!(ch, '\'' | '’' | 'ʼ'))
                {
                    let value_boundary = prefix.len() + '’'.len_utf8();
                    let byte_boundary = token.span.start + apostrophe + ch.len_utf8();
                    sentence.push(GraphToken::new(
                        Cow::Owned(value[..value_boundary].to_owned()),
                        Span::new(token.span.start, byte_boundary),
                        "WORDELD",
                    ));
                    sentence.push(GraphToken::new(
                        Cow::Owned(value[value_boundary..].to_owned()),
                        Span::new(byte_boundary, token.span.end),
                        "WORD",
                    ));
                } else {
                    sentence.push(GraphToken::new(value, token.span, kind(token)));
                }
            }
            if sentence.len() > 1 {
                sentence.push(GraphToken::sentinel("<end>", end));
                sentences.push(sentence);
            }
        }
    }
    sentences
}

fn reference_tokens(source: &str) -> Vec<Vec<GraphToken<'_>>> {
    regex_pipeline::sentence_boundaries(source)
        .filter_map(|sentence| {
            let mut tokens = vec![GraphToken::sentinel("<start>", sentence.start)];
            tokens.extend(
                crate::morphology::spelling::tokens(&source[sentence.start..sentence.end]).map(
                    |(kind, word, span)| {
                        let value = if is_nfc(word) {
                            Cow::Borrowed(word)
                        } else {
                            Cow::Owned(word.nfc().collect())
                        };
                        GraphToken::new(
                            value,
                            Span::new(sentence.start + span.start, sentence.start + span.end),
                            kind,
                        )
                    },
                ),
            );
            (tokens.len() > 1).then(|| {
                tokens.push(GraphToken::sentinel("<end>", sentence.end));
                tokens
            })
        })
        .collect()
}

fn token_position(first: usize, last: usize, index: isize) -> Option<usize> {
    if index > 0 {
        first.checked_add_signed(index - 1)
    } else {
        last.checked_add_signed(index)
    }
}

fn expand<'a>(template: &'a str, context: &Context<'_, '_>) -> Cow<'a, str> {
    static REFERENCES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\(-?[0-9]+)").expect("token reference pattern is valid"));
    REFERENCES.replace_all(template, |capture: &Captures<'_>| {
        let reference: isize = capture[1].parse().expect("bounded token reference");
        let index = match reference {
            0 => context.first.checked_sub(1),
            negative if negative < 0 => token_position(context.first, context.last, negative + 1),
            positive => token_position(context.first, context.last, positive),
        };
        index
            .and_then(|index| context.tokens.get(index))
            .map_or("", |token| token.value.as_ref())
    })
}

fn token_range(
    context: &Context<'_, '_>,
    start: isize,
    end: isize,
) -> Option<std::ops::RangeInclusive<usize>> {
    let first = token_position(context.first, context.last, start)?;
    let last = token_position(context.first, context.last, end)?;
    (first <= last && last < context.tokens.len()).then_some(first..=last)
}

impl Action {
    fn diagnostic(&'static self, context: &Context<'_, '_>) -> Option<Diagnostic> {
        let start = context
            .tokens
            .get(token_position(context.first, context.last, self.start)?)?;
        let end = context
            .tokens
            .get(token_position(context.first, context.last, self.end)?)?;
        if start
            .immunity
            .is_some_and(|option| option == "*" || option.contains(&self.option))
        {
            return None;
        }
        let span = Span::new(
            if self.after_start {
                start.span.end
            } else {
                start.span.start
            },
            if self.before_end {
                end.span.start
            } else {
                end.span.end
            },
        );
        let selected = context.source.get(span.start..span.end)?;
        let expanded = if let Some(suggestion) = &self.suggestion {
            suggestion.render(context)?
        } else if self.replacement == "_" {
            Cow::Borrowed("")
        } else {
            expand(&self.replacement, context)
        };
        let no_suggestions =
            self.suggestion.is_some() && expanded.is_empty() || self.replacement == "_";
        let suggestions = if no_suggestions {
            Vec::new()
        } else {
            expanded
                .split('|')
                .map(|value| {
                    if self.match_case {
                        match_case(selected, value)
                    } else {
                        value.to_owned()
                    }
                })
                .collect()
        };
        let rule = self.rule();
        Some(Diagnostic {
            rule_id: rule.id,
            category: rule.category,
            span,
            message: expand(rule.description, context),
            suggestions,
        })
    }
}

#[derive(Default)]
struct Rewrite {
    remove: bool,
    value: Option<String>,
    merge: Option<(usize, Option<String>)>,
}

struct SentenceText<'a> {
    source: &'a str,
    span: Span,
    working: Vec<char>,
}

impl SentenceText<'_> {
    fn overwrite(&mut self, span: Span, value: &str) {
        let region = &mut self.working[span.start..span.end];
        for (ch, replacement) in region
            .iter_mut()
            .zip(value.chars().chain(std::iter::repeat(' ')))
        {
            *ch = replacement;
        }
    }
}

fn schedule_rewrite(
    pending: &mut [Rewrite],
    context: &Context<'_, '_>,
    range: std::ops::RangeInclusive<usize>,
    replacement: &str,
    computed: Option<&Text>,
    case_sensitive: bool,
) {
    if context.tokens[range.clone()]
        .iter()
        .any(|token| matches!(token.kind, "INFO" | "LINK"))
    {
        return;
    }
    if computed.is_none() && replacement == "*" {
        for edit in &mut pending[range] {
            edit.remove = true;
        }
    } else if computed.is_none()
        && let Some(value) = replacement.strip_prefix('␣')
    {
        pending[*range.start()].merge = Some((
            *range.end(),
            (!value.is_empty()).then(|| expand(value, context).into_owned()),
        ));
    } else if computed.is_none() && replacement == "_" {
        for edit in &mut pending[range] {
            edit.value = Some("_".to_owned());
        }
    } else {
        let replacement = if let Some(computed) = computed {
            let Some(value) = computed.render(context) else {
                return;
            };
            value
        } else {
            expand(replacement, context)
        };
        let many = range.start() != range.end();
        let pieces: Vec<_> = if many {
            replacement.split('|').collect()
        } else {
            vec![&replacement]
        };
        if pieces.len() != range.clone().count() {
            return;
        }
        let uppercase = case_sensitive
            && context.tokens[*range.start()]
                .value
                .starts_with(char::is_uppercase);
        for (index, value) in range.zip(pieces) {
            if many && (value.is_empty() || value == "*") {
                pending[index].remove = true;
            } else {
                pending[index].value = Some(if uppercase {
                    match_case("A", value)
                } else {
                    value.to_owned()
                });
            }
        }
    }
}

fn apply_rewrites(
    tokens: &mut Vec<GraphToken<'_>>,
    pending: Vec<Rewrite>,
    text: &mut SentenceText<'_>,
) {
    let mut input = std::mem::take(tokens).into_iter().zip(pending).enumerate();
    while let Some((index, (mut token, edit))) = input.next() {
        if let Some((mut last, mut merged)) = edit.merge {
            let mut value = token.value.to_string();
            while last > index
                && let Some((position, (next, edit))) = input.next()
            {
                let gap = text
                    .source
                    .get(token.span.end..next.span.start)
                    .map_or(0, |gap| gap.chars().count());
                value.extend(std::iter::repeat_n(' ', gap));
                value.push_str(&next.value);
                token.span.end = next.span.end;
                token.work_span.end = next.work_span.end;
                if let Some((nested_end, nested_value)) = edit.merge
                    && nested_end > last
                {
                    last = nested_end;
                    if nested_value.is_some() {
                        merged = nested_value;
                    }
                }
                if position == last {
                    break;
                }
            }
            if let Some(merged) = merged {
                text.overwrite(token.work_span, &merged);
                value = merged;
            }
            token.replace(value);
        } else if edit.remove {
            text.overwrite(token.work_span, "");
            continue;
        }
        if let Some(value) = edit.value {
            text.overwrite(token.work_span, &value);
            token.replace(value);
        }
        tokens.push(token);
    }
}

type Errors = BTreeMap<usize, (u8, Diagnostic)>;

struct Configuration<'a> {
    enabled: &'a dyn Fn(Rule) -> bool,
    options: &'a GrammalecteOptions,
}

fn save_error(errors: &mut Errors, priority: u8, diagnostic: Diagnostic) {
    if errors
        .get(&diagnostic.span.start)
        .is_none_or(|(previous, _)| priority > *previous)
    {
        errors.insert(diagnostic.span.start, (priority, diagnostic));
    }
}

fn advance(
    token: &GraphToken<'_>,
    graph: &[Node],
    start: usize,
    mut on_match: impl FnMut(usize, Option<usize>),
) {
    let mut node = start;
    let mut jumped = false;
    loop {
        let matched = token.follow(&graph[node], &mut on_match);
        if jumped && !matched && start != 0 {
            on_match(start, None);
        }
        let Some(next) = graph[node].jump else { break };
        node = next;
        jumped = true;
    }
}

fn execute(
    group: &'static [Step],
    tokens: &mut [GraphToken<'_>],
    pending: &mut [Rewrite],
    matched: std::ops::RangeInclusive<usize>,
    text: &SentenceText<'_>,
    config: &Configuration<'_>,
    errors: &mut Errors,
) -> bool {
    let (first, last) = matched.into_inner();
    let mut memo = false;
    let mut memo_known = true;
    let mut changed = false;
    for step in group {
        if !config.options.enabled(&step.option) {
            continue;
        }
        if matches!(step.action, Effect::UnknownGate) {
            break;
        }
        if matches!(step.action, Effect::UnknownMemo) || (step.requires_memo && !memo_known) {
            if matches!(step.action, Effect::Gate) {
                break;
            }
            memo_known = false;
            continue;
        }
        let context = Context {
            tokens,
            source: text.source,
            sentence: text,
            first,
            last,
            memo,
            options: config.options,
        };
        let evaluated = step
            .condition
            .as_ref()
            .map_or(Some(true), |condition| condition.evaluate(&context));
        memo_known = evaluated.is_some();
        memo = evaluated.unwrap_or(false);
        if !memo {
            if matches!(step.action, Effect::Gate) {
                break;
            }
            continue;
        }
        match &step.action {
            Effect::Report(action) => {
                if !(config.enabled)(action.rule()) {
                    continue;
                }
                if let Some(diagnostic) = action.diagnostic(&context) {
                    save_error(errors, action.priority, diagnostic);
                }
            }
            Effect::Rewrite {
                start,
                end,
                replacement,
                computed,
                match_case,
            } => {
                if let Some(range) = token_range(&context, *start, *end) {
                    schedule_rewrite(
                        pending,
                        &context,
                        range,
                        replacement,
                        computed.as_deref(),
                        *match_case,
                    );
                    changed = true;
                }
            }
            Effect::Tag { start, end, value } => {
                if let Some(range) = token_range(&context, *start, *end) {
                    for index in range {
                        tokens[index].tags.extend(value.split('|'));
                    }
                }
            }
            Effect::Immune { start, end, value } => {
                if let Some(range) = token_range(&context, *start, *end) {
                    for index in range {
                        let token = &mut tokens[index];
                        token.immunity = Some(if value.is_empty() { "*" } else { value });
                        errors.remove(&token.span.start);
                    }
                }
            }
            Effect::Select {
                token,
                positive,
                negative,
            } => {
                let Some(index) = token.resolve(&context) else {
                    continue;
                };
                let token = &tokens[index];
                let selected = token.with_morphology(|readings| {
                    if readings.len() < 2 {
                        return None;
                    }
                    let selected: Vec<_> = readings
                        .iter()
                        .filter(|reading| {
                            (positive.is_empty() || positive.matches(reading))
                                && (negative.is_empty() || !negative.matches(reading))
                        })
                        .cloned()
                        .collect();
                    (!selected.is_empty() && selected.len() != readings.len()).then_some(selected)
                });
                if let Some(selected) = selected {
                    token.set_morphology(selected);
                }
            }
            Effect::Define {
                token,
                readings,
                append,
            } => {
                if let Some(index) = token.resolve(&context) {
                    let token = &tokens[index];
                    let mut updated = if *append {
                        token.with_morphology(<[String]>::to_vec)
                    } else {
                        Vec::new()
                    };
                    updated.extend(readings.split('|').map(str::to_owned));
                    token.set_morphology(updated);
                }
            }
            Effect::DefineFrom { token, start, end } => {
                if let Some(index) = token.resolve(&context) {
                    let token = &tokens[index];
                    token.set_morphology(dictionary_readings(conditions::slice(
                        &token.value,
                        *start,
                        *end,
                    )));
                }
            }
            Effect::RewriteMorphology {
                token,
                pattern,
                replacement,
                use_regex,
            } => {
                if let Some(index) = token.resolve(&context) {
                    let token = &tokens[index];
                    let updated = token.with_morphology(|readings| {
                        readings
                            .iter()
                            .map(|reading| pattern.replace(reading, replacement, *use_regex))
                            .collect()
                    });
                    token.set_morphology(updated);
                }
            }
            Effect::SetMeta { token, token_type } => {
                if let Some(index) = token.resolve(&context) {
                    tokens[index].kind = token_type;
                }
            }
            Effect::Multi {
                start,
                end,
                readings,
            } => {
                if let Some(range) = token_range(&context, *start, *end) {
                    let (first, last) = range.into_inner();
                    tokens[first].multi_end = Some(tokens[last].ordinal);
                    tokens[first].multi_readings = readings;
                    tokens[last].multi_readings = readings;
                }
            }
            Effect::Gate | Effect::Memo | Effect::UnknownMemo | Effect::UnknownGate => {}
        }
    }
    changed
}

pub(crate) fn check(
    document: &Document<'_>,
    enabled: impl Fn(Rule) -> bool,
    options: &GrammalecteOptions,
    diagnostics: &mut Vec<Diagnostic>,
    reference: bool,
) {
    let config = Configuration {
        enabled: &enabled,
        options,
    };
    let mut errors = Errors::new();
    for paragraph in regex_pipeline::paragraphs(document) {
        let mapped = regex_pipeline::paragraph(document, paragraph, &config, &mut errors);
        let sentences = if reference {
            reference_tokens(&mapped.working)
        } else {
            graph_tokens(&Document::new(&mapped.working))
        };
        for mut sentence in sentences {
            let first = sentence[0].span.start;
            let last = sentence.last().expect("sentence has end sentinel").span.end;
            // Grammalecte bounds sentence matching to sentences under 3,000 characters.
            if !(3..3000).contains(&mapped.working[first..last].chars().take(3000).count()) {
                continue;
            }
            let mut sentence_text = mapped.window(Span::new(first, last), document.source);
            regex_pipeline::sentence(&mut sentence_text, document, &config, &mut errors, false);
            let mut text = SentenceText {
                source: document.source,
                span: mapped.source_span(Span::new(first, last)),
                working: sentence_text.working.chars().collect(),
            };
            for (ordinal, token) in sentence.iter_mut().enumerate() {
                let local = Span::new(token.span.start - first, token.span.end - first);
                token.work_span = Span::new(
                    sentence_text
                        .scalar_at(local.start)
                        .expect("token start is a character boundary"),
                    sentence_text
                        .scalar_at(local.end)
                        .expect("token end is a character boundary"),
                );
                token.span = sentence_text.source_span(local);
                token.ordinal = ordinal;
            }
            let mut late = false;
            for stage in &*GRAPHS {
                if stage.late && !late {
                    late = true;
                    if regex_pipeline::has_late_rules(options) {
                        sentence_text.sync_working(&text.working);
                        regex_pipeline::sentence(
                            &mut sentence_text,
                            document,
                            &config,
                            &mut errors,
                            true,
                        );
                    }
                }
                if !options.enabled(&stage.option) {
                    continue;
                }
                let graph = &stage.nodes;
                let mut active = Vec::new();
                let mut next = Vec::new();
                let mut pending: Vec<_> = (0..sentence.len()).map(|_| Rewrite::default()).collect();
                let mut changed = false;
                for last in 0..sentence.len() {
                    let token = &sentence[last];
                    active.push((last, 0, None));
                    for (first, node, multi_end) in active.drain(..) {
                        if let Some(end) = multi_end {
                            if token.ordinal <= end {
                                next.push((first, node, multi_end));
                            }
                            if token.ordinal != end {
                                continue;
                            }
                        }
                        advance(token, graph, node, |node, end| {
                            next.push((first, node, end))
                        });
                    }
                    std::mem::swap(&mut active, &mut next);
                    let ordinal = token.ordinal;
                    for (first, node, multi_end) in &mut active {
                        if multi_end.is_some_and(|end| ordinal < end) {
                            continue;
                        }
                        *multi_end = None;
                        for group in &graph[*node].groups {
                            changed |= execute(
                                group,
                                &mut sentence,
                                &mut pending,
                                *first..=last,
                                &text,
                                &config,
                                &mut errors,
                            );
                        }
                    }
                }
                if changed {
                    apply_rewrites(&mut sentence, pending, &mut text);
                }
            }
        }
    }
    diagnostics.retain(|diagnostic| {
        let native = diagnostic.span;
        !errors
            .range(..=native.start)
            .next_back()
            .is_some_and(|(_, (_, imported))| {
                regex_pipeline::replaces_builtin(imported, diagnostic)
            })
    });
    let builtin: BTreeSet<_> = diagnostics
        .iter()
        .map(|diagnostic| diagnostic.span)
        .collect();
    diagnostics.extend(
        errors
            .into_values()
            .map(|(_, error)| error)
            .filter(|error| !builtin.contains(&error.span)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_rewrite_keeps_original_byte_spans_and_effective_token_values() {
        let source = "L’été est bleu clair ici.";
        let document = Document::new(source);
        let mut sentences = graph_tokens(&document);
        let sentence = &mut sentences[0];
        let mut text = SentenceText {
            source,
            span: Span::new(0, source.len()),
            working: source.chars().collect(),
        };
        for token in sentence.iter_mut() {
            token.work_span = Span::new(
                source[..token.span.start].chars().count(),
                source[..token.span.end].chars().count(),
            );
        }
        let mut pending: Vec<_> = (0..sentence.len()).map(|_| Rewrite::default()).collect();
        {
            let context = Context {
                tokens: sentence,
                source,
                sentence: &text,
                first: 3,
                last: 6,
                memo: false,
                options: &GrammalecteOptions::default(),
            };
            schedule_rewrite(&mut pending, &context, 4..=5, "␣", None, false);
            schedule_rewrite(&mut pending, &context, 6..=6, "*", None, false);
            schedule_rewrite(&mut pending, &context, 3..=3, "était", None, false);
            assert_eq!(sentence[3].value, "est");
        }
        apply_rewrites(sentence, pending, &mut text);
        assert_eq!(sentence[3].value, "était");
        assert_eq!(sentence[4].value, "bleu clair");
        let span = sentence[3].span;
        assert_eq!(&source[span.start..span.end], "est");
        let span = sentence[4].span;
        assert_eq!(&source[span.start..span.end], "bleu clair");
        assert_eq!(sentence[5].value, ".");
        assert_eq!(
            text.working.iter().collect::<String>(),
            "L’été éta bleu clair    ."
        );
    }
}
