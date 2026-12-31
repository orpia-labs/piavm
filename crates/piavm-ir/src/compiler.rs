//! Lowering compiler from validated Trading IR (`Program`) to `BytecodeProgram`.

use std::collections::{HashMap, HashSet};

use piavm_abi::{Diagnostic, Span};

use crate::ast::{BinaryOp, CallArg, Expr, FnDef, FnParam, Program, Stmt, TypeDef};
use crate::builtins::{BuiltinSeries, MathOp, TaOp};
use crate::bytecode::{BytecodeProgram, CompiledFn, Constant, OpCode, PlotSpec, TypeSchema};
use crate::validate::validate;

struct Compiler {
    constants: Vec<Constant>,
    type_schemas: Vec<TypeSchema>,
    type_defs: HashMap<String, (u16, TypeDef)>,
    var_names: Vec<String>,
    var_slots: HashMap<String, u16>,
    plot_specs: Vec<PlotSpec>,
    fn_indices: HashMap<String, u16>,
    fn_params: HashMap<String, Vec<FnParam>>,
    base_fn_count: usize,
    extra_functions: Vec<CompiledFn>,
    next_ta_slot: u16,
    anon_counter: usize,
    diagnostics: Vec<Diagnostic>,
}

struct Chunk {
    code: Vec<OpCode>,
    spans: Vec<Span>,
    locals: Option<HashMap<String, u16>>,
    persistent_locals: HashSet<u16>,
    next_local: u16,
}

impl Chunk {
    fn new_main() -> Self {
        Self {
            code: Vec::new(),
            spans: Vec::new(),
            locals: None,
            persistent_locals: HashSet::new(),
            next_local: 0,
        }
    }

