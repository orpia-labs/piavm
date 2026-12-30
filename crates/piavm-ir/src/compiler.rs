//! Lowering compiler from validated Trading IR (`Program`) to `BytecodeProgram`.

use std::collections::HashMap;

use piavm_abi::{Diagnostic, Span};

use crate::ast::{BinaryOp, Expr, FnDef, Program, Stmt};
use crate::builtins::{BuiltinSeries, MathOp, TaOp};
use crate::bytecode::{BytecodeProgram, CompiledFn, Constant, OpCode, PlotSpec};
use crate::validate::validate;

struct Compiler {
    constants: Vec<Constant>,
    var_names: Vec<String>,
    var_slots: HashMap<String, u16>,
    plot_specs: Vec<PlotSpec>,
    fn_indices: HashMap<String, u16>,
    next_ta_slot: u16,
    diagnostics: Vec<Diagnostic>,
}

struct Chunk {
    code: Vec<OpCode>,
    spans: Vec<Span>,
    locals: Option<HashMap<String, u16>>,
    next_local: u16,
}

impl Chunk {
    fn new_main() -> Self {
        Self {
            code: Vec::new(),
            spans: Vec::new(),
            locals: None,
            next_local: 0,
        }
    }

    fn new_fn(params: &[String]) -> Self {
        let mut locals = HashMap::new();
        for (i, p) in params.iter().enumerate() {
            locals.insert(p.clone(), i as u16);
        }
        let next_local = params.len() as u16;
        Self {
            code: Vec::new(),
            spans: Vec::new(),
            locals: Some(locals),
            next_local,
        }
    }

    fn emit(&mut self, op: OpCode, span: Span) -> usize {
        let idx = self.code.len();
        self.code.push(op);
        self.spans.push(span);
        idx
    }

    fn patch_jump(&mut self, idx: usize, target: u32) {
        match &mut self.code[idx] {
            OpCode::Jump(t) | OpCode::JumpIfFalse(t) | OpCode::InitPersistent { skip_to: t, .. } => {
                *t = target;
            }
            _ => {}
        }
    }

    fn alloc_local(&mut self, name: &str) -> u16 {
        let map = self.locals.as_mut().expect("fn locals");
        if let Some(&slot) = map.get(name) {
            return slot;
        }
        let slot = self.next_local;
        self.next_local += 1;
        map.insert(name.to_string(), slot);
        slot
    }

    fn alloc_anon_local(&mut self) -> u16 {
        let slot = self.next_local;
        self.next_local += 1;
        slot
    }
}

/// Compiles an IR [`Program`] into verified [`BytecodeProgram`].
pub fn compile(program: &Program) -> Result<BytecodeProgram, Vec<Diagnostic>> {
    let mut diags = validate(program);
    if diags.iter().any(Diagnostic::is_error) {
        return Err(diags);
    }

    let mut compiler = Compiler {
        constants: Vec::new(),
        var_names: Vec::new(),
        var_slots: HashMap::new(),
        plot_specs: Vec::new(),
        fn_indices: HashMap::new(),
        next_ta_slot: 0,
        diagnostics: std::mem::take(&mut diags),
    };

    for (i, f) in program.functions.iter().enumerate() {
        compiler.fn_indices.insert(f.name.clone(), i as u16);
    }

    let mut functions = Vec::with_capacity(program.functions.len());
    for f in &program.functions {
        functions.push(compiler.compile_fn(f));
    }

    let mut main = Chunk::new_main();
    compiler.compile_stmts(&program.body, &mut main);

    if compiler.diagnostics.iter().any(Diagnostic::is_error) {
        return Err(compiler.diagnostics);
    }

    Ok(BytecodeProgram {
        meta: program.meta.clone(),
        constants: compiler.constants,
        var_names: compiler.var_names,
        plot_specs: compiler.plot_specs,
        functions,
        main: main.code,
        main_spans: main.spans,
        ta_slot_count: compiler.next_ta_slot,
    })
}

