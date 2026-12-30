//! Zero-dependency `#![no_std]` guest SDK for writing PiaVM ABI v1 plugins in Rust.

#![no_std]

pub const PIAVM_ABI_VERSION: i32 = 1;

pub const ACTION_BUY: i32 = 0;
pub const ACTION_SELL: i32 = 1;
pub const ACTION_CLOSE: i32 = 2;
pub const ACTION_UPDATE_BRACKET: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlotId(pub i32);

/// Exports `piavm_abi_version() -> i32` required by the PiaVM plugin loader.
#[macro_export]
macro_rules! export_abi_v1 {
    () => {
        #[no_mangle]
        pub extern "C" fn piavm_abi_version() -> i32 {
            $crate::PIAVM_ABI_VERSION
        }
    };
}

/// Raw host import declarations for the `"piavm"` module (ABI v1).
pub mod sys {
    #[cfg(target_arch = "wasm32")]
    #[link(wasm_import_module = "piavm")]
    extern "C" {
        pub fn set_meta(title_ptr: *const u8, title_len: i32, overlay: i32);
        pub fn register_plot(
            title_ptr: *const u8,
            title_len: i32,
            color_ptr: *const u8,
            color_len: i32,
        ) -> i32;
        pub fn emit_hline(
            value: f64,
            title_ptr: *const u8,
            title_len: i32,
            color_ptr: *const u8,
            color_len: i32,
        );
        pub fn bar_count() -> i32;
        pub fn bar_time(offset: i32) -> i64;
        pub fn bar_open(offset: i32) -> f64;
        pub fn bar_high(offset: i32) -> f64;
        pub fn bar_low(offset: i32) -> f64;
        pub fn bar_close(offset: i32) -> f64;
        pub fn bar_volume(offset: i32) -> f64;
        pub fn emit_plot(plot_id: i32, value: f64);
        pub fn emit_signal(
            action: i32,
            qty: f64,
            stop_loss: f64,
            take_profit: f64,
            comment_ptr: *const u8,
            comment_len: i32,
        );
        pub fn emit_alert(msg_ptr: *const u8, msg_len: i32);
    }

    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn set_meta(_title_ptr: *const u8, _title_len: i32, _overlay: i32) {}
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn register_plot(
        _title_ptr: *const u8,
        _title_len: i32,
        _color_ptr: *const u8,
        _color_len: i32,
    ) -> i32 {
        0
    }
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn emit_hline(
        _value: f64,
        _title_ptr: *const u8,
        _title_len: i32,
        _color_ptr: *const u8,
        _color_len: i32,
    ) {
    }
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn bar_count() -> i32 {
        0
    }
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn bar_time(_offset: i32) -> i64 {
        0
    }
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn bar_open(_offset: i32) -> f64 {
        f64::NAN
    }
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn bar_high(_offset: i32) -> f64 {
        f64::NAN
    }
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn bar_low(_offset: i32) -> f64 {
        f64::NAN
    }
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn bar_close(_offset: i32) -> f64 {
        f64::NAN
    }
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn bar_volume(_offset: i32) -> f64 {
        f64::NAN
    }
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn emit_plot(_plot_id: i32, _value: f64) {}
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn emit_signal(
        _action: i32,
        _qty: f64,
        _stop_loss: f64,
        _take_profit: f64,
        _comment_ptr: *const u8,
        _comment_len: i32,
    ) {
    }
    /// # Safety
    /// Native no-op stub matching the `wasm32` ABI v1 import signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub unsafe fn emit_alert(_msg_ptr: *const u8, _msg_len: i32) {}
}

pub fn set_meta(title: &str, overlay: bool) {
    unsafe {
        sys::set_meta(title.as_ptr(), title.len() as i32, i32::from(overlay));
    }
}

pub fn register_plot(title: &str, color: &str) -> PlotId {
    let id = unsafe {
        sys::register_plot(
            title.as_ptr(),
            title.len() as i32,
            color.as_ptr(),
            color.len() as i32,
        )
    };
    PlotId(id)
}

pub fn emit_hline(value: f64, title: &str, color: &str) {
    unsafe {
        sys::emit_hline(
            value,
            title.as_ptr(),
            title.len() as i32,
            color.as_ptr(),
            color.len() as i32,
        );
    }
}

pub fn bar_count() -> usize {
    let n = unsafe { sys::bar_count() };
    if n > 0 {
        n as usize
    } else {
        0
    }
}

pub fn time(offset: usize) -> i64 {
    unsafe { sys::bar_time(offset as i32) }
}

pub fn open(offset: usize) -> f64 {
    unsafe { sys::bar_open(offset as i32) }
}

pub fn high(offset: usize) -> f64 {
    unsafe { sys::bar_high(offset as i32) }
}

pub fn low(offset: usize) -> f64 {
    unsafe { sys::bar_low(offset as i32) }
}

pub fn close(offset: usize) -> f64 {
    unsafe { sys::bar_close(offset as i32) }
}

pub fn volume(offset: usize) -> f64 {
    unsafe { sys::bar_volume(offset as i32) }
}

pub fn plot(id: PlotId, value: f64) {
    unsafe {
        sys::emit_plot(id.0, value);
    }
}

fn emit_signal_raw(
    action: i32,
    qty: f64,
    stop_loss: Option<f64>,
    take_profit: Option<f64>,
    comment: Option<&str>,
) {
    let (ptr, len) = match comment {
        Some(text) => (text.as_ptr(), text.len() as i32),
        None => (core::ptr::null(), 0),
    };
    unsafe {
        sys::emit_signal(
            action,
            qty,
            stop_loss.unwrap_or(f64::NAN),
            take_profit.unwrap_or(f64::NAN),
            ptr,
            len,
        );
    }
}

