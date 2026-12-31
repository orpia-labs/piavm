//! Metered sandboxed bytecode VM supporting batch backtesting, drawings, UDTs, HTF, and streaming.

use std::collections::HashMap;

use piavm_abi::{
    Alert, BacktestConfig, Bar, BarColor, ChartBox, ChartDrawing, ChartLabel, ChartLine,
    Diagnostic, ExecutionLimits, ExecutionResult, HLine, Plot, Signal, Span, VmMetrics,
};
use piavm_ir::{BinaryOp, BuiltinSeries, BytecodeProgram, MathOp, OpCode, UnaryOp};

use crate::backtest::simulate_backtest;
use crate::heap::VmHeap;
use crate::htf::{infer_bar_interval_secs, parse_timeframe_secs, timeframe_changed, HtfStore};
use crate::ta::TaBank;
use crate::value::Value;

struct ElapsedTimer {
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
}

impl ElapsedTimer {
    fn start() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            start: std::time::Instant::now(),
        }
    }

    fn elapsed_us(&self) -> u64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.start.elapsed().as_micros() as u64
        }
        #[cfg(target_arch = "wasm32")]
        {
            0
        }
    }
}

#[derive(Debug, Clone)]
pub struct BarStepOutput {
    pub bar_index: usize,
    pub plots: Vec<Option<f64>>,
    pub signals: Vec<Signal>,
    pub alerts: Vec<Alert>,
    pub instructions: u64,
}

struct CallFrame {
    fn_idx: usize,
    pc: usize,
    locals: Vec<Value>,
    ctx_key: u64,
    htf_bars_tf: Option<i64>,
}

/// Stateful sandboxed VM session that processes one completed bar at a time.
pub struct VmSession {
    program: BytecodeProgram,
    limits: ExecutionLimits,
    bars: Vec<Bar>,
    var_history: Vec<Vec<Value>>,
    persistent_initialized: Vec<bool>,
    fn_persistent_vars: HashMap<(u64, u16), Value>,
    heap: VmHeap,
    htf_store: HtfStore,
    ta_bank: TaBank,
    hlines: Vec<HLine>,
    bar_colors: Vec<BarColor>,
    total_bars: Option<usize>,
    last_bar_time: Option<i64>,
    bar_interval_secs: i64,
    total_instructions: u64,
}

impl VmSession {
    pub fn new(program: BytecodeProgram, limits: ExecutionLimits) -> Result<Self, Diagnostic> {
        if program.var_names.len() > limits.max_series_slots {
            return Err(Diagnostic::error(
                "E3003",
                format!(
                    "Script allocates {} series slots, exceeding limit {}",
                    program.var_names.len(),
                    limits.max_series_slots
                ),
                None,
            ));
        }
        if program.plot_specs.len() > limits.max_plots {
            return Err(Diagnostic::error(
                "E3004",
                format!(
                    "Script defines {} plots, exceeding limit {}",
                    program.plot_specs.len(),
                    limits.max_plots
                ),
                None,
            ));
        }
        let var_count = program.var_names.len();
        let heap = VmHeap::new(
            program.meta.max_lines_count,
            program.meta.max_boxes_count,
            program.meta.max_labels_count,
            program.meta.max_drawings_count,
        );
        Ok(Self {
            program,
            limits,
            bars: Vec::new(),
            var_history: vec![Vec::new(); var_count],
            persistent_initialized: vec![false; var_count],
            fn_persistent_vars: HashMap::new(),
            heap,
            htf_store: HtfStore::default(),
            ta_bank: TaBank::default(),
            hlines: Vec::new(),
            bar_colors: Vec::new(),
            total_bars: None,
            last_bar_time: None,
            bar_interval_secs: 3_600,
            total_instructions: 0,
        })
    }

    pub fn set_batch_context(&mut self, total_bars: usize, last_bar_time: i64, bar_interval_secs: i64) {
        self.total_bars = Some(total_bars);
        self.last_bar_time = Some(last_bar_time);
        self.bar_interval_secs = bar_interval_secs.max(1);
    }

    pub fn hlines(&self) -> &[HLine] {
        &self.hlines
    }

    pub fn bar_colors(&self) -> &[BarColor] {
        &self.bar_colors
    }

    pub fn export_drawings(
        &self,
    ) -> (
        Vec<ChartLine>,
        Vec<ChartBox>,
        Vec<ChartLabel>,
        Vec<ChartDrawing>,
    ) {
        self.heap.export_drawings(&self.bars, self.bar_interval_secs)
    }

    pub fn plot_specs(&self) -> &[piavm_ir::PlotSpec] {
        &self.program.plot_specs
    }

    pub fn total_instructions(&self) -> u64 {
        self.total_instructions
    }

