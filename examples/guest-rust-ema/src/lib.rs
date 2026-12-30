//! Example Rust guest strategy compiled to `wasm32-unknown-unknown` for PiaVM v0.3.0.

use core::cell::UnsafeCell;

use piavm_guest_sdk::{
    alert, buy, close, close_position, crossover, crossunder, export_abi_v1, high, low, plot,
    register_plot, set_meta, AtrState, EmaState, PlotId,
};

struct GuestCell<T>(UnsafeCell<T>);

// WebAssembly guests execute single-threaded inside a Wasmtime Store.
unsafe impl<T> Sync for GuestCell<T> {}

impl<T> GuestCell<T> {
    const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    #[allow(clippy::mut_from_ref)]
    fn get_mut(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }
}

struct StrategyState {
    fast_plot: PlotId,
    slow_plot: PlotId,
    fast_ema: EmaState,
    slow_ema: EmaState,
    atr: AtrState,
    prev_fast: Option<f64>,
    prev_slow: Option<f64>,
}

impl StrategyState {
    const fn new() -> Self {
        Self {
            fast_plot: PlotId(0),
            slow_plot: PlotId(1),
            fast_ema: EmaState::new(5),
            slow_ema: EmaState::new(12),
            atr: AtrState::new(14),
            prev_fast: None,
            prev_slow: None,
        }
    }
}

static STATE: GuestCell<StrategyState> = GuestCell::new(StrategyState::new());

export_abi_v1!();

#[no_mangle]
pub extern "C" fn piavm_init() -> i32 {
    let state = STATE.get_mut();
    *state = StrategyState::new();
    set_meta("Rust EMA Cross Guest", true);
    state.fast_plot = register_plot("Fast EMA (5)", "#2962ff");
    state.slow_plot = register_plot("Slow EMA (12)", "#ff9800");
    0
}

#[no_mangle]
pub extern "C" fn piavm_on_bar(_bar_index: i32) -> i32 {
    let state = STATE.get_mut();
    let curr_close = close(0);
    let curr_high = high(0);
    let curr_low = low(0);

    let fast = state.fast_ema.next(curr_close);
    let slow = state.slow_ema.next(curr_close);
    let volatility = state.atr.next(curr_high, curr_low, curr_close);

    plot(state.fast_plot, fast.unwrap_or(f64::NAN));
    plot(state.slow_plot, slow.unwrap_or(f64::NAN));

    if crossover(state.prev_fast, fast, state.prev_slow, slow) {
        let (sl, tp) = match volatility {
            Some(vol) => (Some(curr_close - 2.0 * vol), Some(curr_close + 3.0 * vol)),
            None => (None, None),
        };
        buy(2.0, sl, tp, Some("RustEMA Cross"));
        alert("Bullish EMA crossover (Rust WASM guest)");
    } else if crossunder(state.prev_fast, fast, state.prev_slow, slow) {
        close_position(Some("Bearish Cross"));
    }

    state.prev_fast = fast;
    state.prev_slow = slow;
    0
}
