//! Language-agnostic Trading IR AST shared by PiaScript, Pine Script, and future frontends.

use piavm_abi::{SignalAction, SourceLanguage, Span};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptKind {
    #[default]
    Strategy,
    Indicator,
}

fn default_drawing_cap() -> usize {
    500
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptMeta {
    pub title: String,
    pub kind: ScriptKind,
    pub overlay: bool,
    pub language: SourceLanguage,
    #[serde(default = "default_drawing_cap")]
    pub max_lines_count: usize,
    #[serde(default = "default_drawing_cap")]
    pub max_boxes_count: usize,
    #[serde(default = "default_drawing_cap")]
    pub max_labels_count: usize,
    #[serde(default = "default_drawing_cap")]
    pub max_drawings_count: usize,
}

impl Default for ScriptMeta {
    fn default() -> Self {
        Self {
            title: "Untitled Script".to_string(),
            kind: ScriptKind::Strategy,
            overlay: true,
            language: SourceLanguage::Pia,
            max_lines_count: default_drawing_cap(),
            max_boxes_count: default_drawing_cap(),
            max_labels_count: default_drawing_cap(),
            max_drawings_count: default_drawing_cap(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypeDef {
    pub name: String,
    pub fields: Vec<(String, Option<Expr>)>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FnParam {
    pub name: String,
    #[serde(default)]
    pub default: Option<Expr>,
}

impl FnParam {
    pub fn required(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            default: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub meta: ScriptMeta,
    #[serde(default)]
    pub types: Vec<TypeDef>,
    pub functions: Vec<FnDef>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FnDef {
    pub name: String,
    pub params: Vec<FnParam>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Stmt {
    Let {
        name: String,
        expr: Expr,
        persistent: bool,
        span: Span,
    },
    Assign {
        name: String,
        expr: Expr,
        span: Span,
    },
    FieldAssign {
        object: Expr,
        field: String,
        expr: Expr,
        span: Span,
    },
    TupleLet {
        names: Vec<String>,
        expr: Expr,
        span: Span,
    },
    If {
        cond: Expr,
        then_body: Vec<Stmt>,
        else_body: Vec<Stmt>,
        span: Span,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
        span: Span,
    },
    ForRange {
        var: String,
        start: Expr,
        end: Expr,
        step: Option<Expr>,
        inclusive: bool,
        body: Vec<Stmt>,
        span: Span,
    },
    ForEach {
        index_var: Option<String>,
        elem_var: String,
        iterable: Expr,
        body: Vec<Stmt>,
        span: Span,
    },
    Return {
        expr: Option<Expr>,
        span: Span,
    },
    ExprStmt {
        expr: Expr,
        span: Span,
    },
    Plot {
        expr: Expr,
        title: String,
        color: String,
        span: Span,
    },
    HLine {
        value: Expr,
        title: String,
        color: String,
        span: Span,
    },
    EmitSignal {
        action: SignalAction,
        qty: Option<Expr>,
        stop_loss: Option<Expr>,
        take_profit: Option<Expr>,
        comment: Option<String>,
        span: Span,
    },
    EmitAlert {
        message: Expr,
        span: Span,
    },
    EmitBarColor {
        color: Expr,
        cond: Option<Expr>,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallArg {
    pub name: Option<String>,
    pub expr: Expr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Expr {
    Number(f64, Span),
    Bool(bool, Span),
    Str(String, Span),
    Na(Span),
    Var(String, Span),
    SeriesIndex {
        target: String,
        offset: Box<Expr>,
        span: Span,
    },
    ArrayLit(Vec<Expr>, Span),
    TupleLit(Vec<Expr>, Span),
    Field {
        object: Box<Expr>,
        field: String,
        span: Span,
    },
    MethodCall {
        object: Box<Expr>,
        method: String,
        args: Vec<CallArg>,
        span: Span,
    },
    NewObject {
        type_name: String,
        args: Vec<CallArg>,
        span: Span,
    },
    HostCall {
        callee: String,
        args: Vec<CallArg>,
        span: Span,
    },
    Switch {
        subject: Option<Box<Expr>>,
        arms: Vec<(Option<Expr>, Expr)>,
        span: Span,
    },
    RequestSecurity {
        symbol: Box<Expr>,
        timeframe: Box<Expr>,
        expr: Box<Expr>,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        span: Span,
    },
    Ternary {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
        span: Span,
    },
    Call {
        callee: String,
        args: Vec<Expr>,
        span: Span,
    },
    CallKw {
        callee: String,
        args: Vec<CallArg>,
        span: Span,
    },
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Self::Number(_, s)
            | Self::Bool(_, s)
            | Self::Str(_, s)
            | Self::Na(s)
            | Self::Var(_, s)
            | Self::SeriesIndex { span: s, .. }
            | Self::ArrayLit(_, s)
            | Self::TupleLit(_, s)
            | Self::Field { span: s, .. }
            | Self::MethodCall { span: s, .. }
            | Self::NewObject { span: s, .. }
            | Self::HostCall { span: s, .. }
            | Self::Switch { span: s, .. }
            | Self::RequestSecurity { span: s, .. }
            | Self::Unary { span: s, .. }
            | Self::Binary { span: s, .. }
            | Self::Ternary { span: s, .. }
            | Self::Call { span: s, .. }
            | Self::CallKw { span: s, .. } => *s,
        }
    }
}
