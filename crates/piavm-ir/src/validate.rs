//! Static validation pass: anti-look-ahead guard, arity checks, and scope rules.

use std::collections::{HashMap, HashSet};

use piavm_abi::Diagnostic;

use crate::ast::{BinaryOp, CallArg, Expr, FnParam, Program, Stmt, UnaryOp};
use crate::builtins::{MathOp, TaOp};

/// Validates an IR program before bytecode generation.
pub fn validate(program: &Program) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut type_names: HashSet<&str> = HashSet::new();
    let mut fn_defs: HashMap<&str, &[FnParam]> = HashMap::new();

    for ty in &program.types {
        if !type_names.insert(ty.name.as_str()) {
            diagnostics.push(Diagnostic::error(
                "E1007",
                format!("Duplicate type definition '{}'", ty.name),
                Some(ty.span),
            ));
        }
    }

    for f in &program.functions {
        if fn_defs.insert(f.name.as_str(), f.params.as_slice()).is_some() {
            diagnostics.push(Diagnostic::error(
                "E1003",
                format!("Duplicate function definition '{}'", f.name),
                Some(f.span),
            ));
        }
    }

    for ty in &program.types {
        for (_, default) in &ty.fields {
            if let Some(expr) = default {
                validate_expr(expr, &fn_defs, &type_names, &mut diagnostics);
            }
        }
    }

    for f in &program.functions {
        for p in &f.params {
            if let Some(def) = &p.default {
                validate_expr(def, &fn_defs, &type_names, &mut diagnostics);
            }
        }
        validate_stmts(&f.body, true, &fn_defs, &type_names, &mut diagnostics);
    }
    validate_stmts(&program.body, false, &fn_defs, &type_names, &mut diagnostics);

    diagnostics
}

fn validate_stmts(
    stmts: &[Stmt],
    in_fn: bool,
    fn_defs: &HashMap<&str, &[FnParam]>,
    type_names: &HashSet<&str>,
    diags: &mut Vec<Diagnostic>,
) {
    for stmt in stmts {
        match stmt {
            Stmt::Let { expr, .. }
            | Stmt::Assign { expr, .. }
            | Stmt::TupleLet { expr, .. }
            | Stmt::ExprStmt { expr, .. } => {
                validate_expr(expr, fn_defs, type_names, diags);
            }
            Stmt::FieldAssign { object, expr, .. } => {
                validate_expr(object, fn_defs, type_names, diags);
                validate_expr(expr, fn_defs, type_names, diags);
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
                ..
            } => {
                validate_expr(cond, fn_defs, type_names, diags);
                validate_stmts(then_body, in_fn, fn_defs, type_names, diags);
                validate_stmts(else_body, in_fn, fn_defs, type_names, diags);
            }
            Stmt::While { cond, body, .. } => {
                validate_expr(cond, fn_defs, type_names, diags);
                validate_stmts(body, in_fn, fn_defs, type_names, diags);
            }
            Stmt::ForRange {
                start,
                end,
                step,
                body,
                ..
            } => {
                validate_expr(start, fn_defs, type_names, diags);
                validate_expr(end, fn_defs, type_names, diags);
                if let Some(s) = step {
                    validate_expr(s, fn_defs, type_names, diags);
                }
                validate_stmts(body, in_fn, fn_defs, type_names, diags);
            }
            Stmt::ForEach { iterable, body, .. } => {
                validate_expr(iterable, fn_defs, type_names, diags);
                validate_stmts(body, in_fn, fn_defs, type_names, diags);
            }
            Stmt::Return { expr, span } => {
                if !in_fn {
                    diags.push(Diagnostic::error(
                        "E1004",
                        "'return' is only valid inside a function definition",
                        Some(*span),
                    ));
                }
                if let Some(e) = expr {
                    validate_expr(e, fn_defs, type_names, diags);
                }
            }
            Stmt::Plot { expr, .. } => validate_expr(expr, fn_defs, type_names, diags),
            Stmt::HLine { value, .. } => validate_expr(value, fn_defs, type_names, diags),
            Stmt::EmitSignal {
                qty,
                stop_loss,
                take_profit,
                ..
            } => {
                if let Some(e) = qty {
                    validate_expr(e, fn_defs, type_names, diags);
                }
                if let Some(e) = stop_loss {
                    validate_expr(e, fn_defs, type_names, diags);
                }
                if let Some(e) = take_profit {
                    validate_expr(e, fn_defs, type_names, diags);
                }
            }
            Stmt::EmitAlert { message, .. } => validate_expr(message, fn_defs, type_names, diags),
            Stmt::EmitBarColor { color, cond, .. } => {
                validate_expr(color, fn_defs, type_names, diags);
                if let Some(c) = cond {
                    validate_expr(c, fn_defs, type_names, diags);
                }
            }
        }
    }
}

