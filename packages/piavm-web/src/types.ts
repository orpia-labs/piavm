export type SourceLanguage = "pia" | "pine";

export interface Span {
  line: number;
  col: number;
  len: number;
}

export type Severity = "error" | "warning";

export interface Diagnostic {
  severity: Severity;
  code: string;
  message: string;
  span?: Span;
  hint?: string;
}

export interface Bar {
  timestamp: number;
  open: number;
  high: number;
  low: number;
  close: number;
  volume?: number;
}

export interface Tick {
  timestamp: number;
  price: number;
  size?: number;
}

export interface ExecutionLimits {
  max_instructions_per_bar: number;
  max_total_instructions: number;
  max_call_depth: number;
  max_stack_depth: number;
  max_series_slots: number;
  max_plots: number;
  max_bars: number;
}

export interface BacktestConfig {
  initial_capital: number;
  commission_bps: number;
  slippage_bps: number;
  allow_short: boolean;
  fill_on_next_open: boolean;
}

export interface Plot {
  title: string;
  color: string;
  values: Array<number | null>;
}

export interface HLine {
  title: string;
  value: number;
  color: string;
}

export type SignalAction = "buy" | "sell" | "close" | "update_bracket";

export interface Signal {
  index: number;
  timestamp: number;
  action: SignalAction;
  qty: number;
  price: number;
  stop_loss?: number;
  take_profit?: number;
  comment?: string;
}

export interface Alert {
  index: number;
  timestamp: number;
  message: string;
}

export interface Trade {
  entry_time: number;
  exit_time: number;
  side: SignalAction;
  qty: number;
  entry_price: number;
  exit_price: number;
  pnl: number;
  pnl_percent: number;
  commission: number;
  exit_reason?: string;
}

export interface BacktestReport {
  initial_capital: number;
  final_equity: number;
  net_profit: number;
  net_profit_percent: number;
  total_trades: number;
  win_trades: number;
  loss_trades: number;
  win_rate: number;
  profit_factor: number;
  max_drawdown: number;
  max_drawdown_percent: number;
  sharpe_ratio: number;
  sortino_ratio: number;
  expectancy: number;
  avg_win: number;
  avg_loss: number;
  max_consecutive_wins: number;
  max_consecutive_losses: number;
  commission_paid: number;
  trades: Trade[];
  equity_curve: number[];
}

export interface VmMetrics {
  total_instructions: number;
  bars_processed: number;
  compile_time_us: number;
  exec_time_us: number;
}

export interface ExecutionResult {
  success: boolean;
  title: string;
  overlay: boolean;
  diagnostics: Diagnostic[];
  plots: Plot[];
  hlines: HLine[];
  signals: Signal[];
  alerts: Alert[];
  backtest: BacktestReport | null;
  metrics: VmMetrics;
}

export interface CheckSummary {
  ok: boolean;
  title: string;
  overlay: boolean;
  language: SourceLanguage;
  instruction_count: number;
  function_count: number;
  var_count: number;
  ta_slot_count: number;
  plot_count: number;
  diagnostics: Diagnostic[];
}

export interface DisasmResponse {
  ok: boolean;
  disassembly: string | null;
  diagnostics: Diagnostic[];
}

export interface StepResponse {
  ok: boolean;
  bar_index: number;
  plots: Array<number | null>;
  signals: Signal[];
  alerts: Alert[];
  instructions: number;
  error?: Diagnostic;
}

export interface PlotSpec {
  title: string;
  color: string;
}

export interface SessionMeta {
  title: string;
  overlay: boolean;
  plot_specs: PlotSpec[];
}

export interface WasmPiaSessionHandle {
  step_bar(barJson: string): string;
  hlines_json(): string;
  meta_json(): string;
  free?(): void;
}

export interface PiaVmWasmModule {
  check_script(source: string, language: string): string;
  disasm_script(source: string, language: string): string;
  run_script(
    source: string,
    language: string,
    barsJson: string,
    limitsJson?: string,
    backtestJson?: string,
  ): string;
  run_request(requestJson: string): string;
  WasmPiaSession: new (
    source: string,
    language: string,
    limitsJson?: string,
  ) => WasmPiaSessionHandle;
}
