# PiaVM

Sandboxed, deterministic trading bytecode VM and multi-language script runtime in pure Rust.

`PiaVM` decouples trading script syntax from execution. Built-in script frontends compile into one typed Trading IR and stack bytecode format, while compiled WebAssembly guest plugins (Rust, C/C++17, and MQL5-style C++) run inside a fuel-metered `wasmtime` sandbox targeting the same host ABI.

## Architecture

``` 

```

## Workspace Crates and SDKs

| Crate / Package / SDK | Responsibility |
| --- | --- |
| `piavm-abi` | Universal data contracts (`Bar`, `Tick`, `Plot`, `HLine`, `Signal`, `Alert`, `Trade`, `BacktestReport`, `Diagnostic`, `ExecutionLimits`, `ExecutionResult` with `title` and `overlay`). |
| `piavm-ir` | Typed Trading IR, static anti-look-ahead analyzer (`E1001`), arity/scope checks, bytecode ISA, compiler, and disassembler. |
| `piavm-vm` | Metered stack bytecode VM, streaming stateful TA engine (22 operators), conservative broker simulator, and `VmSession` streaming API. |
| `piavm-dsl` | Native PiaScript frontend (indentation and brace blocks, `let`, `var`, `fn`, `for..in`, `while`, series lookback, ternary). |
| `piavm-pine` | Clean-room Pine Script v5/v6 subset frontend (`indicator`/`strategy`, `input.*`, `var`, `:=`, `ta.*`, `math.*`, `color.*`, tuple destructuring for `ta.macd`/`ta.bb`, arrow functions, `strategy.entry`/`exit`/`close`). |
| `piavm-plugin` | Sandboxed `wasmtime` (v48) guest plugin runner enforcing `"piavm"`-only imports (`E5001`), ABI v1 validation (`E5002`), fuel metering (`E3001`), memory limits, anti-look-ahead offsets (`E2001`), and bounds-checked strings (`E5005`). |
| `piavm-guest-sdk` | Zero-dependency `#![no_std]` Rust guest SDK (`set_meta`, `register_plot`, bar accessors, signals, alerts, `EmaState`, `AtrState`, `crossover`/`crossunder`). |
| `sdk/cpp/piavm_guest.h` | Standalone C11/C++17 single-header ABI v1 guest SDK (no libc required). |
| `sdk/mql5/piavm_mql5.hpp` | Clean-room MQL5-style C++17 compatibility header (`iClose`, `iHigh`, `iLow`, `CTrade`, `EmaIndicator`, `SmaIndicator`, `RsiIndicator`, `PIAVM_MQL5_EA`). |
| `piavm-wasm` | `wasm-bindgen` JSON bridge (`cdylib` + `rlib`) exposing check, disasm, batch run, and `WasmPiaSession` streaming without `BigInt` timestamp issues. |
| `piavm-egui-charts` | `userFRM/egui-charts` adapter (`Indicator`, `Signals`, `Marker`, `PriceLine`, `StrategyReport`, optional `widget` helpers). |
| `packages/piavm-web` (`@orpia/piavm`) | Typed browser client and TradingView Lightweight Charts v5 adapter (`PiaLwcOverlay`). |
| `piavm-cli` | `piavm` CLI binary for checking, disassembling (`.pia`/`.pine`), and backtesting `.pia`, `.pine`, and `.wasm` plugins. |

## Sandbox and Correctness Guarantees

- **Zero filesystem or network access:** `.pia`/`.pine` scripts only access supplied bars; `.wasm` guest plugins may only import functions from the `"piavm"` host module (`E5001` rejects WASI/OS imports).
- **Anti-look-ahead enforcement:** negative constant series offsets fail compilation (`E1001`); dynamic negative offsets in bytecode or guest plugins fail at runtime (`E2001`).
- **Resource metering:** instruction/fuel caps (`E3001`), stack/call depth caps (`E3002`), series slot cap (`E3003`), plot cap (`E3004`), bar limit (`E3005`), and linear memory/table caps in `wasmtime`.
- **Bounds-checked guest strings:** all guest pointer/length arguments are validated against linear memory bounds, UTF-8 validity, and a 4096-byte ceiling (`E5005`).
- **Call-site isolated TA state:** streaming TA state in `piavm-vm` is keyed by `(call_context_hash, ta_slot)`.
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

CSV bars (`timestamp,open,high,low,close,volume`) and JSON output (`--json`) are supported for scripts and `.wasm` plugins:

```bash
cargo run -p piavm-cli -- run examples/ema_cross.pia --bars bars.csv --commission-bps 5 --slippage-bps 2 --next-open --json
```

## Guest Plugins (v0.3.0)

Build and run the Rust guest plugin example:

```bash
cargo build --manifest-path examples/guest-rust-ema/Cargo.toml --target wasm32-unknown-unknown --release
cargo run -p piavm-cli -- check examples/guest-rust-ema/target/wasm32-unknown-unknown/release/guest_rust_ema.wasm
cargo run -p piavm-cli -- run examples/guest-rust-ema/target/wasm32-unknown-unknown/release/guest_rust_ema.wasm --bars examples/sample_bars.json
```

For C/C++17 and MQL5-style EAs, see [examples/guest-cpp-mql5/README.md](examples/guest-cpp-mql5/README.md).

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

Build the browser WebAssembly binary and web package:

```bash
cargo build -p piavm-wasm --target wasm32-unknown-unknown --release
cd packages/piavm-web && bun test && bun run build
```

## Language Compatibility Scope (v0.3.0)

| Feature | PiaScript (`.pia`) | Pine v5/v6 subset (`.pine`) | WASM Guests (`.wasm`, ABI v1) |
| --- | --- | --- | --- |
| Bar/series math & lookback | Supported | Supported | Supported (`bar_*` host calls) |
| Persistent state | `var`, `:=` | `var`, `:=` | Guest globals / linear memory |
| Indicators | 22 built-in `ta.*` | 22 built-in `ta.*` | SDK helpers (`EmaState`, `AtrState`, C++ `RsiIndicator`) |
| User functions & loops | Supported | Supported | Full language runtime inside sandbox |
| `plot`, `hline`, `alert`, signals | Supported | Supported | Supported |
| TradingView UI objects (`table.*`, `box.*`) | N/A | Rejected (`E4001`) | N/A |
| WASI / filesystem / network | Blocked | Blocked | Rejected (`E5001`) |

## Roadmap

- **v0.2 (done):** `piavm-wasm` JSON bridge, `@orpia/piavm` Lightweight Charts v5 adapter, and `piavm-egui-charts` adapter for `userFRM/egui-charts`.
- **v0.3 (done):** `wasmtime` guest plugin runner (`piavm-plugin`), `#![no_std]` Rust guest SDK (`piavm-guest-sdk`), C/C++17 header (`sdk/cpp/piavm_guest.h`), MQL5-style C++ header (`sdk/mql5/piavm_mql5.hpp`), and CLI `.wasm` support.
- **v0.4:** Direct integration with ORCA Enterprise and `pia-engine` server-side alert/screener workers.

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.

*Pine Script is a trademark of TradingView, Inc. MetaQuotes and MQL5 are trademarks of MetaQuotes Ltd. PiaVM is an independent clean-room implementation and is not affiliated with or endorsed by TradingView or MetaQuotes.*
