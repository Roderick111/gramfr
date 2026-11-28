use std::{
    error::Error,
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    path::PathBuf,
    process::ExitCode,
    sync::LazyLock,
};

use clap::Parser;
use gramfr_core::{
    Checker, Diagnostic, GrammalecteOptions, Span, format_grammalecte, graphspell_misspellings,
    graphspell_suggestions, rules,
};
use regex::Regex;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

const FLAGS: &[(&str, &str)] = &[
    ("-f", "--file"),
    ("-ff", "--file_to_file"),
    ("-owe", "--only_when_errors"),
    ("-j", "--json"),
    ("-cl", "--concat_lines"),
    ("-tf", "--textformatter"),
    ("-tfo", "--textformatteronly"),
    ("-ctx", "--context"),
    ("-wss", "--with_spell_sugg"),
    ("-pdi", "--personal_dict"),
    ("-w", "--width"),
    ("-lo", "--list_options"),
    ("-lr", "--list_rules"),
    ("-sug", "--suggest"),
    ("-on", "--opt_on"),
    ("-off", "--opt_off"),
    ("-roff", "--rule_off"),
];

pub(super) fn arguments() -> Option<Vec<OsString>> {
    let mut args = std::env::args_os();
    let program = args.next()?;
    let first = args.next()?;
    if first != "legacy"
        && !FLAGS.iter().any(|(short, long)| {
            first == *short
                || first == *long
                || first
                    .to_str()
                    .and_then(|arg| arg.split_once('='))
                    .is_some_and(|(name, _)| name == *long)
        })
    {
        return None;
    }
    Some(
        std::iter::once(program)
            .chain((first != "legacy").then_some(first))
            .chain(args)
            .map(|arg| {
                FLAGS
                    .iter()
                    .find(|(short, _)| arg == *short)
                    .map_or(arg, |(_, long)| (*long).into())
            })
            .collect(),
    )
}

#[derive(Parser)]
#[command(
    bin_name = "gramfr legacy",
    about = "Grammalecte file-processing compatibility"
)]
struct Legacy {
    #[arg(long, conflicts_with = "file_to_file")]
    file: Option<PathBuf>,
    #[arg(long = "file_to_file")]
    file_to_file: Option<PathBuf>,
    #[arg(long = "only_when_errors")]
    only_when_errors: bool,
    #[arg(long)]
    json: bool,
    #[arg(long = "concat_lines")]
    concat_lines: bool,
    #[arg(long)]
    textformatter: bool,
    #[arg(long)]
    textformatteronly: bool,
    #[arg(long)]
    context: bool,
    #[arg(long = "with_spell_sugg")]
    with_spell_sugg: bool,
    #[arg(long = "personal_dict")]
    personal_dict: Option<PathBuf>,
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(40..=200))]
    width: u32,
    #[arg(long = "list_options")]
    list_options: bool,
    #[arg(long = "list_rules", num_args = 0..=1, default_missing_value = "*")]
    list_rules: Option<String>,
    #[arg(long)]
    suggest: Option<String>,
    #[arg(long = "opt_on", num_args = 1..)]
    opt_on: Vec<String>,
    #[arg(long = "opt_off", num_args = 1..)]
    opt_off: Vec<String>,
    #[arg(long = "rule_off", num_args = 1..)]
    rule_off: Vec<String>,
}

static METADATA: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/grammalecte-legacy.json"))
        .expect("legacy rule metadata is valid")
});

