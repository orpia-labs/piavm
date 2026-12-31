//! Causal higher-timeframe (HTF) bar aggregator for `request.security` and `timeframe.*`.

use std::collections::HashMap;

use piavm_abi::Bar;

const MS_THRESHOLD: i64 = 100_000_000_000;

pub fn parse_timeframe_secs(raw: &str, base_secs: i64) -> i64 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return base_secs.max(60);
    }
    match trimmed {
        "D" | "1D" | "d" | "1d" => 86_400,
        "W" | "1W" | "w" | "1w" => 604_800,
        "M" | "1M" => 2_592_000,
        "1h" | "1H" => 3_600,
        "2h" | "2H" => 7_200,
        "4h" | "4H" => 14_400,
        other => {
            if let Some(mins) = other.strip_suffix('m').or_else(|| other.strip_suffix('M')) {
                mins.parse::<i64>().unwrap_or(1).max(1) * 60
            } else if let Some(hrs) = other.strip_suffix('h').or_else(|| other.strip_suffix('H')) {
                hrs.parse::<i64>().unwrap_or(1).max(1) * 3_600
            } else if let Some(days) = other.strip_suffix('D').or_else(|| other.strip_suffix('d')) {
                days.parse::<i64>().unwrap_or(1).max(1) * 86_400
            } else if let Ok(mins) = other.parse::<i64>() {
                mins.max(1) * 60
            } else {
                base_secs.max(60)
            }
        }
    }
}

pub fn infer_bar_interval_secs(bars: &[Bar]) -> i64 {
    if bars.len() < 2 {
        return 3_600;
    }
    let mut min_diff = i64::MAX;
    for pair in bars.windows(2).take(16) {
        let diff = pair[1].timestamp.saturating_sub(pair[0].timestamp).abs();
        if diff > 0 && diff < min_diff {
            min_diff = diff;
        }
    }
    if min_diff == i64::MAX {
        return 3_600;
    }
    if bars[0].timestamp.abs() >= MS_THRESHOLD {
        (min_diff / 1000).max(1)
    } else {
        min_diff.max(1)
    }
}

pub fn bucket_timestamp(ts: i64, tf_secs: i64) -> i64 {
    let tf = tf_secs.max(1);
    if ts.abs() >= MS_THRESHOLD {
        let secs = ts.div_euclid(1000);
        secs.div_euclid(tf).saturating_mul(tf).saturating_mul(1000)
    } else {
        ts.div_euclid(tf).saturating_mul(tf)
    }
}

pub fn timeframe_changed(tf_secs: i64, prev_ts: Option<i64>, cur_ts: i64) -> bool {
    let Some(prev) = prev_ts else {
        return true;
    };
    bucket_timestamp(prev, tf_secs) != bucket_timestamp(cur_ts, tf_secs)
}

#[derive(Default)]
pub struct HtfStore {
    series: HashMap<i64, Vec<Bar>>,
}

impl HtfStore {
    /// Updates all currently tracked HTF series with the newly observed base bar.
    pub fn push_base_bar(&mut self, bar: &Bar) {
        for (&tf_secs, htf_bars) in &mut self.series {
            aggregate_into(htf_bars, bar, tf_secs);
        }
    }

    /// Ensures the HTF series for `tf_secs` exists and returns its causal bars seen so far.
    pub fn ensure_and_get(&mut self, tf_secs: i64, seen_bars: &[Bar]) -> &[Bar] {
        let entry = self.series.entry(tf_secs).or_insert_with(|| {
            let mut htf = Vec::new();
            for b in seen_bars {
                aggregate_into(&mut htf, b, tf_secs);
            }
            htf
        });
        entry.as_slice()
    }

    pub fn get(&self, tf_secs: i64) -> Option<&[Bar]> {
        self.series.get(&tf_secs).map(Vec::as_slice)
    }
}

fn aggregate_into(htf_bars: &mut Vec<Bar>, bar: &Bar, tf_secs: i64) {
    let bucket = bucket_timestamp(bar.timestamp, tf_secs);
    if let Some(last) = htf_bars.last_mut() {
        if last.timestamp == bucket {
            last.high = last.high.max(bar.high);
            last.low = last.low.min(bar.low);
            last.close = bar.close;
            last.volume += bar.volume;
            return;
        }
    }
    htf_bars.push(Bar {
        timestamp: bucket,
        open: bar.open,
        high: bar.high,
        low: bar.low,
        close: bar.close,
        volume: bar.volume,
    });
}