fn validate_call_args(
    args: &[CallArg],
    fn_defs: &HashMap<&str, &[FnParam]>,
    type_names: &HashSet<&str>,
    diags: &mut Vec<Diagnostic>,
) {
    for a in args {
        validate_expr(&a.expr, fn_defs, type_names, diags);
    }
}

fn validate_expr(
    expr: &Expr,
    fn_defs: &HashMap<&str, &[FnParam]>,
    type_names: &HashSet<&str>,
    diags: &mut Vec<Diagnostic>,
) {
    match expr {
        Expr::Number(..) | Expr::Bool(..) | Expr::Str(..) | Expr::Na(..) | Expr::Var(..) => {}
        Expr::SeriesIndex { offset, span, .. } => {
            if let Some(val) = eval_const_num(offset) {
                if val < 0.0 {
                    diags.push(
                        Diagnostic::error(
                            "E1001",
                            format!("Look-ahead series indexing with negative offset ({val}) is forbidden"),
                            Some(*span),
                        )
                        .with_hint("Use a non-negative offset like close[1] to reference completed historical bars."),
                    );
                }
            }
            validate_expr(offset, fn_defs, type_names, diags);
        }
        Expr::ArrayLit(items, _) | Expr::TupleLit(items, _) => {
            for item in items {
                validate_expr(item, fn_defs, type_names, diags);
            }
        }
        Expr::Field { object, .. } => validate_expr(object, fn_defs, type_names, diags),
        Expr::MethodCall { object, args, .. } => {
            validate_expr(object, fn_defs, type_names, diags);
            validate_call_args(args, fn_defs, type_names, diags);
        }
        Expr::NewObject {
            type_name,
            args,
            span,
        } => {
            if !type_names.contains(type_name.as_str()) {
                diags.push(Diagnostic::error(
                    "E1008",
                    format!("Unknown type '{type_name}'"),
                    Some(*span),
                ));
            }
            validate_call_args(args, fn_defs, type_names, diags);
        }
        Expr::HostCall { args, .. } => validate_call_args(args, fn_defs, type_names, diags),
        Expr::Switch { subject, arms, .. } => {
            if let Some(subj) = subject {
                validate_expr(subj, fn_defs, type_names, diags);
            }
            for (pat, val) in arms {
                if let Some(p) = pat {
                    validate_expr(p, fn_defs, type_names, diags);
                }
                validate_expr(val, fn_defs, type_names, diags);
            }
        }
        Expr::RequestSecurity {
            symbol,
            timeframe,
            expr: body,
            ..
        } => {
            validate_expr(symbol, fn_defs, type_names, diags);
            validate_expr(timeframe, fn_defs, type_names, diags);
            validate_expr(body, fn_defs, type_names, diags);
        }
        Expr::Unary { expr: inner, .. } => validate_expr(inner, fn_defs, type_names, diags),
        Expr::Binary { lhs, rhs, .. } => {
            validate_expr(lhs, fn_defs, type_names, diags);
            validate_expr(rhs, fn_defs, type_names, diags);
        }
        Expr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            validate_expr(cond, fn_defs, type_names, diags);
            validate_expr(then_expr, fn_defs, type_names, diags);
            validate_expr(else_expr, fn_defs, type_names, diags);
        }
        Expr::Call { callee, args, span } => {
            for arg in args {
                validate_expr(arg, fn_defs, type_names, diags);
            }
            if let Some(op) = TaOp::from_name(callee) {
                let (min_a, max_a) = op.arity();
                if args.len() < min_a || args.len() > max_a {
                    diags.push(Diagnostic::error(
                        "E1002",
                        format!(
                            "Function '{}' expects {min_a}..={max_a} arguments, got {}",
                            op.as_str(),
                            args.len()
                        ),
                        Some(*span),
                    ));
                }
            } else if let Some(op) = MathOp::from_name(callee) {
                let (min_a, max_a) = op.arity();
                if args.len() < min_a || args.len() > max_a {
                    diags.push(Diagnostic::error(
                        "E1002",
                        format!(
                            "Function '{}' expects {min_a}..={max_a} arguments, got {}",
                            op.as_str(),
                            args.len()
                        ),
                        Some(*span),
                    ));
                }
            } else if let Some(params) = fn_defs.get(callee.as_str()) {
                let required = params.iter().filter(|p| p.default.is_none()).count();
                let max_a = params.len();
                if args.len() > max_a {
                    diags.push(Diagnostic::error(
                        "E1002",
                        format!(
                            "Function '{callee}' expects {required}..={max_a} arguments, got {}",
                            args.len()
                        ),
                        Some(*span),
                    ));
                }
            } else {
                diags.push(Diagnostic::error(
                    "E1005",
                    format!("Unknown function '{callee}'"),
                    Some(*span),
                ));
            }
        }
        Expr::CallKw { callee, args, span } => {
            validate_call_args(args, fn_defs, type_names, diags);
            if let Some(op) = TaOp::from_name(callee) {
                let (min_a, max_a) = op.arity();
                if args.len() < min_a || args.len() > max_a {
                    diags.push(Diagnostic::error(
                        "E1002",
                        format!(
                            "Function '{}' expects {min_a}..={max_a} arguments, got {}",
                            op.as_str(),
                            args.len()
                        ),
                        Some(*span),
                    ));
                }
            } else if let Some(op) = MathOp::from_name(callee) {
                let (min_a, max_a) = op.arity();
                if args.len() < min_a || args.len() > max_a {
                    diags.push(Diagnostic::error(
                        "E1002",
                        format!(
                            "Function '{}' expects {min_a}..={max_a} arguments, got {}",
                            op.as_str(),
                            args.len()
                        ),
                        Some(*span),
                    ));
                }
            } else if let Some(params) = fn_defs.get(callee.as_str()) {
                if args.len() > params.len() {
                    diags.push(Diagnostic::error(
                        "E1002",
                        format!(
                            "Function '{callee}' expects at most {} arguments, got {}",
                            params.len(),
                            args.len()
                        ),
                        Some(*span),
                    ));
                }
            } else {
                diags.push(Diagnostic::error(
                    "E1005",
                    format!("Unknown function '{callee}'"),
                    Some(*span),
                ));
            }
        }
    }
}

fn eval_const_num(expr: &Expr) -> Option<f64> {
    match expr {
        Expr::Number(n, _) => Some(*n),
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } => eval_const_num(expr).map(|v| -v),
        Expr::Binary { op, lhs, rhs, .. } => {
            let a = eval_const_num(lhs)?;
            let b = eval_const_num(rhs)?;
            match op {
                BinaryOp::Add => Some(a + b),
                BinaryOp::Sub => Some(a - b),
                BinaryOp::Mul => Some(a * b),
                BinaryOp::Div if b != 0.0 => Some(a / b),
                _ => None,
            }
        }
        _ => None,
    }
}
