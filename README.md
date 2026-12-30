# PiaVM

Sandboxed, deterministic trading bytecode VM and multi-language script runtime in pure Rust.

`PiaVM` decouples trading script syntax from execution. Multiple frontends compile into one typed Trading IR and stack bytecode format, which executes inside a metered sandbox with identical semantics across batch backtesting, bar-by-bar live streaming, CLI tooling, WebAssembly browsers, and native `egui` charting hosts.

## Architecture

```text
  Native PiaScript (.pia)       ----\
                                     +--> piavm-ir (AST, anti-look-ahead validator, bytecode compiler)
  Pine Script v5/v6 subset (.pine) -/                |
                                                     v
                                           piavm-vm (metered stack VM, streaming TA, broker sim)
                                                     |
                                                     v
                                           piavm-abi (Bar, Tick, Plot, Signal, Alert, BacktestReport)
                                              /                    \
                                             v                      v
                   piavm-wasm + @orpia/piavm                        piavm-egui-charts
                   (WebAssembly + Lightweight Charts v5)            (userFRM/egui-charts host adapter)
```

## Workspace Crates and Packages

| Crate / Package | Responsibility |
| --- | --- |
| `piavm-abi` | Universal data contracts (`Bar`, `Tick`, `Plot`, `HLine`, `Signal`, `Alert`, `Trade`, `BacktestReport`, `Diagnostic`, `ExecutionLimits`, `ExecutionResult` with `title` and `overlay`). |
| `piavm-ir` | Typed Trading IR, static anti-look-ahead analyzer (`E1001`), arity/scope checks, bytecode ISA, compiler, and disassembler. |
| `piavm-vm` | Metered stack bytecode VM, streaming stateful TA engine (22 operators), conservative broker simulator, and `VmSession` streaming API. |
| `piavm-dsl` | Native PiaScript frontend (indentation and brace blocks, `let`, `var`, `fn`, `for..in`, `while`, series lookback, ternary). |
| `piavm-pine` | Clean-room Pine Script v5/v6 subset frontend (`indicator`/`strategy`, `input.*`, `var`, `:=`, `ta.*`, `math.*`, `color.*`, tuple destructuring for `ta.macd`/`ta.bb`, arrow functions, `strategy.entry`/`exit`/`close`). |
| `piavm-wasm` | `wasm-bindgen` JSON bridge (`cdylib` + `rlib`) exposing check, disasm, batch run, and `WasmPiaSession` streaming without `BigInt` timestamp issues. |
| `piavm-egui-charts` | `userFRM/egui-charts` adapter (`Indicator`, `Signals`, `Marker`, `PriceLine`, `StrategyReport`, optional `widget` helpers). |
| `packages/piavm-web` (`@orpia/piavm`) | Typed browser client and TradingView Lightweight Charts v5 adapter (`PiaLwcOverlay`). |
| `piavm-cli` | `piavm` CLI binary for checking, disassembling, and backtesting `.pia` and `.pine` scripts. |

## Sandbox and Correctness Guarantees

- **Zero filesystem or network access:** scripts can only read supplied market bars and emit `Plot`, `HLine`, `Signal`, and `Alert` outputs.
- **Anti-look-ahead enforcement:** negative constant series offsets (such as `close[-1]`) fail compilation (`E1001`); dynamic negative offsets fail at runtime (`E2001`).
- **Resource metering:** per-bar instruction budget (`E3001`), total instruction cap (`E3001`), stack depth and call depth caps (`E3002`), series slot cap (`E3003`), plot cap (`E3004`), and bar limit (`E3005`).
- **Call-site isolated TA state:** streaming TA state is keyed by `(call_context_hash, ta_slot)` so user-defined functions using indicators do not collide across call sites.
- **Conservative intrabar fills:** if both Stop Loss and Take Profit fall inside the same bar range, Stop Loss is evaluated first.

## Quick Start

```bash
cargo test --workspace
cargo test -p piavm-egui-charts --all-features
cargo run -p piavm-cli -- check examples/ema_cross.pia
cargo run -p piavm-cli -- check examples/rsi_reversion.pine
cargo run -p piavm-cli -- disasm examples/ema_cross.pia
cargo run -p piavm-cli -- run examples/ema_cross.pia --bars examples/sample_bars.json
cargo run -p piavm-cli -- run examples/rsi_reversion.pine --bars examples/sample_bars.json
```

