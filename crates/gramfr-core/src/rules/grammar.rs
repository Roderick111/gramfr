use std::{collections::HashMap, sync::LazyLock};

use crate::{
    Diagnostic, Rule, Span, dictionary,
    document::{Document, Token, match_case},
    morphology::{has_tag, tags},
};

use super::emit;

static PLURAL_FORMS: LazyLock<HashMap<&'static str, String>> = LazyLock::new(|| {
    include_str!("../../data/fr_FR.dic")
        .lines()
        .skip(1)
        .filter_map(|line| {
            let (word, flags) = line.split_whitespace().next()?.split_once('/')?;
            if !word.chars().all(char::is_lowercase) || word.ends_with(['s', 'x', 'z']) {
                return None;
            }
            let flags = flags.as_bytes().chunks_exact(2);
            let plural = if word == "œil" {
                "yeux".to_owned()
            } else if flags.clone().any(|flag| flag == b"X.") && word.ends_with("ail") {
                format!("{}aux", word.strip_suffix("ail")?)
            } else if flags.clone().any(|flag| flag == b"X.") && word.ends_with("al") {
                format!("{}aux", word.strip_suffix("al")?)
            } else if flags.clone().any(|flag| matches!(flag, b"X." | b"Wx")) && word.ends_with('u')
            {
                format!("{word}x")
            } else if flags
                .clone()
                .any(|flag| matches!(flag, b"S." | b"F." | b"F+" | b"Fs" | b"Fc" | b"Fe"))
            {
                format!("{word}s")
            } else {
                return None;
            };
            Some((word, plural))
        })
        .collect()
});

pub(super) fn noun_number(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    for group in document.word_groups() {
        for pair in group.windows(2) {
            let [article, noun] = pair else {
                unreachable!()
            };
            if !matches!(
                article.normalized.as_ref(),
                "des" | "ces" | "mes" | "tes" | "ses" | "nos" | "vos" | "leurs"
            ) || !noun.text.starts_with(char::is_lowercase)
            {
                continue;
            }
            // These possessive constructions can also contain a numeral or an invariable word.
            if matches!(
                noun.normalized.as_ref(),
                "deux"
                    | "trois"
                    | "quatre"
                    | "cinq"
                    | "sept"
                    | "huit"
                    | "neuf"
                    | "onze"
                    | "douze"
                    | "treize"
                    | "quatorze"
                    | "quinze"
                    | "seize"
                    | "vingt"
                    | "trente"
                    | "quarante"
                    | "cinquante"
                    | "soixante"
                    | "cent"
                    | "mille"
                    | "même"
                    | "bien"
                    | "ci"
                    | "là"
                    | "super"
                    | "fort"
                    | "si"
                    | "tout"
            ) {
                continue;
            }
            if let Some(plural) = PLURAL_FORMS.get(noun.normalized.as_ref())
                && dictionary::contains(plural)
            {
                replace(
                    diagnostics,
                    rule,
                    noun,
                    "Le déterminant appelle le pluriel.",
                    plural,
                );
            }
        }
    }
}

fn noun_gender(word: &str, plural: bool) -> Option<bool> {
    let number = if plural { "p" } else { "s" };
    let mut nominal = tags(word).filter(|reading| {
        has_tag(reading, "N") && (has_tag(reading, number) || has_tag(reading, "i"))
    });
    let first = nominal.next()?;
    let feminine = if has_tag(first, "f") {
        true
    } else if has_tag(first, "m") {
        false
    } else {
        return None;
    };
    let gender = if feminine { "f" } else { "m" };
    nominal
        .all(|reading| has_tag(reading, gender))
        .then_some(feminine)
}

fn starts_with_elidable_sound(word: &str) -> bool {
    word.starts_with(|ch: char| "aàâäæeéèêëiîïoôöœuùûüyÿ".contains(ch))
        && !matches!(
            word,
            "onze" | "onzième" | "oui" | "ouistiti" | "yaourt" | "yoga" | "yacht"
        )
        || matches!(
            word,
            "habitude"
                | "habitudes"
                | "hiver"
                | "hivers"
                | "homme"
                | "hommes"
                | "hôtel"
                | "hôtels"
                | "heure"
                | "heures"
                | "histoire"
                | "histoires"
                | "huile"
                | "humain"
                | "humaine"
                | "humains"
                | "humaines"
                | "hôpital"
                | "hôpitaux"
        )
}

