//! Sandboxed, fuel-metered Wasmtime runtime for executing PiaVM ABI v1 guest plugins.

use std::time::Instant;

use piavm_abi::{
    Alert, BacktestConfig, Bar, Diagnostic, ExecutionLimits, ExecutionResult, HLine, Plot, Signal,
    SignalAction, VmMetrics,
};
use piavm_vm::{simulate_backtest, BarStepOutput};
use serde::{Deserialize, Serialize};
use wasmtime::{
    Caller, Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, Trap,
    TypedFunc,
};

pub const PIAVM_ABI_VERSION: i32 = 1;
const MAX_GUEST_STR_LEN: usize = 4096;

/// Sandbox resource caps enforced for every WebAssembly guest plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLimits {
    pub max_fuel_per_bar: u64,
    pub max_total_fuel: u64,
    pub max_memory_bytes: usize,
    pub max_table_elements: usize,
    pub max_plots: usize,
    pub max_bars: usize,
}

impl Default for PluginLimits {
    fn default() -> Self {
        Self {
            max_fuel_per_bar: 5_000_000,
            max_total_fuel: 500_000_000,
            max_memory_bytes: 16 * 1024 * 1024,
            max_table_elements: 10_000,
            max_plots: 64,
            max_bars: 500_000,
        }
    }
}

impl From<&ExecutionLimits> for PluginLimits {
    fn from(limits: &ExecutionLimits) -> Self {
        Self {
            max_fuel_per_bar: limits.max_instructions_per_bar.saturating_mul(50).max(10_000),
            max_total_fuel: limits.max_total_instructions.saturating_mul(10).max(100_000),
            max_plots: limits.max_plots,
            max_bars: limits.max_bars,
            ..Default::default()
        }
    }
}

/// Summary returned after validating and initializing a `.wasm` plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginValidation {
    pub title: String,
    pub overlay: bool,
    pub abi_version: i32,
    pub plot_count: usize,
    pub hline_count: usize,
    pub has_init: bool,
    pub has_deinit: bool,
    pub import_count: usize,
}

struct HostState {
    store_limits: StoreLimits,
    limits: PluginLimits,
    title: String,
    overlay: bool,
    plot_specs: Vec<(String, String)>,
    hlines: Vec<HLine>,
    bars: Vec<Bar>,
    current_bar_plots: Vec<Option<f64>>,
    current_bar_signals: Vec<Signal>,
    current_bar_alerts: Vec<Alert>,
    last_error: Option<Diagnostic>,
}

impl HostState {
    fn new(limits: PluginLimits) -> Self {
        let store_limits = StoreLimitsBuilder::new()
            .memory_size(limits.max_memory_bytes)
            .table_elements(limits.max_table_elements)
            .instances(1)
            .build();
        Self {
            store_limits,
            limits,
            title: "WASM Guest Plugin".to_string(),
            overlay: true,
            plot_specs: Vec::new(),
            hlines: Vec::new(),
            bars: Vec::new(),
            current_bar_plots: Vec::new(),
            current_bar_signals: Vec::new(),
            current_bar_alerts: Vec::new(),
            last_error: None,
        }
    }

    fn set_error(&mut self, diag: Diagnostic) -> wasmtime::Error {
        let msg = diag.message.clone();
        self.last_error = Some(diag);
        wasmtime::Error::msg(msg)
    }

    fn take_error(&mut self) -> Option<Diagnostic> {
        self.last_error.take()
    }
}

