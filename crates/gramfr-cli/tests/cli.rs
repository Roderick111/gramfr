use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

#[test]
fn upstream_formatter_applies_default_rules_in_order() {
    let result = run(
        &["format", "--upstream"],
        "  Ca va?Oui...  \r\n    Le coeur  -  J'aime  ce livre... ",
    );
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        "Ça va? Oui…\r\nLe cœur – J’aime ce livre…"
    );
}

#[test]
fn legacy_file_mode_preserves_scalar_positions_and_option_settings() {
    let path = std::env::temp_dir().join(format!("gramfr-legacy-{}.txt", std::process::id()));
    std::fs::write(&path, "Été. Une belle ﬁgure.\n").unwrap();
    let result = run(
        &["-f", path.to_str().unwrap(), "-j", "-ctx", "-on", "liga"],
        "",
    );
    std::fs::remove_file(&path).unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let document: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let diagnostics = document["data"][0]["lGrammarErrors"].as_array().unwrap();
    let ligature = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["sRuleId"] == "ligatures_typographiques")
        .unwrap();
    assert_eq!(ligature["sType"], "liga");
    assert_eq!(ligature["nStart"], 15);
    assert_eq!(ligature["nEnd"], 16);
    assert_eq!(ligature["sUnderlined"], "ﬁ");
    assert_eq!(ligature["aSuggestions"], serde_json::json!(["fi"]));
}

fn run(args: &[&str], text: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gramfr"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn clean_input_has_success_status_and_empty_json() {
    let output = run(&["check", "--json"], "Les chats dormaient.");
    assert!(output.status.success());
    assert_eq!(output.stdout, b"[]\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn json_diagnostics_use_byte_offsets_and_status_one() {
    let text = "Été. Je suit là.";
    let output = run(&["check", "--json", "-"], text);
    assert_eq!(output.status.code(), Some(1));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostic = &json[0];
    assert_eq!(diagnostic["rule_id"], "subject-verb");
    assert_eq!(diagnostic["suggestions"][0], "suis");
    let start = diagnostic["span"]["start"].as_u64().unwrap() as usize;
    let end = diagnostic["span"]["end"].as_u64().unwrap() as usize;
    assert_eq!(&text[start..end], "suit");
}

#[test]
fn human_output_counts_unicode_columns_and_crlf_once() {
    let output = run(&["check"], "Ça va.\r\nÉté. Je suit là.");
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .starts_with("2:9 [subject-verb]")
    );
}

#[test]
fn file_io_and_error_status_work() {
    let path = std::env::temp_dir().join(format!("gramfr-cli-{}.txt", std::process::id()));
    std::fs::write(&path, "Quoi ?").unwrap();
    let output = run(&["format", path.to_str().unwrap()], "");
    std::fs::remove_file(&path).unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, "Quoi\u{202f}?".as_bytes());
    let output = run(&["check", path.to_str().unwrap()], "");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
}

#[test]
fn rule_configuration_validates_ids() {
    let output = run(
        &["check", "--disable", "subject-verb", "--json"],
        "Je suit.",
    );
    assert_eq!(output.status.code(), Some(1));
    let readings: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(readings[0]["rule_id"], "g2__conj_je__b2_a1_1");
    let ok = run(
        &[
            "check",
            "--disable",
            "subject-verb",
            "--disable",
            "g2__conj_je__b2_a1_1",
        ],
        "Je suit.",
    );
    assert!(ok.status.success());
    let error = run(&["check", "--disable", "missing-rule"], "");
    assert_eq!(error.status.code(), Some(2));
    assert!(
        String::from_utf8(error.stderr)
            .unwrap()
            .contains("missing-rule")
    );
}

#[test]
fn lists_rules_and_suggests_spellings() {
    let list = run(&["rules"], "");
    assert!(list.status.success());
    assert!(
        String::from_utf8(list.stdout)
            .unwrap()
            .contains("subject-verb\t")
    );
    let output = run(&["suggest", "ecole"], "");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().lines().next(),
        Some("école")
    );
}

#[test]
fn analyzes_word_forms_as_json() {
    let result = run(&["analyze", "chantaient"], "");
    assert!(result.status.success());
    let readings: Vec<serde_json::Value> = serde_json::from_slice(&result.stdout).unwrap();
    assert!(readings.iter().any(|reading| reading["lemma"] == "chanter"
        && reading["tags"].as_str().unwrap().contains(":3p")));
}