pub(super) fn determiner(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    for group in document.word_groups() {
        for pair in group.windows(2) {
            let [article, noun] = pair else {
                unreachable!()
            };
            if !noun.text.starts_with(char::is_lowercase) {
                continue;
            }
            let head = noun.normalized.split('-').next().unwrap_or_default();
            let Some(feminine) = noun_gender(head, false) else {
                continue;
            };
            let current = article.normalized.as_ref();
            let expected = match current {
                "un" | "une" => {
                    if feminine {
                        "une"
                    } else {
                        "un"
                    }
                }
                "ce" | "cet" | "cette" => {
                    if feminine {
                        "cette"
                    } else if starts_with_elidable_sound(head) {
                        "cet"
                    } else {
                        "ce"
                    }
                }
                "quel" | "quelle" => {
                    if feminine {
                        "quelle"
                    } else {
                        "quel"
                    }
                }
                // « le » and « la » may be clitic objects followed by a verb.
                _ => continue,
            };
            if current != expected {
                replace(diagnostics, rule, article, rule.description, expected);
            }
        }
    }
}

const ADJECTIVES: &[[&str; 4]] = &[
    ["beau", "belle", "beaux", "belles"],
    ["blanc", "blanche", "blancs", "blanches"],
    ["bon", "bonne", "bons", "bonnes"],
    ["brutal", "brutale", "brutaux", "brutales"],
    ["entier", "entière", "entiers", "entières"],
    ["fort", "forte", "forts", "fortes"],
    ["grand", "grande", "grands", "grandes"],
    ["gris", "grise", "gris", "grises"],
    ["haut", "haute", "hauts", "hautes"],
    ["jaune", "jaune", "jaunes", "jaunes"],
    ["jeune", "jeune", "jeunes", "jeunes"],
    ["joli", "jolie", "jolis", "jolies"],
    ["long", "longue", "longs", "longues"],
    ["mauvais", "mauvaise", "mauvais", "mauvaises"],
    ["noir", "noire", "noirs", "noires"],
    ["nouveau", "nouvelle", "nouveaux", "nouvelles"],
    ["petit", "petite", "petits", "petites"],
    ["premier", "première", "premiers", "premières"],
    ["rouge", "rouge", "rouges", "rouges"],
    ["seul", "seule", "seuls", "seules"],
    ["vert", "verte", "verts", "vertes"],
    ["vieux", "vieille", "vieux", "vieilles"],
];

fn adjective_forms(word: &str) -> Option<&'static [&'static str; 4]> {
    let canonical = match word {
        "bel" => "beau",
        "nouvel" => "nouveau",
        "vieil" => "vieux",
        _ => word,
    };
    ADJECTIVES.iter().find(|forms| forms.contains(&canonical))
}

pub(super) fn adjective(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    for group in document.word_groups() {
        for (index, words) in group.windows(3).enumerate() {
            let [article, first, second] = words else {
                unreachable!()
            };
            let plural = match article.normalized.as_ref() {
                "des" | "les" | "ces" | "mes" | "tes" | "ses" | "nos" | "vos" | "leurs" => true,
                "le" | "la" | "un" | "une" | "ce" | "cet" | "cette" => false,
                _ => continue,
            };
            let first_word = first.normalized.as_ref();
            let second_word = second.normalized.as_ref();
            let (adjective, noun, feminine, forms, prenominal) =
                if let (Some(forms), Some(feminine)) = (
                    adjective_forms(first_word),
                    noun_gender(second_word, plural),
                ) {
                    (first, second_word, feminine, forms, true)
                } else if let (Some(forms), Some(feminine)) = (
                    adjective_forms(second_word),
                    noun_gender(first_word, plural),
                ) {
                    (second, first_word, feminine, forms, false)
                } else {
                    continue;
                };
            let current = adjective.normalized.as_ref();
            let target = match (
                forms[usize::from(plural) * 2 + usize::from(feminine)],
                prenominal,
            ) {
                ("beau", true) if starts_with_elidable_sound(noun) => "bel",
                ("nouveau", true) if starts_with_elidable_sound(noun) => "nouvel",
                ("vieux", true) if starts_with_elidable_sound(noun) => "vieil",
                (form, _) => form,
            };
            if !prenominal
                && matches!(
                    forms[0],
                    "blanc" | "gris" | "jaune" | "noir" | "rouge" | "vert"
                )
                && group.get(index + 3).is_some_and(|next| {
                    matches!(
                        next.normalized.as_ref(),
                        "clair"
                            | "foncé"
                            | "vif"
                            | "pâle"
                            | "bleu"
                            | "vert"
                            | "jaune"
                            | "rouge"
                            | "gris"
                    )
                })
            {
                continue;
            }
            if current != target {
                replace(diagnostics, rule, adjective, rule.description, target);
            }
        }
    }
}

