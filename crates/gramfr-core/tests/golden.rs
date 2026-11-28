use gramfr_core::{
    Category, Checker, analyze, graphspell_misspellings, graphspell_suggestions,
    is_spelled_correctly, rules, spelling_suggestions,
};

#[test]
fn grammar_diagnostics_select_the_wrong_text_and_suggest_a_repair() {
    let cases = [
        ("Ils ont vu des cheval.", "noun-number", "cheval", "chevaux"),
        (
            "Ses mensonge sont graves.",
            "noun-number",
            "mensonge",
            "mensonges",
        ),
        ("Une chien aboie.", "determiner", "Une", "Un"),
        ("Cette homme-là sourit.", "determiner", "Cette", "Cet"),
        ("Je mange une pomme vert.", "adjective", "vert", "verte"),
        ("Des chaises rouge.", "adjective", "rouge", "rouges"),
        ("Un beau arbre pousse.", "adjective", "beau", "bel"),
        ("Ils sont arrivé hier.", "participle", "arrivé", "arrivés"),
        ("Elle était venu hier.", "participle", "venu", "venue"),
        ("Je suit sidéré.", "subject-verb", "suit", "suis"),
        ("J’avaient un vélo.", "subject-verb", "avaient", "avais"),
        ("Vous voulez mangé.", "modal-infinitive", "mangé", "manger"),
        ("Je aime la pluie.", "elision", "Je ", "J’"),
        ("Sa va bien.", "word-confusion", "Sa va", "Ça va"),
        (
            "Il le fera comme même.",
            "word-confusion",
            "comme même",
            "quand même",
        ),
    ];
    for (text, rule, wrong, corrected) in cases {
        let diagnostics = Checker::default().check(text);
        let lint = diagnostics
            .iter()
            .find(|lint| lint.rule_id == rule)
            .unwrap_or_else(|| panic!("Missing {rule} for {text:?}: {diagnostics:?}"));
        assert_eq!(&text[lint.span.start..lint.span.end], wrong, "{text:?}");
        assert_eq!(lint.suggestions, [corrected]);
        let fixed = format!(
            "{}{corrected}{}",
            &text[..lint.span.start],
            &text[lint.span.end..]
        );
        assert!(Checker::default().check(&fixed).is_empty(), "{fixed:?}");
    }
}

#[test]
fn valid_french_stays_clean() {
    for text in [
        "L’école est ouverte aujourd’hui.",
        "Nous nous sommes trompés.",
        "Il vous dit que son fils va bien.",
        "On est arrivés hier.",
        "Vous faites de la natation.",
        "Tu ne les vois pas.",
        "Il est important que tu aies le temps.",
        "Le héros cultive des haricots.",
        "J’ai attendu ses quatre enfants.",
        "Elle a des tout petits chatons.",
        "Le crash du Concorde.",
        "Elle a acheté une Mustang.",
        "Ma chambre est trois fois plus grande que la tienne.",
        "Une étude de 2005 publiée dans le Journal",
        "Une mise à jour gratuite.",
        "Ce sont des fort jolis dessins.",
        "Nous avons des chaises rouge vif.",
        "Une livre est une unité de masse.",
        "Ils peignent une chaise en blanc.",
        "Il garde l’un et la seconde de l’autre côté.",
        "Le taux est de 5\u{a0}%.",
        "«\u{a0}Ça va\u{a0}?\u{a0}»",
        "«\u{202f}Ça va\u{202f}?\u{202f}»",
    ] {
        assert_eq!(Checker::default().check(text), [], "{text}");
    }
}

