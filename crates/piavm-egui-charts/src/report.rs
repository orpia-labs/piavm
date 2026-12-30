//! Adapter converting PiaVM backtest results into `egui_charts::model::StrategyReport`.

use chrono::{DateTime, Utc};
use egui_charts::model::{OrderSide, StrategyExit, StrategyReport, StrategyTrade, Timeframe};
use piavm_abi::{ExecutionResult, SignalAction};

use crate::convert::timestamp_to_utc;

/// Converts a PiaVM [`ExecutionResult`] backtest into an `egui-charts` [`StrategyReport`].
///
/// Enforces strictly increasing timestamps on `report.equity` so `StrategyReport::performance()`
/// never invalidates the equity curve due to duplicate or unsorted bars.
pub fn to_egui_strategy_report(
    result: &ExecutionResult,
    name: &str,
    symbol: &str,
    timeframe: Timeframe,
    bars: &[egui_charts::model::Bar],
) -> Option<StrategyReport> {
    let bt = result.backtest.as_ref()?;
    let report_name = if name.trim().is_empty() {
        if result.title.trim().is_empty() {
            "PiaVM Strategy"
        } else {
            result.title.as_str()
        }
    } else {
        name.trim()
    };

    let mut report = StrategyReport::new(report_name, symbol, timeframe, bt.initial_capital);

    for trade in &bt.trades {
        let side = match trade.side {
            SignalAction::Buy => OrderSide::Buy,
            SignalAction::Sell => OrderSide::Sell,
            SignalAction::Close | SignalAction::UpdateBracket => continue,
        };
        let mut entry = StrategyTrade::new(
            side,
            trade.qty,
            timestamp_to_utc(trade.entry_time),
            trade.entry_price,
        );
        entry.fees = trade.commission;
        entry.label = trade.exit_reason.clone();
        entry.exit = Some(StrategyExit::new(
            timestamp_to_utc(trade.exit_time),
            trade.exit_price,
            trade.pnl,
        ));
        report.trades.push(entry);
    }

    let mut last_time: Option<DateTime<Utc>> = None;
    for (bar, &equity) in bars.iter().zip(bt.equity_curve.iter()) {
        if !equity.is_finite() {
            continue;
        }
        if last_time.is_some_and(|prev| bar.time <= prev) {
            continue;
        }
        last_time = Some(bar.time);
        report.equity.push((bar.time, equity));
    }

    report.properties.push((
        "Bars processed".to_string(),
        result.metrics.bars_processed.to_string(),
    ));
    report.properties.push((
        "Total instructions".to_string(),
        result.metrics.total_instructions.to_string(),
    ));
    report.properties.push((
        "Commission paid".to_string(),
        format!("{:.4}", bt.commission_paid),
    ));

    Some(report)
}