const PARTICIPLE_STEMS: &[&str] = &[
    "allé",
    "arrivé",
    "entré",
    "monté",
    "né",
    "passé",
    "parti",
    "rentré",
    "resté",
    "retourné",
    "sorti",
    "tombé",
    "venu",
];

pub(super) fn participle(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    for group in document.word_groups() {
        for words in group.windows(3) {
            let [subject, auxiliary, participle] = words else {
                unreachable!()
            };
            let ending = match (subject.normalized.as_ref(), auxiliary.normalized.as_ref()) {
                ("il", "est" | "était" | "sera" | "serait") => "",
                ("elle", "est" | "était" | "sera" | "serait") => "e",
                ("ils", "sont" | "étaient" | "seront" | "seraient") => "s",
                ("elles", "sont" | "étaient" | "seront" | "seraient") => "es",
                _ => continue,
            };
            let observed = participle.normalized.as_ref();
            let Some(stem) = PARTICIPLE_STEMS.iter().find(|&&stem| {
                observed
                    .strip_prefix(stem)
                    .is_some_and(|suffix| matches!(suffix, "" | "e" | "s" | "es"))
            }) else {
                continue;
            };
            let target = format!("{stem}{ending}");
            if observed != target {
                replace(diagnostics, rule, participle, rule.description, &target);
            }
        }
    }
}

