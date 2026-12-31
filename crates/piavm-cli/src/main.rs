use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use piavm_abi::{BacktestConfig, Bar, ExecutionLimits, ExecutionResult, SourceLanguage};
use piavm_ir::BytecodeProgram;
use piavm_plugin::{PluginLimits, WasmPluginRuntime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputKind {
    Script(SourceLanguage),
    WasmPlugin,
}

fn print_usage() {
    eprintln!(
        "PiaVM CLI v{}\n\
         Usage:\n\
         \x20 piavm check <script.pia|script.pine|plugin.wasm> [--lang auto|pia|pine|wasm]\n\
         \x20 piavm disasm <script.pia|script.pine> [--lang auto|pia|pine]\n\
         \x20 piavm run <script.pia|script.pine|plugin.wasm> --bars <bars.json|bars.csv> [--lang auto|pia|pine|wasm] [--capital 10000] [--commission-bps 10] [--slippage-bps 0] [--next-open] [--json]",
        env!("CARGO_PKG_VERSION")
    );
}

fn detect_input(path: &Path, explicit: &str) -> Result<InputKind, String> {
    match explicit.to_ascii_lowercase().as_str() {
        "pia" | "piascript" => Ok(InputKind::Script(SourceLanguage::Pia)),
        "pine" | "pinescript" => Ok(InputKind::Script(SourceLanguage::Pine)),
        "wasm" | "plugin" => Ok(InputKind::WasmPlugin),
        "auto" => match path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("pine") => Ok(InputKind::Script(SourceLanguage::Pine)),
            Some("wasm") => Ok(InputKind::WasmPlugin),
            _ => Ok(InputKind::Script(SourceLanguage::Pia)),
        },
        other => Err(format!(
            "Unsupported --lang '{other}' (expected auto, pia, pine, or wasm)"
        )),
    }
}

fn compile_source(
    source: &str,
    lang: SourceLanguage,
) -> Result<(BytecodeProgram, u64), Vec<piavm_abi::Diagnostic>> {
    let start = Instant::now();
    let res = match lang {
        SourceLanguage::Pia => piavm_dsl::compile(source),
        SourceLanguage::Pine => piavm_pine::compile(source),
    };
    let elapsed_us = start.elapsed().as_micros() as u64;
    res.map(|bc| (bc, elapsed_us))
}

fn load_bars(path: &Path) -> Result<Vec<Bar>, String> {
    let raw =
        fs::read_to_string(path).map_err(|e| format!("Failed to read '{}': {e}", path.display()))?;
    let is_csv = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    if is_csv {
        let mut bars = Vec::new();
        for (idx, line) in raw.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
            if parts.len() < 5 {
                if idx == 0 {
                    continue;
                }
                return Err(format!("CSV line {} has fewer than 5 columns", idx + 1));
            }
            let Ok(timestamp) = parts[0].parse::<i64>() else {
                if idx == 0 {
                    continue;
                }
                return Err(format!("Invalid timestamp at CSV line {}", idx + 1));
            };
            let parse_f = |i: usize, name: &str| -> Result<f64, String> {
                parts[i]
                    .parse::<f64>()
                    .map_err(|_| format!("Invalid {name} at CSV line {}", idx + 1))
            };
            let open = parse_f(1, "open")?;
            let high = parse_f(2, "high")?;
            let low = parse_f(3, "low")?;
            let close = parse_f(4, "close")?;
            let volume = if parts.len() > 5 {
                parts[5].parse::<f64>().unwrap_or(0.0)
            } else {
                0.0
            };
            bars.push(Bar {
                timestamp,
                open,
                high,
                low,
                close,
                volume,
            });
        }
        Ok(bars)
    } else {
        serde_json::from_str::<Vec<Bar>>(&raw)
            .map_err(|e| format!("Invalid JSON bar array in '{}': {e}", path.display()))
    }
}

