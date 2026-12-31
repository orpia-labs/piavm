//! Bar, timestamp, and color conversions between PiaVM ABI types and `egui-charts`.

use chrono::{DateTime, Utc};
use ecolor::Color32;

const MS_THRESHOLD: i64 = 100_000_000_000;

/// Converts Unix seconds or milliseconds into UTC `DateTime`.
pub fn timestamp_to_utc(ts: i64) -> DateTime<Utc> {
    if ts.abs() < MS_THRESHOLD {
        DateTime::from_timestamp(ts, 0)
    } else {
        DateTime::from_timestamp_millis(ts)
    }
    .unwrap_or(DateTime::UNIX_EPOCH)
}

/// Converts an `egui-charts` bar into a canonical PiaVM bar (timestamps in Unix seconds).
pub fn to_piavm_bar(bar: &egui_charts::model::Bar) -> piavm_abi::Bar {
    piavm_abi::Bar {
        timestamp: bar.time.timestamp(),
        open: bar.open,
        high: bar.high,
        low: bar.low,
        close: bar.close,
        volume: bar.volume,
    }
}

/// Converts a canonical PiaVM bar into an `egui-charts` bar.
pub fn from_piavm_bar(bar: &piavm_abi::Bar) -> egui_charts::model::Bar {
    egui_charts::model::Bar::new(
        timestamp_to_utc(bar.timestamp),
        bar.open,
        bar.high,
        bar.low,
        bar.close,
        bar.volume,
    )
}

/// Converts a slice of `egui-charts` bars into PiaVM bars.
pub fn to_piavm_bars(bars: &[egui_charts::model::Bar]) -> Vec<piavm_abi::Bar> {
    bars.iter().map(to_piavm_bar).collect()
}

/// Converts a slice of PiaVM bars into `egui-charts` bars.
pub fn from_piavm_bars(bars: &[piavm_abi::Bar]) -> Vec<egui_charts::model::Bar> {
    bars.iter().map(from_piavm_bar).collect()
}

/// Parses hex (`#RGB`, `#RRGGBB`, `#RRGGBBAA`) and common Pine/CSS color names directly
/// into unmultiplied `[r, g, b, a]` bytes without premultiplied `Color32` round-tripping.
pub fn parse_rgba_unmultiplied(raw: &str) -> [u8; 4] {
    let default = [0x29, 0x62, 0xFF, 0xFF];
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok();
                let g = u8::from_str_radix(&hex[1..2], 16).ok();
                let b = u8::from_str_radix(&hex[2..3], 16).ok();
                if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                    return [r * 17, g * 17, b * 17, 0xFF];
                }
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok();
                let g = u8::from_str_radix(&hex[2..4], 16).ok();
                let b = u8::from_str_radix(&hex[4..6], 16).ok();
                if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                    return [r, g, b, 0xFF];
                }
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok();
                let g = u8::from_str_radix(&hex[2..4], 16).ok();
                let b = u8::from_str_radix(&hex[4..6], 16).ok();
                let a = u8::from_str_radix(&hex[6..8], 16).ok();
                if let (Some(r), Some(g), Some(b), Some(a)) = (r, g, b, a) {
                    return [r, g, b, a];
                }
            }
            _ => {}
        }
        return default;
    }

    match trimmed.to_ascii_lowercase().as_str() {
        "green" => [0x08, 0x99, 0x81, 0xFF],
        "red" => [0xF2, 0x36, 0x45, 0xFF],
        "blue" => [0x29, 0x62, 0xFF, 0xFF],
        "orange" => [0xFF, 0x98, 0x00, 0xFF],
        "purple" => [0x9C, 0x27, 0xB0, 0xFF],
        "teal" => [0x00, 0x89, 0x7B, 0xFF],
        "yellow" => [0xFF, 0xEB, 0x3B, 0xFF],
        "white" => [0xFF, 0xFF, 0xFF, 0xFF],
        "black" => [0x00, 0x00, 0x00, 0xFF],
        "gray" | "grey" => [0x78, 0x7B, 0x86, 0xFF],
        "aqua" => [0x00, 0xBC, 0xD4, 0xFF],
        "lime" => [0x00, 0xE6, 0x76, 0xFF],
        "maroon" => [0x88, 0x0E, 0x4F, 0xFF],
        "navy" => [0x1A, 0x23, 0x7E, 0xFF],
        "olive" => [0x80, 0x80, 0x00, 0xFF],
        "silver" => [0xB2, 0xB5, 0xBE, 0xFF],
        "fuchsia" => [0xE0, 0x40, 0xFB, 0xFF],
        "transparent" | "none" => [0, 0, 0, 0],
        _ => default,
    }
}

/// Parses hex (`#RGB`, `#RRGGBB`, `#RRGGBBAA`) and common Pine/CSS color names into `Color32`.
pub fn parse_color(raw: &str) -> Color32 {
    let [r, g, b, a] = parse_rgba_unmultiplied(raw);
    Color32::from_rgba_unmultiplied(r, g, b, a)
}