fn read_guest_str(
    caller: &mut Caller<'_, HostState>,
    ptr: i32,
    len: i32,
) -> Result<String, wasmtime::Error> {
    if len == 0 {
        return Ok(String::new());
    }
    if ptr < 0 || len < 0 {
        return Err(caller.data_mut().set_error(Diagnostic::error(
            "E5005",
            "Guest string pointer or length is negative",
            None,
        )));
    }
    let len_u = len as usize;
    if len_u > MAX_GUEST_STR_LEN {
        return Err(caller.data_mut().set_error(Diagnostic::error(
            "E5005",
            format!("Guest string exceeds max length ({MAX_GUEST_STR_LEN} bytes)"),
            None,
        )));
    }
    let start = ptr as usize;
    let Some(end) = start.checked_add(len_u) else {
        return Err(caller.data_mut().set_error(Diagnostic::error(
            "E5005",
            "Guest string range overflows address space",
            None,
        )));
    };
    let Some(memory) = caller.get_export("memory").and_then(|ext| ext.into_memory()) else {
        return Err(caller.data_mut().set_error(Diagnostic::error(
            "E5005",
            "Guest module does not export linear memory 'memory'",
            None,
        )));
    };
    let data = memory.data(&caller);
    let mem_len = data.len();
    let parsed = match data.get(start..end) {
        Some(slice) => std::str::from_utf8(slice)
            .map(str::to_owned)
            .map_err(|_| "Guest string is not valid UTF-8".to_string()),
        None => Err(format!(
            "Guest string out of bounds ({start}..{end}, mem={mem_len})"
        )),
    };
    parsed.map_err(|msg| caller.data_mut().set_error(Diagnostic::error("E5005", msg, None)))
}

fn read_bar_field(
    caller: &mut Caller<'_, HostState>,
    offset: i32,
    extract: impl FnOnce(&Bar) -> f64,
) -> Result<f64, wasmtime::Error> {
    if offset < 0 {
        return Err(caller.data_mut().set_error(Diagnostic::error(
            "E2001",
            "Look-ahead violation: negative bar offset is forbidden",
            None,
        )));
    }
    let bars = &caller.data().bars;
    let idx = offset as usize;
    if bars.is_empty() || idx >= bars.len() {
        return Ok(f64::NAN);
    }
    Ok(extract(&bars[bars.len() - 1 - idx]))
}