impl Compiler {
    fn add_const(&mut self, c: Constant) -> u16 {
        if let Some(pos) = self.constants.iter().position(|existing| existing == &c) {
            return pos as u16;
        }
        let idx = self.constants.len() as u16;
        self.constants.push(c);
        idx
    }

    fn alloc_var(&mut self, name: &str) -> u16 {
        if let Some(&slot) = self.var_slots.get(name) {
            return slot;
        }
        let slot = self.var_names.len() as u16;
        self.var_names.push(name.to_string());
        self.var_slots.insert(name.to_string(), slot);
        slot
    }

    fn alloc_ta_slot(&mut self) -> u16 {
        let slot = self.next_ta_slot;
        self.next_ta_slot += 1;
        slot
    }

    fn compile_fn(&mut self, f: &FnDef) -> CompiledFn {
        let mut chunk = Chunk::new_fn(&f.params);
        self.compile_stmts(&f.body, &mut chunk);
        let na_idx = self.add_const(Constant::Na);
        chunk.emit(OpCode::PushConst(na_idx), f.span);
        chunk.emit(OpCode::Return, f.span);
        CompiledFn {
            name: f.name.clone(),
            arity: f.params.len() as u8,
            local_count: chunk.next_local,
            code: chunk.code,
            spans: chunk.spans,
        }
    }

    fn compile_stmts(&mut self, stmts: &[Stmt], chunk: &mut Chunk) {
        for stmt in stmts {
            self.compile_stmt(stmt, chunk);
        }
    }