#[test]
fn spelling_handles_affixes_cases_and_normalized_forms() {
    for word in [
        "bonjour",
        "Bonjour",
        "BONJOUR",
        "ÉCOLE",
        "e\u{301}cole",
        "Paris",
        "mangeaient",
        "finissions",
        "prendront",
        "chevaux",
        "chiennes",
        "l'école",
        "l’École",
        "n’avaient",
        "Qu’on",
        "kilomètres",
        "aujourd’hui",
        "arc-en-ciel",
        "l’homme-là",
        "qu’est-ce",
    ] {
        assert!(is_spelled_correctly(word), "{word}");
    }
    for word in ["chatt", "ecloe", "l'ecole", "xxgramfrxx", "équitationn"] {
        assert!(!is_spelled_correctly(word), "{word}");
    }
    assert_eq!(
        spelling_suggestions("ecole").first().map(String::as_str),
        Some("école")
    );
    assert!(
        spelling_suggestions("L’ECOLE")
            .iter()
            .any(|item| item == "L’ÉCOLE")
    );
    assert_eq!(
        spelling_suggestions("écloe").first().map(String::as_str),
        Some("école"),
    );
    assert!(spelling_suggestions("l’école").is_empty());
    assert!(spelling_suggestions(&"x".repeat(300)).is_empty());
}

#[test]
fn upstream_compound_rewrites_preserve_diagnostic_context_and_source_spans() {
    let text = "Cette femme-là étaient partout.";
    let diagnostics = Checker::default().check_grammalecte(text, false);
    let conjugation = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.rule_id == "gv2__conj_det_sing_nom__b2_a3_1")
        .expect("conjugation after a demonstrative compound");
    assert_eq!(
        &text[conjugation.span.start..conjugation.span.end],
        "étaient"
    );
    assert!(conjugation.message.contains("Cette femme…"));
    assert!(conjugation.suggestions.iter().any(|word| word == "était"));
}

#[test]
fn graphspell_checks_elided_tokens_and_ranks_suggestions() {
    let source = "Été. L’écloe reste fermée. Une maisson.";
    let tokens: Vec<_> = graphspell_misspellings(source).collect();
    assert_eq!(
        tokens.iter().map(|(_, word, _)| *word).collect::<Vec<_>>(),
        ["écloe", "maisson"]
    );
    assert!(
        tokens
            .iter()
            .all(|(_, word, span)| &source[span.start..span.end] == *word)
    );
    assert_eq!(
        graphspell_suggestions("maisson"),
        [
            "méson", "mésons", "misons", "saison", "mais son", "maison", "caisson", "moisson",
            "raison", "maisons"
        ]
    );
}

#[test]
fn typography_preserves_source_layout_and_is_idempotent() {
    let before = "  J'aime  ça !\r\n«Quoi ?»\nAttends ... 5% ?";
    let after =
        "  J’aime ça\u{202f}!\r\n«\u{202f}Quoi\u{202f}?\u{202f}»\nAttends… 5\u{a0}%\u{202f}?";
    let checker = Checker::default();
    assert_eq!(checker.format(before), after);
    assert_eq!(checker.format(after), after);
    assert_eq!(checker.format("Un doute . . ."), "Un doute…");
    assert_eq!(checker.format("J'ai des cheval."), "J’ai des cheval.");
}

#[test]
fn protected_tokens_and_decimal_numbers_do_not_get_rewritten() {
    let text = "Voir https://example.org/a,b?id=1&mode=test, ou écrire à personne@example.org. Le taux est de 3,14.";
    assert!(Checker::default().check(text).is_empty());
    assert_eq!(Checker::default().format(text), text);
}

#[test]
fn utf8_spans_are_sorted_and_slice_the_unchanged_source() {
    let text = "Été ☀️\r\nJ’ai vu un chatt.";
    let diagnostics = Checker::default().check(text);
    let lint = diagnostics
        .iter()
        .find(|lint| lint.category == Category::Spelling)
        .unwrap();
    assert_eq!(&text[lint.span.start..lint.span.end], "chatt");
    assert_eq!(lint.suggestions.first().map(String::as_str), Some("chat"));
    for pair in diagnostics.windows(2) {
        assert!(pair[0].span <= pair[1].span);
    }
}

