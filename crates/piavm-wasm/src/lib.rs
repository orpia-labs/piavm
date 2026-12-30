//! JSON bridge and streaming session API for running PiaVM inside WebAssembly hosts.
//!
//! All data crosses the boundary as UTF-8 JSON strings so `i64` timestamps stay standard
//! JavaScript numbers instead of `BigInt` and `Option<f64>::None` serializes cleanly as `null`.

#[cfg(target_arch = "wasm32")]
mod wasm;

use piavm_abi::{
    Alert, BacktestConfig, Bar, Diagnostic, ExecutionLimits, ExecutionResult, Signal,
    SourceLanguage,
};
use piavm_ir::{BytecodeProgram, PlotSpec};
use piavm_vm::VmSession;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSummary {
    pub ok: bool,
    pub title: String,
    pub overlay: bool,
    pub language: SourceLanguage,
    pub instruction_count: usize,
    pub function_count: usize,
    pub var_count: usize,
    pub ta_slot_count: usize,
    pub plot_count: usize,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRequest {
    pub source: String,
    pub language: String,
    pub bars: Vec<Bar>,
    #[serde(default)]
    pub limits: ExecutionLimits,
    #[serde(default)]
    pub backtest: BacktestConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisasmResponse {
    pub ok: bool,
    pub disassembly: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepResponse {
    pub ok: bool,
    pub bar_index: usize,
    pub plots: Vec<Option<f64>>,
    pub signals: Vec<Signal>,
    pub alerts: Vec<Alert>,
    pub instructions: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMeta {
    pub title: String,
    pub overlay: bool,
    pub plot_specs: Vec<PlotSpec>,
}

/// Parses a frontend language label (`"pia"`, `"piascript"`, `"pine"`, `"pinescript"`).
pub fn parse_language(raw: &str) -> Result<SourceLanguage, Diagnostic> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "pia" | "piascript" => Ok(SourceLanguage::Pia),
        "pine" | "pinescript" => Ok(SourceLanguage::Pine),
        other => Err(Diagnostic::error(
            "E0001",
            format!("Unsupported language '{other}' (expected pia or pine)"),
            None,
        )),
    }
}

/// Compiles source text into validated PiaVM bytecode for the given language.
pub fn compile_by_lang(
    source: &str,
    language: SourceLanguage,
) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    match language {
        SourceLanguage::Pia => piavm_dsl::compile(source),
        SourceLanguage::Pine => piavm_pine::compile(source),
    }
}

fn to_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|err| {
        format!(
            r#"{{"ok":false,"success":false,"diagnostics":[{{"severity":"error","code":"E0002","message":"Serialization failed: {}"}}]}}"#,
            err.to_string().replace('"', "'")
        )
    })
}

/// Compiles and validates a script, returning a serialized [`CheckSummary`].
pub fn check_script_json(source: &str, language: &str) -> String {
    let lang = match parse_language(language) {
        Ok(lang) => lang,
        Err(diag) => {
            return to_json(&CheckSummary {
                ok: false,
                title: String::new(),
                overlay: true,
                language: SourceLanguage::Pia,
                instruction_count: 0,
                function_count: 0,
                var_count: 0,
                ta_slot_count: 0,
                plot_count: 0,
                diagnostics: vec![diag],
            });
        }
    };

    match compile_by_lang(source, lang) {
        Ok(program) => to_json(&CheckSummary {
            ok: true,
            title: program.meta.title,
            overlay: program.meta.overlay,
            language: lang,
            instruction_count: program.main.len(),
            function_count: program.functions.len(),
            var_count: program.var_names.len(),
            ta_slot_count: program.ta_slot_count as usize,
            plot_count: program.plot_specs.len(),
            diagnostics: Vec::new(),
        }),
        Err(diagnostics) => to_json(&CheckSummary {
            ok: false,
            title: String::new(),
            overlay: true,
            language: lang,
            instruction_count: 0,
            function_count: 0,
            var_count: 0,
            ta_slot_count: 0,
            plot_count: 0,
            diagnostics,
        }),
    }
}

/// Compiles and disassembles a script, returning a serialized [`DisasmResponse`].
pub fn disasm_script_json(source: &str, language: &str) -> String {
    let lang = match parse_language(language) {
        Ok(lang) => lang,
        Err(diag) => {
            return to_json(&DisasmResponse {
                ok: false,
                disassembly: None,
                diagnostics: vec![diag],
            });
        }
    };

    match compile_by_lang(source, lang) {
        Ok(program) => to_json(&DisasmResponse {
            ok: true,
            disassembly: Some(program.disassemble()),
            diagnostics: Vec::new(),
        }),
        Err(diagnostics) => to_json(&DisasmResponse {
            ok: false,
            disassembly: None,
            diagnostics,
        }),
    }
}

