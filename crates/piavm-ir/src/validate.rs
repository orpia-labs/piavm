//! Static validation pass: anti-look-ahead guard, arity checks, and scope rules.

use std::collections::HashMap;

use piavm_abi::Diagnostic;

use crate::ast::{BinaryOp, Expr, Program, Stmt, UnaryOp};
use crate::builtins::{MathOp, TaOp};

/// Validates an IR program before bytecode generation.
pub fn validate(program: &Program) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut fn_arities: HashMap<&str, usize> = HashMap::new();

    for f in &program.functions {
        if fn_arities.insert(f.name.as_str(), f.params.len()).is_some() {
            diagnostics.push(Diagnostic::error(
                "E1003",
                format!("Duplicate function definition '{}'", f.name),
                Some(f.span),
            ));
        }
    }

    for f in &program.functions {
        validate_stmts(&f.body, true, &fn_arities, &mut diagnostics);
    }
    validate_stmts(&program.body, false, &fn_arities, &mut diagnostics);

    diagnostics
}

fn validate_stmts(
    stmts: &[Stmt],
    in_fn: bool,
    fn_arities: &HashMap<&str, usize>,
    diags: &mut Vec<Diagnostic>,
) {
    for stmt in stmts {
        match stmt {
            Stmt::Let { expr, .. } | Stmt::Assign { expr, .. } | Stmt::ExprStmt { expr, .. } => {
                validate_expr(expr, fn_arities, diags);
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
                ..
            } => {
                validate_expr(cond, fn_arities, diags);
                validate_stmts(then_body, in_fn, fn_arities, diags);
                validate_stmts(else_body, in_fn, fn_arities, diags);
            }
            Stmt::While { cond, body, .. } => {
                validate_expr(cond, fn_arities, diags);
                validate_stmts(body, in_fn, fn_arities, diags);
            }
            Stmt::ForRange {
                start,
                end,
                step,
                body,
                ..
            } => {
                validate_expr(start, fn_arities, diags);
                validate_expr(end, fn_arities, diags);
                if let Some(s) = step {
                    validate_expr(s, fn_arities, diags);
                }
                validate_stmts(body, in_fn, fn_arities, diags);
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
                    validate_expr(e, fn_arities, diags);
                }
            }
            Stmt::Plot { expr, .. } => validate_expr(expr, fn_arities, diags),
            Stmt::HLine { value, .. } => validate_expr(value, fn_arities, diags),
            Stmt::EmitSignal {
                qty,
                stop_loss,
                take_profit,
                ..
            } => {
                if let Some(e) = qty {
                    validate_expr(e, fn_arities, diags);
                }
                if let Some(e) = stop_loss {
                    validate_expr(e, fn_arities, diags);
                }
                if let Some(e) = take_profit {
                    validate_expr(e, fn_arities, diags);
                }
            }
            Stmt::EmitAlert { message, .. } => validate_expr(message, fn_arities, diags),
        }
    }
}

fn validate_expr(expr: &Expr, fn_arities: &HashMap<&str, usize>, diags: &mut Vec<Diagnostic>) {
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
            validate_expr(offset, fn_arities, diags);
        }
        Expr::Unary { expr: inner, .. } => validate_expr(inner, fn_arities, diags),
        Expr::Binary { lhs, rhs, .. } => {
            validate_expr(lhs, fn_arities, diags);
            validate_expr(rhs, fn_arities, diags);
        }
        Expr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            validate_expr(cond, fn_arities, diags);
            validate_expr(then_expr, fn_arities, diags);
            validate_expr(else_expr, fn_arities, diags);
        }
        Expr::Call { callee, args, span } => {
            for arg in args {
                validate_expr(arg, fn_arities, diags);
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
            } else if let Some(&expected) = fn_arities.get(callee.as_str()) {
                if args.len() != expected {
                    diags.push(Diagnostic::error(
                        "E1002",
                        format!(
                            "Function '{callee}' expects {expected} arguments, got {}",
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