#[test]
fn options_disable_individual_rules_and_categories() {
    let mut checker = Checker {
        typography: false,
        spelling: false,
        style: false,
        ..Checker::default()
    };
    checker.disabled_rules.insert("noun-number".to_owned());
    assert_eq!(checker.check("J'ai j'ai vu des cheval et un chatt !"), []);
    checker.disabled_rules.clear();
    assert_eq!(checker.check("J'ai vu des cheval !").len(), 1);
    assert_eq!(checker.format(" Quoi ?"), " Quoi ?");
    let ids: std::collections::BTreeSet<_> = rules().map(|rule| rule.id).collect();
    assert_eq!(ids.len(), rules().count());
}

#[test]
fn style_suggestions_have_local_spans() {
    let text = "Il est très très tard. Au jour d’aujourd’hui, tout va bien.";
    let diagnostics = Checker::default().check(text);
    let repetition = diagnostics
        .iter()
        .find(|lint| lint.rule_id == "repetition")
        .unwrap();
    assert_eq!(&text[repetition.span.start..repetition.span.end], " très");
    assert_eq!(repetition.suggestions, [""]);
    let redundancy = diagnostics
        .iter()
        .find(|lint| lint.rule_id == "redundancy")
        .unwrap();
    assert_eq!(redundancy.suggestions, ["Aujourd’hui"]);
}

#[test]
fn empty_and_whitespace_only_documents_are_preserved() {
    let checker = Checker::default();
    for source in ["", "  \t \r\n  \n", "🦀\n"] {
        assert!(checker.check(source).is_empty());
        assert_eq!(checker.format(source), source);
    }
}

#[test]
fn graphspell_preserves_ambiguity_lemmas_and_unicode() {
    let cases = [
        ("chantions", "chanter", ":Iq"),
        ("LIVRES", "livre", ":N"),
        ("LIVRES", "livrer", ":V1"),
        ("e\u{301}crivez", "écrire", ":2p"),
    ];
    for (word, lemma, tag) in cases {
        assert!(
            analyze(word)
                .iter()
                .any(|entry| entry.lemma == lemma && entry.tags.contains(tag)),
            "{word}: {:?}",
            analyze(word)
        );
    }
    assert!(analyze("zzzzgramfr").is_empty());
}

#[test]
fn imported_graph_matches_literals_and_lemmas_with_original_offsets() {
    let source = "Évidemment, il est parti à tord. C’est un comte bancaire.";
    let mut checker = Checker::default();
    let diagnostics = checker.check(source);
    for (word, correction, rule) in [
        ("tord", "tort", "g3__conf_tort_tord_tore__b1_a1_1"),
        ("comte", "compte", "g2__conf_compte__b5_a1_1"),
    ] {
        let lint = diagnostics
            .iter()
            .find(|lint| lint.rule_id == rule)
            .unwrap_or_else(|| panic!("{word}: {diagnostics:?}"));
        assert_eq!(&source[lint.span.start..lint.span.end], word);
        assert!(
            lint.suggestions
                .iter()
                .any(|suggestion| suggestion == correction)
        );
        assert!(rules().any(|registered| registered.id == lint.rule_id));
        checker.disabled_rules.insert(lint.rule_id.to_owned());
    }
    assert!(checker.check(source).is_empty());
    assert!(
        checker
            .check("Il tord le métal et ouvre un compte bancaire.")
            .is_empty()
    );
}

#[test]
fn imported_graph_uses_morphology_selectors_and_case() {
    let source = "J’ai attendu deux moi.\nOu vont ces enfants\u{a0}?";
    let diagnostics = Checker::default().check(source);
    let corrections: Vec<_> = diagnostics
        .iter()
        .map(|lint| {
            (
                &source[lint.span.start..lint.span.end],
                lint.suggestions[0].as_str(),
            )
        })
        .collect();
    assert_eq!(corrections, [("moi", "mois"), ("Ou", "Où")]);
    assert!(
        Checker::default()
            .check("J’ai attendu deux mois.\nOù vont ces enfants\u{a0}?")
            .is_empty()
    );
}