fn register_host_imports(linker: &mut Linker<HostState>) -> Result<(), wasmtime::Error> {
    linker.func_wrap(
        "piavm",
        "set_meta",
        |mut caller: Caller<'_, HostState>, title_ptr: i32, title_len: i32, overlay: i32| {
            let title = read_guest_str(&mut caller, title_ptr, title_len)?;
            if !title.trim().is_empty() {
                caller.data_mut().title = title;
            }
            caller.data_mut().overlay = overlay != 0;
            Ok(())
        },
    )?;

    linker.func_wrap(
        "piavm",
        "register_plot",
        |mut caller: Caller<'_, HostState>,
         title_ptr: i32,
         title_len: i32,
         color_ptr: i32,
         color_len: i32|
         -> Result<i32, wasmtime::Error> {
            let title = read_guest_str(&mut caller, title_ptr, title_len)?;
            let color = read_guest_str(&mut caller, color_ptr, color_len)?;
            let state = caller.data_mut();
            if state.plot_specs.len() >= state.limits.max_plots {
                return Err(state.set_error(Diagnostic::error(
                    "E3004",
                    format!("Guest exceeded plot limit ({})", state.limits.max_plots),
                    None,
                )));
            }
            let safe_color = if color.trim().is_empty() {
                "#2962ff".to_string()
            } else {
                color
            };
            let id = state.plot_specs.len() as i32;
            state.plot_specs.push((title, safe_color));
            state.current_bar_plots.push(None);
            Ok(id)
        },
    )?;

    linker.func_wrap(
        "piavm",
        "emit_hline",
        |mut caller: Caller<'_, HostState>,
         value: f64,
         title_ptr: i32,
         title_len: i32,
         color_ptr: i32,
         color_len: i32| {
            let title = read_guest_str(&mut caller, title_ptr, title_len)?;
            let color = read_guest_str(&mut caller, color_ptr, color_len)?;
            if value.is_finite() {
                let safe_color = if color.trim().is_empty() {
                    "#787b86".to_string()
                } else {
                    color
                };
                caller.data_mut().hlines.push(HLine {
                    title,
                    value,
                    color: safe_color,
                });
            }
            Ok(())
        },
    )?;

    linker.func_wrap("piavm", "bar_count", |caller: Caller<'_, HostState>| {
        caller.data().bars.len() as i32
    })?;

    linker.func_wrap(
        "piavm",
        "bar_time",
        |mut caller: Caller<'_, HostState>, offset: i32| -> Result<i64, wasmtime::Error> {
            if offset < 0 {
                return Err(caller.data_mut().set_error(Diagnostic::error(
                    "E2001",
                    "Look-ahead violation: negative bar offset is forbidden",
                    None,
                )));
            }
            let bars = &caller.data().bars;
            let idx = offset as usize;
            if bars.is_empty() || idx >= bars.len() {
                return Ok(0);
            }
            Ok(bars[bars.len() - 1 - idx].timestamp)
        },
    )?;

    linker.func_wrap(
        "piavm",
        "bar_open",
        |mut caller: Caller<'_, HostState>, offset: i32| read_bar_field(&mut caller, offset, |b| b.open),
    )?;
    linker.func_wrap(
        "piavm",
        "bar_high",
        |mut caller: Caller<'_, HostState>, offset: i32| read_bar_field(&mut caller, offset, |b| b.high),
    )?;
    linker.func_wrap(
        "piavm",
        "bar_low",
        |mut caller: Caller<'_, HostState>, offset: i32| read_bar_field(&mut caller, offset, |b| b.low),
    )?;
    linker.func_wrap(
        "piavm",
        "bar_close",
        |mut caller: Caller<'_, HostState>, offset: i32| read_bar_field(&mut caller, offset, |b| b.close),
    )?;
    linker.func_wrap(
        "piavm",
        "bar_volume",
        |mut caller: Caller<'_, HostState>, offset: i32| read_bar_field(&mut caller, offset, |b| b.volume),
    )?;

    linker.func_wrap(
        "piavm",
        "emit_plot",
        |mut caller: Caller<'_, HostState>, plot_id: i32, value: f64| -> Result<(), wasmtime::Error> {
            let state = caller.data_mut();
            if plot_id < 0 || (plot_id as usize) >= state.plot_specs.len() {
                return Err(state.set_error(Diagnostic::error(
                    "E5004",
                    format!("Invalid plot id {plot_id}"),
                    None,
                )));
            }
            let idx = plot_id as usize;
            if state.current_bar_plots.len() < state.plot_specs.len() {
                state.current_bar_plots.resize(state.plot_specs.len(), None);
            }
            state.current_bar_plots[idx] = value.is_finite().then_some(value);
            Ok(())
        },
    )?;

    linker.func_wrap(
        "piavm",
        "emit_signal",
        |mut caller: Caller<'_, HostState>,
         action: i32,
         qty: f64,
         stop_loss: f64,
         take_profit: f64,
         comment_ptr: i32,
         comment_len: i32|
         -> Result<(), wasmtime::Error> {
            let mapped_action = match action {
                0 => SignalAction::Buy,
                1 => SignalAction::Sell,
                2 => SignalAction::Close,
                3 => SignalAction::UpdateBracket,
                other => {
                    return Err(caller.data_mut().set_error(Diagnostic::error(
                        "E5004",
                        format!("Invalid signal action code {other}"),
                        None,
                    )));
                }
            };
            let comment = if comment_len == 0 {
                None
            } else {
                let text = read_guest_str(&mut caller, comment_ptr, comment_len)?;
                let trimmed = text.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            };
            let state = caller.data_mut();
            let Some(bar) = state.bars.last() else {
                return Err(state.set_error(Diagnostic::error(
                    "E5004",
                    "Cannot emit signal before bar processing starts",
                    None,
                )));
            };
            let safe_qty = if qty.is_finite() && qty > 0.0 { qty } else { 1.0 };
            state.current_bar_signals.push(Signal {
                index: state.bars.len() - 1,
                timestamp: bar.timestamp,
                action: mapped_action,
                qty: safe_qty,
                price: bar.close,
                stop_loss: stop_loss.is_finite().then_some(stop_loss),
                take_profit: take_profit.is_finite().then_some(take_profit),
                comment,
            });
            Ok(())
        },
    )?;

    linker.func_wrap(
        "piavm",
        "emit_alert",
        |mut caller: Caller<'_, HostState>, msg_ptr: i32, msg_len: i32| {
            let message = read_guest_str(&mut caller, msg_ptr, msg_len)?;
            let state = caller.data_mut();
            let Some(bar) = state.bars.last() else {
                return Err(state.set_error(Diagnostic::error(
                    "E5004",
                    "Cannot emit alert before bar processing starts",
                    None,
                )));
            };
            state.current_bar_alerts.push(Alert {
                index: state.bars.len() - 1,
                timestamp: bar.timestamp,
                message,
            });
            Ok(())
        },
    )?;

    Ok(())
}

