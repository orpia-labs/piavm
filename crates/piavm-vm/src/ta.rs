//! Streaming stateful technical analysis operators keyed by `(call_ctx, ta_slot)`.

use std::collections::{HashMap, VecDeque};

use piavm_abi::Bar;
use piavm_ir::TaOp;

use crate::value::Value;

#[derive(Default)]
struct RollingWindow {
    buf: VecDeque<f64>,
    sum: f64,
}

impl RollingWindow {
    fn push(&mut self, val: f64, cap: usize) {
        if cap == 0 {
            return;
        }
        self.buf.push_back(val);
        self.sum += val;
        while self.buf.len() > cap {
            if let Some(old) = self.buf.pop_front() {
                self.sum -= old;
            }
        }
    }

    fn is_full(&self, cap: usize) -> bool {
        cap > 0 && self.buf.len() >= cap
    }

    fn mean(&self, cap: usize) -> Option<f64> {
        self.is_full(cap).then(|| self.sum / self.buf.len() as f64)
    }

    fn stdev(&self, cap: usize) -> Option<f64> {
        let mean = self.mean(cap)?;
        let var = self
            .buf
            .iter()
            .map(|v| {
                let d = v - mean;
                d * d
            })
            .sum::<f64>()
            / self.buf.len() as f64;
        Some(var.sqrt())
    }

    fn wma(&self, cap: usize) -> Option<f64> {
        if !self.is_full(cap) {
            return None;
        }
        let mut weighted = 0.0;
        let mut denom = 0.0;
        for (i, v) in self.buf.iter().enumerate() {
            let w = (i + 1) as f64;
            weighted += v * w;
            denom += w;
        }
        (denom > 0.0).then_some(weighted / denom)
    }

    fn max(&self, cap: usize) -> Option<f64> {
        self.is_full(cap)
            .then(|| self.buf.iter().copied().fold(f64::NEG_INFINITY, f64::max))
    }

    fn min(&self, cap: usize) -> Option<f64> {
        self.is_full(cap)
            .then(|| self.buf.iter().copied().fold(f64::INFINITY, f64::min))
    }
}

#[derive(Default)]
struct EmaState {
    val: Option<f64>,
    seed_sum: f64,
    seed_count: usize,
}

impl EmaState {
    fn step(&mut self, x: f64, len: usize) -> Option<f64> {
        if len == 0 {
            return None;
        }
        let alpha = 2.0 / (len as f64 + 1.0);
        if let Some(prev) = self.val {
            let next = alpha * x + (1.0 - alpha) * prev;
            self.val = Some(next);
            Some(next)
        } else {
            self.seed_sum += x;
            self.seed_count += 1;
            if self.seed_count >= len {
                let seed = self.seed_sum / self.seed_count as f64;
                self.val = Some(seed);
                Some(seed)
            } else {
                None
            }
        }
    }
}

#[derive(Default)]
struct RmaState {
    val: Option<f64>,
    seed_sum: f64,
    seed_count: usize,
}

impl RmaState {
    fn step(&mut self, x: f64, len: usize) -> Option<f64> {
        if len == 0 {
            return None;
        }
        if let Some(prev) = self.val {
            let next = (prev * (len as f64 - 1.0) + x) / len as f64;
            self.val = Some(next);
            Some(next)
        } else {
            self.seed_sum += x;
            self.seed_count += 1;
            if self.seed_count >= len {
                let seed = self.seed_sum / self.seed_count as f64;
                self.val = Some(seed);
                Some(seed)
            } else {
                None
            }
        }
    }
}

#[derive(Default)]
struct RsiState {
    prev_price: Option<f64>,
    avg_gain: RmaState,
    avg_loss: RmaState,
}

impl RsiState {
    fn step(&mut self, price: f64, len: usize) -> Option<f64> {
        let Some(prev) = self.prev_price else {
            self.prev_price = Some(price);
            return None;
        };
        self.prev_price = Some(price);
        let diff = price - prev;
        let gain = diff.max(0.0);
        let loss = (-diff).max(0.0);
        let ag = self.avg_gain.step(gain, len);
        let al = self.avg_loss.step(loss, len);
        match (ag, al) {
            (Some(g), Some(l)) => {
                if l == 0.0 {
                    Some(if g == 0.0 { 50.0 } else { 100.0 })
                } else {
                    let rs = g / l;
                    Some(100.0 - 100.0 / (1.0 + rs))
                }
            }
            _ => None,
        }
    }
}

#[derive(Default)]
struct MacdState {
    fast: EmaState,
    slow: EmaState,
    signal: EmaState,
}

