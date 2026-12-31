//! Typed Trading IR, static anti-repaint validator, bytecode ISA, and IR compiler.

pub mod ast;
pub mod builtins;
pub mod bytecode;
pub mod compiler;
pub mod validate;

pub use ast::{
    BinaryOp, CallArg, Expr, FnDef, FnParam, Program, ScriptKind, ScriptMeta, Stmt, TypeDef,
    UnaryOp,
};
pub use builtins::{BuiltinSeries, MathOp, TaOp};
pub use bytecode::{BytecodeProgram, CompiledFn, Constant, OpCode, PlotSpec, TypeSchema};
pub use compiler::compile;
pub use validate::validate;
