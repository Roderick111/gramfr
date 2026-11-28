# Gramfr

Offline French grammar and spelling checker. The Rust library is independent of the CLI. Both run locally with an embedded French dictionary.

## Commands

`check` reads a UTF-8 file or standard input and reports grammar, spelling, style, and typography diagnostics. `--json` returns half-open UTF-8 byte spans and ordered suggestions. Text output uses one-based line and Unicode scalar columns. Exit codes are 0 for clean input, 1 for findings, and 2 for command or I/O errors.

`check --upstream` runs the imported Grammalecte rules and Graphspell spelling. List grammar options with `options` and select them with `check --enable-option` and `check --disable-option`. Use `--no-spelling-suggestions` to skip ranking spelling candidates.

`format` writes French typography edits to standard output. `format --upstream` applies the pinned Grammalecte formatter’s default transformations in order. `suggest` returns spelling candidates for one word. `suggest --upstream` uses Graphspell. `analyze` returns Graphspell lemmas and morphology tags as JSON. `rules` lists the rule IDs accepted by `check --disable`.

`legacy` accepts Grammalecte's file-processing flags and reads standard input when no file is supplied. Its JSON format uses character positions and includes the upstream grammar and spelling fields. See `gramfr legacy --help` for supported flags.

## Architecture

- `gramfr-core` tokenizes the original text once and runs independently configurable rules over that document. Diagnostics link to unchanged source bytes. Formatting applies typography edits in source order.
- The upstream mode shares an embedded Graphspell finite-state dictionary across spelling and morphology. The default CLI mode also has a compact index of the Classique dictionary’s suffix classes and prefix eligibility. Spelling and grammar checking require no network or operating-system dictionary.
- The native graph runner finds candidate token matches, validates them against context, and renders diagnostics after the conditions pass. It applies token rewrites between graph passes, retains byte spans from the original text, and uses upstream conjugation, agreement, and phonetic tables for supported suggestions.
- The paragraph regex pass prepares text for sentence analysis. Sentence processing runs regex and token graphs in upstream order. All passes map diagnostics back to byte spans in the original input.
- `gramfr-cli` handles files, streams, display, and exit codes. It uses the same library entry points as other callers.
- `gramfr-wasm` exposes upstream-mode diagnostics to Margin for Obsidian. Margin runs it in a worker and converts byte offsets to editor positions.

The golden suite checks faulty and valid French. [Harper architecture](https://writewithharper.com/docs/contributors/architecture) · [Migration plan](docs/plans/2026-11-27-grammalecte-migration-design.md)

## Scope

The Rust port includes the default and optional grammar profiles, Graphspell spelling, the default French formatter, and legacy file processing. The strict grammar comparison matches all 6,089 diagnostics across 14,127 fixtures. Some spelling suggestion lists still differ from Python, and the legacy CLI interactive shell remains outside the port. [Grammalecte source](https://github.com/algoo/grammalecte)

Graphspell uses the pinned all-variants dictionary. The default CLI and original Rust API retain Olivier R.’s **Classique v7.0** for spelling. The data notice records sources, revision, and licenses. [Embedded data notice](crates/gramfr-core/data/NOTICE.md)

## Verification

Rust 1.88 or later. `cargo test --workspace --locked` runs the grammar and CLI suites. `cargo clippy --workspace --all-targets --locked -- -D warnings` checks all targets. `cargo fmt --all --check` checks formatting.

To build for Margin, install the `wasm32-unknown-unknown` Rust target and wasm-bindgen CLI 0.2.121, then run `sh tools/build-wasm.sh`. The script writes the JavaScript module, WebAssembly, and data notices to `target/wasm`. Set `WASM_BINDGEN` if the CLI is outside `PATH`.

Run `tools/compare_grammalecte.py` with Python 3, the built Python Grammalecte directory, and the release `gramfr` binary to compare rule IDs, spans, messages, and suggestion sets across the default and optional profiles. The script reads fixtures from `upstream/grammalecte` unless overridden by `--rules`. Use `--strict` to fail on any difference and `PYTHONHASHSEED=0` for reproducible reference results.

The import tools in `tools/` convert a built Grammalecte checkout into the embedded data. The rule exporters translate supported callbacks into typed conditions and skips actions that require unsupported callbacks. They are development tools. The Rust build and runtime work without Python and without the checkout.