    fn compile_stmt(&mut self, stmt: &Stmt, chunk: &mut Chunk) {
        match stmt {
            Stmt::Let {
                name,
                expr,
                persistent,
                span,
            } => {
                if chunk.locals.is_some() {
                    let slot = chunk.alloc_local(name);
                    self.compile_expr(expr, chunk);
                    chunk.emit(OpCode::StoreLocal(slot), *span);
                } else {
                    let slot = self.alloc_var(name);
                    if *persistent {
                        let jump_idx =
                            chunk.emit(OpCode::InitPersistent { slot, skip_to: 0 }, *span);
                        self.compile_expr(expr, chunk);
                        chunk.emit(OpCode::StoreVar(slot), *span);
                        let end = chunk.code.len() as u32;
                        chunk.patch_jump(jump_idx, end);
                    } else {
                        self.compile_expr(expr, chunk);
                        chunk.emit(OpCode::StoreVar(slot), *span);
                    }
                }
            }
            Stmt::Assign { name, expr, span } => {
                if let Some(locals) = &chunk.locals {
                    if let Some(&slot) = locals.get(name) {
                        self.compile_expr(expr, chunk);
                        chunk.emit(OpCode::StoreLocal(slot), *span);
                        return;
                    }
                }
                let slot = self.alloc_var(name);
                self.compile_expr(expr, chunk);
                chunk.emit(OpCode::StoreVar(slot), *span);
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
                span,
            } => {
                self.compile_expr(cond, chunk);
                let jf = chunk.emit(OpCode::JumpIfFalse(0), *span);
                self.compile_stmts(then_body, chunk);
                if else_body.is_empty() {
                    let end = chunk.code.len() as u32;
                    chunk.patch_jump(jf, end);
                } else {
                    let jend = chunk.emit(OpCode::Jump(0), *span);
                    let else_start = chunk.code.len() as u32;
                    chunk.patch_jump(jf, else_start);
                    self.compile_stmts(else_body, chunk);
                    let end = chunk.code.len() as u32;
                    chunk.patch_jump(jend, end);
                }
            }
            Stmt::While { cond, body, span } => {
                let loop_start = chunk.code.len() as u32;
                self.compile_expr(cond, chunk);
                let jf = chunk.emit(OpCode::JumpIfFalse(0), *span);
                self.compile_stmts(body, chunk);
                chunk.emit(OpCode::Jump(loop_start), *span);
                let end = chunk.code.len() as u32;
                chunk.patch_jump(jf, end);
            }
            Stmt::ForRange {
                var,
                start,
                end,
                step,
                inclusive,
                body,
                span,
            } => {
                let in_fn = chunk.locals.is_some();
                let (var_slot, end_slot, step_slot) = if in_fn {
                    let v = chunk.alloc_local(var);
                    let e = chunk.alloc_anon_local();
                    let s = chunk.alloc_anon_local();
                    (v, e, s)
                } else {
                    let v = self.alloc_var(var);
                    let e = self.alloc_var(&format!("__for_end_{}", self.var_names.len()));
                    let s = self.alloc_var(&format!("__for_step_{}", self.var_names.len()));
                    (v, e, s)
                };

                self.compile_expr(start, chunk);
                chunk.emit(
                    if in_fn {
                        OpCode::StoreLocal(var_slot)
                    } else {
                        OpCode::StoreVar(var_slot)
                    },
                    *span,
                );
                self.compile_expr(end, chunk);
                chunk.emit(
                    if in_fn {
                        OpCode::StoreLocal(end_slot)
                    } else {
                        OpCode::StoreVar(end_slot)
                    },
                    *span,
                );
                if let Some(step_expr) = step {
                    self.compile_expr(step_expr, chunk);
                } else {
                    let one = self.add_const(Constant::Num(1.0));
                    chunk.emit(OpCode::PushConst(one), *span);
                }
                chunk.emit(
                    if in_fn {
                        OpCode::StoreLocal(step_slot)
                    } else {
                        OpCode::StoreVar(step_slot)
                    },
                    *span,
                );

                let loop_start = chunk.code.len() as u32;
                chunk.emit(
                    if in_fn {
                        OpCode::LoadLocal(var_slot)
                    } else {
                        OpCode::LoadVar {
                            slot: var_slot,
                            indexed: false,
                        }
                    },
                    *span,
                );
                chunk.emit(
                    if in_fn {
                        OpCode::LoadLocal(end_slot)
                    } else {
                        OpCode::LoadVar {
                            slot: end_slot,
                            indexed: false,
                        }
                    },
                    *span,
                );
                chunk.emit(
                    OpCode::Binary(if *inclusive {
                        BinaryOp::Le
                    } else {
                        BinaryOp::Lt
                    }),
                    *span,
                );
                let jf = chunk.emit(OpCode::JumpIfFalse(0), *span);

                self.compile_stmts(body, chunk);

                chunk.emit(
                    if in_fn {
                        OpCode::LoadLocal(var_slot)
                    } else {
                        OpCode::LoadVar {
                            slot: var_slot,
                            indexed: false,
                        }
                    },
                    *span,
                );
                chunk.emit(
                    if in_fn {
                        OpCode::LoadLocal(step_slot)
                    } else {
                        OpCode::LoadVar {
                            slot: step_slot,
                            indexed: false,
                        }
                    },
                    *span,
                );
                chunk.emit(OpCode::Binary(BinaryOp::Add), *span);
                chunk.emit(
                    if in_fn {
                        OpCode::StoreLocal(var_slot)
                    } else {
                        OpCode::StoreVar(var_slot)
                    },
                    *span,
                );
                chunk.emit(OpCode::Jump(loop_start), *span);
                let end_pc = chunk.code.len() as u32;
                chunk.patch_jump(jf, end_pc);
            }
            Stmt::Return { expr, span } => {
                if let Some(e) = expr {
                    self.compile_expr(e, chunk);
                } else {
                    let na_idx = self.add_const(Constant::Na);
                    chunk.emit(OpCode::PushConst(na_idx), *span);
                }
                chunk.emit(OpCode::Return, *span);
            }
            Stmt::ExprStmt { expr, span } => {
                self.compile_expr(expr, chunk);
                chunk.emit(OpCode::Pop, *span);
            }
            Stmt::Plot {
                expr,
                title,
                color,
                span,
            } => {
                let plot_idx = self.plot_specs.len() as u16;
                self.plot_specs.push(PlotSpec {
                    title: title.clone(),
                    color: color.clone(),
                });
                self.compile_expr(expr, chunk);
                chunk.emit(OpCode::EmitPlot { plot_idx }, *span);
            }
            Stmt::HLine {
                value,
                title,
                color,
                span,
            } => {
                let title_const = self.add_const(Constant::Str(title.clone()));
                let color_const = self.add_const(Constant::Str(color.clone()));
                self.compile_expr(value, chunk);
                chunk.emit(
                    OpCode::EmitHLine {
                        title_const,
                        color_const,
                    },
                    *span,
                );
            }
            Stmt::EmitSignal {
                action,
                qty,
                stop_loss,
                take_profit,
                comment,
                span,
            } => {
                if let Some(q) = qty {
                    self.compile_expr(q, chunk);
                }
                if let Some(sl) = stop_loss {
                    self.compile_expr(sl, chunk);
                }
                if let Some(tp) = take_profit {
                    self.compile_expr(tp, chunk);
                }
                let comment_const = comment
                    .as_ref()
                    .map(|c| self.add_const(Constant::Str(c.clone())));
                chunk.emit(
                    OpCode::EmitSignal {
                        action: *action,
                        has_qty: qty.is_some(),
                        has_sl: stop_loss.is_some(),
                        has_tp: take_profit.is_some(),
                        comment_const,
                    },
                    *span,
                );
            }
            Stmt::EmitAlert { message, span } => {
                self.compile_expr(message, chunk);
                chunk.emit(OpCode::EmitAlert, *span);
            }
        }
    }

