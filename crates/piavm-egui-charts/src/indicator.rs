//! `egui_charts::studies::Indicator` wrapper executing compiled PiaVM bytecode.

use std::sync::Arc;

use ecolor::Color32;
use egui_charts::model::{Marker, PriceLine, Signal, StrategyReport, Timeframe};
use egui_charts::studies::{Indicator, IndicatorValues, StudyPane};
use piavm_abi::{
    BacktestConfig, Diagnostic, ExecutionLimits, ExecutionResult, HLine, SourceLanguage,
};
use piavm_ir::BytecodeProgram;

use crate::convert::{parse_color, to_piavm_bars};
use crate::report::to_egui_strategy_report;
use crate::signals::{to_egui_markers, to_egui_price_lines, to_egui_signals, PiaSignalSource};

fn static_level_caption(title: &str) -> &'static str {
    match title.trim().to_ascii_lowercase().as_str() {
        "overbought" => "Overbought",
        "oversold" => "Oversold",
        "midline" => "Midline",
        "zero" => "Zero",
        "upper" => "Upper",
        "lower" => "Lower",
        "neutral" => "Neutral",
        _ => "",
    }
}

/// Runs any compiled PiaScript or Pine Script program as a native `egui-charts` study.
#[derive(Clone)]
pub struct PiaScriptIndicator {
    program: BytecodeProgram,
    source: Option<String>,
    limits: ExecutionLimits,
    backtest_config: BacktestConfig,
    overlay: bool,
    visible: bool,
    colors: Vec<Color32>,
    values: IndicatorValues,
    hlines: Vec<HLine>,
    alerts_by_bar: Vec<Option<String>>,
    last_result: Option<ExecutionResult>,
    last_bars: Vec<egui_charts::model::Bar>,
    signal_sink: Option<Arc<PiaSignalSource>>,
    signal_category: String,
}

impl PiaScriptIndicator {
    /// Creates an indicator wrapper from precompiled PiaVM bytecode.
    pub fn from_program(program: BytecodeProgram) -> Self {
        let colors = program
            .plot_specs
            .iter()
            .map(|spec| parse_color(&spec.color))
            .collect();
        let overlay = program.meta.overlay;
        let signal_category = program.meta.title.clone();
        Self {
            program,
            source: None,
            limits: ExecutionLimits::default(),
            backtest_config: BacktestConfig::default(),
            overlay,
            visible: true,
            colors,
            values: IndicatorValues::new(),
            hlines: Vec::new(),
            alerts_by_bar: Vec::new(),
            last_result: None,
            last_bars: Vec::new(),
            signal_sink: None,
            signal_category,
        }
    }

    /// Compiles script source into bytecode and wraps it as an `egui-charts` indicator.
    pub fn from_source(source: &str, language: SourceLanguage) -> Result<Self, Vec<Diagnostic>> {
        let program = match language {
            SourceLanguage::Pia => piavm_dsl::compile(source)?,
            SourceLanguage::Pine => piavm_pine::compile(source)?,
        };
        let mut indicator = Self::from_program(program);
        indicator.source = Some(source.to_string());
        Ok(indicator)
    }

    pub fn with_limits(mut self, limits: ExecutionLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn with_backtest_config(mut self, backtest_config: BacktestConfig) -> Self {
        self.backtest_config = backtest_config;
        self
    }

    pub fn with_overlay(mut self, overlay: bool) -> Self {
        self.overlay = overlay;
        self
    }

    /// Attaches a [`PiaSignalSource`] that receives updated signals on every `calculate` call.
    pub fn with_signal_sink(
        mut self,
        sink: Arc<PiaSignalSource>,
        category: impl Into<String>,
    ) -> Self {
        self.signal_sink = Some(sink);
        self.signal_category = category.into();
        self
    }

    pub fn program(&self) -> &BytecodeProgram {
        &self.program
    }

    pub fn last_result(&self) -> Option<&ExecutionResult> {
        self.last_result.as_ref()
    }

    pub fn last_diagnostics(&self) -> &[Diagnostic] {
        self.last_result
            .as_ref()
            .map_or(&[], |res| res.diagnostics.as_slice())
    }

    pub fn signals(&self, category: &str) -> Vec<Signal> {
        self.last_result
            .as_ref()
            .map(|res| to_egui_signals(res, category, self.overlay))
            .unwrap_or_default()
    }

    pub fn markers(&self) -> Vec<Marker> {
        self.last_result
            .as_ref()
            .map(to_egui_markers)
            .unwrap_or_default()
    }

    pub fn price_lines(&self) -> Vec<PriceLine> {
        self.last_result
            .as_ref()
            .map(to_egui_price_lines)
            .unwrap_or_default()
    }

    pub fn strategy_report(&self, symbol: &str, timeframe: Timeframe) -> Option<StrategyReport> {
        let result = self.last_result.as_ref()?;
        to_egui_strategy_report(
            result,
            &self.program.meta.title,
            symbol,
            timeframe,
            &self.last_bars,
        )
    }
}

impl Indicator for PiaScriptIndicator {
    fn name(&self) -> &str {
        &self.program.meta.title
    }