impl MacdState {
    fn step(&mut self, price: f64, fast_len: usize, slow_len: usize, sig_len: usize) -> (Option<f64>, Option<f64>, Option<f64>) {
        let f = self.fast.step(price, fast_len);
        let s = self.slow.step(price, slow_len);
        let macd = match (f, s) {
            (Some(fv), Some(sv)) => Some(fv - sv),
            _ => None,
        };
        let sig = if sig_len > 0 {
            macd.and_then(|m| self.signal.step(m, sig_len))
        } else {
            None
        };
        let hist = match (macd, sig) {
            (Some(m), Some(sg)) => Some(m - sg),
            _ => None,
        };
        (macd, sig, hist)
    }
}

#[derive(Default)]
struct CrossState {
    prev: Option<(f64, f64)>,
}

impl CrossState {
    fn step(&mut self, a: f64, b: f64, over: bool) -> bool {
        let crossed = if let Some((pa, pb)) = self.prev {
            if over {
                pa <= pb && a > b
            } else {
                pa >= pb && a < b
            }
        } else {
            false
        };
        self.prev = Some((a, b));
        crossed
    }
}

#[derive(Default)]
struct TaSlotState {
    window: RollingWindow,
    ema: EmaState,
    rma: RmaState,
    rsi: RsiState,
    macd: MacdState,
    cross: CrossState,
    cum_pv: f64,
    cum_vol: f64,
    cum_sum: f64,
    history: VecDeque<f64>,
}

#[derive(Default)]
pub struct TaBank {
    slots: HashMap<(u64, u16), TaSlotState>,
}

fn as_len(v: Option<&Value>) -> usize {
    v.and_then(Value::as_num)
        .map(|n| n.round().max(1.0) as usize)
        .unwrap_or(1)
}

fn true_range(bar: &Bar, prev_close: Option<f64>) -> f64 {
    let hl = bar.high - bar.low;
    match prev_close {
        Some(pc) => hl.max((bar.high - pc).abs()).max((bar.low - pc).abs()),
        None => hl,
    }
}