pub fn buy(qty: f64, stop_loss: Option<f64>, take_profit: Option<f64>, comment: Option<&str>) {
    emit_signal_raw(ACTION_BUY, qty, stop_loss, take_profit, comment);
}

pub fn sell(qty: f64, stop_loss: Option<f64>, take_profit: Option<f64>, comment: Option<&str>) {
    emit_signal_raw(ACTION_SELL, qty, stop_loss, take_profit, comment);
}

pub fn close_position(comment: Option<&str>) {
    emit_signal_raw(ACTION_CLOSE, 0.0, None, None, comment);
}

pub fn update_bracket(stop_loss: Option<f64>, take_profit: Option<f64>) {
    emit_signal_raw(ACTION_UPDATE_BRACKET, 0.0, stop_loss, take_profit, None);
}

pub fn alert(message: &str) {
    unsafe {
        sys::emit_alert(message.as_ptr(), message.len() as i32);
    }
}

/// Streaming exponential moving average (seeded with the SMA of the first `period` inputs).
#[derive(Debug, Clone, Copy)]
pub struct EmaState {
    period: usize,
    count: usize,
    sum: f64,
    value: f64,
}

impl EmaState {
    pub const fn new(period: usize) -> Self {
        Self {
            period: if period == 0 { 1 } else { period },
            count: 0,
            sum: 0.0,
            value: f64::NAN,
        }
    }

    pub fn next(&mut self, input: f64) -> Option<f64> {
        if !input.is_finite() {
            return self.value();
        }
        if self.count < self.period {
            self.sum += input;
            self.count += 1;
            if self.count == self.period {
                self.value = self.sum / (self.period as f64);
                return Some(self.value);
            }
            return None;
        }
        let alpha = 2.0 / ((self.period as f64) + 1.0);
        self.value = (input - self.value) * alpha + self.value;
        Some(self.value)
    }

    pub fn value(&self) -> Option<f64> {
        if self.count >= self.period && self.value.is_finite() {
            Some(self.value)
        } else {
            None
        }
    }
}

/// Streaming Wilder ATR state.
#[derive(Debug, Clone, Copy)]
pub struct AtrState {
    period: usize,
    count: usize,
    prev_close: Option<f64>,
    sum_tr: f64,
    value: f64,
}

impl AtrState {
    pub const fn new(period: usize) -> Self {
        Self {
            period: if period == 0 { 1 } else { period },
            count: 0,
            prev_close: None,
            sum_tr: 0.0,
            value: f64::NAN,
        }
    }

    pub fn next(&mut self, high: f64, low: f64, close: f64) -> Option<f64> {
        if !high.is_finite() || !low.is_finite() || !close.is_finite() {
            return self.value();
        }
        let tr = match self.prev_close {
            Some(pc) => {
                let a = high - low;
                let b = (high - pc).abs();
                let c = (low - pc).abs();
                let m = if a > b { a } else { b };
                if m > c {
                    m
                } else {
                    c
                }
            }
            None => high - low,
        };
        self.prev_close = Some(close);

        if self.count < self.period {
            self.sum_tr += tr;
            self.count += 1;
            if self.count == self.period {
                self.value = self.sum_tr / (self.period as f64);
                return Some(self.value);
            }
            return None;
        }
        let p = self.period as f64;
        self.value = ((self.value * (p - 1.0)) + tr) / p;
        Some(self.value)
    }

    pub fn value(&self) -> Option<f64> {
        if self.count >= self.period && self.value.is_finite() {
            Some(self.value)
        } else {
            None
        }
    }
}

pub fn crossover(
    prev_a: Option<f64>,
    curr_a: Option<f64>,
    prev_b: Option<f64>,
    curr_b: Option<f64>,
) -> bool {
    match (prev_a, curr_a, prev_b, curr_b) {
        (Some(pa), Some(ca), Some(pb), Some(cb)) => pa <= pb && ca > cb,
        _ => false,
    }
}

pub fn crossunder(
    prev_a: Option<f64>,
    curr_a: Option<f64>,
    prev_b: Option<f64>,
    curr_b: Option<f64>,
) -> bool {
    match (prev_a, curr_a, prev_b, curr_b) {
        (Some(pa), Some(ca), Some(pb), Some(cb)) => pa >= pb && ca < cb,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ema_seeds_with_sma_and_updates_exponentially() {
        let mut ema = EmaState::new(3);
        assert_eq!(ema.next(10.0), None);
        assert_eq!(ema.next(20.0), None);
        let seed = ema.next(30.0).unwrap();
        assert!((seed - 20.0).abs() < 1e-12);
        let next = ema.next(40.0).unwrap();
        assert!((next - 30.0).abs() < 1e-12);
    }

    #[test]
    fn atr_computes_true_range_and_wilder_smoothing() {
        let mut atr = AtrState::new(2);
        assert_eq!(atr.next(12.0, 10.0, 11.0), None); // TR = 2
        let seed = atr.next(15.0, 12.0, 14.0).unwrap(); // TR = max(3, 4, 1) = 4 -> avg 3
        assert!((seed - 3.0).abs() < 1e-12);
        let next = atr.next(16.0, 13.0, 15.0).unwrap(); // TR = 3 -> (3*1 + 3)/2 = 3
        assert!((next - 3.0).abs() < 1e-12);
    }

    #[test]
    fn cross_helpers_detect_transitions() {
        assert!(crossover(Some(1.0), Some(3.0), Some(2.0), Some(2.0)));
        assert!(!crossover(Some(3.0), Some(4.0), Some(2.0), Some(2.0)));
        assert!(crossunder(Some(3.0), Some(1.0), Some(2.0), Some(2.0)));
        assert!(!crossunder(None, Some(1.0), Some(2.0), Some(2.0)));
    }
}