    fn new_fn(params: &[FnParam]) -> Self {
        let mut locals = HashMap::new();
        for (i, p) in params.iter().enumerate() {
            locals.insert(p.name.clone(), i as u16);
        }
        let next_local = params.len() as u16;
        Self {
            code: Vec::new(),
            spans: Vec::new(),
            locals: Some(locals),
            persistent_locals: HashSet::new(),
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
            OpCode::Jump(t)
            | OpCode::JumpIfFalse(t)
            | OpCode::InitPersistent { skip_to: t, .. }
            | OpCode::InitPersistentLocal { skip_to: t, .. } => {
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

    let mut type_schemas = Vec::with_capacity(program.types.len());
    let mut type_defs = HashMap::new();
    for (idx, ty) in program.types.iter().enumerate() {
        type_schemas.push(TypeSchema {
            name: ty.name.clone(),
            fields: ty.fields.iter().map(|(n, _)| n.clone()).collect(),
        });
        type_defs.insert(ty.name.clone(), (idx as u16, ty.clone()));
    }

    let mut compiler = Compiler {
        constants: Vec::new(),
        type_schemas,
        type_defs,
        var_names: Vec::new(),
        var_slots: HashMap::new(),
        plot_specs: Vec::new(),
        fn_indices: HashMap::new(),
        fn_params: HashMap::new(),
        base_fn_count: program.functions.len(),
        extra_functions: Vec::new(),
        next_ta_slot: 0,
        anon_counter: 0,
        diagnostics: std::mem::take(&mut diags),
    };

    for (i, f) in program.functions.iter().enumerate() {
        compiler.fn_indices.insert(f.name.clone(), i as u16);
        compiler.fn_params.insert(f.name.clone(), f.params.clone());
    }

    // Pre-declare all global variable slots so functions compiled ahead of `main`
    // can read and mutate top-level Pine variables and constants.
    compiler.predeclare_globals(&program.body);

    let mut functions = Vec::with_capacity(program.functions.len());
    for f in &program.functions {
        functions.push(compiler.compile_fn(f));
    }

    let mut main = Chunk::new_main();
    compiler.compile_stmts(&program.body, &mut main);
    functions.extend(compiler.extra_functions);

    if compiler.diagnostics.iter().any(Diagnostic::is_error) {
        return Err(compiler.diagnostics);
    }

    Ok(BytecodeProgram {
        meta: program.meta.clone(),
        type_schemas: compiler.type_schemas,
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

    fn alloc_anon_var(&mut self, prefix: &str) -> u16 {
        let id = self.anon_counter;
        self.anon_counter += 1;
        self.alloc_var(&format!("{prefix}_{id}"))
    }

    fn alloc_ta_slot(&mut self) -> u16 {
        let slot = self.next_ta_slot;
        self.next_ta_slot += 1;
        slot
    }

    fn predeclare_globals(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            match stmt {
                Stmt::Let { name, .. } | Stmt::Assign { name, .. } => {
                    self.alloc_var(name);
                }
                Stmt::TupleLet { names, .. } => {
                    for name in names {
                        self.alloc_var(name);
                    }
                }
                Stmt::If {
                    then_body,
                    else_body,
                    ..
                } => {
                    self.predeclare_globals(then_body);
                    self.predeclare_globals(else_body);
                }
                Stmt::While { body, .. } => self.predeclare_globals(body),
                Stmt::ForRange { var, body, .. } => {
                    self.alloc_var(var);
                    self.predeclare_globals(body);
                }
                Stmt::ForEach {
                    index_var,
                    elem_var,
                    body,
                    ..
                } => {
                    if let Some(iv) = index_var {
                        self.alloc_var(iv);
                    }
                    self.alloc_var(elem_var);
                    self.predeclare_globals(body);
                }
                _ => {}
            }
        }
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
                    if *persistent {
                        chunk.persistent_locals.insert(slot);
                        let jump_idx =
                            chunk.emit(OpCode::InitPersistentLocal { slot, skip_to: 0 }, *span);
                        self.compile_expr(expr, chunk);
                        chunk.emit(OpCode::StorePersistentLocal(slot), *span);
                        let end = chunk.code.len() as u32;
                        chunk.patch_jump(jump_idx, end);
                    } else {
                        self.compile_expr(expr, chunk);
                        chunk.emit(OpCode::StoreLocal(slot), *span);
                    }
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
                        let op = if chunk.persistent_locals.contains(&slot) {
                            OpCode::StorePersistentLocal(slot)
                        } else {
                            OpCode::StoreLocal(slot)
                        };
                        chunk.emit(op, *span);
                        return;
                    }
                }
                let slot = self.alloc_var(name);
                self.compile_expr(expr, chunk);
                chunk.emit(OpCode::StoreVar(slot), *span);
            }
            Stmt::FieldAssign {
                object,
                field,
                expr,
                span,
            } => {
                self.compile_expr(object, chunk);
                self.compile_expr(expr, chunk);
                let field_const = self.add_const(Constant::Str(field.clone()));
                chunk.emit(OpCode::SetField(field_const), *span);
            }
            Stmt::TupleLet { names, expr, span } => {
                self.compile_expr(expr, chunk);
                chunk.emit(OpCode::UnpackTuple(names.len() as u16), *span);
                for name in names {
                    if chunk.locals.is_some() {
                        let slot = chunk.alloc_local(name);
                        chunk.emit(OpCode::StoreLocal(slot), *span);
                    } else {
                        let slot = self.alloc_var(name);
                        chunk.emit(OpCode::StoreVar(slot), *span);
                    }
                }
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
                    (
                        chunk.alloc_local(var),
                        chunk.alloc_anon_local(),
                        chunk.alloc_anon_local(),
                    )
                } else {
                    (
                        self.alloc_var(var),
                        self.alloc_anon_var("__for_end"),
                        self.alloc_anon_var("__for_step"),
                    )
                };

                self.compile_expr(start, chunk);
                Self::emit_store(chunk, in_fn, var_slot, *span);
                self.compile_expr(end, chunk);
                Self::emit_store(chunk, in_fn, end_slot, *span);
                if let Some(step_expr) = step {
                    self.compile_expr(step_expr, chunk);
                } else {
                    let one = self.add_const(Constant::Num(1.0));
                    chunk.emit(OpCode::PushConst(one), *span);
                }
                Self::emit_store(chunk, in_fn, step_slot, *span);

                let loop_start = chunk.code.len() as u32;
                Self::emit_load(chunk, in_fn, var_slot, *span);
                Self::emit_load(chunk, in_fn, end_slot, *span);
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

                Self::emit_load(chunk, in_fn, var_slot, *span);
                Self::emit_load(chunk, in_fn, step_slot, *span);
                chunk.emit(OpCode::Binary(BinaryOp::Add), *span);
                Self::emit_store(chunk, in_fn, var_slot, *span);
                chunk.emit(OpCode::Jump(loop_start), *span);
                let end_pc = chunk.code.len() as u32;
                chunk.patch_jump(jf, end_pc);
            }
            Stmt::ForEach {
                index_var,
                elem_var,
                iterable,
                body,
                span,
            } => {
                let in_fn = chunk.locals.is_some();
                let (arr_slot, idx_slot, elem_slot, user_idx_slot) = if in_fn {
                    (
                        chunk.alloc_anon_local(),
                        chunk.alloc_anon_local(),
                        chunk.alloc_local(elem_var),
                        index_var.as_deref().map(|n| chunk.alloc_local(n)),
                    )
                } else {
                    (
                        self.alloc_anon_var("__fe_arr"),
                        self.alloc_anon_var("__fe_idx"),
                        self.alloc_var(elem_var),
                        index_var.as_deref().map(|n| self.alloc_var(n)),
                    )
                };

                self.compile_expr(iterable, chunk);
                Self::emit_store(chunk, in_fn, arr_slot, *span);
                let zero = self.add_const(Constant::Num(0.0));
                chunk.emit(OpCode::PushConst(zero), *span);
                Self::emit_store(chunk, in_fn, idx_slot, *span);

                let loop_start = chunk.code.len() as u32;
                Self::emit_load(chunk, in_fn, idx_slot, *span);
                Self::emit_load(chunk, in_fn, arr_slot, *span);
                chunk.emit(OpCode::ArrayLen, *span);
                chunk.emit(OpCode::Binary(BinaryOp::Lt), *span);
                let jf = chunk.emit(OpCode::JumpIfFalse(0), *span);

                if let Some(u_idx) = user_idx_slot {
                    Self::emit_load(chunk, in_fn, idx_slot, *span);
                    Self::emit_store(chunk, in_fn, u_idx, *span);
                }
                Self::emit_load(chunk, in_fn, arr_slot, *span);
                Self::emit_load(chunk, in_fn, idx_slot, *span);
                chunk.emit(OpCode::ArrayGet, *span);
                Self::emit_store(chunk, in_fn, elem_slot, *span);

                self.compile_stmts(body, chunk);

                Self::emit_load(chunk, in_fn, idx_slot, *span);
                let one = self.add_const(Constant::Num(1.0));
                chunk.emit(OpCode::PushConst(one), *span);
                chunk.emit(OpCode::Binary(BinaryOp::Add), *span);
                Self::emit_store(chunk, in_fn, idx_slot, *span);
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
            Stmt::EmitBarColor { color, cond, span } => {
                if let Some(c) = cond {
                    self.compile_expr(c, chunk);
                    let jf = chunk.emit(OpCode::JumpIfFalse(0), *span);
                    self.compile_expr(color, chunk);
                    chunk.emit(OpCode::EmitBarColor, *span);
                    let end = chunk.code.len() as u32;
                    chunk.patch_jump(jf, end);
                } else {
                    self.compile_expr(color, chunk);
                    chunk.emit(OpCode::EmitBarColor, *span);
                }
            }
        }
    }

