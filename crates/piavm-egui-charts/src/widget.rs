//! Direct `egui_charts::Chart` attachment helpers (requires the `widget` feature).

use std::sync::Arc;

use egui_charts::model::{StrategyReport, Timeframe};
use egui_charts::studies::Indicator;
use egui_charts::widget::SeriesId;
use egui_charts::Chart;
use piavm_abi::{Diagnostic, ExecutionResult, SourceLanguage};

use crate::indicator::PiaScriptIndicator;
use crate::signals::{to_egui_markers, to_egui_price_lines, PiaSignalSource};

/// Handles returned after attaching a PiaVM script to an `egui_charts::Chart`.
pub struct PiaChartAttachment {
    pub series_id: SeriesId,
    pub signal_source: Arc<PiaSignalSource>,
    pub report: Option<StrategyReport>,
}

/// Compiles `source`, runs it on the chart's current bars, attaches the indicator and signal
/// source, and applies overlay price lines when applicable.
pub fn attach_script_to_chart(
    chart: &mut Chart,
    source: &str,
    language: SourceLanguage,
    symbol: &str,
    timeframe: Timeframe,
) -> Result<PiaChartAttachment, Vec<Diagnostic>> {
    let base_indicator = PiaScriptIndicator::from_source(source, language)?;
    let category = base_indicator.program().meta.title.clone();
    let signal_source = Arc::new(PiaSignalSource::new());
    let mut indicator = base_indicator.with_signal_sink(Arc::clone(&signal_source), category);

    let existing_bars = chart.state().data().bars.clone();
    let report = if !existing_bars.is_empty() {
        indicator.calculate(&existing_bars);
        if indicator.is_overlay() {
            let lines = indicator.price_lines();
            if !lines.is_empty() {
                chart.set_price_lines(SeriesId::MAIN, lines);
            }
        }
        indicator.strategy_report(symbol, timeframe)
    } else {
        None
    };

    let series_id = chart.add_indicator(Box::new(indicator));
    let signal_trait: Arc<dyn egui_charts::services::Signals> = signal_source.clone();
    chart.set_signal_source(Some(signal_trait));

    Ok(PiaChartAttachment {
        series_id,
        signal_source,
        report,
    })
}

/// Applies markers (and optionally price lines) from a precomputed [`ExecutionResult`] onto `chart`.
pub fn apply_execution_to_chart(
    chart: &mut Chart,
    result: &ExecutionResult,
    include_hlines_as_price_lines: bool,
) {
    let markers = to_egui_markers(result);
    chart.set_markers(SeriesId::MAIN, markers);
    if include_hlines_as_price_lines {
        let lines = to_egui_price_lines(result);
        chart.set_price_lines(SeriesId::MAIN, lines);
    }
}