    pub fn step_bar(&mut self, bar: &Bar) -> Result<BarStepOutput, Diagnostic> {
        if self.bars.len() >= self.limits.max_bars {
            return Err(Diagnostic::error(
                "E3005",
                format!("Bar limit exceeded ({})", self.limits.max_bars),
                None,
            ));
        }

        let bar_idx = self.bars.len();
        let prev_close = self.bars.last().map(|b| b.close);
        let prev_ts = self.bars.last().map(|b| b.timestamp);
        self.bars.push(*bar);
        self.heap.set_current_bar(*bar);
        self.htf_store.push_base_bar(bar);

        let mut current_vars = vec![Value::Na; self.program.var_names.len()];
        let mut bar_plots = vec![None; self.program.plot_specs.len()];
        let mut bar_signals = Vec::new();
        let mut bar_alerts = Vec::new();

        let mut stack: Vec<Value> = Vec::with_capacity(64);
        let mut frames: Vec<CallFrame> = Vec::new();
        let mut main_pc: usize = 0;
        let mut bar_instructions: u64 = 0;

        loop {
            let (op, span) = if let Some(frame) = frames.last_mut() {
                let func = &self.program.functions[frame.fn_idx];
                if frame.pc >= func.code.len() {
                    return Err(Diagnostic::error(
                        "E2002",
                        "Function exited without return instruction",
                        None,
                    ));
                }
                let op = func.code[frame.pc];
                let sp = func.spans.get(frame.pc).copied();
                frame.pc += 1;
                (op, sp)
            } else {
                if main_pc >= self.program.main.len() {
                    break;
                }
                let op = self.program.main[main_pc];
                let sp = self.program.main_spans.get(main_pc).copied();
                main_pc += 1;
                (op, sp)
            };

            bar_instructions += 1;
            self.total_instructions += 1;
            if bar_instructions > self.limits.max_instructions_per_bar {
                return Err(Diagnostic::error(
                    "E3001",
                    format!(
                        "Per-bar instruction limit exceeded ({})",
                        self.limits.max_instructions_per_bar
                    ),
                    span,
                )
                .with_hint("Check for unbounded while loops or overly heavy recursion."));
            }
            if self.total_instructions > self.limits.max_total_instructions {
                return Err(Diagnostic::error(
                    "E3001",
                    format!(
                        "Total instruction budget exceeded ({})",
                        self.limits.max_total_instructions
                    ),
                    span,
                ));
            }

            match op {
                OpCode::PushConst(idx) => {
                    let v = self
                        .program
                        .constants
                        .get(idx as usize)
                        .map(Value::from_constant)
                        .unwrap_or(Value::Na);
                    push_checked(&mut stack, v, self.limits.max_stack_depth, span)?;
                }
                OpCode::Pop => {
                    let _ = stack.pop();
                }
                OpCode::Dup => {
                    let top = stack.last().cloned().unwrap_or(Value::Na);
                    push_checked(&mut stack, top, self.limits.max_stack_depth, span)?;
                }
                OpCode::LoadBuiltin { series, indexed } => {
                    let offset = if indexed {
                        pop_offset(&mut stack, span)?
                    } else {
                        0
                    };
                    let active_bars = frames
                        .last()
                        .and_then(|f| f.htf_bars_tf)
                        .and_then(|tf| self.htf_store.get(tf))
                        .unwrap_or(&self.bars);
                    let active_idx = active_bars.len().saturating_sub(1);
                    let val = if offset > active_idx || active_bars.is_empty() {
                        Value::Na
                    } else {
                        let target_idx = active_idx - offset;
                        let target_bar = &active_bars[target_idx];
                        let target_prev_close =
                            (target_idx > 0).then(|| active_bars[target_idx - 1].close);
                        self.read_builtin(series, target_bar, target_idx, target_prev_close)
                    };
                    push_checked(&mut stack, val, self.limits.max_stack_depth, span)?;
                }
                OpCode::LoadVar { slot, indexed } => {
                    let offset = if indexed {
                        pop_offset(&mut stack, span)?
                    } else {
                        0
                    };
                    let s = slot as usize;
                    let val = if offset == 0 {
                        current_vars.get(s).cloned().unwrap_or(Value::Na)
                    } else if offset > bar_idx {
                        Value::Na
                    } else {
                        self.var_history
                            .get(s)
                            .and_then(|hist| hist.get(bar_idx - offset))
                            .cloned()
                            .unwrap_or(Value::Na)
                    };
                    push_checked(&mut stack, val, self.limits.max_stack_depth, span)?;
                }
                OpCode::StoreVar(slot) => {
                    let v = stack.pop().unwrap_or(Value::Na);
                    if let Some(cell) = current_vars.get_mut(slot as usize) {
                        *cell = v;
                    }
                }
                OpCode::InitPersistent { slot, skip_to } => {
                    let s = slot as usize;
                    if self.persistent_initialized.get(s).copied().unwrap_or(false) {
                        let prev = if bar_idx > 0 {
                            self.var_history
                                .get(s)
                                .and_then(|hist| hist.get(bar_idx - 1))
                                .cloned()
                                .unwrap_or(Value::Na)
                        } else {
                            current_vars.get(s).cloned().unwrap_or(Value::Na)
                        };
                        if let Some(cell) = current_vars.get_mut(s) {
                            *cell = prev;
                        }
                        if let Some(frame) = frames.last_mut() {
                            frame.pc = skip_to as usize;
                        } else {
                            main_pc = skip_to as usize;
                        }
                    } else if let Some(flag) = self.persistent_initialized.get_mut(s) {
                        *flag = true;
                    }
                }
                OpCode::LoadLocal(slot) => {
                    let v = frames
                        .last()
                        .and_then(|f| f.locals.get(slot as usize))
                        .cloned()
                        .unwrap_or(Value::Na);
                    push_checked(&mut stack, v, self.limits.max_stack_depth, span)?;
                }
                OpCode::StoreLocal(slot) => {
                    let v = stack.pop().unwrap_or(Value::Na);
                    if let Some(frame) = frames.last_mut() {
                        if let Some(cell) = frame.locals.get_mut(slot as usize) {
                            *cell = v;
                        }
                    }
                }
                OpCode::InitPersistentLocal { slot, skip_to } => {
                    if let Some(frame) = frames.last_mut() {
                        let key = (frame.ctx_key, slot);
                        if let Some(prev) = self.fn_persistent_vars.get(&key).cloned() {
                            if let Some(cell) = frame.locals.get_mut(slot as usize) {
                                *cell = prev;
                            }
                            frame.pc = skip_to as usize;
                        }
                    }
                }
                OpCode::StorePersistentLocal(slot) => {
                    let v = stack.pop().unwrap_or(Value::Na);
                    if let Some(frame) = frames.last_mut() {
                        if let Some(cell) = frame.locals.get_mut(slot as usize) {
                            *cell = v.clone();
                        }
                        self.fn_persistent_vars.insert((frame.ctx_key, slot), v);
                    }
                }
                OpCode::MakeArray(count) => {
                    let items = pop_args(&mut stack, count as usize);
                    let arr = self.heap.alloc_array(items);
                    push_checked(&mut stack, arr, self.limits.max_stack_depth, span)?;
                }
                OpCode::MakeTuple(count) => {
                    let items = pop_args(&mut stack, count as usize);
                    push_checked(
                        &mut stack,
                        Value::Tuple(items),
                        self.limits.max_stack_depth,
                        span,
                    )?;
                }
                OpCode::UnpackTuple(count) => {
                    let raw = stack.pop().unwrap_or(Value::Na);
                    let n = count as usize;
                    let elems = match raw {
                        Value::Tuple(items) => items,
                        other => vec![other],
                    };
                    for i in (0..n).rev() {
                        let v = elems.get(i).cloned().unwrap_or(Value::Na);
                        push_checked(&mut stack, v, self.limits.max_stack_depth, span)?;
                    }
                }
                OpCode::ArrayLen => {
                    let arr = stack.pop().unwrap_or(Value::Na);
                    let len = self.heap.array_len(&arr);
                    push_checked(
                        &mut stack,
                        Value::from_f64(len as f64),
                        self.limits.max_stack_depth,
                        span,
                    )?;
                }
                OpCode::ArrayGet => {
                    let idx = stack.pop().unwrap_or(Value::Na).as_i64().unwrap_or(-1);
                    let arr = stack.pop().unwrap_or(Value::Na);
                    let v = self.heap.array_get(&arr, idx);
                    push_checked(&mut stack, v, self.limits.max_stack_depth, span)?;
                }
                OpCode::NewObject {
                    type_idx,
                    field_count,
                } => {
                    let field_values = pop_args(&mut stack, field_count as usize);
                    let obj = self
                        .program
                        .type_schemas
                        .get(type_idx as usize)
                        .map_or(Value::Na, |schema| {
                            self.heap.alloc_object(schema, field_values)
                        });
                    push_checked(&mut stack, obj, self.limits.max_stack_depth, span)?;
                }
                OpCode::GetField(name_const) => {
                    let obj = stack.pop().unwrap_or(Value::Na);
                    let field = const_str(&self.program, name_const);
                    let val = self.heap.get_field(&obj, &field);
                    push_checked(&mut stack, val, self.limits.max_stack_depth, span)?;
                }
                OpCode::SetField(name_const) => {
                    let val = stack.pop().unwrap_or(Value::Na);
                    let obj = stack.pop().unwrap_or(Value::Na);
                    let field = const_str(&self.program, name_const);
                    self.heap.set_field(&obj, &field, val);
                }
                OpCode::CallMethodKw {
                    name_const,
                    pos_argc,
                    kw_argc,
                } => {
                    let kw = pop_kw_args(&mut stack, kw_argc as usize);
                    let pos = pop_args(&mut stack, pos_argc as usize);
                    let receiver = stack.pop().unwrap_or(Value::Na);
                    let method = const_str(&self.program, name_const);
                    let res = self.heap.call_method(&receiver, &method, &pos, &kw);
                    push_checked(&mut stack, res, self.limits.max_stack_depth, span)?;
                }
                OpCode::CallHostKw {
                    name_const,
                    pos_argc,
                    kw_argc,
                } => {
                    let kw = pop_kw_args(&mut stack, kw_argc as usize);
                    let pos = pop_args(&mut stack, pos_argc as usize);
                    let callee = const_str(&self.program, name_const);
                    let res = match callee.as_str() {
                        "timeframe.in_seconds" => {
                            let secs = pos
                                .first()
                                .and_then(Value::as_str_opt)
                                .map_or(self.bar_interval_secs, |tf| {
                                    parse_timeframe_secs(tf, self.bar_interval_secs)
                                });
                            Value::from_f64(secs as f64)
                        }
                        "timeframe.change" => {
                            let tf_secs = pos
                                .first()
                                .and_then(Value::as_str_opt)
                                .map_or(self.bar_interval_secs, |tf| {
                                    parse_timeframe_secs(tf, self.bar_interval_secs)
                                });
                            Value::Bool(timeframe_changed(tf_secs, prev_ts, bar.timestamp))
                        }
                        _ => self.heap.call_host(&callee, &pos, &kw),
                    };
                    push_checked(&mut stack, res, self.limits.max_stack_depth, span)?;
                }
                OpCode::RequestSecurity { fn_idx } => {
                    if frames.len() >= self.limits.max_call_depth {
                        return Err(Diagnostic::error(
                            "E3002",
                            format!("Maximum call depth exceeded ({})", self.limits.max_call_depth),
                            span,
                        ));
                    }
                    let tf_val = stack.pop().unwrap_or(Value::Na);
                    let tf_secs = tf_val
                        .as_str_opt()
                        .map_or(self.bar_interval_secs, |s| {
                            parse_timeframe_secs(s, self.bar_interval_secs)
                        });
                    self.htf_store.ensure_and_get(tf_secs, &self.bars);
                    let fidx = fn_idx as usize;
                    let func = &self.program.functions[fidx];
                    let parent_ctx = frames
                        .last()
                        .map_or(0xcbf29ce484222325_u64, |f| f.ctx_key);
                    let call_pc = frames.last().map_or(main_pc, |f| f.pc) as u64;
                    let ctx_key = fnv_mix(fnv_mix(parent_ctx, fidx as u64), call_pc);
                    frames.push(CallFrame {
                        fn_idx: fidx,
                        pc: 0,
                        locals: vec![Value::Na; func.local_count as usize],
                        ctx_key,
                        htf_bars_tf: Some(tf_secs),
                    });
                }
                OpCode::Unary(u) => {
                    let v = stack.pop().unwrap_or(Value::Na);
                    let out = match u {
                        UnaryOp::Neg => v.as_num().map_or(Value::Na, |n| Value::from_f64(-n)),
                        UnaryOp::Not => Value::Bool(!v.as_bool()),
                    };
                    push_checked(&mut stack, out, self.limits.max_stack_depth, span)?;
                }
                OpCode::Binary(b) => {
                    let rhs = stack.pop().unwrap_or(Value::Na);
                    let lhs = stack.pop().unwrap_or(Value::Na);
                    let out = eval_binary(b, &lhs, &rhs);
                    push_checked(&mut stack, out, self.limits.max_stack_depth, span)?;
                }
                OpCode::Jump(target) => {
                    if let Some(frame) = frames.last_mut() {
                        frame.pc = target as usize;
                    } else {
                        main_pc = target as usize;
                    }
                }
                OpCode::JumpIfFalse(target) => {
                    let cond = stack.pop().unwrap_or(Value::Na).as_bool();
                    if !cond {
                        if let Some(frame) = frames.last_mut() {
                            frame.pc = target as usize;
                        } else {
                            main_pc = target as usize;
                        }
                    }
                }
                OpCode::CallTa { op, slot, argc } => {
                    let args = pop_args(&mut stack, argc as usize);
                    let ctx_key = frames.last().map_or(0, |f| f.ctx_key);
                    let out = self.ta_bank.eval(op, ctx_key, slot, &args, bar, prev_close);
                    push_checked(&mut stack, out, self.limits.max_stack_depth, span)?;
                }
                OpCode::CallMath { op, argc } => {
                    let args = pop_args(&mut stack, argc as usize);
                    let out = eval_math(op, &args);
                    push_checked(&mut stack, out, self.limits.max_stack_depth, span)?;
                }
                OpCode::CallFn { fn_idx, argc } => {
                    if frames.len() >= self.limits.max_call_depth {
                        return Err(Diagnostic::error(
                            "E3002",
                            format!("Maximum call depth exceeded ({})", self.limits.max_call_depth),
                            span,
                        ));
                    }
                    let fidx = fn_idx as usize;
                    let func = &self.program.functions[fidx];
                    let args = pop_args(&mut stack, argc as usize);
                    let mut locals = vec![Value::Na; func.local_count as usize];
                    for (i, arg) in args.into_iter().enumerate() {
                        if let Some(cell) = locals.get_mut(i) {
                            *cell = arg;
                        }
                    }
                    let parent_ctx = frames
                        .last()
                        .map_or(0xcbf29ce484222325_u64, |f| f.ctx_key);
                    let call_pc = frames.last().map_or(main_pc, |f| f.pc) as u64;
                    let ctx_key = fnv_mix(fnv_mix(parent_ctx, fidx as u64), call_pc);
                    frames.push(CallFrame {
                        fn_idx: fidx,
                        pc: 0,
                        locals,
                        ctx_key,
                        htf_bars_tf: None,
                    });
                }
                OpCode::Return => {
                    let ret = stack.pop().unwrap_or(Value::Na);
                    frames.pop();
                    push_checked(&mut stack, ret, self.limits.max_stack_depth, span)?;
                }
                OpCode::EmitPlot { plot_idx } => {
                    let val = stack.pop().unwrap_or(Value::Na);
                    if let Some(slot) = bar_plots.get_mut(plot_idx as usize) {
                        *slot = val.as_plot_f64();
                    }
                }
                OpCode::EmitHLine {
                    title_const,
                    color_const,
                } => {
                    let val = stack.pop().unwrap_or(Value::Na);
                    if bar_idx == 0 {
                        if let Some(v) = val.as_plot_f64() {
                            let title = const_str(&self.program, title_const);
                            let color = const_str(&self.program, color_const);
                            self.hlines.push(HLine {
                                title,
                                value: v,
                                color,
                            });
                        }
                    }
                }
                OpCode::EmitSignal {
                    action,
                    has_qty,
                    has_sl,
                    has_tp,
                    comment_const,
                } => {
                    let take_profit = if has_tp {
                        stack.pop().unwrap_or(Value::Na).as_num()
                    } else {
                        None
                    };
                    let stop_loss = if has_sl {
                        stack.pop().unwrap_or(Value::Na).as_num()
                    } else {
                        None
                    };
                    let qty = if has_qty {
                        stack.pop().unwrap_or(Value::Na).as_num().unwrap_or(1.0)
                    } else {
                        1.0
                    };
                    let comment = comment_const.map(|c| const_str(&self.program, c));
                    bar_signals.push(Signal {
                        index: bar_idx,
                        timestamp: bar.timestamp,
                        action,
                        qty,
                        price: bar.close,
                        stop_loss,
                        take_profit,
                        comment,
                    });
                }
                OpCode::EmitAlert => {
                    let msg = stack.pop().unwrap_or(Value::Na).into_display_string();
                    bar_alerts.push(Alert {
                        index: bar_idx,
                        timestamp: bar.timestamp,
                        message: msg,
                    });
                }
                OpCode::EmitBarColor => {
                    if let Some(color) = stack.pop().unwrap_or(Value::Na).as_str_opt() {
                        if !color.trim().is_empty() {
                            self.bar_colors.push(BarColor {
                                index: bar_idx,
                                timestamp: bar.timestamp,
                                color: color.to_string(),
                            });
                        }
                    }
                }
            }
        }

        for (i, val) in current_vars.into_iter().enumerate() {
            if let Some(hist) = self.var_history.get_mut(i) {
                hist.push(val);
            }
        }

        Ok(BarStepOutput {
            bar_index: bar_idx,
            plots: bar_plots,
            signals: bar_signals,
            alerts: bar_alerts,
            instructions: bar_instructions,
        })
    }