fn emit_run_result(label: &str, result: &ExecutionResult, as_json: bool) -> ExitCode {
    if as_json {
        match serde_json::to_string_pretty(result) {
            Ok(json) => println!("{json}"),
            Err(e) => {
                eprintln!("Failed to serialize result: {e}");
                return ExitCode::FAILURE;
            }
        }
        return if result.success {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    if !result.success {
        for d in &result.diagnostics {
            eprintln!("{d}");
        }
        return ExitCode::FAILURE;
    }

    println!("Script: \"{}\" ({label})", result.title);
    println!(
        "Bars: {} | Instructions: {} | Compile: {}us | Exec: {}us",
        result.metrics.bars_processed,
        result.metrics.total_instructions,
        result.metrics.compile_time_us,
        result.metrics.exec_time_us
    );
    println!(
        "Plots: {} | HLines: {} | Lines: {} | Boxes: {} | Labels: {} | Drawings: {} | Signals: {} | Alerts: {}",
        result.plots.len(),
        result.hlines.len(),
        result.lines.len(),
        result.boxes.len(),
        result.labels.len(),
        result.drawings.len(),
        result.signals.len(),
        result.alerts.len()
    );
    if let Some(bt) = &result.backtest {
        println!(
            "Equity: {:.2} -> {:.2} (Net {:+.2} / {:+.2}%)",
            bt.initial_capital, bt.final_equity, bt.net_profit, bt.net_profit_percent
        );
        println!(
            "Trades: {} (Win {}, Loss {}, WinRate {:.1}%, PF {:.2})",
            bt.total_trades, bt.win_trades, bt.loss_trades, bt.win_rate, bt.profit_factor
        );
        println!(
            "MaxDD: {:.2} ({:.2}%) | Sharpe: {:.2} | Sortino: {:.2} | Commission: {:.2}",
            bt.max_drawdown,
            bt.max_drawdown_percent,
            bt.sharpe_ratio,
            bt.sortino_ratio,
            bt.commission_paid
        );
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return ExitCode::SUCCESS;
    }

    let cmd = args[0].as_str();
    let Some(script_arg) = args.get(1) else {
        print_usage();
        return ExitCode::FAILURE;
    };

    let mut lang_opt = "auto".to_string();
    let mut bars_path: Option<String> = None;
    let mut capital = 10_000.0_f64;
    let mut commission_bps = 10.0_f64;
    let mut slippage_bps = 0.0_f64;
    let mut fill_on_next_open = false;
    let mut as_json = false;

    let mut i = 2usize;
    while i < args.len() {
        match args[i].as_str() {
            "--lang" => {
                if let Some(v) = args.get(i + 1) {
                    lang_opt = v.clone();
                    i += 2;
                } else {
                    eprintln!("Missing value for --lang");
                    return ExitCode::FAILURE;
                }
            }
            "--bars" => {
                if let Some(v) = args.get(i + 1) {
                    bars_path = Some(v.clone());
                    i += 2;
                } else {
                    eprintln!("Missing value for --bars");
                    return ExitCode::FAILURE;
                }
            }
            "--capital" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<f64>().ok()) {
                    capital = v;
                    i += 2;
                } else {
                    eprintln!("Invalid value for --capital");
                    return ExitCode::FAILURE;
                }
            }
            "--commission-bps" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<f64>().ok()) {
                    commission_bps = v;
                    i += 2;
                } else {
                    eprintln!("Invalid value for --commission-bps");
                    return ExitCode::FAILURE;
                }
            }
            "--slippage-bps" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<f64>().ok()) {
                    slippage_bps = v;
                    i += 2;
                } else {
                    eprintln!("Invalid value for --slippage-bps");
                    return ExitCode::FAILURE;
                }
            }
            "--next-open" => {
                fill_on_next_open = true;
                i += 1;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            other => {
                eprintln!("Unknown flag: {other}");
                print_usage();
                return ExitCode::FAILURE;
            }
        }
    }

    let script_path = Path::new(script_arg);
    let kind = match detect_input(script_path, &lang_opt) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };

    match kind {
        InputKind::WasmPlugin => {
            let wasm_bytes = match fs::read(script_path) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("Failed to read '{}': {e}", script_path.display());
                    return ExitCode::FAILURE;
                }
            };
            let runtime = match WasmPluginRuntime::new() {
                Ok(r) => r,
                Err(d) => {
                    eprintln!("{d}");
                    return ExitCode::FAILURE;
                }
            };
            match cmd {
                "check" => {
                    let start = Instant::now();
                    match runtime.validate_wasm(&wasm_bytes, &PluginLimits::default()) {
                        Ok(val) => {
                            println!(
                                "OK: \"{}\" (WasmPlugin, abi=v{}, overlay={}, {} plots, {} hlines, {} imports, validated in {}us)",
                                val.title,
                                val.abi_version,
                                val.overlay,
                                val.plot_count,
                                val.hline_count,
                                val.import_count,
                                start.elapsed().as_micros()
                            );
                            ExitCode::SUCCESS
                        }
                        Err(d) => {
                            eprintln!("{d}");
                            ExitCode::FAILURE
                        }
                    }
                }
                "disasm" => {
                    eprintln!(
                        "'disasm' applies to PiaVM bytecode (.pia/.pine); use wasm-tools print for .wasm modules"
                    );
                    ExitCode::FAILURE
                }
                "run" => {
                    let Some(bars_arg) = bars_path else {
                        eprintln!("'run' requires --bars <bars.json|bars.csv>");
                        return ExitCode::FAILURE;
                    };
                    let bars = match load_bars(Path::new(&bars_arg)) {
                        Ok(b) => b,
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::FAILURE;
                        }
                    };
                    let cfg = BacktestConfig {
                        initial_capital: capital,
                        commission_bps,
                        slippage_bps,
                        allow_short: true,
                        fill_on_next_open,
                    };
                    let result =
                        runtime.run_bars(&wasm_bytes, &bars, &PluginLimits::default(), &cfg);
                    emit_run_result("WasmPlugin, abi=v1", &result, as_json)
                }
                other => {
                    eprintln!("Unknown subcommand '{other}'");
                    print_usage();
                    ExitCode::FAILURE
                }
            }
        }
        InputKind::Script(lang) => {
            let source = match fs::read_to_string(script_path) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("Failed to read '{}': {e}", script_path.display());
                    return ExitCode::FAILURE;
                }
            };
            let (bc, compile_time_us) = match compile_source(&source, lang) {
                Ok(ok) => ok,
                Err(diags) => {
                    for d in diags {
                        eprintln!("{d}");
                    }
                    return ExitCode::FAILURE;
                }
            };

            match cmd {
                "check" => {
                    println!(
                        "OK: \"{}\" ({:?}, lang={:?}, {} instructions, {} functions, {} vars, {} ta slots, {} plots, compiled in {}us)",
                        bc.meta.title,
                        bc.meta.kind,
                        bc.meta.language,
                        bc.main.len(),
                        bc.functions.len(),
                        bc.var_names.len(),
                        bc.ta_slot_count,
                        bc.plot_specs.len(),
                        compile_time_us
                    );
                    ExitCode::SUCCESS
                }
                "disasm" => {
                    print!("{}", bc.disassemble());
                    ExitCode::SUCCESS
                }
                "run" => {
                    let Some(bars_arg) = bars_path else {
                        eprintln!("'run' requires --bars <bars.json|bars.csv>");
                        return ExitCode::FAILURE;
                    };
                    let bars = match load_bars(Path::new(&bars_arg)) {
                        Ok(b) => b,
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::FAILURE;
                        }
                    };
                    let cfg = BacktestConfig {
                        initial_capital: capital,
                        commission_bps,
                        slippage_bps,
                        allow_short: true,
                        fill_on_next_open,
                    };
                    let mut result =
                        piavm_vm::run_bars(&bc, &bars, &ExecutionLimits::default(), &cfg);
                    result.metrics.compile_time_us = compile_time_us;
                    let label = format!("{:?}, {:?}", bc.meta.kind, bc.meta.language);
                    emit_run_result(&label, &result, as_json)
                }
                other => {
                    eprintln!("Unknown subcommand '{other}'");
                    print_usage();
                    ExitCode::FAILURE
                }
            }
        }
    }
}
