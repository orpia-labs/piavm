//! Runtime value representation with Na-propagation semantics.

use piavm_ir::Constant;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Num(f64),
    Bool(bool),
    Str(String),
    Na,
}

impl Value {
    pub fn from_constant(c: &Constant) -> Self {
        match c {
            Constant::Num(n) => {
                if n.is_finite() {
                    Self::Num(*n)
                } else {
                    Self::Na
                }
            }
            Constant::Bool(b) => Self::Bool(*b),
            Constant::Str(s) => Self::Str(s.clone()),
            Constant::Na => Self::Na,
        }
    }

    pub fn from_f64(v: f64) -> Self {
        if v.is_finite() {
            Self::Num(v)
        } else {
            Self::Na
        }
    }

    pub fn is_na(&self) -> bool {
        match self {
            Self::Na => true,
            Self::Num(n) => !n.is_finite(),
            _ => false,
        }
    }

    pub fn as_num(&self) -> Option<f64> {
        match self {
            Self::Num(n) if n.is_finite() => Some(*n),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Num(n) => n.is_finite() && *n != 0.0,
            Self::Str(s) => !s.is_empty(),
            Self::Na => false,
        }
    }

    pub fn as_plot_f64(&self) -> Option<f64> {
        match self {
            Self::Num(n) if n.is_finite() => Some(*n),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    pub fn into_display_string(self) -> String {
        match self {
            Self::Str(s) => s,
            Self::Num(n) => format!("{n}"),
            Self::Bool(b) => b.to_string(),
            Self::Na => "na".to_string(),
        }
    }

    pub fn approx_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Na, Self::Na) => true,
            (Self::Num(a), Self::Num(b)) => (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0),
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Str(a), Self::Str(b)) => a == b,
            _ => false,
        }
    }
}