    fn read_builtin(
        &self,
        series: BuiltinSeries,
        bar: &Bar,
        bar_idx: usize,
        prev_close: Option<f64>,
    ) -> Value {
        let is_last = self
            .total_bars
            .is_some_and(|total| bar_idx + 1 >= total);
        match series {
            BuiltinSeries::Open => Value::from_f64(bar.open),
            BuiltinSeries::High => Value::from_f64(bar.high),
            BuiltinSeries::Low => Value::from_f64(bar.low),
            BuiltinSeries::Close => Value::from_f64(bar.close),
            BuiltinSeries::Volume => Value::from_f64(bar.volume),
            BuiltinSeries::Hl2 => Value::from_f64((bar.high + bar.low) * 0.5),
            BuiltinSeries::Hlc3 => Value::from_f64((bar.high + bar.low + bar.close) / 3.0),
            BuiltinSeries::Ohlc4 => {
                Value::from_f64((bar.open + bar.high + bar.low + bar.close) * 0.25)
            }
            BuiltinSeries::Time => Value::from_f64(bar.timestamp as f64),
            BuiltinSeries::BarIndex => Value::from_f64(bar_idx as f64),
            BuiltinSeries::Tr => {
                let hl = bar.high - bar.low;
                let tr = match prev_close {
                    Some(pc) => hl.max((bar.high - pc).abs()).max((bar.low - pc).abs()),
                    None => hl,
                };
                Value::from_f64(tr)
            }
            BuiltinSeries::LastBarIndex => {
                let idx = self.total_bars.map_or(bar_idx, |t| t.saturating_sub(1));
                Value::from_f64(idx as f64)
            }
            BuiltinSeries::LastBarTime => {
                let ts = self.last_bar_time.unwrap_or(bar.timestamp);
                Value::from_f64(ts as f64)
            }
            BuiltinSeries::BarIsFirst => Value::Bool(bar_idx == 0),
            BuiltinSeries::BarIsLast | BuiltinSeries::BarIsLastConfirmedHistory => {
                Value::Bool(is_last)
            }
            BuiltinSeries::BarIsRealtime => Value::Bool(false),
            BuiltinSeries::BarIsConfirmed | BuiltinSeries::BarIsHistory => Value::Bool(true),
            BuiltinSeries::TfIsDaily => Value::Bool(self.bar_interval_secs == 86_400),
            BuiltinSeries::TfIsWeekly => Value::Bool(self.bar_interval_secs == 604_800),
            BuiltinSeries::TfIsMonthly => {
                Value::Bool(self.bar_interval_secs >= 2_419_200 && self.bar_interval_secs <= 2_678_400)
            }
            BuiltinSeries::TfIsIntraday => Value::Bool(self.bar_interval_secs < 86_400),
            BuiltinSeries::SyminfoTickerId => Value::Str("CHART".to_string()),
        }
    }
}