    fn emit_load(chunk: &mut Chunk, in_fn: bool, slot: u16, span: Span) {
        if in_fn {
            chunk.emit(OpCode::LoadLocal(slot), span);
        } else {
            chunk.emit(
                OpCode::LoadVar {
                    slot,
                    indexed: false,
                },
                span,
            );
        }
    }

    fn emit_store(chunk: &mut Chunk, in_fn: bool, slot: u16, span: Span) {
        if in_fn {
            chunk.emit(OpCode::StoreLocal(slot), span);
        } else {
            chunk.emit(OpCode::StoreVar(slot), span);
        }
    }

    fn compile_kw_args(&mut self, args: &[CallArg], chunk: &mut Chunk) -> (u8, u8) {
        let mut pos_args = Vec::new();
        let mut kw_args = Vec::new();
        for arg in args {
            if let Some(name) = &arg.name {
                kw_args.push((name.clone(), &arg.expr));
            } else {
                pos_args.push(&arg.expr);
            }
        }
        for expr in &pos_args {
            self.compile_expr(expr, chunk);
        }
        for (name, expr) in &kw_args {
            let name_const = self.add_const(Constant::Str(name.clone()));
            chunk.emit(OpCode::PushConst(name_const), expr.span());
            self.compile_expr(expr, chunk);
        }
        (pos_args.len() as u8, kw_args.len() as u8)
    }

