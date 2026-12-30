# C++ / MQL5-Style Guest Plugin Example

This example targets the exact same PiaVM ABI v1 host imports as Rust guests compiled with `piavm-guest-sdk`, using the standalone headers in `sdk/cpp/piavm_guest.h` and `sdk/mql5/piavm_mql5.hpp` (no libc or STL required).

## Build to WebAssembly

With `clang++` and `wasm-ld` installed:

```bash
clang++ --target=wasm32 -std=c++17 -nostdlib -fno-exceptions -fno-rtti -O2 \
  -Wl,--no-entry -Wl,--export-dynamic \
  -o ema_cross_ea.wasm ema_cross_ea.cpp
```

## Validate and Run with PiaVM CLI

```bash
cargo run -p piavm-cli -- check ema_cross_ea.wasm
cargo run -p piavm-cli -- run ema_cross_ea.wasm --bars ../sample_bars.json
```

*MetaQuotes and MQL5 are trademarks of MetaQuotes Ltd. `piavm_mql5.hpp` is an independent clean-room compatibility header and is not affiliated with or endorsed by MetaQuotes.*