pub(super) fn run(
    args: Vec<OsString>,
    output: &mut impl Write,
) -> Result<ExitCode, Box<dyn Error>> {
    let args = Legacy::parse_from(args);
    if args.list_options || args.list_rules.is_some() {
        if args.list_options {
            for (name, enabled) in GrammalecteOptions::defaults() {
                writeln!(output, "{name}\t{enabled}")?;
            }
        }
        if let Some(filter) = args.list_rules {
            let pattern = (filter != "*").then(|| Regex::new(&filter)).transpose()?;
            for rule in rules().filter(|rule| {
                METADATA["rules"].get(rule.id).is_some()
                    && pattern
                        .as_ref()
                        .is_none_or(|pattern| pattern.is_match(rule.id))
            }) {
                writeln!(output, "{}\t{}", rule.id, rule.description)?;
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(word) = args.suggest {
        let suggestions = graphspell_suggestions(&word);
        if args.json {
            writeln!(output, "{}", json!({ "aSuggestions": suggestions }))?;
        } else {
            writeln!(output, "Suggestions : {}", suggestions.join(" | "))?;
        }
        return Ok(ExitCode::SUCCESS);
    }

    let path = args.file.as_ref().or(args.file_to_file.as_ref());
    let mut source = String::new();
    if let Some(path) = path.filter(|path| path.as_os_str() != "-") {
        source = fs::read_to_string(path)?;
    } else {
        io::stdin().read_to_string(&mut source)?;
    }
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let personal = args
        .personal_dict
        .as_ref()
        .map(fs::read_to_string)
        .transpose()?
        .map(|source| serde_json::from_str::<Value>(&source))
        .transpose()?;
    let mut options = GrammalecteOptions::default();
    options.set("html", true);
    for (names, enabled) in [(&args.opt_on, true), (&args.opt_off, false)] {
        for name in names {
            if !options.set(name, enabled) {
                return Err(format!("option Grammalecte inconnue : {name}").into());
            }
        }
    }
    let checker = Checker {
        spelling: false,
        disabled_rules: args.rule_off.iter().cloned().collect(),
        ..Checker::default()
    };
    if let Some(path) = &args.file_to_file {
        let mut file = io::BufWriter::new(fs::File::create(path.with_extension("res.txt"))?);
        write_document(
            &mut file,
            &source,
            &args,
            &checker,
            &options,
            personal.as_ref(),
        )?;
        file.flush()?;
    } else {
        write_document(
            output,
            &source,
            &args,
            &checker,
            &options,
            personal.as_ref(),
        )?;
    }
    Ok(ExitCode::SUCCESS)
}

struct Paragraph {
    index: usize,
    source: String,
    lines: Vec<(usize, usize, usize)>,
}

fn paragraphs(source: &str, concat: bool) -> Vec<Paragraph> {
    if !concat {
        return source
            .split_inclusive('\n')
            .enumerate()
            .map(|(index, text)| Paragraph {
                index: index + 1,
                source: text.to_owned(),
                lines: Vec::new(),
            })
            .collect();
    }
    let mut output = Vec::new();
    let mut batch = Vec::new();
    for (index, text) in source.split_inclusive('\n').enumerate() {
        if text.trim().is_empty() {
            if !batch.is_empty() {
                output.push(merge_lines(index + 1, &batch));
                batch.clear();
            }
        } else {
            batch.push((index + 1, text.trim_end_matches('\n')));
        }
    }
    if !batch.is_empty() {
        output.push(merge_lines(
            source.split_inclusive('\n').count() + 1,
            &batch,
        ));
    }
    output
}

fn merge_lines(index: usize, lines: &[(usize, &str)]) -> Paragraph {
    let mut paragraph = Paragraph {
        index,
        source: String::new(),
        lines: Vec::new(),
    };
    let mut offset = 0;
    for (i, &(line, text)) in lines.iter().enumerate() {
        paragraph.source.push_str(text);
        let gap = i + 1 < lines.len() && !text.ends_with([' ', '\u{a0}', '-', '–', '—']);
        if gap {
            paragraph.source.push(' ');
        }
        let end = offset + text.chars().count() + usize::from(gap);
        paragraph.lines.push((line, offset, end));
        offset = end;
    }
    paragraph
}

fn positions(error: &mut Value, source: &str, span: Span, lines: &[(usize, usize, usize)]) {
    let start = source[..span.start].chars().count();
    let end = start + source[span.start..span.end].chars().count();
    if lines.is_empty() {
        error["nStart"] = json!(start);
        error["nEnd"] = json!(end);
    } else if let Some(to) = lines.iter().position(|&(_, _, limit)| end <= limit) {
        let (line, offset, _) = lines[to];
        error["nEndY"] = json!(line);
        error["nEndX"] = json!(end - offset);
        if let Some(&(line, offset, _)) = lines[..=to]
            .iter()
            .rev()
            .find(|&&(_, offset, _)| start >= offset)
        {
            error["nStartY"] = json!(line);
            error["nStartX"] = json!(start - offset);
        }
    }
}

fn context(source: &str, span: Span, error: &mut Value) {
    let from = source[..span.start]
        .char_indices()
        .rev()
        .nth(79)
        .map_or(0, |(byte, _)| byte);
    let to = source[span.end..]
        .char_indices()
        .nth(80)
        .map_or(source.len(), |(byte, _)| span.end + byte);
    error["sBefore"] = json!(&source[from..span.start]);
    error["sUnderlined"] = json!(&source[span.start..span.end]);
    error["sAfter"] = json!(&source[span.end..to]);
}

fn grammar_json(diagnostic: &Diagnostic, paragraph: &Paragraph, include_context: bool) -> Value {
    let rule = &METADATA["rules"][diagnostic.rule_id];
    let option = rule[1].as_str().unwrap_or("notype");
    let mut error = json!({
        "sLineId": rule[0].as_str().unwrap_or(""),
        "sRuleId": diagnostic.rule_id,
        "sType": option,
        "aColor": METADATA["colors"][option],
        "sMessage": diagnostic.message,
        "aSuggestions": diagnostic.suggestions,
        "URL": rule[2].as_str().unwrap_or(""),
    });
    positions(
        &mut error,
        &paragraph.source,
        diagnostic.span,
        &paragraph.lines,
    );
    if include_context {
        context(&paragraph.source, diagnostic.span, &mut error);
    }
    error
}

fn personal_contains(dictionary: &Value, word: &str) -> bool {
    if let Some(entries) = dictionary
        .as_array()
        .or_else(|| dictionary["words"].as_array())
    {
        return entries.iter().any(|entry| entry.as_str() == Some(word));
    }
    let (Some(arcs), Some(width)) = (
        dictionary["lByDic"].as_array(),
        dictionary["nBytesArc"].as_u64(),
    ) else {
        return false;
    };
    if !(1..=4).contains(&width) {
        return false;
    }
    let final_node = 1u64 << (width * 8 - 1);
    let last_arc = final_node >> 1;
    let mask = (last_arc >> 1) - 1;
    let Some(node) = word.chars().try_fold(0usize, |mut node, ch| {
        let id = dictionary["dChar"][ch.to_string()].as_u64()?;
        loop {
            let record = arcs.get(node)?.as_u64()?;
            if record & mask == id {
                return arcs
                    .get(node + 1)?
                    .as_u64()
                    .and_then(|next| usize::try_from(next).ok());
            }
            if record & last_arc != 0 {
                return None;
            }
            node += 2;
        }
    }) else {
        return false;
    };
    arcs.get(node)
        .and_then(Value::as_u64)
        .is_some_and(|arc| arc & final_node != 0)
}

fn write_document(
    output: &mut impl Write,
    source: &str,
    args: &Legacy,
    checker: &Checker,
    options: &GrammalecteOptions,
    personal: Option<&Value>,
) -> Result<(), Box<dyn Error>> {
    if args.textformatteronly {
        write!(output, "{}", format_grammalecte(source))?;
        return Ok(());
    }
    let mut results = Vec::new();
    let formatted = args.textformatter && !args.concat_lines;
    for mut paragraph in paragraphs(source, args.concat_lines) {
        if formatted {
            paragraph.source = format_grammalecte(&paragraph.source);
        }
        let grammar = checker.check_with_options(&paragraph.source, false, options);
        let spelling: Vec<_> = graphspell_misspellings(&paragraph.source)
            .filter(|(_, word, _)| {
                personal.is_none_or(|dictionary| !personal_contains(dictionary, word))
            })
            .collect();
        if args.only_when_errors && grammar.is_empty() && spelling.is_empty() {
            continue;
        }
        if !args.json {
            write_readable(
                output,
                &paragraph.source,
                &grammar,
                &spelling,
                args.width as usize,
                args.with_spell_sugg,
            )?;
            continue;
        }
        let grammar: Vec<_> = grammar
            .iter()
            .map(|error| grammar_json(error, &paragraph, args.context))
            .collect();
        let spelling: Vec<_> = spelling
            .into_iter()
            .map(|(index, word, span)| {
                let word: String = word.nfc().collect();
                let mut error = json!({"i": index, "sType": "WORD", "sValue": word});
                positions(&mut error, &paragraph.source, span, &paragraph.lines);
                if args.with_spell_sugg {
                    error["aSuggestions"] = json!(graphspell_suggestions(&word));
                }
                error
            })
            .collect();
        let mut entry = json!({"iParagraph": paragraph.index, "lGrammarErrors": grammar, "lSpellingErrors": spelling});
        if formatted {
            entry["sText"] = json!(paragraph.source);
        }
        results.push(entry);
    }
    if args.json {
        writeln!(
            output,
            "{}",
            json!({"grammalecte": METADATA["version"], "lang": "fr", "data": results})
        )?;
    }
    Ok(())
}

fn write_readable(
    output: &mut impl Write,
    source: &str,
    grammar: &[Diagnostic],
    spelling: &[(usize, &str, Span)],
    width: usize,
    spelling_suggestions: bool,
) -> io::Result<()> {
    let mut text = source.trim_end_matches('\n');
    let mut offset = 0;
    while !text.is_empty() {
        let cut = text
            .char_indices()
            .nth(width)
            .map_or(text.len(), |(byte, _)| {
                text[..byte].rfind(' ').map_or(byte, |space| space + 1)
            });
        writeln!(output, "{}", &text[..cut])?;
        let end = offset + cut;
        let mut marks = vec![' '; text[..cut].chars().count()];
        let mut mark = |span: Span, symbol| {
            if span.start < end && span.end > offset {
                let start = source[offset..span.start.max(offset)].chars().count();
                let end = source[offset..span.end.min(end)].chars().count();
                marks[start..end].fill(symbol);
            }
        };
        for error in grammar {
            mark(error.span, '^');
        }
        for (_, _, span) in spelling {
            mark(*span, '°');
        }
        let line: String = marks.into_iter().collect();
        if !line.trim_end().is_empty() {
            writeln!(output, "{}", line.trim_end())?;
            for error in grammar
                .iter()
                .filter(|error| (offset..end).contains(&error.span.start))
            {
                writeln!(output, "* {}\n  {}", error.rule_id, error.message)?;
                if !error.suggestions.is_empty() {
                    writeln!(
                        output,
                        "  > Suggestions : {}",
                        error.suggestions.join(" | ")
                    )?;
                }
            }
            if spelling_suggestions {
                for (_, word, span) in spelling
                    .iter()
                    .filter(|(_, _, span)| (offset..end).contains(&span.start))
                {
                    writeln!(output, "* {} [{}:{}]", word, span.start, span.end)?;
                    writeln!(
                        output,
                        "  > Suggestions : {}",
                        graphspell_suggestions(word).join(" | ")
                    )?;
                }
            }
            writeln!(output)?;
        }
        text = &text[cut..];
        offset = end;
    }
    Ok(())
}
