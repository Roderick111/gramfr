#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
bindgen=${WASM_BINDGEN:-wasm-bindgen}
if ! command -v "$bindgen" >/dev/null || [ "$("$bindgen" --version)" != "wasm-bindgen 0.2.121" ]; then
    printf '%s\n' 'Install wasm-bindgen CLI 0.2.121 or set WASM_BINDGEN to its path.' >&2
    exit 1
fi

build_dir=${CARGO_TARGET_DIR:-target}
output_dir=${GRAMFR_WASM_DIR:-"$build_dir/wasm"}
cargo build -p gramfr-wasm --release --locked --target wasm32-unknown-unknown --target-dir "$build_dir"
"$bindgen" --target web --remove-name-section --out-dir "$output_dir" --out-name gramfr \
    "$build_dir/wasm32-unknown-unknown/release/gramfr_wasm.wasm"
cp crates/gramfr-core/data/NOTICE.md "$output_dir/NOTICE-gramfr.md"
cp crates/gramfr-core/data/Grammalecte-GPL-3.0.txt crates/gramfr-core/data/MPL-2.0.txt "$output_dir/"
