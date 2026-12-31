//! Canonical built-in series, technical analysis operators, and math functions.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BuiltinSeries {
    Open,
    High,
    Low,
    Close,
    Volume,
    Hl2,
    Hlc3,
    Ohlc4,
    Time,
    BarIndex,
    Tr,
    LastBarIndex,
    LastBarTime,
    BarIsFirst,
    BarIsLast,
    BarIsLastConfirmedHistory,
    BarIsRealtime,
    BarIsConfirmed,
    BarIsHistory,
    TfIsDaily,
    TfIsWeekly,
    TfIsMonthly,
    TfIsIntraday,
    SyminfoTickerId,
}

impl BuiltinSeries {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "open" => Some(Self::Open),
            "high" => Some(Self::High),
            "low" => Some(Self::Low),
            "close" => Some(Self::Close),
            "volume" | "vol" => Some(Self::Volume),
            "hl2" => Some(Self::Hl2),
            "hlc3" => Some(Self::Hlc3),
            "ohlc4" => Some(Self::Ohlc4),
            "time" => Some(Self::Time),
            "bar_index" => Some(Self::BarIndex),
            "ta.tr" => Some(Self::Tr),
            "last_bar_index" => Some(Self::LastBarIndex),
            "last_bar_time" => Some(Self::LastBarTime),
            "barstate.isfirst" => Some(Self::BarIsFirst),
            "barstate.islast" => Some(Self::BarIsLast),
            "barstate.islastconfirmedhistory" => Some(Self::BarIsLastConfirmedHistory),
            "barstate.isrealtime" => Some(Self::BarIsRealtime),
            "barstate.isconfirmed" => Some(Self::BarIsConfirmed),
            "barstate.ishistory" => Some(Self::BarIsHistory),
            "timeframe.isdaily" => Some(Self::TfIsDaily),
            "timeframe.isweekly" => Some(Self::TfIsWeekly),
            "timeframe.ismonthly" => Some(Self::TfIsMonthly),
            "timeframe.isintraday" => Some(Self::TfIsIntraday),
            "syminfo.tickerid" | "syminfo.ticker" => Some(Self::SyminfoTickerId),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::High => "high",
            Self::Low => "low",
            Self::Close => "close",
            Self::Volume => "volume",
            Self::Hl2 => "hl2",
            Self::Hlc3 => "hlc3",
            Self::Ohlc4 => "ohlc4",
            Self::Time => "time",
            Self::BarIndex => "bar_index",
            Self::Tr => "ta.tr",
            Self::LastBarIndex => "last_bar_index",
            Self::LastBarTime => "last_bar_time",
            Self::BarIsFirst => "barstate.isfirst",
            Self::BarIsLast => "barstate.islast",
            Self::BarIsLastConfirmedHistory => "barstate.islastconfirmedhistory",
            Self::BarIsRealtime => "barstate.isrealtime",
            Self::BarIsConfirmed => "barstate.isconfirmed",
            Self::BarIsHistory => "barstate.ishistory",
            Self::TfIsDaily => "timeframe.isdaily",
            Self::TfIsWeekly => "timeframe.isweekly",
            Self::TfIsMonthly => "timeframe.ismonthly",
            Self::TfIsIntraday => "timeframe.isintraday",
            Self::SyminfoTickerId => "syminfo.tickerid",
        }
    }
}

impl fmt::Display for BuiltinSeries {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TaOp {
    Sma,
    Ema,
    Rma,
    Wma,
    Vwap,
    Rsi,
    Macd,
    MacdSignal,
    MacdHist,
    Atr,
    Tr,
    Cum,
    Stdev,
    BbUpper,
    BbLower,
    Highest,
    Lowest,
    Change,
    Roc,
    Crossover,
    Crossunder,
    Rising,
    Falling,
}

impl TaOp {
    pub fn from_name(name: &str) -> Option<Self> {
        let bare = name.strip_prefix("ta.").unwrap_or(name);
        match bare {
            "sma" => Some(Self::Sma),
            "ema" => Some(Self::Ema),
            "rma" => Some(Self::Rma),
            "wma" => Some(Self::Wma),
            "vwap" => Some(Self::Vwap),
            "rsi" => Some(Self::Rsi),
            "macd" => Some(Self::Macd),
            "macd_signal" => Some(Self::MacdSignal),
            "macd_hist" => Some(Self::MacdHist),
            "atr" => Some(Self::Atr),
            "tr" => Some(Self::Tr),
            "cum" => Some(Self::Cum),
            "stdev" => Some(Self::Stdev),
            "bb_upper" => Some(Self::BbUpper),
            "bb_lower" => Some(Self::BbLower),
            "highest" => Some(Self::Highest),
            "lowest" => Some(Self::Lowest),
            "change" => Some(Self::Change),
            "roc" => Some(Self::Roc),
            "crossover" => Some(Self::Crossover),
            "crossunder" => Some(Self::Crossunder),
            "rising" => Some(Self::Rising),
            "falling" => Some(Self::Falling),
            _ => None,
        }
    }

