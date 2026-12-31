//! Direct `egui_charts::Chart` attachment helpers (requires the `widget` feature).

use std::sync::Arc;

use egui_charts::config::DrawingToolType;
use egui_charts::drawings::Drawing;
use egui_charts::model::{LineStyle, StrategyReport, Timeframe};
use egui_charts::studies::Indicator;
use egui_charts::widget::SeriesId;
use egui_charts::Chart;
use piavm_abi::{Diagnostic, ExecutionResult, ExtendMode, LabelSize, SourceLanguage};

use crate::convert::{parse_rgba_unmultiplied, timestamp_to_utc};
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
    parse_rgba_unmultiplied(raw)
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

/// Resolves a canonical or aliased drawing tool name onto `egui_charts::config::DrawingToolType`.
pub fn resolve_drawing_tool(raw: &str) -> Option<DrawingToolType> {
    let key = raw.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    let tool = match key.as_str() {
        "horizontal_line" | "horizontalline" | "hline" => DrawingToolType::HorizontalLine,
        "horizontal_ray" | "horizontalray" | "hray" => DrawingToolType::HorizontalRay,
        "vertical_line" | "verticalline" | "vline" => DrawingToolType::VerticalLine,
        "cross_line" | "crossline" => DrawingToolType::CrossLine,
        "trend_line" | "trendline" | "trend" => DrawingToolType::TrendLine,
        "ray" => DrawingToolType::Ray,
        "info_line" | "infoline" | "info" => DrawingToolType::InfoLine,
        "extended_line" | "extendedline" | "extended" => DrawingToolType::ExtendedLine,
        "trend_angle" | "trendangle" | "angle" => DrawingToolType::TrendAngle,
        "parallel_channel" | "parallelchannel" | "channel" => DrawingToolType::ParallelChannel,
        "regression_trend" | "regressiontrend" | "regression" | "linear_regression" => {
            DrawingToolType::RegressionTrend
        }
        "flat_top_bottom" | "flattopbottom" | "flat_channel" => DrawingToolType::FlatTopBottom,
        "disjoint_channel" | "disjointchannel" => DrawingToolType::DisjointChannel,
        "pitchfork" | "andrews_pitchfork" | "andrews" => DrawingToolType::Pitchfork,
        "schiff_pitchfork" | "schiffpitchfork" | "schiff" => DrawingToolType::SchiffPitchfork,
        "modified_schiff_pitchfork" | "modifiedschiffpitchfork" | "modified_schiff" => {
            DrawingToolType::ModifiedSchiffPitchfork
        }
        "inside_pitchfork" | "insidepitchfork" => DrawingToolType::InsidePitchfork,
        "fibonacci_retracement" | "fibonacciretracement" | "fib_retracement" | "fib" => {
            DrawingToolType::FibonacciRetracement
        }
        "fibonacci_extension" | "fibonacciextension" | "fib_extension" | "fib_ext" => {
            DrawingToolType::FibonacciExtension
        }
        "fibonacci_channel" | "fibonaccichannel" | "fib_channel" => {
            DrawingToolType::FibonacciChannel
        }
        "fibonacci_time_zones" | "fibonaccitimezones" | "fib_time_zones" => {
            DrawingToolType::FibonacciTimeZones
        }
        "fibonacci_speed_fan" | "fibonaccispeedfan" | "fib_speed_fan" | "speed_fan" => {
            DrawingToolType::FibonacciSpeedFan
        }
        "trend_based_fib_time" | "trendbasedfibtime" | "fib_trend_time" => {
            DrawingToolType::TrendBasedFibTime
        }
        "fibonacci_circles" | "fibonaccicircles" | "fib_circles" => {
            DrawingToolType::FibonacciCircles
        }
        "fibonacci_spiral" | "fibonaccispiral" | "fib_spiral" | "spiral" => {
            DrawingToolType::FibonacciSpiral
        }
        "fibonacci_speed_resistance_arcs"
        | "fibonaccispeedresistancearcs"
        | "fib_arcs"
        | "arcs" => DrawingToolType::FibonacciSpeedResistanceArcs,
        "fibonacci_wedge" | "fibonacciwedge" | "fib_wedge" => DrawingToolType::FibonacciWedge,
        "pitchfan" | "pitch_fan" => DrawingToolType::Pitchfan,
        "gann_box" | "gannbox" => DrawingToolType::GannBox,
        "gann_square" | "gannsquare" => DrawingToolType::GannSquare,
        "gann_fixed" | "gannfixed" => DrawingToolType::GannFixed,
        "gann_fan" | "gannfan" | "gann" => DrawingToolType::GannFan,
        "xabcd_pattern" | "xabcdpattern" | "xabcd" => DrawingToolType::XABCDPattern,
        "cypher_pattern" | "cypherpattern" | "cypher" => DrawingToolType::CypherPattern,
        "head_and_shoulders" | "headandshoulders" | "h&s" => DrawingToolType::HeadAndShoulders,
        "abcd_pattern" | "abcdpattern" | "abcd" => DrawingToolType::ABCDPattern,
        "triangle_pattern" | "trianglepattern" => DrawingToolType::TrianglePattern,
        "three_drives_pattern" | "threedrivespattern" | "three_drives" => {
            DrawingToolType::ThreeDrivesPattern
        }
        "elliott_impulse" | "elliottimpulse" | "impulse_wave" => DrawingToolType::ElliottImpulse,
        "elliott_correction" | "elliottcorrection" | "abc" => DrawingToolType::ElliottCorrection,
        "elliott_triangle" | "elliotttriangle" => DrawingToolType::ElliottTriangle,
        "elliott_double_combo" | "elliottdoublecombo" | "wxy" => {
            DrawingToolType::ElliottDoubleCombo
        }
        "elliott_triple_combo" | "elliotttriplecombo" | "wxyxz" => {
            DrawingToolType::ElliottTripleCombo
        }
        "cyclic_lines" | "cycliclines" | "cyclic" => DrawingToolType::CyclicLines,
        "time_cycles" | "timecycles" => DrawingToolType::TimeCycles,
        "sine_line" | "sineline" | "sine" => DrawingToolType::SineLine,
        "long_pos" | "longpos" | "long_position" | "longposition" | "long" => {
            DrawingToolType::LongPos
        }
        "short_pos" | "shortpos" | "short_position" | "shortposition" | "short" => {
            DrawingToolType::ShortPos
        }
        "forecast" | "prediction" => DrawingToolType::Forecast,
        "bars_pattern" | "barspattern" => DrawingToolType::BarsPattern,
        "ghost_feed" | "ghostfeed" => DrawingToolType::GhostFeed,
        "projection_tool" | "projectiontool" | "projection" => DrawingToolType::ProjectionTool,
        "anchored_vwap" | "anchoredvwap" | "avwap" => DrawingToolType::AnchoredVWAP,
        "fixed_range_volume_profile" | "fixedrangevolumeprofile" | "fixed_range_vp" => {
            DrawingToolType::FixedRangeVolumeProfile
        }
        "anchored_volume_profile" | "anchoredvolumeprofile" | "anchored_vp" => {
            DrawingToolType::AnchoredVolumeProfile
        }
        "measure" | "ruler" => DrawingToolType::Measure,
        "price_range" | "pricerange" => DrawingToolType::PriceRange,
        "date_range" | "daterange" | "time_range" => DrawingToolType::DateRange,
        "date_and_price_range" | "dateandpricerange" => DrawingToolType::DateAndPriceRange,
        "brush" | "freehand" | "paintbrush" => DrawingToolType::Brush,
        "highlighter" | "highlight" => DrawingToolType::Highlighter,
        "arrow_marker" | "arrowmarker" => DrawingToolType::ArrowMarker,
        "arrow" => DrawingToolType::Arrow,
        "arrow_mark_up" | "arrowmarkup" | "arrow_up" => DrawingToolType::ArrowMarkUp,
        "arrow_mark_down" | "arrowmarkdown" | "arrow_down" => DrawingToolType::ArrowMarkDown,
        "arrow_mark_left" | "arrowmarkleft" | "arrow_left" => DrawingToolType::ArrowMarkLeft,
        "arrow_mark_right" | "arrowmarkright" | "arrow_right" => DrawingToolType::ArrowMarkRight,
        "rect" | "rectangle" | "zone" => DrawingToolType::Rect,
        "rotated_rect" | "rotatedrect" => DrawingToolType::RotatedRect,
        "path" | "multipath" => DrawingToolType::Path,
        "circle" => DrawingToolType::Circle,
        "ellipse" | "oval" => DrawingToolType::Ellipse,
        "polyline" | "poly_line" | "multiline" => DrawingToolType::Polyline,
        "triangle" => DrawingToolType::Triangle,
        "arc" => DrawingToolType::Arc,
        "sector" => DrawingToolType::Sector,
        "curve" | "bezier_quadro" => DrawingToolType::Curve,
        "double_curve" | "doublecurve" | "bezier_cubic" => DrawingToolType::DoubleCurve,
        "text_label" | "textlabel" | "text" | "label" => DrawingToolType::TextLabel,
        "anchored_text" | "anchoredtext" => DrawingToolType::AnchoredText,
        "note" | "text_note" | "textnote" => DrawingToolType::Note,
        "price_note" | "pricenote" => DrawingToolType::PriceNote,
        "anchored_note" | "anchorednote" | "pin" => DrawingToolType::AnchoredNote,
        "table" => DrawingToolType::Table,
        "callout" => DrawingToolType::Callout,
        "comment" => DrawingToolType::Comment,
        "price_label" | "pricelabel" => DrawingToolType::PriceLabel,
        "signpost" => DrawingToolType::Signpost,
        "flag_note" | "flagnote" | "flag" | "flagmark" => DrawingToolType::FlagNote,
        "font_icon" | "fonticon" | "icon" | "emoji" => DrawingToolType::FontIcon,
        "sticker" => DrawingToolType::Sticker,
        _ => return None,
    };
    Some(tool)
}

