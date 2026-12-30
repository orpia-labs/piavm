//! `wasm-bindgen` entrypoints wrapping the JSON bridge API.

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn check_script(source: &str, language: &str) -> String {
    crate::check_script_json(source, language)
}

#[wasm_bindgen]
pub fn disasm_script(source: &str, language: &str) -> String {
    crate::disasm_script_json(source, language)
}

#[wasm_bindgen]
pub fn run_script(
    source: &str,
    language: &str,
    bars_json: &str,
    limits_json: Option<String>,
    backtest_json: Option<String>,
) -> String {
    crate::run_script_json(
        source,
        language,
        bars_json,
        limits_json.as_deref(),
        backtest_json.as_deref(),
    )
}

#[wasm_bindgen]
pub fn run_request(request_json: &str) -> String {
    crate::run_request_json(request_json)
}

#[wasm_bindgen]
pub struct WasmPiaSession {
    inner: crate::StreamingSession,
}

#[wasm_bindgen]
impl WasmPiaSession {
    #[wasm_bindgen(constructor)]
    pub fn new(
        source: &str,
        language: &str,
        limits_json: Option<String>,
    ) -> Result<WasmPiaSession, JsValue> {
        crate::StreamingSession::new(source, language, limits_json.as_deref())
            .map(|inner| Self { inner })
            .map_err(|diags| {
                let msg = serde_json::to_string(&diags).unwrap_or_else(|_| "compile error".into());
                JsValue::from_str(&msg)
            })
    }

    pub fn step_bar(&mut self, bar_json: &str) -> String {
        self.inner.step_bar_json(bar_json)
    }

    pub fn hlines_json(&self) -> String {
        self.inner.hlines_json()
    }

    pub fn meta_json(&self) -> String {
        self.inner.meta_json()
    }
}
