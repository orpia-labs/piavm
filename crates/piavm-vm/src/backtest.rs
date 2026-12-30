//! Deterministic bar-by-bar broker simulator with conservative SL/TP ordering and institutional metrics.

use piavm_abi::{BacktestConfig, BacktestReport, Bar, Signal, SignalAction, Trade};

#[derive(Debug, Clone)]
struct Position {
    side: SignalAction, // Buy or Sell
    qty: f64,
    entry_time: i64,
    entry_price: f64,
    entry_commission: f64,
    stop_loss: Option<f64>,
    take_profit: Option<f64>,
}

fn apply_slippage(price: f64, is_buy: bool, slippage_bps: f64) -> f64 {
    let slip = slippage_bps.max(0.0) / 10_000.0;
    if is_buy {
        price * (1.0 + slip)
    } else {
        price * (1.0 - slip)
    }
}

fn calc_pnl(side: SignalAction, entry: f64, exit: f64, qty: f64) -> f64 {
    match side {
        SignalAction::Buy => (exit - entry) * qty,
        SignalAction::Sell => (entry - exit) * qty,
        _ => 0.0,
    }
}

/// Simulates signals over OHLCV bars deterministically.
pub fn simulate_backtest(bars: &[Bar], signals: &[Signal], cfg: &BacktestConfig) -> BacktestReport {
    let initial_capital = if cfg.initial_capital.is_finite() && cfg.initial_capital > 0.0 {
        cfg.initial_capital
    } else {
        10_000.0
    };
    let fee_rate = cfg.commission_bps.max(0.0) / 10_000.0;

    let mut cash = initial_capital;
    let mut commission_paid = 0.0;
    let mut pos: Option<Position> = None;
    let mut pending_signal: Option<Signal> = None;
    let mut trades: Vec<Trade> = Vec::new();
    let mut equity_curve: Vec<f64> = Vec::with_capacity(bars.len());
    let mut returns: Vec<f64> = Vec::new();

    let mut sig_cursor = 0usize;

    let close_position = |pos: &mut Option<Position>,
                          cash: &mut f64,
                          commission_paid: &mut f64,
                          trades: &mut Vec<Trade>,
                          returns: &mut Vec<f64>,
                          exit_time: i64,
                          raw_exit_price: f64,
                          reason: Option<String>| {
        let Some(p) = pos.take() else { return };
        let exit_is_buy = p.side == SignalAction::Sell;
        let exit_price = apply_slippage(raw_exit_price, exit_is_buy, cfg.slippage_bps);
        let exit_comm = exit_price * p.qty * fee_rate;
        let gross = calc_pnl(p.side, p.entry_price, exit_price, p.qty);
        let total_comm = p.entry_commission + exit_comm;
        let net_pnl = gross - total_comm;
        let notional = (p.entry_price * p.qty).max(1e-9);
        let pnl_pct = net_pnl / notional * 100.0;

        *cash += gross - exit_comm;
        *commission_paid += exit_comm;
        returns.push(net_pnl / initial_capital);
        trades.push(Trade {
            entry_time: p.entry_time,
            exit_time,
            side: p.side,
            qty: p.qty,
            entry_price: p.entry_price,
            exit_price,
            pnl: net_pnl,
            pnl_percent: pnl_pct,
            commission: total_comm,
            exit_reason: reason,
        });
    };

    let apply_signal = |sig: &Signal,
                        fill_time: i64,
                        fill_price: f64,
                        pos: &mut Option<Position>,
                        cash: &mut f64,
                        commission_paid: &mut f64,
                        trades: &mut Vec<Trade>,
                        returns: &mut Vec<f64>| {
        match sig.action {
            SignalAction::UpdateBracket => {
                if let Some(p) = pos.as_mut() {
                    if sig.stop_loss.is_some() {
                        p.stop_loss = sig.stop_loss;
                    }
                    if sig.take_profit.is_some() {
                        p.take_profit = sig.take_profit;
                    }
                }
            }
            SignalAction::Close => {
                close_position(
                    pos,
                    cash,
                    commission_paid,
                    trades,
                    returns,
                    fill_time,
                    fill_price,
                    sig.comment.clone().or_else(|| Some("Signal Close".into())),
                );
            }
            SignalAction::Buy | SignalAction::Sell => {
                if sig.action == SignalAction::Sell && !cfg.allow_short {
                    if pos.as_ref().is_some_and(|p| p.side == SignalAction::Buy) {
                        close_position(
                            pos,
                            cash,
                            commission_paid,
                            trades,
                            returns,
                            fill_time,
                            fill_price,
                            Some("Long Closed".into()),
                        );
                    }
                    return;
                }
                if pos.as_ref().is_some_and(|p| p.side != sig.action) {
                    close_position(
                        pos,
                        cash,
                        commission_paid,
                        trades,
                        returns,
                        fill_time,
                        fill_price,
                        Some("Reversed".into()),
                    );
                }
                if pos.is_none() {
                    let qty = if sig.qty.is_finite() && sig.qty > 0.0 {
                        sig.qty
                    } else {
                        1.0
                    };
                    let entry_price =
                        apply_slippage(fill_price, sig.action == SignalAction::Buy, cfg.slippage_bps);
                    let entry_comm = entry_price * qty * fee_rate;
                    *cash -= entry_comm;
                    *commission_paid += entry_comm;
                    *pos = Some(Position {
                        side: sig.action,
                        qty,
                        entry_time: fill_time,
                        entry_price,
                        entry_commission: entry_comm,
                        stop_loss: sig.stop_loss,
                        take_profit: sig.take_profit,
                    });
                }
            }
        }
    };

    for (bar_idx, bar) in bars.iter().enumerate() {
        // 1. Fill queued next-bar-open order if enabled.
        if let Some(pending) = pending_signal.take() {
            apply_signal(
                &pending,
                bar.timestamp,
                bar.open,
                &mut pos,
                &mut cash,
                &mut commission_paid,
                &mut trades,
                &mut returns,
            );
        }

        // 2. Conservative intrabar SL/TP check (stop loss wins if both hit inside the same bar).
        if let Some(p) = pos.clone() {
            let sl_hit = p.stop_loss.is_some_and(|sl| match p.side {
                SignalAction::Buy => bar.low <= sl,
                SignalAction::Sell => bar.high >= sl,
                _ => false,
            });
            let tp_hit = p.take_profit.is_some_and(|tp| match p.side {
                SignalAction::Buy => bar.high >= tp,
                SignalAction::Sell => bar.low <= tp,
                _ => false,
            });
            if sl_hit {
                close_position(
                    &mut pos,
                    &mut cash,
                    &mut commission_paid,
                    &mut trades,
                    &mut returns,
                    bar.timestamp,
                    p.stop_loss.unwrap_or(bar.close),
                    Some("Stop Loss Hit".into()),
                );
            } else if tp_hit {
                close_position(
                    &mut pos,
                    &mut cash,
                    &mut commission_paid,
                    &mut trades,
                    &mut returns,
                    bar.timestamp,
                    p.take_profit.unwrap_or(bar.close),
                    Some("Take Profit Hit".into()),
                );
            }
        }

        // 3. Process signals emitted on this bar.
        while sig_cursor < signals.len() && signals[sig_cursor].index == bar_idx {
            let sig = &signals[sig_cursor];
            if cfg.fill_on_next_open && sig.action != SignalAction::UpdateBracket {
                pending_signal = Some(sig.clone());
            } else {
                apply_signal(
                    sig,
                    bar.timestamp,
                    bar.close,
                    &mut pos,
                    &mut cash,
                    &mut commission_paid,
                    &mut trades,
                    &mut returns,
                );
            }
            sig_cursor += 1;
        }

        let unrealized = pos
            .as_ref()
            .map_or(0.0, |p| calc_pnl(p.side, p.entry_price, bar.close, p.qty));
        equity_curve.push(cash + unrealized);
    }

    // Close open position at the final bar for honest mark-to-market reporting.
    if let (Some(_), Some(last)) = (&pos, bars.last()) {
        close_position(
            &mut pos,
            &mut cash,
            &mut commission_paid,
            &mut trades,
            &mut returns,
            last.timestamp,
            last.close,
            Some("End of Data".into()),
        );
        if let Some(eq) = equity_curve.last_mut() {
            *eq = cash;
        }
    }

    let final_equity = equity_curve.last().copied().unwrap_or(initial_capital);
    let net_profit = final_equity - initial_capital;
    let net_profit_percent = net_profit / initial_capital * 100.0;

    let mut peak = initial_capital;
    let mut max_dd = 0.0_f64;
    let mut max_dd_pct = 0.0_f64;
    for &eq in &equity_curve {
        if eq > peak {
            peak = eq;
        }
        let dd = (peak - eq).max(0.0);
        if dd > max_dd {
            max_dd = dd;
        }
        if peak > 0.0 {
            let pct = dd / peak * 100.0;
            if pct > max_dd_pct {
                max_dd_pct = pct;
            }
        }
    }

    let total_trades = trades.len();
    let mut win_trades = 0usize;
    let mut loss_trades = 0usize;
    let mut gross_profit = 0.0_f64;
    let mut gross_loss = 0.0_f64;
    let mut cur_w = 0usize;
    let mut cur_l = 0usize;
    let mut max_w = 0usize;
    let mut max_l = 0usize;
    for t in &trades {
        if t.pnl > 0.0 {
            win_trades += 1;
            gross_profit += t.pnl;
            cur_w += 1;
            cur_l = 0;
            max_w = max_w.max(cur_w);
        } else if t.pnl < 0.0 {
            loss_trades += 1;
            gross_loss += t.pnl.abs();
            cur_l += 1;
            cur_w = 0;
            max_l = max_l.max(cur_l);
        } else {
            cur_w = 0;
            cur_l = 0;
        }
    }

    let win_rate = if total_trades > 0 {
        win_trades as f64 / total_trades as f64 * 100.0
    } else {
        0.0
    };
    let profit_factor = if gross_loss > 0.0 {
        gross_profit / gross_loss
    } else if gross_profit > 0.0 {
        99.99
    } else {
        0.0
    };
    let avg_win = if win_trades > 0 {
        gross_profit / win_trades as f64
    } else {
        0.0
    };
    let avg_loss = if loss_trades > 0 {
        gross_loss / loss_trades as f64
    } else {
        0.0
    };
    let expectancy = if total_trades > 0 {
        let wr = win_trades as f64 / total_trades as f64;
        let lr = loss_trades as f64 / total_trades as f64;
        wr * avg_win - lr * avg_loss
    } else {
        0.0
    };

    let (sharpe_ratio, sortino_ratio) = if returns.len() >= 2 {
        let n = returns.len() as f64;
        let mean = returns.iter().sum::<f64>() / n;
        let var = returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0);
        let std = var.sqrt();
        let sharpe = if std > 1e-12 {
            mean / std * n.sqrt()
        } else {
            0.0
        };
        let down_var = returns
            .iter()
            .filter(|&&r| r < 0.0)
            .map(|r| r * r)
            .sum::<f64>()
            / n;
        let down_std = down_var.sqrt();
        let sortino = if down_std > 1e-12 {
            mean / down_std * n.sqrt()
        } else if mean > 0.0 {
            99.99
        } else {
            0.0
        };
        (sharpe, sortino)
    } else {
        (0.0, 0.0)
    };

    BacktestReport {
        initial_capital,
        final_equity,
        net_profit,
        net_profit_percent,
        total_trades,
        win_trades,
        loss_trades,
        win_rate,
        profit_factor,
        max_drawdown: max_dd,
        max_drawdown_percent: max_dd_pct,
        sharpe_ratio,
        sortino_ratio,
        expectancy,
        avg_win,
        avg_loss,
        max_consecutive_wins: max_w,
        max_consecutive_losses: max_l,
        commission_paid,
        trades,
        equity_curve,
    }
}