    fn compile_user_fn_call(
        &mut self,
        callee: &str,
        args: &[CallArg],
        span: Span,
        chunk: &mut Chunk,
    ) {
        let Some(&fn_idx) = self.fn_indices.get(callee) else {
            return;
        };
        let params = self
            .fn_params
            .get(callee)
            .cloned()
            .unwrap_or_default();
        let mut bound: Vec<Option<Expr>> = vec![None; params.len()];
        let mut pos_idx = 0usize;
        for arg in args {
            if let Some(name) = &arg.name {
                if let Some(slot) = params.iter().position(|p| &p.name == name) {
                    bound[slot] = Some(arg.expr.clone());
                }
            } else if pos_idx < bound.len() {
                bound[pos_idx] = Some(arg.expr.clone());
                pos_idx += 1;
            }
        }
        for (i, slot) in bound.into_iter().enumerate() {
            if let Some(expr) = slot {
                self.compile_expr(&expr, chunk);
            } else if let Some(def) = &params[i].default {
                self.compile_expr(def, chunk);
            } else {
                let na_idx = self.add_const(Constant::Na);
                chunk.emit(OpCode::PushConst(na_idx), span);
            }
        }
        chunk.emit(
            OpCode::CallFn {
                fn_idx,
                argc: params.len() as u8,
            },
            span,
        );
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
                if let Some(locals) = &chunk.locals {
                    if let Some(&slot) = locals.get(target) {
                        // Local scalar indexed as `x[0]` returns local; non-zero returns na.
                        chunk.emit(OpCode::Pop, *span);
                        chunk.emit(OpCode::LoadLocal(slot), *span);
                        return;
                    }
                }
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
            Expr::ArrayLit(items, span) => {
                for item in items {
                    self.compile_expr(item, chunk);
                }
                chunk.emit(OpCode::MakeArray(items.len() as u16), *span);
            }
            Expr::TupleLit(items, span) => {
                for item in items {
                    self.compile_expr(item, chunk);
                }
                chunk.emit(OpCode::MakeTuple(items.len() as u16), *span);
            }
            Expr::Field {
                object,
                field,
                span,
            } => {
                self.compile_expr(object, chunk);
                let field_const = self.add_const(Constant::Str(field.clone()));
                chunk.emit(OpCode::GetField(field_const), *span);
            }
            Expr::MethodCall {
                object,
                method,
                args,
                span,
            } => {
                self.compile_expr(object, chunk);
                let (pos_argc, kw_argc) = self.compile_kw_args(args, chunk);
                let name_const = self.add_const(Constant::Str(method.clone()));
                chunk.emit(
                    OpCode::CallMethodKw {
                        name_const,
                        pos_argc,
                        kw_argc,
                    },
                    *span,
                );
            }
            Expr::NewObject {
                type_name,
                args,
                span,
            } => {
                let Some((type_idx, ty_def)) = self.type_defs.get(type_name).cloned() else {
                    return;
                };
                let mut bound: Vec<Option<Expr>> = vec![None; ty_def.fields.len()];
                let mut pos_idx = 0usize;
                for arg in args {
                    if let Some(name) = &arg.name {
                        if let Some(slot) = ty_def.fields.iter().position(|(f, _)| f == name) {
                            bound[slot] = Some(arg.expr.clone());
                        }
                    } else if pos_idx < bound.len() {
                        bound[pos_idx] = Some(arg.expr.clone());
                        pos_idx += 1;
                    }
                }
                for (i, slot) in bound.into_iter().enumerate() {
                    if let Some(expr) = slot {
                        self.compile_expr(&expr, chunk);
                    } else if let Some(def) = &ty_def.fields[i].1 {
                        self.compile_expr(def, chunk);
                    } else {
                        let na_idx = self.add_const(Constant::Na);
                        chunk.emit(OpCode::PushConst(na_idx), *span);
                    }
                }
                chunk.emit(
                    OpCode::NewObject {
                        type_idx,
                        field_count: ty_def.fields.len() as u16,
                    },
                    *span,
                );
            }
            Expr::HostCall { callee, args, span } => {
                let (pos_argc, kw_argc) = self.compile_kw_args(args, chunk);
                let name_const = self.add_const(Constant::Str(callee.clone()));
                chunk.emit(
                    OpCode::CallHostKw {
                        name_const,
                        pos_argc,
                        kw_argc,
                    },
                    *span,
                );
            }
            Expr::Switch {
                subject,
                arms,
                span,
            } => {
                let in_fn = chunk.locals.is_some();
                let subj_slot = if let Some(subj) = subject {
                    let s = if in_fn {
                        chunk.alloc_anon_local()
                    } else {
                        self.alloc_anon_var("__sw")
                    };
                    self.compile_expr(subj, chunk);
                    Self::emit_store(chunk, in_fn, s, *span);
                    Some(s)
                } else {
                    None
                };

                let mut end_jumps = Vec::new();
                let mut has_default = false;
                for (pat, val) in arms {
                    if let Some(pat_expr) = pat {
                        if let Some(s) = subj_slot {
                            Self::emit_load(chunk, in_fn, s, pat_expr.span());
                            self.compile_expr(pat_expr, chunk);
                            chunk.emit(OpCode::Binary(BinaryOp::Eq), pat_expr.span());
                        } else {
                            self.compile_expr(pat_expr, chunk);
                        }
                        let jf = chunk.emit(OpCode::JumpIfFalse(0), pat_expr.span());
                        self.compile_expr(val, chunk);
                        end_jumps.push(chunk.emit(OpCode::Jump(0), val.span()));
                        let next = chunk.code.len() as u32;
                        chunk.patch_jump(jf, next);
                    } else {
                        has_default = true;
                        self.compile_expr(val, chunk);
                        end_jumps.push(chunk.emit(OpCode::Jump(0), val.span()));
                    }
                }
                if !has_default {
                    let na_idx = self.add_const(Constant::Na);
                    chunk.emit(OpCode::PushConst(na_idx), *span);
                }
                let end = chunk.code.len() as u32;
                for j in end_jumps {
                    chunk.patch_jump(j, end);
                }
            }
            Expr::RequestSecurity {
                symbol: _,
                timeframe,
                expr: body,
                span,
            } => {
                let extra_idx = self.extra_functions.len();
                let fn_idx = (self.base_fn_count + extra_idx) as u16;
                self.extra_functions.push(CompiledFn {
                    name: format!("__sec_{extra_idx}"),
                    arity: 0,
                    local_count: 0,
                    code: Vec::new(),
                    spans: Vec::new(),
                });
                let mut sec_chunk = Chunk::new_fn(&[]);
                self.compile_expr(body, &mut sec_chunk);
                sec_chunk.emit(OpCode::Return, *span);
                self.extra_functions[extra_idx] = CompiledFn {
                    name: format!("__sec_{extra_idx}"),
                    arity: 0,
                    local_count: sec_chunk.next_local,
                    code: sec_chunk.code,
                    spans: sec_chunk.spans,
                };
                self.compile_expr(timeframe, chunk);
                chunk.emit(OpCode::RequestSecurity { fn_idx }, *span);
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
                if let Some(op) = TaOp::from_name(callee) {
                    for arg in args {
                        self.compile_expr(arg, chunk);
                    }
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
                    for arg in args {
                        self.compile_expr(arg, chunk);
                    }
                    chunk.emit(
                        OpCode::CallMath {
                            op,
                            argc: args.len() as u8,
                        },
                        *span,
                    );
                } else {
                    let wrapped: Vec<CallArg> = args
                        .iter()
                        .cloned()
                        .map(|expr| CallArg { name: None, expr })
                        .collect();
                    self.compile_user_fn_call(callee, &wrapped, *span, chunk);
                }
            }
            Expr::CallKw { callee, args, span } => {
                if let Some(op) = TaOp::from_name(callee) {
                    for arg in args {
                        self.compile_expr(&arg.expr, chunk);
                    }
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
                    for arg in args {
                        self.compile_expr(&arg.expr, chunk);
                    }
                    chunk.emit(
                        OpCode::CallMath {
                            op,
                            argc: args.len() as u8,
                        },
                        *span,
                    );
                } else {
                    self.compile_user_fn_call(callee, args, *span, chunk);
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
            types: vec![],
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
    fn disassembler_outputs_readable_instructions() {
        let s = Span::new(1, 1, 1);
        let program = Program {
            meta: ScriptMeta::default(),
            types: vec![],
            functions: vec![],
            body: vec![Stmt::Plot {
                expr: Expr::Var("close".into(), s),
                title: "C".into(),
                color: "#2962ff".into(),
                span: s,
            }],
        };
        let bc = compile(&program).unwrap();
        let text = bc.disassemble();
        assert!(text.contains("LOAD_BUILTIN close"));
        assert!(text.contains("EMIT_PLOT"));
    }
}
