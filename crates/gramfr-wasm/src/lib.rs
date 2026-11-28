use gramfr_core::Checker;
use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen]
pub fn check_json(text: &str) -> String {
    serde_json::to_string(&Checker::default().check_grammalecte(text, true))
        .expect("checker diagnostics serialize to JSON")
}
