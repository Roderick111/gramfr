mod legacy;

use std::{
    error::Error,
    fs,
    io::{self, BufWriter, Read, Write},
    path::PathBuf,
    process::ExitCode,
};

use clap::{Args, Parser, Subcommand};
use gramfr_core::{
    Checker, Diagnostic, GrammalecteOptions, analyze, format_grammalecte, graphspell_suggestions,
    rules, spelling_suggestions,
};

#[derive(Parser)]
#[command(version, about = "Correcteur français hors ligne")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Signaler les erreurs du texte.
    Check {
        #[command(flatten)]
        input: Input,
        /// Produire des diagnostics JSON avec des positions en octets UTF-8.
        #[arg(short, long)]
        json: bool,
        /// Désactiver les diagnostics orthographiques.
        #[arg(long)]
        no_spelling: bool,
        /// Désactiver les diagnostics typographiques.
        #[arg(long)]
        no_typography: bool,
        /// Désactiver les diagnostics de style.
        #[arg(long)]
        no_style: bool,
        /// Désactiver une règle par identifiant (répétable).
        #[arg(long, value_name = "RÈGLE")]
        disable: Vec<String>,
        /// Vérifier avec les règles Grammalecte et le dictionnaire Graphspell.
        #[arg(long)]
        upstream: bool,
        /// Activer une option Grammalecte (répétable).
        #[arg(long, requires = "upstream", value_name = "OPTION")]
        enable_option: Vec<String>,
        /// Désactiver une option Grammalecte (répétable).
        #[arg(long, requires = "upstream", value_name = "OPTION")]
        disable_option: Vec<String>,
        /// Vérifier l’orthographe sans rechercher de suggestions.
        #[arg(long, requires = "upstream")]
        no_spelling_suggestions: bool,
    },
    /// Écrire le texte avec la typographie corrigée.
    Format {
        #[command(flatten)]
        input: Input,
        /// Appliquer les transformations du formateur Grammalecte.
        #[arg(long)]
        upstream: bool,
    },
    /// Proposer des corrections orthographiques.
    Suggest {
        word: String,
        /// Classer les suggestions selon Graphspell.
        #[arg(long)]
        upstream: bool,
    },
    /// Afficher les lemmes et les étiquettes grammaticales d’un mot.
    Analyze { word: String },
    /// Lister les règles disponibles.
    Rules,
    /// Lister les options Grammalecte et leurs valeurs par défaut.
    Options,
}

#[derive(Args)]
struct Input {
    /// Fichier UTF-8. Sans fichier ou avec « - », lire l’entrée standard.
    #[arg(value_name = "FICHIER")]
    file: Option<PathBuf>,
}

impl Input {
    fn read(self) -> io::Result<String> {
        if let Some(path) = self.file.filter(|path| path.as_os_str() != "-") {
            fs::read_to_string(&path).map_err(|error| {
                io::Error::new(error.kind(), format!("{} : {error}", path.display()))
            })
        } else {
            let mut text = String::new();
            io::stdin().lock().read_to_string(&mut text)?;
            Ok(text)
        }
    }
}

fn main() -> ExitCode {
    let mut stdout = BufWriter::new(io::stdout().lock());
    let result = if let Some(args) = legacy::arguments() {
        legacy::run(args, &mut stdout)
    } else {
        run(Cli::parse().command, &mut stdout)
    }
    .and_then(|code| {
        stdout.flush()?;
        Ok(code)
    });
    match result {
        Ok(code) => code,
        Err(error) => {
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == io::ErrorKind::BrokenPipe)
                || error
                    .downcast_ref::<serde_json::Error>()
                    .and_then(serde_json::Error::io_error_kind)
                    == Some(io::ErrorKind::BrokenPipe)
            {
                return ExitCode::SUCCESS;
            }
            eprintln!("gramfr: {error}");
            ExitCode::from(2)
        }
    }
}

fn run(command: Command, output: &mut impl Write) -> Result<ExitCode, Box<dyn Error>> {
    match command {
        Command::Check {
            input,
            json,
            no_spelling,
            no_typography,
            no_style,
            disable,
            upstream,
            enable_option,
            disable_option,
            no_spelling_suggestions,
        } => {
            for id in &disable {
                if !rules().any(|rule| rule.id == id) {
                    return Err(format!("règle inconnue : {id}").into());
                }
            }
            let text = input.read()?;
            let checker = Checker {
                spelling: !no_spelling,
                typography: !no_typography,
                style: !no_style,
                disabled_rules: disable.into_iter().collect(),
            };
            let lints = if upstream {
                let mut options = GrammalecteOptions::default();
                for (names, enabled) in [(enable_option, true), (disable_option, false)] {
                    for name in names {
                        if !options.set(&name, enabled) {
                            return Err(format!("option Grammalecte inconnue : {name}").into());
                        }
                    }
                }
                checker.check_with_options(&text, !no_spelling_suggestions, &options)
            } else {
                checker.check(&text)
            };
            if json {
                serde_json::to_writer(&mut *output, &lints)?;
                writeln!(output)?;
            } else {
                print_diagnostics(output, &text, &lints)?;
            }
            if !lints.is_empty() {
                return Ok(ExitCode::from(1));
            }
        }
        Command::Format { input, upstream } => {
            let source = input.read()?;
            let formatted = if upstream {
                format_grammalecte(&source)
            } else {
                Checker::default().format(&source)
            };
            write!(output, "{formatted}")?;
        }
        Command::Suggest { word, upstream } => {
            let suggestions = if upstream {
                graphspell_suggestions(&word)
            } else {
                spelling_suggestions(&word)
            };
            for suggestion in suggestions {
                writeln!(output, "{suggestion}")?;
            }
        }
        Command::Analyze { word } => {
            serde_json::to_writer(&mut *output, &analyze(&word))?;
            writeln!(output)?;
        }
        Command::Rules => {
            for rule in rules() {
                writeln!(output, "{}\t{}", rule.id, rule.description)?;
            }
        }
        Command::Options => {
            for (name, enabled) in GrammalecteOptions::defaults() {
                writeln!(output, "{name}\t{enabled}")?;
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn print_diagnostics(output: &mut impl Write, text: &str, lints: &[Diagnostic]) -> io::Result<()> {
    let mut cursor = 0;
    let (mut line, mut column) = (1, 1);
    let mut after_cr = false;
    for lint in lints {
        for ch in text[cursor..lint.span.start].chars() {
            match ch {
                '\n' if after_cr => {}
                '\r' | '\n' | '\u{2028}' | '\u{2029}' => {
                    line += 1;
                    column = 1;
                }
                _ => column += 1,
            }
            after_cr = ch == '\r';
        }
        cursor = lint.span.start;
        write!(
            output,
            "{line}:{column} [{}] {}",
            lint.rule_id, lint.message
        )?;
        if !lint.suggestions.is_empty() {
            write!(output, " → {}", lint.suggestions.join(" | "))?;
        }
        writeln!(output)?;
    }
    Ok(())
}