/// Executes a compiled bytecode program across a historical slice of bars and runs backtesting.
pub fn run_bars(
    program: &BytecodeProgram,
    bars: &[Bar],
    limits: &ExecutionLimits,
    backtest_cfg: &BacktestConfig,
) -> ExecutionResult {
    let timer = ElapsedTimer::start();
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

    let mut session = match VmSession::new(program.clone(), *limits) {
        Ok(s) => s,
        Err(diag) => return ExecutionResult::failed(vec![diag], 0),
    };
    let interval_secs = infer_bar_interval_secs(bars);
    session.set_batch_context(bars.len(), bars[bars.len() - 1].timestamp, interval_secs);

    let mut plot_series: Vec<Vec<Option<f64>>> = session
        .plot_specs()
        .iter()
        .map(|_| Vec::with_capacity(bars.len()))
        .collect();
    let mut all_signals = Vec::new();
    let mut all_alerts = Vec::new();

    for bar in bars {
        match session.step_bar(bar) {
            Ok(out) => {
                for (i, v) in out.plots.into_iter().enumerate() {
                    if let Some(series) = plot_series.get_mut(i) {
                        series.push(v);
                    }
                }
                all_signals.extend(out.signals);
                all_alerts.extend(out.alerts);
            }
            Err(diag) => {
                return ExecutionResult {
                    success: false,
                    title: program.meta.title.clone(),
                    overlay: program.meta.overlay,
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
                        total_instructions: session.total_instructions(),
                        bars_processed: 0,
                        compile_time_us: 0,
                        exec_time_us: timer.elapsed_us(),
                    },
                };
            }
        }
    }

    let plots = program
        .plot_specs
        .iter()
        .zip(plot_series)
        .map(|(spec, values)| Plot {
            title: spec.title.clone(),
            color: spec.color.clone(),
            values,
        })
        .collect();
    let (lines, boxes, labels, drawings) = session.export_drawings();
    let backtest = simulate_backtest(bars, &all_signals, backtest_cfg);

    ExecutionResult {
        success: true,
        title: program.meta.title.clone(),
        overlay: program.meta.overlay,
        diagnostics: Vec::new(),
        plots,
        hlines: session.hlines().to_vec(),
        lines,
        boxes,
        labels,
        drawings,
        bar_colors: session.bar_colors().to_vec(),
        signals: all_signals,
        alerts: all_alerts,
        backtest: Some(backtest),
        metrics: VmMetrics {
            total_instructions: session.total_instructions(),
            bars_processed: bars.len(),
            compile_time_us: 0,
            exec_time_us: timer.elapsed_us(),
        },
    }
}

