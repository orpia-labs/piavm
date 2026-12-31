//! Direct `egui_charts::Chart` attachment helpers (requires the `widget` feature).

use std::sync::Arc;

use egui_charts::config::DrawingToolType;
use egui_charts::drawings::Drawing;
use egui_charts::model::{LineStyle, StrategyReport, Timeframe};
use egui_charts::studies::Indicator;
use egui_charts::widget::SeriesId;
use egui_charts::Chart;
use piavm_abi::{Diagnostic, ExecutionResult, ExtendMode, LabelSize, SourceLanguage};

use crate::convert::{parse_color, timestamp_to_utc};
use crate::indicator::PiaScriptIndicator;
use crate::signals::{
    to_egui_markers, to_egui_price_lines, PiaSignalSource, PIAVM_DRAWING_GROUP,
};

/// Handles returned after attaching a PiaVM script to an `egui_charts::Chart`.
pub struct PiaChartAttachment {
    pub series_id: SeriesId,
    pub signal_source: Arc<PiaSignalSource>,
    pub report: Option<StrategyReport>,
}

fn color_rgba(raw: &str) -> [u8; 4] {
    let c = parse_color(raw);
    [c.r(), c.g(), c.b(), c.a()]
}

fn map_line_style(style: piavm_abi::LineStyle) -> LineStyle {
    match style {
        piavm_abi::LineStyle::Solid => LineStyle::Solid,
        piavm_abi::LineStyle::Dashed => LineStyle::Dashed,
        piavm_abi::LineStyle::Dotted => LineStyle::Dotted,
    }
}

fn map_label_size(size: LabelSize) -> f32 {
    match size {
        LabelSize::Tiny => 9.5,
        LabelSize::Small => 11.0,
        LabelSize::Normal => 12.5,
        LabelSize::Large => 14.0,
        LabelSize::Huge => 16.0,
    }
}

/// Clears prior PiaVM drawings and renders `lines`, `boxes`, and `labels` onto `chart`.
pub fn apply_drawings_to_chart(chart: &mut Chart, result: &ExecutionResult) -> usize {
    let ids: Vec<usize> = chart
        .drawings()
        .drawings
        .iter()
        .filter(|d| d.group.as_deref() == Some(PIAVM_DRAWING_GROUP))
        .map(|d| d.id)
        .collect();
    if !ids.is_empty() {
        chart.drawings_mut().delete_drawings(&ids);
    }

    let mut created = 0usize;
    for line in &result.lines {
        if !line.y1.is_finite() || !line.y2.is_finite() || line.x1_time <= 0 || line.x2_time <= 0 {
            continue;
        }
        let tool = if matches!(line.extend, ExtendMode::Right | ExtendMode::Both) {
            DrawingToolType::Ray
        } else {
            DrawingToolType::TrendLine
        };
        let mut d = Drawing::new(0, tool);
        d.color = color_rgba(&line.color);
        d.line_style = map_line_style(line.style);
        d.stroke_width = line.width.max(0.5);
        d.group = Some(PIAVM_DRAWING_GROUP.to_string());
        let pts = [
            (timestamp_to_utc(line.x1_time), line.y1),
            (timestamp_to_utc(line.x2_time), line.y2),
        ];
        if chart.create_drawing(d, &pts).is_ok() {
            created += 1;
        }
    }

    for bx in &result.boxes {
        if !bx.top.is_finite() || !bx.bottom.is_finite() || bx.left_time <= 0 || bx.right_time <= 0
        {
            continue;
        }
        let mut d = Drawing::new(0, DrawingToolType::Rect);
        d.color = bx
            .border_color
            .as_deref()
            .map_or([0, 0, 0, 0], color_rgba);
        d.fill_color = bx.bg_color.as_deref().map(color_rgba);
        d.line_style = map_line_style(bx.border_style);
        d.stroke_width = bx.border_width.max(0.0);
        if let Some(txt) = &bx.text {
            if !txt.trim().is_empty() {
                d.text = Some(txt.clone());
            }
        }
        d.group = Some(PIAVM_DRAWING_GROUP.to_string());
        let pts = [
            (timestamp_to_utc(bx.left_time), bx.top),
            (timestamp_to_utc(bx.right_time), bx.bottom),
        ];
        if chart.create_drawing(d, &pts).is_ok() {
            created += 1;
        }
    }

    for lbl in &result.labels {
        if !lbl.price.is_finite() || lbl.time <= 0 || lbl.text.trim().is_empty() {
            continue;
        }
        let mut d = Drawing::new(0, DrawingToolType::TextLabel);
        d.color = color_rgba(&lbl.text_color);
        d.font_size = map_label_size(lbl.size);
        d.text = Some(lbl.text.clone());
        d.label = Some(lbl.text.clone());
        d.group = Some(PIAVM_DRAWING_GROUP.to_string());
        let pts = [(timestamp_to_utc(lbl.time), lbl.price)];
        if chart.create_drawing(d, &pts).is_ok() {
            created += 1;
        }
    }

    created
}

/// Compiles `source`, runs it on the chart's current bars, attaches the indicator and signal
/// source, applies overlay price lines, and renders any chart drawings.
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
        if let Some(res) = indicator.last_result() {
            if res.success {
                apply_drawings_to_chart(chart, res);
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

/// Applies markers, drawings, and optionally price lines from a precomputed [`ExecutionResult`].
pub fn apply_execution_to_chart(
    chart: &mut Chart,
    result: &ExecutionResult,
    include_hlines_as_price_lines: bool,
) {
    let markers = to_egui_markers(result);
    chart.set_markers(SeriesId::MAIN, markers);
    apply_drawings_to_chart(chart, result);
    if include_hlines_as_price_lines {
        let lines = to_egui_price_lines(result);
        chart.set_price_lines(SeriesId::MAIN, lines);
    }
}