fn classify_wasmtime_error(
    err: &wasmtime::Error,
    host_err: Option<Diagnostic>,
    context: &str,
) -> Diagnostic {
    if let Some(diag) = host_err {
        return diag;
    }
    if err.root_cause().downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) {
        return Diagnostic::error(
            "E3001",
            format!("WASM guest fuel limit exceeded during {context}"),
            None,
        )
        .with_hint("Check for unbounded loops or raise PluginLimits::max_fuel_per_bar.");
    }
    Diagnostic::error(
        "E5003",
        format!("WASM guest trap during {context}: {err}"),
        None,
    )
}

/// Stateful sandboxed WebAssembly plugin session executing one bar at a time.
pub struct WasmPluginSession {
    store: Store<HostState>,
    on_bar: TypedFunc<i32, i32>,
    on_deinit: Option<TypedFunc<(), ()>>,
    limits: PluginLimits,
    total_fuel: u64,
}

impl WasmPluginSession {
    pub fn title(&self) -> &str {
        &self.store.data().title
    }

    pub fn overlay(&self) -> bool {
        self.store.data().overlay
    }

    pub fn plot_specs(&self) -> &[(String, String)] {
        &self.store.data().plot_specs
    }

    pub fn hlines(&self) -> &[HLine] {
        &self.store.data().hlines
    }

    pub fn total_fuel(&self) -> u64 {
        self.total_fuel
    }

    /// Processes a single completed OHLCV bar inside a fresh fuel budget.
    pub fn step_bar(&mut self, bar: &Bar) -> Result<BarStepOutput, Diagnostic> {
        let bar_idx = self.store.data().bars.len();
        if bar_idx >= self.limits.max_bars {
            return Err(Diagnostic::error(
                "E3005",
                format!("Bar limit exceeded ({})", self.limits.max_bars),
                None,
            ));
        }

        let remaining_total = self.limits.max_total_fuel.saturating_sub(self.total_fuel);
        if remaining_total == 0 {
            return Err(Diagnostic::error(
                "E3001",
                format!("Total guest fuel budget exceeded ({})", self.limits.max_total_fuel),
                None,
            ));
        }
        let budget = self.limits.max_fuel_per_bar.min(remaining_total);
        self.store.set_fuel(budget).map_err(|err| {
            Diagnostic::error("E5003", format!("Failed to set guest fuel: {err}"), None)
        })?;

        {
            let state = self.store.data_mut();
            state.bars.push(*bar);
            state.current_bar_plots = vec![None; state.plot_specs.len()];
            state.current_bar_signals.clear();
            state.current_bar_alerts.clear();
            state.last_error = None;
        }

        let call_res = self.on_bar.call(&mut self.store, bar_idx as i32);
        let fuel_left = self.store.get_fuel().unwrap_or(0);
        let spent = budget.saturating_sub(fuel_left);
        self.total_fuel = self.total_fuel.saturating_add(spent);

        let ret = match call_res {
            Ok(code) => code,
            Err(err) => {
                let host_err = self.store.data_mut().take_error();
                return Err(classify_wasmtime_error(&err, host_err, "piavm_on_bar"));
            }
        };
        if ret != 0 {
            return Err(Diagnostic::error(
                "E5003",
                format!("piavm_on_bar returned non-zero status code {ret} at bar {bar_idx}"),
                None,
            ));
        }

        let state = self.store.data_mut();
        Ok(BarStepOutput {
            bar_index: bar_idx,
            plots: state.current_bar_plots.clone(),
            signals: std::mem::take(&mut state.current_bar_signals),
            alerts: std::mem::take(&mut state.current_bar_alerts),
            instructions: spent,
        })
    }

    /// Invokes optional `piavm_on_deinit` best-effort with a bounded fuel allowance.
    pub fn deinit(&mut self) {
        if let Some(deinit) = &self.on_deinit {
            let remaining = self.limits.max_total_fuel.saturating_sub(self.total_fuel);
            let budget = self.limits.max_fuel_per_bar.min(remaining);
            if budget > 0 && self.store.set_fuel(budget).is_ok() {
                let _ = deinit.call(&mut self.store, ());
                let left = self.store.get_fuel().unwrap_or(0);
                self.total_fuel = self.total_fuel.saturating_add(budget.saturating_sub(left));
            }
        }
    }
}