impl TaBank {
    pub fn eval(
        &mut self,
        op: TaOp,
        ctx_key: u64,
        slot: u16,
        args: &[Value],
        bar: &Bar,
        prev_close: Option<f64>,
    ) -> Value {
        let state = self.slots.entry((ctx_key, slot)).or_default();
        match op {
            TaOp::Sma => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let len = as_len(args.get(1));
                state.window.push(src, len);
                state.window.mean(len).map_or(Value::Na, Value::from_f64)
            }
            TaOp::Ema => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let len = as_len(args.get(1));
                state.ema.step(src, len).map_or(Value::Na, Value::from_f64)
            }
            TaOp::Rma => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let len = as_len(args.get(1));
                state.rma.step(src, len).map_or(Value::Na, Value::from_f64)
            }
            TaOp::Wma => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let len = as_len(args.get(1));
                state.window.push(src, len);
                state.window.wma(len).map_or(Value::Na, Value::from_f64)
            }
            TaOp::Vwap => {
                let price = args
                    .first()
                    .and_then(Value::as_num)
                    .unwrap_or((bar.high + bar.low + bar.close) / 3.0);
                let vol = bar.volume.max(0.0);
                state.cum_pv += price * vol;
                state.cum_vol += vol;
                if state.cum_vol > 0.0 {
                    Value::from_f64(state.cum_pv / state.cum_vol)
                } else {
                    Value::Na
                }
            }
            TaOp::Rsi => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let len = as_len(args.get(1));
                state.rsi.step(src, len).map_or(Value::Na, Value::from_f64)
            }
            TaOp::Macd => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let (m, _, _) =
                    state
                        .macd
                        .step(src, as_len(args.get(1)), as_len(args.get(2)), 0);
                m.map_or(Value::Na, Value::from_f64)
            }
            TaOp::MacdSignal => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let (_, sig, _) = state.macd.step(
                    src,
                    as_len(args.get(1)),
                    as_len(args.get(2)),
                    as_len(args.get(3)),
                );
                sig.map_or(Value::Na, Value::from_f64)
            }
            TaOp::MacdHist => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let (_, _, hist) = state.macd.step(
                    src,
                    as_len(args.get(1)),
                    as_len(args.get(2)),
                    as_len(args.get(3)),
                );
                hist.map_or(Value::Na, Value::from_f64)
            }
            TaOp::Tr => Value::from_f64(true_range(bar, prev_close)),
            TaOp::Cum => {
                if let Some(src) = args.first().and_then(Value::as_num) {
                    state.cum_sum += src;
                }
                Value::from_f64(state.cum_sum)
            }
            TaOp::Atr => {
                let len = as_len(args.first());
                let tr = true_range(bar, prev_close);
                state.rma.step(tr, len).map_or(Value::Na, Value::from_f64)
            }
            TaOp::Stdev => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let len = as_len(args.get(1));
                state.window.push(src, len);
                state.window.stdev(len).map_or(Value::Na, Value::from_f64)
            }
            TaOp::BbUpper | TaOp::BbLower => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let len = as_len(args.get(1));
                let Some(mult) = args.get(2).and_then(Value::as_num) else {
                    return Value::Na;
                };
                state.window.push(src, len);
                match (state.window.mean(len), state.window.stdev(len)) {
                    (Some(m), Some(sd)) => {
                        let v = if op == TaOp::BbUpper {
                            m + mult * sd
                        } else {
                            m - mult * sd
                        };
                        Value::from_f64(v)
                    }
                    _ => Value::Na,
                }
            }
            TaOp::Highest => {
                let (src, len) = if args.len() == 1 {
                    (bar.high, as_len(args.first()))
                } else {
                    let Some(s) = args.first().and_then(Value::as_num) else {
                        return Value::Na;
                    };
                    (s, as_len(args.get(1)))
                };
                state.window.push(src, len);
                state.window.max(len).map_or(Value::Na, Value::from_f64)
            }
            TaOp::Lowest => {
                let (src, len) = if args.len() == 1 {
                    (bar.low, as_len(args.first()))
                } else {
                    let Some(s) = args.first().and_then(Value::as_num) else {
                        return Value::Na;
                    };
                    (s, as_len(args.get(1)))
                };
                state.window.push(src, len);
                state.window.min(len).map_or(Value::Na, Value::from_f64)
            }
            TaOp::Change | TaOp::Roc => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Na;
                };
                let len = if args.len() >= 2 {
                    as_len(args.get(1))
                } else {
                    1
                };
                state.history.push_back(src);
                while state.history.len() > len + 1 {
                    state.history.pop_front();
                }
                if state.history.len() <= len {
                    return Value::Na;
                }
                let prev = state.history[0];
                if op == TaOp::Change {
                    Value::from_f64(src - prev)
                } else if prev != 0.0 {
                    Value::from_f64((src - prev) / prev * 100.0)
                } else {
                    Value::Na
                }
            }
            TaOp::Crossover | TaOp::Crossunder => {
                let (Some(a), Some(b)) = (
                    args.first().and_then(Value::as_num),
                    args.get(1).and_then(Value::as_num),
                ) else {
                    state.cross.prev = None;
                    return Value::Bool(false);
                };
                Value::Bool(state.cross.step(a, b, op == TaOp::Crossover))
            }
            TaOp::Rising | TaOp::Falling => {
                let Some(src) = args.first().and_then(Value::as_num) else {
                    return Value::Bool(false);
                };
                let len = if args.len() >= 2 {
                    as_len(args.get(1))
                } else {
                    1
                };
                state.history.push_back(src);
                while state.history.len() > len + 1 {
                    state.history.pop_front();
                }
                if state.history.len() <= len {
                    return Value::Bool(false);
                }
                let ok = state
                    .history
                    .iter()
                    .copied()
                    .collect::<Vec<_>>()
                    .windows(2)
                    .all(|w| {
                        if op == TaOp::Rising {
                            w[1] > w[0]
                        } else {
                            w[1] < w[0]
                        }
                    });
                Value::Bool(ok)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_bar(i: i64, close: f64) -> Bar {
        Bar {
            timestamp: i,
            open: close,
            high: close + 1.0,
            low: close - 1.0,
            close,
            volume: 100.0,
        }
    }

    #[test]
    fn sma_ema_rsi_and_crossover_math() {
        let mut bank = TaBank::default();
        let vals = [10.0, 12.0, 14.0, 16.0, 18.0];
        let mut last_sma = Value::Na;
        let mut last_rsi = Value::Na;
        for (i, &v) in vals.iter().enumerate() {
            let b = mk_bar(i as i64, v);
            let prev = (i > 0).then(|| vals[i - 1]);
            last_sma = bank.eval(TaOp::Sma, 0, 0, &[Value::Num(v), Value::Num(3.0)], &b, prev);
            last_rsi = bank.eval(TaOp::Rsi, 0, 1, &[Value::Num(v), Value::Num(3.0)], &b, prev);
        }
        assert!(last_sma.approx_eq(&Value::Num(16.0)));
        assert!(last_rsi.approx_eq(&Value::Num(100.0)));

        let b0 = mk_bar(0, 1.0);
        assert_eq!(
            bank.eval(TaOp::Crossover, 0, 2, &[Value::Num(1.0), Value::Num(2.0)], &b0, None),
            Value::Bool(false)
        );
        assert_eq!(
            bank.eval(TaOp::Crossover, 0, 2, &[Value::Num(3.0), Value::Num(2.0)], &b0, None),
            Value::Bool(true)
        );
        assert_eq!(
            bank.eval(TaOp::Crossunder, 0, 3, &[Value::Num(3.0), Value::Num(2.0)], &b0, None),
            Value::Bool(false)
        );
        assert_eq!(
            bank.eval(TaOp::Crossunder, 0, 3, &[Value::Num(1.0), Value::Num(2.0)], &b0, None),
            Value::Bool(true)
        );
    }
}