CSV bars (`timestamp,open,high,low,close,volume`) and JSON output (`--json`) are also supported:

```bash
cargo run -p piavm-cli -- run examples/ema_cross.pia --bars bars.csv --commission-bps 5 --slippage-bps 2 --next-open --json
```

## Charting Integrations (v0.2.0)

### 1. Rust Desktop with `userFRM/egui-charts`

Default features keep `piavm-egui-charts` headless (`egui-charts` with `default-features = false`):

```rust
use egui_charts::model::Timeframe;
use egui_charts::studies::Indicator;
use piavm_abi::SourceLanguage;
use piavm_egui_charts::{PiaScriptIndicator, PiaSignalSource};

let sink = std::sync::Arc::new(PiaSignalSource::new());
let mut study = PiaScriptIndicator::from_source(source, SourceLanguage::Pine)?
    .with_signal_sink(std::sync::Arc::clone(&sink), "RSI Mean Reversion");
study.calculate(&bars);
let report = study.strategy_report("BTCUSDT", Timeframe::Hour1);
```

Enable `features = ["widget"]` to attach directly onto an `egui_charts::Chart`:

```rust
use egui_charts::model::Timeframe;
use piavm_abi::SourceLanguage;
use piavm_egui_charts::attach_script_to_chart;

let attachment = attach_script_to_chart(
    &mut chart,
    source,
    SourceLanguage::Pine,
    "BTCUSDT",
    Timeframe::Hour1,
)?;
```

### 2. Web Browser with TradingView Lightweight Charts v5

```ts
import { createChart, CandlestickSeries, LineSeries, createSeriesMarkers } from "lightweight-charts";
import { PiaLwcOverlay, PiaVmClient, barsToLwcCandlesticks } from "@orpia/piavm";

const chart = createChart(container, { autoSize: true });
const candleSeries = chart.addSeries(CandlestickSeries);
candleSeries.setData(barsToLwcCandlesticks(bars));

const overlay = new PiaLwcOverlay({
  chart,
  candleSeries,
  lineSeriesType: LineSeries,
  createSeriesMarkers,
});

const client = new PiaVmClient(wasmModule);
const result = client.runScript(source, "pine", bars);
overlay.applyResult(result, bars);
```

Build the WebAssembly binary and web package:

```bash
cargo build -p piavm-wasm --target wasm32-unknown-unknown --release
cd packages/piavm-web && bun test && bun run build
```

## Language Compatibility Scope (v0.2.0)

| Feature | PiaScript (`.pia`) | Pine v5/v6 subset (`.pine`) |
| --- | --- | --- |
| Bar/series math & lookback (`close[1]`) | Supported | Supported |
| Persistent state (`var`, `:=`) | Supported | Supported |
| `ta.*` streaming indicators (22 ops) | Supported | Supported |
| User functions (`fn` / `=>`) | Supported | Supported |
| Loops (`for`, `while`) & conditionals | Supported | Supported |
| Tuple destructuring (`ta.macd`, `ta.bb`) | Planned | Supported |
| `plot`, `hline`, `alert`, strategy signals | Supported | Supported |
| TradingView UI objects (`table.*`, `box.*`, `line.*`) | N/A | Rejected with `E4001` |
| `request.security` | Planned | Rejected with `E4001` |

## Roadmap

- **v0.2 (done):** `piavm-wasm` JSON bridge, `@orpia/piavm` Lightweight Charts v5 adapter, and `piavm-egui-charts` adapter for `userFRM/egui-charts`.
- **v0.3:** `wasmtime` guest plugin runner supporting Rust, C++, and MQL5-style compatibility headers compiled to `.wasm`.
- **v0.4:** Direct integration with ORCA Enterprise and `pia-engine` server-side alert/screener workers.

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.

*Pine Script is a trademark of TradingView, Inc. PiaVM is an independent clean-room implementation and is not affiliated with or endorsed by TradingView or MetaQuotes.*
