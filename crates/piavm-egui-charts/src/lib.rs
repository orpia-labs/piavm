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
    from_piavm_bar, from_piavm_bars, parse_color, parse_rgba_unmultiplied, timestamp_to_utc,
    to_piavm_bar, to_piavm_bars,
};
pub use indicator::PiaScriptIndicator;
pub use report::to_egui_strategy_report;
pub use signals::{
    to_egui_markers, to_egui_price_lines, to_egui_signals, PiaSignalSource, PIAVM_DRAWING_GROUP,
};
#[cfg(feature = "widget")]
pub use widget::{
    apply_drawings_to_chart, apply_execution_to_chart, attach_script_to_chart,
    resolve_drawing_tool, PiaChartAttachment,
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

    #[test]
    fn parse_rgba_unmultiplied_preserves_translucent_bytes() {
        assert_eq!(parse_rgba_unmultiplied("#3179f533"), [0x31, 0x79, 0xf5, 0x33]);
        assert_eq!(parse_rgba_unmultiplied("#00ff684d"), [0x00, 0xff, 0x68, 0x4d]);
        assert_eq!(parse_rgba_unmultiplied("#089981"), [0x08, 0x99, 0x81, 0xff]);
        assert_eq!(parse_rgba_unmultiplied("transparent"), [0, 0, 0, 0]);
        assert_eq!(parse_rgba_unmultiplied("#f0a"), [0xff, 0x00, 0xaa, 0xff]);
    }

    #[cfg(feature = "widget")]
    #[test]
    fn borderless_translucent_box_and_all_orca_drawings_attach_cleanly() {
        use egui_charts::{config::DrawingToolType, model::BarData, Chart};
        use piavm_abi::{BacktestConfig, ExecutionLimits};

        let pia_bars: Vec<Bar> = serde_json::from_str(SAMPLE_BARS).unwrap();
        let bars = from_piavm_bars(&pia_bars);
        let mut chart = Chart::new(BarData::from_bars(bars));

        // 1. Borderless translucent Pine box with extend.right
        let pine = r#"//@version=5
indicator("Box Test", overlay=true)
if barstate.islast
    box.new(chart.point.new(time[5], na, high), chart.point.new(time, na, low), xloc=xloc.bar_time, bgcolor=color.new(#3179f5, 80), border_color=na, extend=extend.right)
"#;
        let pine_bc = piavm_pine::compile(pine).expect("compile pine box test");
        let pine_res = piavm_vm::run_bars(
            &pine_bc,
            &pia_bars,
            &ExecutionLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(pine_res.success, "pine failed: {:?}", pine_res.diagnostics);
        assert_eq!(pine_res.boxes.len(), 1);
        let added = apply_drawings_to_chart(&mut chart, &pine_res);
        assert_eq!(added, 1);
        let d = &chart.drawings().drawings[0];
        assert_eq!(d.tool_type, DrawingToolType::Rect);
        assert_eq!(d.fill_color, Some([0x31, 0x79, 0xf5, 0x33]));
        assert_eq!(d.color, [0, 0, 0, 0]);
        assert!(d.stroke_width > 0.0);
        assert!(d.extend_right);

        // 2. Native PiaScript invoking diverse ORCA chart drawing tools
        let dsl = r##"
if barstate.islast:
    draw.zone(pt(time[8], high[2]), pt(time, low[2]), fill=color.new("#3179f5", 76), extend=extend.right, text="OB")
    draw.fib(pt(time[12], low[5]), pt(time, high[1]), color=color.blue)
    draw.avwap(pt(time[10], close[10]), color=color.orange)
    draw.channel(pt(time[12], low[6]), pt(time[4], high[2]), pt(time[8], high[1]), color=color.green)
    draw.long_pos(pt(time[6], close[6]), pt(time, close[6] + 6.0), pt(time, close[6] - 3.0))
    draw.table(pt(time, high), "Metric\tValue\nBias\tBullish", text_color=color.white)
    draw.callout(pt(time[3], high[3]), pt(time, high[3] + 2.0), "Breakout")
    draw.price_label(pt(time, high), color=color.red)
    orca.draw("fixed_range_volume_profile", [pt(time[15], low[5]), pt(time, high[1])], color=color.aqua)
"##;
        let dsl_bc = piavm_dsl::compile(dsl).expect("compile dsl tools");
        let dsl_res = piavm_vm::run_bars(
            &dsl_bc,
            &pia_bars,
            &ExecutionLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(dsl_res.success, "dsl failed: {:?}", dsl_res.diagnostics);
        assert_eq!(dsl_res.drawings.len(), 9);
        let attached = apply_drawings_to_chart(&mut chart, &dsl_res);
        assert_eq!(attached, 9, "expected all 9 ORCA drawings attached");
        let tools: Vec<_> = chart.drawings().drawings.iter().map(|d| d.tool_type).collect();
        assert!(tools.contains(&DrawingToolType::Rect));
        assert!(tools.contains(&DrawingToolType::FibonacciRetracement));
        assert!(tools.contains(&DrawingToolType::AnchoredVWAP));
        assert!(tools.contains(&DrawingToolType::ParallelChannel));
        assert!(tools.contains(&DrawingToolType::LongPos));
        assert!(tools.contains(&DrawingToolType::Table));
        assert!(tools.contains(&DrawingToolType::Callout));
        assert!(tools.contains(&DrawingToolType::PriceLabel));
        assert!(tools.contains(&DrawingToolType::FixedRangeVolumeProfile));
    }
}
