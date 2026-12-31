//! First-class `userFRM/egui-charts` adapter for PiaVM.
//!
//! By default this crate builds headlessly with `default-features = false` on `egui-charts`,
//! exposing [`PiaScriptIndicator`], [`PiaSignalSource`], and conversion utilities for bars,
//! signals, markers, price lines, and [`egui_charts::model::StrategyReport`]. Enable the `widget`
//! feature for direct [`attach_script_to_chart`] and [`apply_execution_to_chart`] helpers.

pub mod convert;
pub mod indicator;
pub mod report;
pub mod signals;
#[cfg(feature = "widget")]
pub mod widget;

pub use convert::{
    from_piavm_bar, from_piavm_bars, parse_color, timestamp_to_utc, to_piavm_bar, to_piavm_bars,
};
pub use indicator::PiaScriptIndicator;
pub use report::to_egui_strategy_report;
pub use signals::{
    to_egui_markers, to_egui_price_lines, to_egui_signals, PiaSignalSource, PIAVM_DRAWING_GROUP,
};
#[cfg(feature = "widget")]
pub use widget::{
    apply_drawings_to_chart, apply_execution_to_chart, attach_script_to_chart, PiaChartAttachment,
};

#[cfg(test)]
mod tests {
    use super::*;
    use egui_charts::model::Timeframe;
    use egui_charts::services::{EventsReader, SignalEvent, Signals};
    use egui_charts::studies::Indicator;
    use piavm_abi::{Bar, SourceLanguage};

    const EMA_PIA: &str = include_str!("../../../examples/ema_cross.pia");
    const RSI_PINE: &str = include_str!("../../../examples/rsi_reversion.pine");
    const SAMPLE_BARS: &str = include_str!("../../../examples/sample_bars.json");

    fn load_sample_bars() -> Vec<egui_charts::model::Bar> {
        let pia_bars: Vec<Bar> = serde_json::from_str(SAMPLE_BARS).unwrap();
        from_piavm_bars(&pia_bars)
    }

    #[test]
    fn ema_cross_overlay_indicator_signals_and_report() {
        let bars = load_sample_bars();
        let sink = std::sync::Arc::new(PiaSignalSource::new());
        let (reader, events) = EventsReader::<SignalEvent>::new();
        sink.subscribe("SAMPLE", Timeframe::Hour1, events);

        let mut indicator = PiaScriptIndicator::from_source(EMA_PIA, SourceLanguage::Pia)
            .unwrap()
            .with_signal_sink(std::sync::Arc::clone(&sink), "EMA Cross");
        indicator.calculate(&bars);

        assert!(indicator.is_overlay());
        assert_eq!(indicator.line_count(), 2);
        assert_eq!(indicator.line_names().len(), 2);
        assert!(indicator.values().value(0, bars.len() - 1).is_some());
        assert!(indicator.values().value(1, bars.len() - 1).is_some());

        let alert_count = (0..bars.len())
            .filter(|&i| indicator.alert_condition(0, i) == Some(true))
            .count();
        assert!(alert_count > 0);

        let pushed = reader.take();
        assert!(pushed.iter().any(|ev| matches!(ev, SignalEvent::Upsert(_))));
        assert!(!sink.snapshot().is_empty());

        let report = indicator
            .strategy_report("SAMPLE", Timeframe::Hour1)
            .expect("backtest report");
        let perf = report.performance();
        assert_eq!(perf.all.closed_trades, 4);
        assert!(!report.equity.is_empty());
        assert!(!report.signals().is_empty());
    }

    #[test]
    fn rsi_reversion_subpane_levels_and_report() {
        let bars = load_sample_bars();
        let mut indicator =
            PiaScriptIndicator::from_source(RSI_PINE, SourceLanguage::Pine).unwrap();
        indicator.calculate(&bars);

        assert!(!indicator.is_overlay());
        assert_eq!(indicator.line_count(), 1);
        assert_eq!(indicator.line_names().len(), 1);

        let pane = indicator.pane();
        assert_eq!(pane.levels.len(), 2);
        assert!((pane.levels[0].0 - 35.0).abs() < 1e-9);
        assert_eq!(pane.levels[0].2, "Oversold");
        assert!((pane.levels[1].0 - 65.0).abs() < 1e-9);
        assert_eq!(pane.levels[1].2, "Overbought");

        assert!(!indicator.signals("RSI").is_empty());
        assert!(!indicator.markers().is_empty());
        assert_eq!(indicator.price_lines().len(), 2);

        let report = indicator
            .strategy_report("SAMPLE", Timeframe::Hour1)
            .expect("backtest report");
        assert_eq!(report.performance().all.closed_trades, 4);
    }

    #[cfg(feature = "widget")]
    #[test]
    fn attaches_script_to_real_egui_chart_widget() {
        use egui_charts::{model::BarData, Chart};

        let bars = load_sample_bars();
        let mut chart = Chart::new(BarData::from_bars(bars));
        let attachment = attach_script_to_chart(
            &mut chart,
            RSI_PINE,
            SourceLanguage::Pine,
            "SAMPLE",
            Timeframe::Hour1,
        )
        .expect("attach pine script");

        assert!(!attachment.signal_source.snapshot().is_empty());
        let report = attachment.report.expect("strategy report");
        assert_eq!(report.performance().all.closed_trades, 4);
        assert!(chart
            .indicators()
            .any(|(id, _)| id == attachment.series_id));
    }
}