/// Clears prior PiaVM drawings and renders `lines`, `boxes`, `labels`, and universal `drawings`.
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
        let tool = match line.extend {
            ExtendMode::Both => DrawingToolType::ExtendedLine,
            ExtendMode::Right => DrawingToolType::Ray,
            ExtendMode::Left | ExtendMode::None => DrawingToolType::TrendLine,
        };
        let mut d = Drawing::new(0, tool);
        d.color = color_rgba(&line.color);
        d.line_style = map_line_style(line.style);
        d.stroke_width = line.width.clamp(0.5, 100.0);
        d.extend_left = matches!(line.extend, ExtendMode::Left | ExtendMode::Both);
        d.extend_right = matches!(line.extend, ExtendMode::Right | ExtendMode::Both);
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
        let has_border = bx.border_color.is_some() && bx.border_width > 0.0;
        let mut d = Drawing::new(0, DrawingToolType::Rect);
        d.color = if has_border {
            bx.border_color
                .as_deref()
                .map_or([0, 0, 0, 0], color_rgba)
        } else {
            [0, 0, 0, 0]
        };
        d.fill_color = bx.bg_color.as_deref().map(color_rgba);
        d.line_style = map_line_style(bx.border_style);
        // egui-charts validation requires stroke_width > 0.0 even when border color is transparent.
        d.stroke_width = if has_border {
            bx.border_width.clamp(0.5, 100.0)
        } else {
            1.0
        };
        d.extend_left = matches!(bx.extend, ExtendMode::Left | ExtendMode::Both);
        d.extend_right = matches!(bx.extend, ExtendMode::Right | ExtendMode::Both);
        if let Some(txt) = &bx.text {
            if !txt.trim().is_empty() {
                d.text = Some(txt.clone());
            }
        }
        if let Some(tc) = bx.text_color.as_deref() {
            d.text_color = Some(color_rgba(tc));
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
        let tc = color_rgba(&lbl.text_color);
        let mut d = Drawing::new(0, DrawingToolType::TextLabel);
        d.color = tc;
        d.text_color = Some(tc);
        if let Some(bg) = lbl.color.as_deref() {
            d.background = true;
            d.fill_color = Some(color_rgba(bg));
            d.border = false;
        } else {
            d.background = false;
            d.border = false;
        }
        d.font_size = map_label_size(lbl.size);
        d.text = Some(lbl.text.clone());
        d.label = Some(lbl.text.clone());
        d.group = Some(PIAVM_DRAWING_GROUP.to_string());
        let pts = [(timestamp_to_utc(lbl.time), lbl.price)];
        if chart.create_drawing(d, &pts).is_ok() {
            created += 1;
        }
    }

    for dr in &result.drawings {
        let Some(tool) = resolve_drawing_tool(&dr.tool) else {
            continue;
        };
        let pts: Vec<_> = dr
            .points
            .iter()
            .filter(|p| p.time > 0 && p.price.is_finite())
            .map(|p| (timestamp_to_utc(p.time), p.price))
            .collect();
        if pts.is_empty() {
            continue;
        }
        let mut d = Drawing::new(0, tool);
        if let Some(c) = dr.color.as_deref() {
            d.color = color_rgba(c);
        }
        if let Some(fc) = dr.fill_color.as_deref() {
            d.fill_color = Some(color_rgba(fc));
        }
        if let Some(tc) = dr.text_color.as_deref() {
            d.text_color = Some(color_rgba(tc));
        }
        d.line_style = map_line_style(dr.line_style);
        if dr.stroke_width == Some(0.0) {
            d.color = [0, 0, 0, 0];
            d.stroke_width = 1.0;
        } else if let Some(w) = dr.stroke_width {
            d.stroke_width = w.clamp(0.5, 100.0);
        }
        if let Some(fs) = dr.font_size {
            d.font_size = fs.clamp(8.0, 128.0);
        }
        if dr.extend != ExtendMode::None {
            d.extend_left = matches!(dr.extend, ExtendMode::Left | ExtendMode::Both);
            d.extend_right = matches!(dr.extend, ExtendMode::Right | ExtendMode::Both);
        }
        if let Some(closed) = dr.closed {
            d.closed = closed;
        }
        if let Some(bg) = dr.background {
            d.background = bg;
        }
        if let Some(border) = dr.border {
            d.border = border;
        }
        if let Some(lbl) = dr.label.clone().filter(|s| !s.trim().is_empty()) {
            d.label = Some(lbl);
        }
        if let Some(txt) = dr.text.clone().filter(|s| !s.trim().is_empty()) {
            d.text = Some(txt);
        }
        d.group = Some(PIAVM_DRAWING_GROUP.to_string());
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
