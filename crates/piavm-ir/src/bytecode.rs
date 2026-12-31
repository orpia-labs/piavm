//! Bytecode instruction set and human-readable disassembler for PiaVM.

use std::fmt::Write;

use piavm_abi::{SignalAction, Span};
use serde::{Deserialize, Serialize};

use crate::ast::{BinaryOp, ScriptMeta, UnaryOp};
use crate::builtins::{BuiltinSeries, MathOp, TaOp};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Constant {
    Num(f64),
    Bool(bool),
    Str(String),
    Na,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpCode {
    PushConst(u16),
    Pop,
    Dup,
    LoadBuiltin {
        series: BuiltinSeries,
        indexed: bool,
    },
    LoadVar {
        slot: u16,
        indexed: bool,
    },
    StoreVar(u16),
    InitPersistent {
        slot: u16,
        skip_to: u32,
    },
    LoadLocal(u16),
    StoreLocal(u16),
    InitPersistentLocal {
        slot: u16,
        skip_to: u32,
    },
    StorePersistentLocal(u16),
    MakeArray(u16),
    MakeTuple(u16),
    UnpackTuple(u16),
    ArrayLen,
    ArrayGet,
    NewObject {
        type_idx: u16,
        field_count: u16,
    },
    GetField(u16),
    SetField(u16),
    CallMethodKw {
        name_const: u16,
        pos_argc: u8,
        kw_argc: u8,
    },
    CallHostKw {
        name_const: u16,
        pos_argc: u8,
        kw_argc: u8,
    },
    RequestSecurity {
        fn_idx: u16,
    },
    Unary(UnaryOp),
    Binary(BinaryOp),
    Jump(u32),
    JumpIfFalse(u32),
    CallTa {
        op: TaOp,
        slot: u16,
        argc: u8,
    },
    CallMath {
        op: MathOp,
        argc: u8,
    },
    CallFn {
        fn_idx: u16,
        argc: u8,
    },
    Return,
    EmitPlot {
        plot_idx: u16,
    },
    EmitHLine {
        title_const: u16,
        color_const: u16,
    },
    EmitSignal {
        action: SignalAction,
        has_qty: bool,
        has_sl: bool,
        has_tp: bool,
        comment_const: Option<u16>,
    },
    EmitAlert,
    EmitBarColor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeSchema {
    pub name: String,
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledFn {
    pub name: String,
    pub arity: u8,
    pub local_count: u16,
    pub code: Vec<OpCode>,
    pub spans: Vec<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlotSpec {
    pub title: String,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BytecodeProgram {
    pub meta: ScriptMeta,
    #[serde(default)]
    pub type_schemas: Vec<TypeSchema>,
    pub constants: Vec<Constant>,
    pub var_names: Vec<String>,
    pub plot_specs: Vec<PlotSpec>,
    pub functions: Vec<CompiledFn>,
    pub main: Vec<OpCode>,
    pub main_spans: Vec<Span>,
    pub ta_slot_count: u16,
}

impl BytecodeProgram {
    pub fn disassemble(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "; PiaVM bytecode: \"{}\" ({:?}, lang={:?}, overlay={}, types={}, vars={}, ta_slots={}, plots={})",
            self.meta.title,
            self.meta.kind,
            self.meta.language,
            self.meta.overlay,
            self.type_schemas.len(),
            self.var_names.len(),
            self.ta_slot_count,
            self.plot_specs.len()
        );
        for (i, f) in self.functions.iter().enumerate() {
            let _ = writeln!(
                out,
                "\nfn #{i} {} (arity={}, locals={}):",
                f.name, f.arity, f.local_count
            );
            self.fmt_chunk(&mut out, &f.code);
        }
        let _ = writeln!(out, "\nmain:");
        self.fmt_chunk(&mut out, &self.main);
        out
    }

    fn fmt_chunk(&self, out: &mut String, code: &[OpCode]) {
        for (pc, op) in code.iter().enumerate() {
            let detail = match op {
                OpCode::PushConst(idx) => match self.constants.get(*idx as usize) {
                    Some(Constant::Num(n)) => format!("PUSH_CONST #{idx} ({n})"),
                    Some(Constant::Bool(b)) => format!("PUSH_CONST #{idx} ({b})"),
                    Some(Constant::Str(s)) => format!("PUSH_CONST #{idx} ({s:?})"),
                    Some(Constant::Na) => format!("PUSH_CONST #{idx} (na)"),
                    None => format!("PUSH_CONST #{idx} (?)"),
                },
                OpCode::Pop => "POP".to_string(),
                OpCode::Dup => "DUP".to_string(),
                OpCode::LoadBuiltin { series, indexed } => {
                    if *indexed {
                        format!("LOAD_BUILTIN_IDX {series}")
                    } else {
                        format!("LOAD_BUILTIN {series}")
                    }
                }
                OpCode::LoadVar { slot, indexed } => {
                    let name = self
                        .var_names
                        .get(*slot as usize)
                        .map(String::as_str)
                        .unwrap_or("?");
                    if *indexed {
                        format!("LOAD_VAR_IDX ${slot} ({name})")
                    } else {
                        format!("LOAD_VAR ${slot} ({name})")
                    }
                }
                OpCode::StoreVar(slot) => {
                    let name = self
                        .var_names
                        .get(*slot as usize)
                        .map(String::as_str)
                        .unwrap_or("?");
                    format!("STORE_VAR ${slot} ({name})")
                }
                OpCode::InitPersistent { slot, skip_to } => {
                    format!("INIT_PERSISTENT ${slot} -> @{skip_to}")
                }
                OpCode::LoadLocal(slot) => format!("LOAD_LOCAL #{slot}"),
                OpCode::StoreLocal(slot) => format!("STORE_LOCAL #{slot}"),
                OpCode::InitPersistentLocal { slot, skip_to } => {
                    format!("INIT_PERSISTENT_LOCAL #{slot} -> @{skip_to}")
                }
                OpCode::StorePersistentLocal(slot) => format!("STORE_PERSISTENT_LOCAL #{slot}"),
                OpCode::MakeArray(n) => format!("MAKE_ARRAY {n}"),
                OpCode::MakeTuple(n) => format!("MAKE_TUPLE {n}"),
                OpCode::UnpackTuple(n) => format!("UNPACK_TUPLE {n}"),
                OpCode::ArrayLen => "ARRAY_LEN".to_string(),
                OpCode::ArrayGet => "ARRAY_GET".to_string(),
                OpCode::NewObject {
                    type_idx,
                    field_count,
                } => {
                    let name = self
                        .type_schemas
                        .get(*type_idx as usize)
                        .map(|t| t.name.as_str())
                        .unwrap_or("?");
                    format!("NEW_OBJECT #{type_idx} {name} (fields={field_count})")
                }
                OpCode::GetField(name_const) => format!("GET_FIELD #{name_const}"),
                OpCode::SetField(name_const) => format!("SET_FIELD #{name_const}"),
                OpCode::CallMethodKw {
                    name_const,
                    pos_argc,
                    kw_argc,
                } => format!("CALL_METHOD #{name_const} (pos={pos_argc}, kw={kw_argc})"),
                OpCode::CallHostKw {
                    name_const,
                    pos_argc,
                    kw_argc,
                } => format!("CALL_HOST #{name_const} (pos={pos_argc}, kw={kw_argc})"),
                OpCode::RequestSecurity { fn_idx } => format!("REQUEST_SECURITY fn #{fn_idx}"),
                OpCode::Unary(u) => format!("UNARY {u:?}"),
                OpCode::Binary(b) => format!("BINARY {b:?}"),
                OpCode::Jump(target) => format!("JUMP @{target}"),
                OpCode::JumpIfFalse(target) => format!("JUMP_IF_FALSE @{target}"),
                OpCode::CallTa { op, slot, argc } => {
                    format!("CALL_TA {op} (slot={slot}, argc={argc})")
                }
                OpCode::CallMath { op, argc } => format!("CALL_MATH {op} (argc={argc})"),
                OpCode::CallFn { fn_idx, argc } => {
                    let name = self
                        .functions
                        .get(*fn_idx as usize)
                        .map(|f| f.name.as_str())
                        .unwrap_or("?");
                    format!("CALL_FN #{fn_idx} {name} (argc={argc})")
                }
                OpCode::Return => "RETURN".to_string(),
                OpCode::EmitPlot { plot_idx } => {
                    let title = self
                        .plot_specs
                        .get(*plot_idx as usize)
                        .map(|p| p.title.as_str())
                        .unwrap_or("?");
                    format!("EMIT_PLOT #{plot_idx} ({title:?})")
                }
                OpCode::EmitHLine {
                    title_const,
                    color_const,
                } => format!("EMIT_HLINE title=#{title_const} color=#{color_const}"),
                OpCode::EmitSignal {
                    action,
                    has_qty,
                    has_sl,
                    has_tp,
                    comment_const,
                } => format!(
                    "EMIT_SIGNAL {action} qty={has_qty} sl={has_sl} tp={has_tp} comment={comment_const:?}"
                ),
                OpCode::EmitAlert => "EMIT_ALERT".to_string(),
                OpCode::EmitBarColor => "EMIT_BAR_COLOR".to_string(),
            };
            let _ = writeln!(out, "  {pc:04}: {detail}");
        }
    }
}