fn push_checked(
    stack: &mut Vec<Value>,
    val: Value,
    max_depth: usize,
    span: Option<Span>,
) -> Result<(), Diagnostic> {
    if stack.len() >= max_depth {
        return Err(Diagnostic::error(
            "E3002",
            format!("VM stack depth exceeded ({max_depth})"),
            span,
        ));
    }
    stack.push(val);
    Ok(())
}

fn pop_args(stack: &mut Vec<Value>, argc: usize) -> Vec<Value> {
    let mut args = vec![Value::Na; argc];
    for i in (0..argc).rev() {
        args[i] = stack.pop().unwrap_or(Value::Na);
    }
    args
}

fn pop_kw_args(stack: &mut Vec<Value>, kw_argc: usize) -> HashMap<String, Value> {
    let mut map = HashMap::with_capacity(kw_argc);
    for _ in 0..kw_argc {
        let val = stack.pop().unwrap_or(Value::Na);
        let name = stack.pop().unwrap_or(Value::Na).into_display_string();
        map.insert(name, val);
    }
    map
}

fn pop_offset(stack: &mut Vec<Value>, span: Option<Span>) -> Result<usize, Diagnostic> {
    let raw = stack.pop().unwrap_or(Value::Na);
    let Some(num) = raw.as_num() else {
        return Err(Diagnostic::error(
            "E2001",
            "Series index offset must be a finite integer",
            span,
        ));
    };
    if num < 0.0 {
        return Err(Diagnostic::error(
            "E2001",
            format!("Runtime look-ahead series access forbidden (offset {num})"),
            span,
        ));
    }
    Ok(num.floor() as usize)
}