/// Reusable Wasmtime engine configured with deterministic fuel metering.
pub struct WasmPluginRuntime {
    engine: Engine,
}

impl Default for WasmPluginRuntime {
    fn default() -> Self {
        Self::new().expect("default Wasmtime engine initialization must succeed")
    }
}

impl WasmPluginRuntime {
    pub fn new() -> Result<Self, Diagnostic> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config).map_err(|err| {
            Diagnostic::error("E5001", format!("Failed to initialize Wasmtime: {err}"), None)
        })?;
        Ok(Self { engine })
    }

    fn compile_and_instantiate(
        &self,
        wasm_bytes: &[u8],
        limits: PluginLimits,
    ) -> Result<(WasmPluginSession, PluginValidation), Diagnostic> {
        let module = Module::new(&self.engine, wasm_bytes).map_err(|err| {
            Diagnostic::error("E5001", format!("Invalid WebAssembly module: {err}"), None)
        })?;

        let mut import_count = 0usize;
        for imp in module.imports() {
            import_count += 1;
            if imp.module() != "piavm" {
                return Err(Diagnostic::error(
                    "E5001",
                    format!(
                        "Disallowed import '{}::{}' (sandbox permits only 'piavm' host imports)",
                        imp.module(),
                        imp.name()
                    ),
                    None,
                )
                .with_hint("Compile guests for wasm32-unknown-unknown without WASI or OS imports."));
            }
        }

        let mut linker = Linker::new(&self.engine);
        register_host_imports(&mut linker).map_err(|err| {
            Diagnostic::error("E5001", format!("Failed to register host imports: {err}"), None)
        })?;

        let mut store = Store::new(&self.engine, HostState::new(limits));
        store.limiter(|state| &mut state.store_limits);
        store.set_fuel(limits.max_fuel_per_bar).map_err(|err| {
            Diagnostic::error("E5001", format!("Failed to set init fuel: {err}"), None)
        })?;

        let instance = linker.instantiate(&mut store, &module).map_err(|err| {
            let host_err = store.data_mut().take_error();
            host_err.unwrap_or_else(|| {
                Diagnostic::error("E5001", format!("Failed to instantiate guest module: {err}"), None)
            })
        })?;

        if instance.get_memory(&mut store, "memory").is_none() {
            return Err(Diagnostic::error(
                "E5002",
                "Guest module must export linear memory named 'memory'",
                None,
            ));
        }

        let on_bar = instance
            .get_typed_func::<i32, i32>(&mut store, "piavm_on_bar")
            .map_err(|err| {
                Diagnostic::error(
                    "E5002",
                    format!("Guest module must export piavm_on_bar(i32) -> i32: {err}"),
                    None,
                )
            })?;

        let abi_version = if let Ok(ver_fn) =
            instance.get_typed_func::<(), i32>(&mut store, "piavm_abi_version")
        {
            match ver_fn.call(&mut store, ()) {
                Ok(ver) if ver == PIAVM_ABI_VERSION => ver,
                Ok(ver) => {
                    return Err(Diagnostic::error(
                        "E5002",
                        format!(
                            "Unsupported guest ABI version {ver} (host expects {PIAVM_ABI_VERSION})"
                        ),
                        None,
                    ));
                }
                Err(err) => {
                    let host_err = store.data_mut().take_error();
                    return Err(classify_wasmtime_error(&err, host_err, "piavm_abi_version"));
                }
            }
        } else {
            PIAVM_ABI_VERSION
        };

        let mut has_init = false;
        if let Ok(init_fn) = instance.get_typed_func::<(), i32>(&mut store, "piavm_init") {
            has_init = true;
            match init_fn.call(&mut store, ()) {
                Ok(0) => {}
                Ok(code) => {
                    return Err(Diagnostic::error(
                        "E5003",
                        format!("piavm_init returned non-zero status code {code}"),
                        None,
                    ));
                }
                Err(err) => {
                    let host_err = store.data_mut().take_error();
                    return Err(classify_wasmtime_error(&err, host_err, "piavm_init"));
                }
            }
        }

        let on_deinit = instance
            .get_typed_func::<(), ()>(&mut store, "piavm_on_deinit")
            .ok();

        let fuel_left = store.get_fuel().unwrap_or(0);
        let init_fuel = limits.max_fuel_per_bar.saturating_sub(fuel_left);

        let validation = PluginValidation {
            title: store.data().title.clone(),
            overlay: store.data().overlay,
            abi_version,
            plot_count: store.data().plot_specs.len(),
            hline_count: store.data().hlines.len(),
            has_init,
            has_deinit: on_deinit.is_some(),
            import_count,
        };

        let session = WasmPluginSession {
            store,
            on_bar,
            on_deinit,
            limits,
            total_fuel: init_fuel,
        };
        Ok((session, validation))
    }

    /// Validates imports, exports, ABI version, and initialization of a guest `.wasm` module.
    pub fn validate_wasm(
        &self,
        wasm_bytes: &[u8],
        limits: &PluginLimits,
    ) -> Result<PluginValidation, Diagnostic> {
        let (mut session, validation) = self.compile_and_instantiate(wasm_bytes, *limits)?;
        session.deinit();
        Ok(validation)
    }

    /// Opens a stateful bar-by-bar streaming session for a guest `.wasm` module.
    pub fn open_session(
        &self,
        wasm_bytes: &[u8],
        limits: PluginLimits,
    ) -> Result<WasmPluginSession, Diagnostic> {
        let (session, _) = self.compile_and_instantiate(wasm_bytes, limits)?;
        Ok(session)
    }

    /// Runs a guest `.wasm` plugin across OHLCV bars and executes deterministic backtesting.
    pub fn run_bars(
        &self,
        wasm_bytes: &[u8],
        bars: &[Bar],
        limits: &PluginLimits,
        backtest_cfg: &BacktestConfig,
    ) -> ExecutionResult {
        let compile_start = Instant::now();
        if bars.is_empty() {
            return ExecutionResult::failed(
                vec![Diagnostic::error(
                    "E2000",
                    "No OHLCV bars supplied for execution",
                    None,
                )],
                0,
            );
        }

        let mut session = match self.open_session(wasm_bytes, *limits) {
            Ok(s) => s,
            Err(diag) => {
                return ExecutionResult::failed(
                    vec![diag],
                    compile_start.elapsed().as_micros() as u64,
                );
            }
        };
        let compile_time_us = compile_start.elapsed().as_micros() as u64;

        let exec_start = Instant::now();
        let mut plot_series: Vec<Vec<Option<f64>>> = session
            .plot_specs()
            .iter()
            .map(|_| Vec::with_capacity(bars.len()))
            .collect();
        let mut all_signals = Vec::new();
        let mut all_alerts = Vec::new();

        for (bar_idx, bar) in bars.iter().enumerate() {
            match session.step_bar(bar) {
                Ok(out) => {
                    if plot_series.len() < out.plots.len() {
                        plot_series.resize_with(out.plots.len(), || vec![None; bar_idx]);
                    }
                    for (idx, val) in out.plots.into_iter().enumerate() {
                        plot_series[idx].push(val);
                    }
                    for series in plot_series.iter_mut() {
                        if series.len() <= bar_idx {
                            series.push(None);
                        }
                    }
                    all_signals.extend(out.signals);
                    all_alerts.extend(out.alerts);
                }
                Err(diag) => {
                    return ExecutionResult {
                        success: false,
                        title: session.title().to_string(),
                        overlay: session.overlay(),
                        diagnostics: vec![diag],
                        plots: Vec::new(),
                        hlines: Vec::new(),
                        lines: Vec::new(),
                        boxes: Vec::new(),
                        labels: Vec::new(),
                        drawings: Vec::new(),
                        bar_colors: Vec::new(),
                        signals: Vec::new(),
                        alerts: Vec::new(),
                        backtest: None,
                        metrics: VmMetrics {
                            total_instructions: session.total_fuel(),
                            bars_processed: bar_idx,
                            compile_time_us,
                            exec_time_us: exec_start.elapsed().as_micros() as u64,
                        },
                    };
                }
            }
        }

        session.deinit();

        let plots = session
            .plot_specs()
            .iter()
            .enumerate()
            .map(|(idx, (title, color))| Plot {
                title: title.clone(),
                color: color.clone(),
                values: plot_series.get(idx).cloned().unwrap_or_default(),
            })
            .collect();
        let backtest = simulate_backtest(bars, &all_signals, backtest_cfg);

        ExecutionResult {
            success: true,
            title: session.title().to_string(),
            overlay: session.overlay(),
            diagnostics: Vec::new(),
            plots,
            hlines: session.hlines().to_vec(),
            lines: Vec::new(),
            boxes: Vec::new(),
            labels: Vec::new(),
            drawings: Vec::new(),
            bar_colors: Vec::new(),
            signals: all_signals,
            alerts: all_alerts,
            backtest: Some(backtest),
            metrics: VmMetrics {
                total_instructions: session.total_fuel(),
                bars_processed: bars.len(),
                compile_time_us,
                exec_time_us: exec_start.elapsed().as_micros() as u64,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_BARS: &str = include_str!("../../../examples/sample_bars.json");

    fn sample_bars() -> Vec<Bar> {
        serde_json::from_str(SAMPLE_BARS).unwrap()
    }

    #[test]
    fn wat_guest_full_lifecycle_and_streaming_parity() {
        let wasm = wat::parse_str(
            r##"
            (module
              (import "piavm" "set_meta" (func $set_meta (param i32 i32 i32)))
              (import "piavm" "register_plot" (func $register_plot (param i32 i32 i32 i32) (result i32)))
              (import "piavm" "emit_hline" (func $emit_hline (param f64 i32 i32 i32 i32)))
              (import "piavm" "bar_close" (func $bar_close (param i32) (result f64)))
              (import "piavm" "emit_plot" (func $emit_plot (param i32 f64)))
              (import "piavm" "emit_signal" (func $emit_signal (param i32 f64 f64 f64 i32 i32)))
              (import "piavm" "emit_alert" (func $emit_alert (param i32 i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "WAT Demo")
              (data (i32.const 16) "Close")
              (data (i32.const 32) "#2962ff")
              (data (i32.const 48) "Pivot")
              (data (i32.const 64) "Up bar")
              (global $plot_id (mut i32) (i32.const 0))

              (func (export "piavm_abi_version") (result i32)
                i32.const 1
              )

              (func (export "piavm_init") (result i32)
                i32.const 0
                i32.const 8
                i32.const 1
                call $set_meta
                i32.const 16
                i32.const 5
                i32.const 32
                i32.const 7
                call $register_plot
                global.set $plot_id
                f64.const 100.0
                i32.const 48
                i32.const 5
                i32.const 32
                i32.const 7
                call $emit_hline
                i32.const 0
              )

              (func (export "piavm_on_bar") (param $bar_idx i32) (result i32)
                (local $curr f64)
                (local $prev f64)
                i32.const 0
                call $bar_close
                local.set $curr
                i32.const 1
                call $bar_close
                local.set $prev

                global.get $plot_id
                local.get $curr
                call $emit_plot

                local.get $bar_idx
                i32.const 1
                i32.eq
                if
                  i32.const 0
                  f64.const 2.0
                  f64.const nan
                  f64.const nan
                  i32.const 64
                  i32.const 6
                  call $emit_signal
                  i32.const 64
                  i32.const 6
                  call $emit_alert
                end

                local.get $bar_idx
                i32.const 5
                i32.eq
                if
                  i32.const 2
                  f64.const 0.0
                  f64.const nan
                  f64.const nan
                  i32.const 0
                  i32.const 0
                  call $emit_signal
                end
                i32.const 0
              )
            )
            "##,
        )
        .unwrap();

        let runtime = WasmPluginRuntime::new().unwrap();
        let limits = PluginLimits::default();
        let bars = sample_bars();

        let val = runtime.validate_wasm(&wasm, &limits).unwrap();
        assert_eq!(val.title, "WAT Demo");
        assert!(val.overlay);
        assert_eq!(val.abi_version, 1);
        assert_eq!(val.plot_count, 1);
        assert_eq!(val.hline_count, 1);

        let batch = runtime.run_bars(&wasm, &bars, &limits, &BacktestConfig::default());
        assert!(batch.success, "{:?}", batch.diagnostics);
        assert_eq!(batch.title, "WAT Demo");
        assert_eq!(batch.plots.len(), 1);
        assert_eq!(batch.plots[0].values.len(), bars.len());
        assert_eq!(batch.hlines.len(), 1);
        assert_eq!(batch.signals.len(), 2);
        assert_eq!(batch.alerts.len(), 1);
        assert_eq!(batch.backtest.as_ref().unwrap().total_trades, 1);

        let mut session = runtime.open_session(&wasm, limits).unwrap();
        let mut streamed_signals = 0usize;
        for bar in &bars {
            let step = session.step_bar(bar).unwrap();
            streamed_signals += step.signals.len();
        }
        assert_eq!(streamed_signals, batch.signals.len());
    }

    #[test]
    fn rejects_negative_lookahead_offset() {
        let wasm = wat::parse_str(
            r#"
            (module
              (import "piavm" "bar_close" (func $bar_close (param i32) (result f64)))
              (memory (export "memory") 1)
              (func (export "piavm_on_bar") (param i32) (result i32)
                i32.const -1
                call $bar_close
                drop
                i32.const 0
              )
            )
            "#,
        )
        .unwrap();

        let runtime = WasmPluginRuntime::new().unwrap();
        let res = runtime.run_bars(
            &wasm,
            &sample_bars()[..3],
            &PluginLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(!res.success);
        assert_eq!(res.diagnostics[0].code, "E2001");
    }

    #[test]
    fn halts_infinite_loop_via_fuel_metering() {
        let wasm = wat::parse_str(
            r#"
            (module
              (memory (export "memory") 1)
              (func (export "piavm_on_bar") (param i32) (result i32)
                (loop $spin
                  br $spin
                )
                i32.const 0
              )
            )
            "#,
        )
        .unwrap();

        let runtime = WasmPluginRuntime::new().unwrap();
        let limits = PluginLimits {
            max_fuel_per_bar: 5_000,
            ..Default::default()
        };
        let res = runtime.run_bars(
            &wasm,
            &sample_bars()[..1],
            &limits,
            &BacktestConfig::default(),
        );
        assert!(!res.success);
        assert_eq!(res.diagnostics[0].code, "E3001");
    }

    #[test]
    fn rejects_wasi_imports() {
        let wasm = wat::parse_str(
            r#"
            (module
              (import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))
              (memory (export "memory") 1)
              (func (export "piavm_on_bar") (param i32) (result i32)
                i32.const 0
              )
            )
            "#,
        )
        .unwrap();

        let runtime = WasmPluginRuntime::new().unwrap();
        let err = runtime
            .validate_wasm(&wasm, &PluginLimits::default())
            .unwrap_err();
        assert_eq!(err.code, "E5001");
    }

    #[test]
    fn rejects_unsupported_abi_version() {
        let wasm = wat::parse_str(
            r#"
            (module
              (memory (export "memory") 1)
              (func (export "piavm_abi_version") (result i32)
                i32.const 99
              )
              (func (export "piavm_on_bar") (param i32) (result i32)
                i32.const 0
              )
            )
            "#,
        )
        .unwrap();

        let runtime = WasmPluginRuntime::new().unwrap();
        let err = runtime
            .validate_wasm(&wasm, &PluginLimits::default())
            .unwrap_err();
        assert_eq!(err.code, "E5002");
    }

    #[test]
    fn traps_out_of_bounds_guest_string_pointer() {
        let wasm = wat::parse_str(
            r#"
            (module
              (import "piavm" "emit_alert" (func $emit_alert (param i32 i32)))
              (memory (export "memory") 1)
              (func (export "piavm_on_bar") (param i32) (result i32)
                i32.const 90000
                i32.const 16
                call $emit_alert
                i32.const 0
              )
            )
            "#,
        )
        .unwrap();

        let runtime = WasmPluginRuntime::new().unwrap();
        let res = runtime.run_bars(
            &wasm,
            &sample_bars()[..1],
            &PluginLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(!res.success);
        assert_eq!(res.diagnostics[0].code, "E5005");
    }
}