    fn compile_expr(&mut self, expr: &Expr, chunk: &mut Chunk) {
        match expr {
            Expr::Number(n, span) => {
                let idx = self.add_const(Constant::Num(*n));
                chunk.emit(OpCode::PushConst(idx), *span);
            }
            Expr::Bool(b, span) => {
                let idx = self.add_const(Constant::Bool(*b));
                chunk.emit(OpCode::PushConst(idx), *span);
            }
            Expr::Str(s, span) => {
                let idx = self.add_const(Constant::Str(s.clone()));
                chunk.emit(OpCode::PushConst(idx), *span);
            }
            Expr::Na(span) => {
                let idx = self.add_const(Constant::Na);
                chunk.emit(OpCode::PushConst(idx), *span);
            }
            Expr::Var(name, span) => {
                if let Some(locals) = &chunk.locals {
                    if let Some(&slot) = locals.get(name) {
                        chunk.emit(OpCode::LoadLocal(slot), *span);
                        return;
                    }
                }
                if let Some(series) = BuiltinSeries::from_name(name) {
                    chunk.emit(
                        OpCode::LoadBuiltin {
                            series,
                            indexed: false,
                        },
                        *span,
                    );
                } else if let Some(&slot) = self.var_slots.get(name) {
                    chunk.emit(
                        OpCode::LoadVar {
                            slot,
                            indexed: false,
                        },
                        *span,
                    );
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "E1006",
                        format!("Undefined variable '{name}'"),
                        Some(*span),
                    ));
                    let na_idx = self.add_const(Constant::Na);
                    chunk.emit(OpCode::PushConst(na_idx), *span);
                }
            }
            Expr::SeriesIndex {
                target,
                offset,
                span,
            } => {
                self.compile_expr(offset, chunk);
                if let Some(series) = BuiltinSeries::from_name(target) {
                    chunk.emit(
                        OpCode::LoadBuiltin {
                            series,
                            indexed: true,
                        },
                        *span,
                    );
                } else if let Some(&slot) = self.var_slots.get(target) {
                    chunk.emit(
                        OpCode::LoadVar {
                            slot,
                            indexed: true,
                        },
                        *span,
                    );
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "E1006",
                        format!("Undefined series variable '{target}'"),
                        Some(*span),
                    ));
                    chunk.emit(OpCode::Pop, *span);
                    let na_idx = self.add_const(Constant::Na);
                    chunk.emit(OpCode::PushConst(na_idx), *span);
                }
            }
            Expr::Unary { op, expr, span } => {
                self.compile_expr(expr, chunk);
                chunk.emit(OpCode::Unary(*op), *span);
            }
            Expr::Binary { op, lhs, rhs, span } => match op {
                BinaryOp::And => {
                    self.compile_expr(lhs, chunk);
                    chunk.emit(OpCode::Dup, *span);
                    let jf = chunk.emit(OpCode::JumpIfFalse(0), *span);
                    chunk.emit(OpCode::Pop, *span);
                    self.compile_expr(rhs, chunk);
                    let end = chunk.code.len() as u32;
                    chunk.patch_jump(jf, end);
                }
                BinaryOp::Or => {
                    self.compile_expr(lhs, chunk);
                    chunk.emit(OpCode::Dup, *span);
                    chunk.emit(OpCode::Unary(crate::ast::UnaryOp::Not), *span);
                    let jf = chunk.emit(OpCode::JumpIfFalse(0), *span);
                    chunk.emit(OpCode::Pop, *span);
                    self.compile_expr(rhs, chunk);
                    let end = chunk.code.len() as u32;
                    chunk.patch_jump(jf, end);
                }
                _ => {
                    self.compile_expr(lhs, chunk);
                    self.compile_expr(rhs, chunk);
                    chunk.emit(OpCode::Binary(*op), *span);
                }
            },
            Expr::Ternary {
                cond,
                then_expr,
                else_expr,
                span,
            } => {
                self.compile_expr(cond, chunk);
                let jf = chunk.emit(OpCode::JumpIfFalse(0), *span);
                self.compile_expr(then_expr, chunk);
                let jend = chunk.emit(OpCode::Jump(0), *span);
                let else_start = chunk.code.len() as u32;
                chunk.patch_jump(jf, else_start);
                self.compile_expr(else_expr, chunk);
                let end = chunk.code.len() as u32;
                chunk.patch_jump(jend, end);
            }
            Expr::Call { callee, args, span } => {
                for arg in args {
                    self.compile_expr(arg, chunk);
                }
                if let Some(op) = TaOp::from_name(callee) {
                    let slot = self.alloc_ta_slot();
                    chunk.emit(
                        OpCode::CallTa {
                            op,
                            slot,
                            argc: args.len() as u8,
                        },
                        *span,
                    );
                } else if let Some(op) = MathOp::from_name(callee) {
                    chunk.emit(
                        OpCode::CallMath {
                            op,
                            argc: args.len() as u8,
                        },
                        *span,
                    );
                } else if let Some(&fn_idx) = self.fn_indices.get(callee) {
                    chunk.emit(
                        OpCode::CallFn {
                            fn_idx,
                            argc: args.len() as u8,
                        },
                        *span,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::ScriptMeta;

    #[test]
    fn rejects_negative_lookahead_indexing() {
        let s = Span::new(1, 1, 9);
        let program = Program {
            meta: ScriptMeta::default(),
            functions: vec![],
            body: vec![Stmt::Let {
                name: "x".into(),
                expr: Expr::SeriesIndex {
                    target: "close".into(),
                    offset: Box::new(Expr::Unary {
                        op: crate::ast::UnaryOp::Neg,
                        expr: Box::new(Expr::Number(1.0, s)),
                        span: s,
                    }),
                    span: s,
                },
                persistent: false,
                span: s,
            }],
        };
        let errs = compile(&program).expect_err("negative offset must fail");
        assert!(errs.iter().any(|d| d.code == "E1001"));
    }

    #[test]
    fn compiles_and_disassembles_basic_program() {
        let s = Span::new(1, 1, 5);
        let program = Program {
            meta: ScriptMeta {
                title: "Demo".into(),
                ..Default::default()
            },
            functions: vec![],
            body: vec![
                Stmt::Let {
                    name: "fast".into(),
                    expr: Expr::Call {
                        callee: "ema".into(),
                        args: vec![Expr::Var("close".into(), s), Expr::Number(9.0, s)],
                        span: s,
                    },
                    persistent: false,
                    span: s,
                },
                Stmt::Plot {
                    expr: Expr::Var("fast".into(), s),
                    title: "Fast".into(),
                    color: "#2962ff".into(),
                    span: s,
                },
            ],
        };
        let bc = compile(&program).expect("compile ok");
        let asm = bc.disassemble();
        assert!(asm.contains("CALL_TA ta.ema"));
        assert!(asm.contains("EMIT_PLOT #0"));
    }
}