/// Compiles and executes a script on JSON-encoded OHLCV bars, returning [`ExecutionResult`] JSON.
pub fn run_script_json(
    source: &str,
    language: &str,
    bars_json: &str,
    limits_json: Option<&str>,
    backtest_json: Option<&str>,
) -> String {
    let lang = match parse_language(language) {
        Ok(lang) => lang,
        Err(diag) => return to_json(&ExecutionResult::failed(vec![diag], 0)),
    };

    let bars: Vec<Bar> = match serde_json::from_str(bars_json) {
        Ok(bars) => bars,
        Err(err) => {
            return to_json(&ExecutionResult::failed(
                vec![Diagnostic::error(
                    "E0002",
                    format!("Invalid bars JSON: {err}"),
                    None,
                )],
                0,
            ));
        }
    };

    let limits: ExecutionLimits = match limits_json.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => match serde_json::from_str(raw) {
            Ok(limits) => limits,
            Err(err) => {
                return to_json(&ExecutionResult::failed(
                    vec![Diagnostic::error(
                        "E0002",
                        format!("Invalid limits JSON: {err}"),
                        None,
                    )],
                    0,
                ));
            }
        },
        None => ExecutionLimits::default(),
    };

    let backtest_cfg: BacktestConfig = match backtest_json.map(str::trim).filter(|s| !s.is_empty())
    {
        Some(raw) => match serde_json::from_str(raw) {
            Ok(cfg) => cfg,
            Err(err) => {
                return to_json(&ExecutionResult::failed(
                    vec![Diagnostic::error(
                        "E0002",
                        format!("Invalid backtest config JSON: {err}"),
                        None,
                    )],
                    0,
                ));
            }
        },
        None => BacktestConfig::default(),
    };

    let program = match compile_by_lang(source, lang) {
        Ok(program) => program,
        Err(diagnostics) => return to_json(&ExecutionResult::failed(diagnostics, 0)),
    };

    let result = piavm_vm::run_bars(&program, &bars, &limits, &backtest_cfg);
    to_json(&result)
}

/// Executes a single JSON-encoded [`RunRequest`], returning [`ExecutionResult`] JSON.
pub fn run_request_json(request_json: &str) -> String {
    let req: RunRequest = match serde_json::from_str(request_json) {
        Ok(req) => req,
        Err(err) => {
            return to_json(&ExecutionResult::failed(
                vec![Diagnostic::error(
                    "E0002",
                    format!("Invalid RunRequest JSON: {err}"),
                    None,
                )],
                0,
            ));
        }
    };

    let lang = match parse_language(&req.language) {
        Ok(lang) => lang,
        Err(diag) => return to_json(&ExecutionResult::failed(vec![diag], 0)),
    };

    let program = match compile_by_lang(&req.source, lang) {
        Ok(program) => program,
        Err(diagnostics) => return to_json(&ExecutionResult::failed(diagnostics, 0)),
    };

    let result = piavm_vm::run_bars(&program, &req.bars, &req.limits, &req.backtest);
    to_json(&result)
}

/// Stateful streaming VM wrapper exposing JSON methods for live bar-by-bar updates.
pub struct StreamingSession {
    vm: VmSession,
    title: String,
    overlay: bool,
    plot_specs: Vec<PlotSpec>,
}