    pub const fn arity(self) -> (usize, usize) {
        match self {
            Self::Tr => (0, 0),
            Self::Vwap => (0, 1),
            Self::Atr | Self::Cum => (1, 1),
            Self::Change | Self::Roc | Self::Rising | Self::Falling | Self::Highest | Self::Lowest => {
                (1, 2)
            }
            Self::Sma
            | Self::Ema
            | Self::Rma
            | Self::Wma
            | Self::Rsi
            | Self::Stdev
            | Self::Crossover
            | Self::Crossunder => (2, 2),
            Self::Macd | Self::BbUpper | Self::BbLower => (3, 3),
            Self::MacdSignal | Self::MacdHist => (4, 4),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sma => "ta.sma",
            Self::Ema => "ta.ema",
            Self::Rma => "ta.rma",
            Self::Wma => "ta.wma",
            Self::Vwap => "ta.vwap",
            Self::Rsi => "ta.rsi",
            Self::Macd => "ta.macd",
            Self::MacdSignal => "ta.macd_signal",
            Self::MacdHist => "ta.macd_hist",
            Self::Atr => "ta.atr",
            Self::Tr => "ta.tr",
            Self::Cum => "ta.cum",
            Self::Stdev => "ta.stdev",
            Self::BbUpper => "ta.bb_upper",
            Self::BbLower => "ta.bb_lower",
            Self::Highest => "ta.highest",
            Self::Lowest => "ta.lowest",
            Self::Change => "ta.change",
            Self::Roc => "ta.roc",
            Self::Crossover => "ta.crossover",
            Self::Crossunder => "ta.crossunder",
            Self::Rising => "ta.rising",
            Self::Falling => "ta.falling",
        }
    }
}

impl fmt::Display for TaOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MathOp {
    Abs,
    Min,
    Max,
    Sqrt,
    Log,
    Exp,
    Pow,
    Round,
    Floor,
    Ceil,
    Clamp,
    Nz,
    IsNa,
    Avg,
}

impl MathOp {
    pub fn from_name(name: &str) -> Option<Self> {
        let bare = name.strip_prefix("math.").unwrap_or(name);
        match bare {
            "abs" => Some(Self::Abs),
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            "sqrt" => Some(Self::Sqrt),
            "log" => Some(Self::Log),
            "exp" => Some(Self::Exp),
            "pow" => Some(Self::Pow),
            "round" => Some(Self::Round),
            "floor" => Some(Self::Floor),
            "ceil" => Some(Self::Ceil),
            "clamp" => Some(Self::Clamp),
            "nz" => Some(Self::Nz),
            "na" | "isna" => Some(Self::IsNa),
            "avg" => Some(Self::Avg),
            _ => None,
        }
    }

    pub const fn arity(self) -> (usize, usize) {
        match self {
            Self::Abs
            | Self::Sqrt
            | Self::Log
            | Self::Exp
            | Self::Round
            | Self::Floor
            | Self::Ceil
            | Self::IsNa => (1, 1),
            Self::Nz => (1, 2),
            Self::Pow => (2, 2),
            Self::Clamp => (3, 3),
            Self::Min | Self::Max | Self::Avg => (1, 16),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Abs => "math.abs",
            Self::Min => "math.min",
            Self::Max => "math.max",
            Self::Sqrt => "math.sqrt",
            Self::Log => "math.log",
            Self::Exp => "math.exp",
            Self::Pow => "math.pow",
            Self::Round => "math.round",
            Self::Floor => "math.floor",
            Self::Ceil => "math.ceil",
            Self::Clamp => "math.clamp",
            Self::Nz => "nz",
            Self::IsNa => "na",
            Self::Avg => "math.avg",
        }
    }
}

impl fmt::Display for MathOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