type Conjugation = [&'static str; 6];

const CONJUGATIONS: &[Conjugation] = &[
    ["suis", "es", "est", "sommes", "êtes", "sont"],
    ["ai", "as", "a", "avons", "avez", "ont"],
    ["vais", "vas", "va", "allons", "allez", "vont"],
    ["fais", "fais", "fait", "faisons", "faites", "font"],
    ["dis", "dis", "dit", "disons", "dites", "disent"],
    ["peux", "peux", "peut", "pouvons", "pouvez", "peuvent"],
    ["veux", "veux", "veut", "voulons", "voulez", "veulent"],
    ["dois", "dois", "doit", "devons", "devez", "doivent"],
    ["viens", "viens", "vient", "venons", "venez", "viennent"],
    ["vois", "vois", "voit", "voyons", "voyez", "voient"],
    ["sais", "sais", "sait", "savons", "savez", "savent"],
    ["prends", "prends", "prend", "prenons", "prenez", "prennent"],
    ["mets", "mets", "met", "mettons", "mettez", "mettent"],
    ["lis", "lis", "lit", "lisons", "lisez", "lisent"],
    ["écris", "écris", "écrit", "écrivons", "écrivez", "écrivent"],
    ["suis", "suis", "suit", "suivons", "suivez", "suivent"],
    ["mange", "manges", "mange", "mangeons", "mangez", "mangent"],
    ["parle", "parles", "parle", "parlons", "parlez", "parlent"],
    [
        "travaille",
        "travailles",
        "travaille",
        "travaillons",
        "travaillez",
        "travaillent",
    ],
    [
        "finis",
        "finis",
        "finit",
        "finissons",
        "finissez",
        "finissent",
    ],
    ["étais", "étais", "était", "étions", "étiez", "étaient"],
    ["avais", "avais", "avait", "avions", "aviez", "avaient"],
    ["serai", "seras", "sera", "serons", "serez", "seront"],
    ["aurai", "auras", "aura", "aurons", "aurez", "auront"],
    [
        "serais", "serais", "serait", "serions", "seriez", "seraient",
    ],
    [
        "aurais", "aurais", "aurait", "aurions", "auriez", "auraient",
    ],
];

pub(super) fn subject_verb(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    for group in document.word_groups() {
        for (index, words) in group.iter().enumerate() {
            let pronoun = words.normalized.as_ref();
            let person = match pronoun {
                "je" => 0,
                "tu" => 1,
                "il" | "elle" | "on" => 2,
                // In mid-clause, these may be object pronouns.
                "nous" if index == 0 => 3,
                "vous" if index == 0 => 4,
                "ils" | "elles" => 5,
                _ => continue,
            };
            let mut rest = group[index + 1..].iter();
            let Some(verb) = rest.find(|token| {
                !matches!(
                    token.normalized.as_ref(),
                    "ne" | "me"
                        | "te"
                        | "se"
                        | "nous"
                        | "vous"
                        | "leur"
                        | "lui"
                        | "en"
                        | "y"
                        | "le"
                        | "la"
                        | "les"
                )
            }) else {
                continue;
            };
            let observed = verb.normalized.as_ref();
            check_conjugation(rule, diagnostics, verb.span, verb.text, observed, person);
        }

        for token in group {
            let Some(("j", verb)) = token.normalized.split_once('\'') else {
                continue;
            };
            let Some((offset, apostrophe)) = token
                .text
                .char_indices()
                .find(|&(_, ch)| matches!(ch, '\'' | '’' | 'ʼ'))
            else {
                continue;
            };
            let start = token.span.start + offset + apostrophe.len_utf8();
            check_conjugation(
                rule,
                diagnostics,
                Span::new(start, token.span.end),
                &document.source[start..token.span.end],
                verb,
                0,
            );
        }
    }
}

fn check_conjugation(
    rule: Rule,
    diagnostics: &mut Vec<Diagnostic>,
    span: Span,
    source: &str,
    word: &str,
    person: usize,
) {
    let mut candidates = CONJUGATIONS.iter().filter(|forms| forms.contains(&word));
    if candidates.clone().any(|forms| forms[person] == word) {
        return;
    }
    let Some(first) = candidates.next() else {
        return;
    };
    let expected = first[person];
    if candidates.all(|forms| forms[person] == expected) {
        emit(
            diagnostics,
            rule,
            span,
            rule.description,
            vec![match_case(source, expected)],
        );
    }
}

pub(super) fn modal_infinitive(
    document: &Document<'_>,
    rule: Rule,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for group in document.word_groups() {
        for pair in group.windows(2) {
            let [modal, verb] = pair else { unreachable!() };
            if !matches!(
                modal.normalized.as_ref(),
                "vais"
                    | "vas"
                    | "va"
                    | "allons"
                    | "allez"
                    | "vont"
                    | "peux"
                    | "peut"
                    | "pouvons"
                    | "pouvez"
                    | "peuvent"
                    | "dois"
                    | "doit"
                    | "devons"
                    | "devez"
                    | "doivent"
                    | "veux"
                    | "veut"
                    | "voulons"
                    | "voulez"
                    | "veulent"
            ) {
                continue;
            }
            let infinitive = match verb.normalized.as_ref() {
                "aimé" => "aimer",
                "allé" => "aller",
                "arrivé" => "arriver",
                "commencé" => "commencer",
                "demandé" => "demander",
                "écouté" => "écouter",
                "essayé" => "essayer",
                "mangé" => "manger",
                "parlé" => "parler",
                "rentré" => "rentrer",
                "travaillé" => "travailler",
                _ => continue,
            };
            replace(diagnostics, rule, verb, rule.description, infinitive);
        }
    }
}

pub(super) fn elision(document: &Document<'_>, rule: Rule, diagnostics: &mut Vec<Diagnostic>) {
    for group in document.word_groups() {
        for pair in group.windows(2) {
            let [left, right] = pair else { unreachable!() };
            let prefix = match left.normalized.as_ref() {
                "je" => "j",
                "me" => "m",
                "te" => "t",
                "se" => "s",
                "ne" => "n",
                "le" | "la" => "l",
                "de" => "d",
                "que" => "qu",
                "jusque" => "jusqu",
                "lorsque" => "lorsqu",
                "puisque" => "puisqu",
                _ => continue,
            };
            if !right.text.starts_with(char::is_lowercase)
                || !starts_with_elidable_sound(&right.normalized)
                || matches!(right.normalized.as_ref(), "un" | "une")
                    && matches!(left.normalized.as_ref(), "le" | "la")
                    && group.iter().any(|token| token.normalized == "autre")
            {
                continue;
            }
            let suggestion = format!("{}’", match_case(left.text, prefix));
            emit(
                diagnostics,
                rule,
                Span::new(left.span.start, right.span.start),
                rule.description,
                vec![suggestion],
            );
        }
    }
}

pub(super) fn word_confusion(
    document: &Document<'_>,
    rule: Rule,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for group in document.word_groups() {
        for pair in group.windows(2) {
            let [left, right] = pair else { unreachable!() };
            let replacement = match (left.normalized.as_ref(), right.normalized.as_ref()) {
                ("sa", "va") => "ça va",
                ("comme", "même") => "quand même",
                ("voir", "même") => "voire même",
                ("malgré", "que") => "bien que",
                _ => continue,
            };
            // « comme même » and « voir même » have valid literal readings.
            if matches!(left.normalized.as_ref(), "comme" | "voir")
                && group.last().map(|t| t.span) != Some(right.span)
            {
                continue;
            }
            emit(
                diagnostics,
                rule,
                Span::new(left.span.start, right.span.end),
                rule.description,
                vec![match_case(left.text, replacement)],
            );
        }
    }
}

fn replace(
    diagnostics: &mut Vec<Diagnostic>,
    rule: Rule,
    token: &Token<'_>,
    message: &'static str,
    value: &str,
) {
    emit(
        diagnostics,
        rule,
        token.span,
        message,
        vec![match_case(token.text, value)],
    );
}
