//! Metered sandboxed bytecode VM, streaming technical analysis library, and deterministic backtester.

pub mod backtest;
pub mod ta;
pub mod value;
pub mod vm;

pub use backtest::simulate_backtest;
pub use value::Value;
pub use vm::{run_bars, BarStepOutput, VmSession};