fn const_str(program: &BytecodeProgram, idx: u16) -> String {
    match program.constants.get(idx as usize) {
        Some(piavm_ir::Constant::Str(s)) => s.clone(),
        Some(piavm_ir::Constant::Num(n)) => format!("{n}"),
        Some(piavm_ir::Constant::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn eval_binary(op: BinaryOp, lhs: &Value, rhs: &Value) -> Value {
    match op {
        BinaryOp::And => Value::Bool(lhs.as_bool() && rhs.as_bool()),
        BinaryOp::Or => Value::Bool(lhs.as_bool() || rhs.as_bool()),
        BinaryOp::Eq => Value::Bool(lhs.approx_eq(rhs)),
        BinaryOp::Ne => Value::Bool(!lhs.approx_eq(rhs)),
        BinaryOp::Add => match (lhs, rhs) {
            (Value::Str(a), b) => Value::Str(format!("{a}{}", b.clone().into_display_string())),
            (a, Value::Str(b)) => Value::Str(format!("{}{b}", a.clone().into_display_string())),
            _ => match (lhs.as_num(), rhs.as_num()) {
                (Some(a), Some(b)) => Value::from_f64(a + b),
                _ => Value::Na,
            },
        },
        BinaryOp::Sub => match (lhs.as_num(), rhs.as_num()) {
            (Some(a), Some(b)) => Value::from_f64(a - b),
            _ => Value::Na,
        },
        BinaryOp::Mul => match (lhs.as_num(), rhs.as_num()) {
            (Some(a), Some(b)) => Value::from_f64(a * b),
            _ => Value::Na,
        },
        BinaryOp::Div => match (lhs.as_num(), rhs.as_num()) {
            (Some(a), Some(b)) if b != 0.0 => Value::from_f64(a / b),
            _ => Value::Na,
        },
        BinaryOp::Mod => match (lhs.as_num(), rhs.as_num()) {
            (Some(a), Some(b)) if b != 0.0 => Value::from_f64(a % b),
            _ => Value::Na,
        },
        BinaryOp::Lt => match (lhs.as_num(), rhs.as_num()) {
            (Some(a), Some(b)) => Value::Bool(a < b),
            _ => Value::Bool(false),
        },
        BinaryOp::Le => match (lhs.as_num(), rhs.as_num()) {
            (Some(a), Some(b)) => Value::Bool(a <= b),
            _ => Value::Bool(false),
        },
        BinaryOp::Gt => match (lhs.as_num(), rhs.as_num()) {
            (Some(a), Some(b)) => Value::Bool(a > b),
            _ => Value::Bool(false),
        },
        BinaryOp::Ge => match (lhs.as_num(), rhs.as_num()) {
            (Some(a), Some(b)) => Value::Bool(a >= b),
            _ => Value::Bool(false),
        },
    }
}

fn eval_math(op: MathOp, args: &[Value]) -> Value {
    match op {
        MathOp::Abs => args
            .first()
            .and_then(Value::as_num)
            .map_or(Value::Na, |v| Value::from_f64(v.abs())),
        MathOp::Sqrt => args
            .first()
            .and_then(Value::as_num)
            .map_or(Value::Na, |v| Value::from_f64(v.sqrt())),
        MathOp::Log => args
            .first()
            .and_then(Value::as_num)
            .map_or(Value::Na, |v| Value::from_f64(v.ln())),
        MathOp::Exp => args
            .first()
            .and_then(Value::as_num)
            .map_or(Value::Na, |v| Value::from_f64(v.exp())),
        MathOp::Round => args
            .first()
            .and_then(Value::as_num)
            .map_or(Value::Na, |v| Value::from_f64(v.round())),
        MathOp::Floor => args
            .first()
            .and_then(Value::as_num)
            .map_or(Value::Na, |v| Value::from_f64(v.floor())),
        MathOp::Ceil => args
            .first()
            .and_then(Value::as_num)
            .map_or(Value::Na, |v| Value::from_f64(v.ceil())),
        MathOp::Pow => match (
            args.first().and_then(Value::as_num),
            args.get(1).and_then(Value::as_num),
        ) {
            (Some(a), Some(b)) => Value::from_f64(a.powf(b)),
            _ => Value::Na,
        },
        MathOp::Clamp => match (
            args.first().and_then(Value::as_num),
            args.get(1).and_then(Value::as_num),
            args.get(2).and_then(Value::as_num),
        ) {
            (Some(v), Some(lo), Some(hi)) => Value::from_f64(v.clamp(lo, hi)),
            _ => Value::Na,
        },
        MathOp::Min => {
            let mut best: Option<f64> = None;
            for a in args {
                if let Some(n) = a.as_num() {
                    best = Some(best.map_or(n, |b| b.min(n)));
                }
            }
            best.map_or(Value::Na, Value::from_f64)
        }
        MathOp::Max => {
            let mut best: Option<f64> = None;
            for a in args {
                if let Some(n) = a.as_num() {
                    best = Some(best.map_or(n, |b| b.max(n)));
                }
            }
            best.map_or(Value::Na, Value::from_f64)
        }
        MathOp::Avg => {
            let mut sum = 0.0;
            let mut count = 0usize;
            for a in args {
                if let Some(n) = a.as_num() {
                    sum += n;
                    count += 1;
                }
            }
            if count > 0 {
                Value::from_f64(sum / count as f64)
            } else {
                Value::Na
            }
        }
        MathOp::Nz => match args.first() {
            Some(v) if !v.is_na() => v.clone(),
            _ => args.get(1).cloned().unwrap_or(Value::Num(0.0)),
        },
        MathOp::IsNa => Value::Bool(args.first().is_none_or(Value::is_na)),
    }
}

fn fnv_mix(hash: u64, value: u64) -> u64 {
    let mut h = hash ^ value;
    h = h.wrapping_mul(0x100000001b3);
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use piavm_ir::{compile, Expr, Program, ScriptMeta, Stmt};

    fn sample_bars() -> Vec<Bar> {
        (0..20)
            .map(|i| {
                let p = 100.0 + (i as f64 * 0.5).sin() * 5.0;
                Bar {
                    timestamp: 1_700_000_000 + i * 60,
                    open: p,
                    high: p + 1.0,
                    low: p - 1.0,
                    close: p,
                    volume: 100.0,
                }
            })
            .collect()
    }

    #[test]
    fn halts_infinite_loop_via_instruction_budget() {
        let s = Span::new(1, 1, 1);
        let program = Program {
            meta: ScriptMeta::default(),
            types: vec![],
            functions: vec![],
            body: vec![Stmt::While {
                cond: Expr::Bool(true, s),
                body: vec![],
                span: s,
            }],
        };
        let bc = compile(&program).expect("compiles");
        let limits = ExecutionLimits {
            max_instructions_per_bar: 500,
            ..Default::default()
        };
        let res = run_bars(&bc, &sample_bars(), &limits, &BacktestConfig::default());
        assert!(!res.success);
        assert_eq!(res.diagnostics[0].code, "E3001");
    }

    #[test]
    fn rejects_runtime_negative_lookahead_offset() {
        let s = Span::new(1, 1, 1);
        let program = Program {
            meta: ScriptMeta::default(),
            types: vec![],
            functions: vec![],
            body: vec![
                Stmt::Let {
                    name: "off".into(),
                    expr: Expr::Number(-2.0, s),
                    persistent: false,
                    span: s,
                },
                Stmt::Plot {
                    expr: Expr::SeriesIndex {
                        target: "close".into(),
                        offset: Box::new(Expr::Var("off".into(), s)),
                        span: s,
                    },
                    title: "Bad".into(),
                    color: "#f7525f".into(),
                    span: s,
                },
            ],
        };
        let bc = compile(&program).expect("dynamic offset compiles");
        let res = run_bars(
            &bc,
            &sample_bars(),
            &ExecutionLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(!res.success);
        assert_eq!(res.diagnostics[0].code, "E2001");
    }

    #[test]
    fn streaming_session_matches_batch_run_bars() {
        let s = Span::new(1, 1, 1);
        let program = Program {
            meta: ScriptMeta::default(),
            types: vec![],
            functions: vec![],
            body: vec![Stmt::Plot {
                expr: Expr::Call {
                    callee: "ema".into(),
                    args: vec![Expr::Var("close".into(), s), Expr::Number(5.0, s)],
                    span: s,
                },
                title: "EMA5".into(),
                color: "#2962ff".into(),
                span: s,
            }],
        };
        let bc = compile(&program).unwrap();
        let bars = sample_bars();
        let batch = run_bars(&bc, &bars, &ExecutionLimits::default(), &BacktestConfig::default());
        assert!(batch.success);

        let mut session = VmSession::new(bc, ExecutionLimits::default()).unwrap();
        let mut streamed = Vec::new();
        for b in &bars {
            streamed.push(session.step_bar(b).unwrap().plots[0]);
        }
        assert_eq!(batch.plots[0].values, streamed);
    }
}