#[test]
fn imported_conditions_return_inflected_fixes_without_changing_input() {
    let source = "Été. Nous riez souvent. Je peux colorié deux fleurs.";
    let diagnostics = Checker::default().check(source);
    let pairs: Vec<_> = diagnostics
        .iter()
        .map(|lint| {
            (
                &source[lint.span.start..lint.span.end],
                lint.suggestions.as_slice(),
            )
        })
        .collect();
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].0, "riez");
    assert_eq!(pairs[0].1, ["rions"]);
    assert_eq!(pairs[1].0, "colorié");
    assert_eq!(pairs[1].1, ["colorier"]);
    assert!(
        Checker::default()
            .check("Été. Nous rions souvent. Je peux colorier deux fleurs.")
            .is_empty()
    );
}

#[test]
fn imported_participle_rule_renders_context_after_its_gate_passes() {
    let checker = Checker {
        spelling: false,
        ..Checker::default()
    };
    let source = "Été. Si riches soit-elle.";
    let diagnostics = checker.check(source);
    let [lint] = diagnostics.as_slice() else {
        panic!("expected one agreement diagnostic, got {diagnostics:?}");
    };
    assert_eq!(lint.rule_id, "g2__ppas_si_x_être__b3_a2_1");
    assert_eq!(&source[lint.span.start..lint.span.end], "riches");
    assert_eq!(lint.suggestions, ["riche"]);
    assert_eq!(
        lint.message,
        "Accord avec “soit-elle”\u{a0}: l’adjectif doit être au féminin singulier."
    );
    assert!(checker.check("Été. Si riche soit-elle.").is_empty());
}

#[test]
fn imported_participle_suggestion_agrees_with_reference_token() {
    let checker = Checker {
        spelling: false,
        ..Checker::default()
    };
    let source = "Ils crurent avoir été trompés et volé.";
    let diagnostics = checker.check(source);
    let [lint] = diagnostics.as_slice() else {
        panic!("expected one participle diagnostic, got {diagnostics:?}");
    };
    assert_eq!(
        lint.rule_id,
        "gv1__ppas_fin_loc_verb_état_adj_et_adj__b1_a1_1"
    );
    assert_eq!(&source[lint.span.start..lint.span.end], "volé");
    assert_eq!(lint.suggestions, ["volés"]);
    assert!(
        checker
            .check("Ils crurent avoir été trompés et volés.")
            .is_empty()
    );
}

#[test]
fn paragraph_rewrites_preserve_sentence_regex_byte_offsets() {
    let source = "Été. La date 31/02/2024 est impossible.\r\nL’équipe vérifie https://example.org puis recompte 2O3 pièces.";
    let checker = Checker::default();
    let lints = checker.check(source);
    let date = lints
        .iter()
        .find(|lint| lint.rule_id == "date_nombres")
        .unwrap();
    assert_eq!(&source[date.span.start..date.span.end], "31/02/2024");
    let number = lints
        .iter()
        .find(|lint| lint.rule_id == "num_lettre_O_zéro1")
        .unwrap();
    assert_eq!(&source[number.span.start..number.span.end], "2O3");
    assert_eq!(number.suggestions, ["203"]);
    assert!(
        checker
            .check("Été. La date 29/02/2024 est valide.")
            .is_empty()
    );
}

#[test]
fn regex_backreferences_and_typographic_fallbacks_report_once() {
    let source = "Il répète encore encore cette phrase.";
    let lints = Checker::default().check(source);
    assert_eq!(lints.len(), 1, "{lints:?}");
    let lint = &lints[0];
    assert_eq!(lint.rule_id, "doublon");
    assert_eq!(&source[lint.span.start..lint.span.end], "encore encore");
    assert_eq!(lint.suggestions, ["encore"]);
    assert!(
        Checker::default()
            .check("Il répète encore correctement cette phrase.")
            .is_empty()
    );
    assert_eq!(Checker::default().check("« Bonjour »").len(), 2);
}