    fn definition(&self) -> Option<&str> {
        self.source.as_deref()
    }

    fn calculate(&mut self, data: &[egui_charts::model::Bar]) {
        self.values = IndicatorValues::new();
        self.hlines.clear();
        self.alerts_by_bar = vec![None; data.len()];
        self.last_bars = data.to_vec();

        if data.is_empty() {
            self.last_result = None;
            if let Some(sink) = &self.signal_sink {
                sink.clear();
            }
            return;
        }

        let pia_bars = to_piavm_bars(data);
        let result = piavm_vm::run_bars(&self.program, &pia_bars, &self.limits, &self.backtest_config);

        if result.success {
            let line_count = result.plots.len();
            let mut row = vec![f64::NAN; line_count];
            for bar_idx in 0..data.len() {
                for (line_idx, plot) in result.plots.iter().enumerate() {
                    row[line_idx] = plot
                        .values
                        .get(bar_idx)
                        .and_then(|v| *v)
                        .filter(|v| v.is_finite())
                        .unwrap_or(f64::NAN);
                }
                self.values.push_lines(&row);
            }

            self.hlines = result.hlines.clone();
            for alert in &result.alerts {
                if let Some(slot) = self.alerts_by_bar.get_mut(alert.index) {
                    *slot = Some(alert.message.clone());
                }
            }

            if let Some(sink) = &self.signal_sink {
                sink.replace_from_result(&result, &self.signal_category, self.overlay);
            }
        } else if let Some(sink) = &self.signal_sink {
            sink.clear();
        }

        self.last_result = Some(result);
    }

    fn values(&self) -> &IndicatorValues {
        &self.values
    }

    fn colors(&self) -> Vec<Color32> {
        self.colors.clone()
    }

    fn set_colors(&mut self, colors: Vec<Color32>) {
        self.colors = colors;
    }

    fn is_overlay(&self) -> bool {
        self.overlay
    }

    fn set_overlay(&mut self, overlay: bool) -> bool {
        self.overlay = overlay;
        true
    }

    fn pane(&self) -> StudyPane {
        let mut pane = StudyPane::default();
        if !self.overlay {
            pane.levels = self
                .hlines
                .iter()
                .filter(|h| h.value.is_finite())
                .map(|h| (h.value, parse_color(&h.color), static_level_caption(&h.title)))
                .collect();
        }
        pane
    }

    fn line_names(&self) -> Vec<String> {
        self.program
            .plot_specs
            .iter()
            .map(|spec| spec.title.clone())
            .collect()
    }

    fn line_count(&self) -> usize {
        self.program.plot_specs.len()
    }

    fn is_visible(&self) -> bool {
        self.visible
    }

    fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    fn alert_conditions(&self) -> Vec<String> {
        vec!["Script alert".to_string()]
    }

    fn alert_condition(&self, condition: usize, bar: usize) -> Option<bool> {
        if condition != 0 || bar >= self.alerts_by_bar.len() {
            return None;
        }
        Some(self.alerts_by_bar[bar].is_some())
    }

    fn alert_message(&self, condition: usize, bar: usize) -> Option<&str> {
        if condition != 0 {
            return None;
        }
        self.alerts_by_bar.get(bar).and_then(Option::as_deref)
    }

    fn clone_box(&self) -> Box<dyn Indicator> {
        Box::new(self.clone())
    }
}