impl StreamingSession {
    pub fn new(
        source: &str,
        language: &str,
        limits_json: Option<&str>,
    ) -> Result<Self, Vec<Diagnostic>> {
        let lang = parse_language(language).map_err(|d| vec![d])?;
        let limits: ExecutionLimits = match limits_json.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => serde_json::from_str(raw).map_err(|err| {
                vec![Diagnostic::error(
                    "E0002",
                    format!("Invalid limits JSON: {err}"),
                    None,
                )]
            })?,
            None => ExecutionLimits::default(),
        };
        let program = compile_by_lang(source, lang)?;
        let title = program.meta.title.clone();
        let overlay = program.meta.overlay;
        let plot_specs = program.plot_specs.clone();
        let vm = VmSession::new(program, limits).map_err(|d| vec![d])?;
        Ok(Self {
            vm,
            title,
            overlay,
            plot_specs,
        })
    }

    /// Processes a single completed JSON-encoded [`Bar`], returning a [`StepResponse`] JSON.
    pub fn step_bar_json(&mut self, bar_json: &str) -> String {
        let bar: Bar = match serde_json::from_str(bar_json) {
            Ok(bar) => bar,
            Err(err) => {
                return to_json(&StepResponse {
                    ok: false,
                    bar_index: 0,
                    plots: Vec::new(),
                    signals: Vec::new(),
                    alerts: Vec::new(),
                    instructions: 0,
                    error: Some(Diagnostic::error(
                        "E0002",
                        format!("Invalid bar JSON: {err}"),
                        None,
                    )),
                });
            }
        };

        match self.vm.step_bar(&bar) {
            Ok(step) => to_json(&StepResponse {
                ok: true,
                bar_index: step.bar_index,
                plots: step.plots,
                signals: step.signals,
                alerts: step.alerts,
                instructions: step.instructions,
                error: None,
            }),
            Err(diag) => to_json(&StepResponse {
                ok: false,
                bar_index: 0,
                plots: Vec::new(),
                signals: Vec::new(),
                alerts: Vec::new(),
                instructions: self.vm.total_instructions(),
                error: Some(diag),
            }),
        }
    }

    /// Returns the horizontal lines emitted so far as JSON.
    pub fn hlines_json(&self) -> String {
        to_json(&self.vm.hlines())
    }

    /// Returns script metadata and plot specifications as JSON.
    pub fn meta_json(&self) -> String {
        to_json(&SessionMeta {
            title: self.title.clone(),
            overlay: self.overlay,
            plot_specs: self.plot_specs.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMA_PIA: &str = include_str!("../../../examples/ema_cross.pia");
    const RSI_PINE: &str = include_str!("../../../examples/rsi_reversion.pine");
    const SAMPLE_BARS: &str = include_str!("../../../examples/sample_bars.json");

    #[test]
    fn check_and_disasm_round_trip() {
        let summary: CheckSummary =
            serde_json::from_str(&check_script_json(EMA_PIA, "pia")).unwrap();
        assert!(summary.ok);
        assert!(summary.overlay);
        assert_eq!(summary.plot_count, 2);
        assert_eq!(summary.language, SourceLanguage::Pia);

        let disasm: DisasmResponse =
            serde_json::from_str(&disasm_script_json(EMA_PIA, "piascript")).unwrap();
        assert!(disasm.ok);
        assert!(disasm.disassembly.unwrap().contains("CALL_TA"));
    }

    #[test]
    fn run_script_supports_pia_and_pine() {
        let pia_res: ExecutionResult =
            serde_json::from_str(&run_script_json(EMA_PIA, "pia", SAMPLE_BARS, None, None))
                .unwrap();
        assert!(pia_res.success);
        assert!(pia_res.overlay);
        assert_eq!(pia_res.plots.len(), 2);
        assert_eq!(pia_res.backtest.as_ref().unwrap().total_trades, 4);

        let pine_res: ExecutionResult =
            serde_json::from_str(&run_script_json(RSI_PINE, "pine", SAMPLE_BARS, None, None))
                .unwrap();
        assert!(pine_res.success);
        assert!(!pine_res.overlay);
        assert_eq!(pine_res.plots.len(), 1);
        assert_eq!(pine_res.hlines.len(), 2);
        assert_eq!(pine_res.backtest.as_ref().unwrap().total_trades, 4);
    }

    #[test]
    fn streaming_session_steps_bars_and_emits_hlines() {
        let bars: Vec<Bar> = serde_json::from_str(SAMPLE_BARS).unwrap();
        let mut session = StreamingSession::new(RSI_PINE, "pine", None).unwrap();
        let meta: SessionMeta = serde_json::from_str(&session.meta_json()).unwrap();
        assert!(!meta.overlay);
        assert_eq!(meta.plot_specs.len(), 1);

        for (idx, bar) in bars.iter().enumerate() {
            let step: StepResponse =
                serde_json::from_str(&session.step_bar_json(&serde_json::to_string(bar).unwrap()))
                    .unwrap();
            assert!(step.ok);
            assert_eq!(step.bar_index, idx);
            assert_eq!(step.plots.len(), 1);
        }

        let hlines: Vec<piavm_abi::HLine> = serde_json::from_str(&session.hlines_json()).unwrap();
        assert_eq!(hlines.len(), 2);
    }

    #[test]
    fn rejects_invalid_language_and_lookahead() {
        let bad_lang: CheckSummary =
            serde_json::from_str(&check_script_json(EMA_PIA, "mql99")).unwrap();
        assert!(!bad_lang.ok);
        assert_eq!(bad_lang.diagnostics[0].code, "E0001");

        let lookahead = "x = close[-1]\nplot(x, \"Bad\", \"#ff0000\")\n";
        let res: ExecutionResult =
            serde_json::from_str(&run_script_json(lookahead, "pia", SAMPLE_BARS, None, None))
                .unwrap();
        assert!(!res.success);
        assert_eq!(res.diagnostics[0].code, "E1001");
    }
}
