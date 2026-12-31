//! Runtime value representation with Na-propagation and reference-handle semantics.

use piavm_ir::Constant;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Num(f64),
    Bool(bool),
    Str(String),
    Na,
    Array(u32),
    Object(u32),
    Tuple(Vec<Value>),
    Point {
        time: Option<i64>,
        index: Option<i64>,
        price: f64,
    },
    Line(u32),
    Box(u32),
    Label(u32),
    Drawing(u32),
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

    pub fn as_i64(&self) -> Option<i64> {
        self.as_num().map(|n| n.round() as i64)
    }

    pub fn as_str_opt(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Num(n) => n.is_finite() && *n != 0.0,
            Self::Str(s) => !s.is_empty(),
            Self::Na => false,
            _ => true,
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
            Self::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", n as i64)
                } else {
                    format!("{n}")
                }
            }
            Self::Bool(b) => b.to_string(),
            Self::Na => "na".to_string(),
            Self::Array(id) => format!("array#{id}"),
            Self::Object(id) => format!("object#{id}"),
            Self::Tuple(items) => {
                let parts: Vec<String> = items.into_iter().map(Value::into_display_string).collect();
                format!("[{}]", parts.join(", "))
            }
            Self::Point { time, index, price } => {
                format!("point(time={time:?}, index={index:?}, price={price})")
            }
            Self::Line(id) => format!("line#{id}"),
            Self::Box(id) => format!("box#{id}"),
            Self::Label(id) => format!("label#{id}"),
            Self::Drawing(id) => format!("drawing#{id}"),
        }
    }

    pub fn approx_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Na, Self::Na) => true,
            (Self::Num(a), Self::Num(b)) => (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0),
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::Array(a), Self::Array(b)) => a == b,
            (Self::Object(a), Self::Object(b)) => a == b,
            (Self::Line(a), Self::Line(b)) => a == b,
            (Self::Box(a), Self::Box(b)) => a == b,
            (Self::Label(a), Self::Label(b)) => a == b,
            (Self::Drawing(a), Self::Drawing(b)) => a == b,
            _ => false,
        }
    }
}
