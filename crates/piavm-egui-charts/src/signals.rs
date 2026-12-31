//! Signal, marker, price line, and streaming `Signals` service adapters for `egui-charts`.

use std::sync::{Arc, Mutex};

use egui_charts::model::{Direction, Marker, PriceLine, Signal, SignalId, SignalShape, Timeframe};
use egui_charts::services::{Events, SignalEvent, Signals};
use piavm_abi::{ExecutionResult, SignalAction};

use crate::convert::{parse_color, timestamp_to_utc};

/// `egui-charts` drops and terminates streams that exceed 10,000 pushes between frames.
/// Reserve one slot for `SignalEvent::Clear` so a replacement burst never overflows.
const MAX_EVENTS_PER_BURST: usize = 9_999;

/// Drawing group assigned to Pine/PiaScript drawing objects managed by PiaVM.
pub const PIAVM_DRAWING_GROUP: &str = "piavm";

fn format_signal_tooltip(sig: &piavm_abi::Signal) -> String {
    let mut text = format!("{} {} @ {:.4}", sig.action, sig.qty, sig.price);
    if let Some(sl) = sig.stop_loss {
        text.push_str(&format!(" | SL {sl:.4}"));
    }
    if let Some(tp) = sig.take_profit {
        text.push_str(&format!(" | TP {tp:.4}"));
    }
    if let Some(comment) = &sig.comment {
        if !comment.trim().is_empty() {
            text.push_str(&format!(" | {}", comment.trim()));
        }
    }
    text
}

fn default_label(sig: &piavm_abi::Signal) -> String {
    if let Some(comment) = &sig.comment {
        let trimmed = comment.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    match sig.action {
        SignalAction::Buy => "BUY".to_string(),
        SignalAction::Sell => "SELL".to_string(),
        SignalAction::Close => "CLOSE".to_string(),
        SignalAction::UpdateBracket => "BRACKET".to_string(),
    }
}

/// Converts PiaVM execution signals (and optionally `HLine`s) into `egui-charts` `Signal`s.
pub fn to_egui_signals(
    result: &ExecutionResult,
    category: &str,
    include_hlines_as_levels: bool,
) -> Vec<Signal> {
    let mut out = Vec::with_capacity(
        result.signals.len() + if include_hlines_as_levels { result.hlines.len() } else { 0 },
    );

    for (idx, sig) in result.signals.iter().enumerate() {
        let direction = match sig.action {
            SignalAction::Buy => Direction::Up,
            SignalAction::Sell => Direction::Down,
            SignalAction::Close | SignalAction::UpdateBracket => Direction::Neutral,
        };
        let mut s = Signal::new(
            SignalId(format!("piavm:{category}:sig:{idx}:{}", sig.index)),
            SignalShape::Marker {
                time: timestamp_to_utc(sig.timestamp),
                price: sig.price.is_finite().then_some(sig.price),
                direction,
            },
            category,
        );
        s.label = Some(default_label(sig));
        s.tooltip = Some(format_signal_tooltip(sig));
        out.push(s);
    }

    if include_hlines_as_levels {
        for (idx, hline) in result.hlines.iter().enumerate() {
            if !hline.value.is_finite() {
                continue;
            }
            let mut s = Signal::new(
                SignalId(format!("piavm:{category}:hline:{idx}")),
                SignalShape::Level {
                    price: hline.value,
                    from: None,
                },
                category,
            );
            if !hline.title.trim().is_empty() {
                s.label = Some(hline.title.clone());
            }
            s.tooltip = Some(format!("{} ({:.4})", hline.title, hline.value));
            out.push(s);
        }
    }

    out
}

/// Converts PiaVM signals into `egui-charts` bar `Marker`s.
pub fn to_egui_markers(result: &ExecutionResult) -> Vec<Marker> {
    result
        .signals
        .iter()
        .enumerate()
        .map(|(idx, sig)| {
            let time = timestamp_to_utc(sig.timestamp);
            let label = default_label(sig);
            let marker = match sig.action {
                SignalAction::Buy => Marker::buy_signal(time),
                SignalAction::Sell => Marker::sell_signal(time),
                SignalAction::Close | SignalAction::UpdateBracket => Marker::event(time, label),
            };
            marker
                .with_id(format!("piavm-marker-{idx}-{}", sig.index))
                .with_tooltip(format_signal_tooltip(sig))
        })
        .collect()
}

/// Converts PiaVM horizontal lines into `egui-charts` `PriceLine`s.
pub fn to_egui_price_lines(result: &ExecutionResult) -> Vec<PriceLine> {
    result
        .hlines
        .iter()
        .filter(|h| h.value.is_finite())
        .map(|h| PriceLine::new(h.value, parse_color(&h.color)).with_title(h.title.clone()))
        .collect()
}

#[derive(Default)]
struct SignalHub {
    signals: Vec<Signal>,
    subscribers: Vec<Events<SignalEvent>>,
    clicked: Vec<SignalId>,
}

impl SignalHub {
    fn push_snapshot(&mut self) {
        self.subscribers.retain(|events| events.is_active());
        let start = self.signals.len().saturating_sub(MAX_EVENTS_PER_BURST);
        for events in &self.subscribers {
            events.push(SignalEvent::Clear);
            for signal in &self.signals[start..] {
                events.push(SignalEvent::Upsert(signal.clone()));
            }
        }
    }
}

/// Thread-safe signal source implementing `egui_charts::services::Signals`.
#[derive(Clone, Default)]
pub struct PiaSignalSource {
    hub: Arc<Mutex<SignalHub>>,
}

impl PiaSignalSource {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the published signal set and broadcasts the snapshot to active subscribers.
    pub fn replace_signals(&self, signals: Vec<Signal>) {
        if let Ok(mut hub) = self.hub.lock() {
            hub.signals = signals;
            hub.push_snapshot();
        }
    }

    /// Replaces the published signal set from a PiaVM [`ExecutionResult`].
    pub fn replace_from_result(
        &self,
        result: &ExecutionResult,
        category: &str,
        include_hlines_as_levels: bool,
    ) {
        self.replace_signals(to_egui_signals(result, category, include_hlines_as_levels));
    }

    /// Clears all published signals and notifies active subscribers.
    pub fn clear(&self) {
        if let Ok(mut hub) = self.hub.lock() {
            hub.signals.clear();
            hub.subscribers.retain(|events| events.is_active());
            for events in &hub.subscribers {
                events.push(SignalEvent::Clear);
            }
        }
    }

    /// Returns a cloned snapshot of currently stored signals.
    pub fn snapshot(&self) -> Vec<Signal> {
        self.hub
            .lock()
            .map(|hub| hub.signals.clone())
            .unwrap_or_default()
    }

    /// Drains signal IDs clicked by the user since the previous call.
    pub fn take_clicked(&self) -> Vec<SignalId> {
        self.hub
            .lock()
            .map(|mut hub| std::mem::take(&mut hub.clicked))
            .unwrap_or_default()
    }
}

impl Signals for PiaSignalSource {
    fn subscribe(&self, _symbol: &str, _timeframe: Timeframe, events: Events<SignalEvent>) {
        if let Ok(mut hub) = self.hub.lock() {
            hub.subscribers.retain(|sub| sub.is_active());
            let start = hub.signals.len().saturating_sub(MAX_EVENTS_PER_BURST);
            for signal in &hub.signals[start..] {
                events.push(SignalEvent::Upsert(signal.clone()));
            }
            hub.subscribers.push(events);
        }
    }

    fn clicked(&self, id: &SignalId) {
        if let Ok(mut hub) = self.hub.lock() {
            hub.clicked.push(id.clone());
        }
    }
}
