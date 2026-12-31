//! Metered sandboxed bytecode VM, streaming TA bank, heap objects, HTF aggregator, and backtester.

pub mod backtest;
pub mod heap;
pub mod htf;
pub mod ta;
pub mod value;
pub mod vm;

pub use backtest::simulate_backtest;
pub use value::Value;
pub use vm::{run_bars, BarStepOutput, VmSession};
