# Grammalecte to Gramfr migration

Use Grammalecte revision `6b5e40a` as the French behavior reference. Keep the Rust checker offline and independent of its clients.

| Decision | Scope |
| --- | --- |
| Preserve from Grammalecte | Graphspell morphology, conjugation and inflection data, ordered paragraph and sentence rules, token rewrites, disambiguation, priorities, options, and French exceptions. Compile the upstream rule format into typed Rust data. |
| Adopt from Harper | Shared token and diagnostic types with source spans, format adapters, and a match followed by context validation and optional diagnostic emission. Keep the validation stage inside the ordered graph runner so contextual state reaches later rules. |
| Replace in Gramfr | Move Python rule evaluation to Rust. Keep Python for asset generation and reference tests. Retire fallback rules when upstream coverage and compatibility tests support the change. |
| Defer | A new rule language, French Brill tagging, phrase chunking, transformers, and LoRA. Evaluate a learned model only against a measured French diagnostic gap. |

## Sequence

1. **Migrate the grammar engine.** Rust runs the ordered regex passes, token graphs, contextual predicates, morphology disambiguation, and token rewrites. The strict comparison against the pinned Python engine matches 5,850 default diagnostics and all 239 optional-profile diagnostics, with zero missing or extra diagnostics across 14,127 fixtures. It checks rule IDs, spans, messages, and suggestion contents.
2. **Migrate spelling, formatting, and the CLI.** Graphspell matched all 609 spelling diagnostics across the default fixture corpus. Some ranked suggestion lists still differ. `format --upstream` matches the pinned default formatter across all 14,127 line-level fixtures. Native `legacy` supports file processing and JSON with upstream character positions. The interactive shell remains outside the port.
3. **Integrate Margin for Obsidian.** Margin handles Markdown and source offsets, sends French prose to the Gramfr worker, and reuses results for unchanged prose. In desktop Obsidian, 40 warm edits to a 966-word French note took 18 ms p95 for both spelling and grammar. The first underline took 611 ms. Renderer private memory grew by 123 MiB. Targets were 50 ms for spelling, 150 ms for grammar, and 128 MiB for French checking. A mixed note routed French through Gramfr and English through Harper, skipped inline code, and displayed a French correction in the sidebar.
4. **Validate release artifacts.** Workspace tests, Clippy, formatting, the strict grammar comparison, audit, and dependency checks passed. Desktop testing used the packaged 10.7 MiB WASM built by `tools/build-wasm.sh`. The native CLI was 33.8 MiB. Fifteen fresh CLI invocations on 933 words took 366 ms p95 including startup, with 113 MiB peak resident memory measured separately. Data licenses ship with the plugin.

## Unresolved questions

None. Release scope covers the CLI and Margin’s Obsidian plugin.
