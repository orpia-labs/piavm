//! Recursive-descent + Pratt parser lowering native PiaScript tokens into PiaVM IR.

use piavm_abi::{Diagnostic, SignalAction, SourceLanguage, Span};
use piavm_ir::{BinaryOp, CallArg, Expr, FnDef, FnParam, Program, ScriptMeta, Stmt, UnaryOp};

use crate::lexer::{Token, TokenKind};

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    errors: Vec<Diagnostic>,
}

pub fn parse_tokens(tokens: &[Token]) -> Result<Program, Vec<Diagnostic>> {
    let mut p = Parser {
        tokens,
        pos: 0,
        errors: Vec::new(),
    };
    let mut functions = Vec::new();
    let mut body = Vec::new();

    while !p.at_eof() {
        p.skip_newlines();
        if p.at_eof() {
            break;
        }
        if p.check(&TokenKind::Fn) {
            if let Some(f) = p.parse_fn() {
                functions.push(f);
            }
        } else if let Some(s) = p.parse_stmt() {
            body.push(s);
        } else {
            p.sync_line();
        }
    }

    if !p.errors.is_empty() {
        return Err(p.errors);
    }

    Ok(Program {
        meta: ScriptMeta {
            title: "PiaScript Strategy".to_string(),
            language: SourceLanguage::Pia,
            ..Default::default()
        },
        types: Vec::new(),
        functions,
        body,
    })
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn peek_next(&self) -> Option<&Token> {
        self.tokens.get(self.pos + 1)
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }

    fn check(&self, kind: &TokenKind) -> bool {
        std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(kind)
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if !self.at_eof() {
            self.pos += 1;
        }
        tok
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek().kind, TokenKind::Newline) {
            self.advance();
        }
    }

    fn sync_line(&mut self) {
        while !self.at_eof()
            && !matches!(
                self.peek().kind,
                TokenKind::Newline | TokenKind::Dedent | TokenKind::RBrace
            )
        {
            self.advance();
        }
        self.skip_newlines();
    }

    fn expect(&mut self, expected: TokenKind, msg: &str) -> Option<Span> {
        if std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(&expected) {
            Some(self.advance().span)
        } else {
            let sp = self.peek().span;
            self.errors.push(Diagnostic::error("E0100", msg, Some(sp)));
            None
        }
    }

    fn parse_fn(&mut self) -> Option<FnDef> {
        let kw = self.advance();
        let name = match self.advance().kind {
            TokenKind::Ident(n) => n,
            _ => {
                self.errors.push(Diagnostic::error(
                    "E0101",
                    "Expected function name after 'fn'",
                    Some(kw.span),
                ));
                return None;
            }
        };
        self.expect(TokenKind::LParen, "Expected '(' after function name")?;
        let mut params = Vec::new();
        while !self.at_eof() && !self.check(&TokenKind::RParen) {
            match self.advance().kind {
                TokenKind::Ident(pn) => params.push(FnParam::required(pn)),
                _ => {
                    self.errors.push(Diagnostic::error(
                        "E0102",
                        "Expected parameter name",
                        Some(self.peek().span),
                    ));
                    break;
                }
            }
            if self.check(&TokenKind::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        self.expect(TokenKind::RParen, "Expected ')' after parameter list")?;
        let body = self.parse_block()?;
        Some(FnDef {
            name,
            params,
            body,
            span: kw.span,
        })
    }

    fn parse_block(&mut self) -> Option<Vec<Stmt>> {
        if self.check(&TokenKind::LBrace) {
            self.advance();
            let mut stmts = Vec::new();
            while !self.at_eof() && !self.check(&TokenKind::RBrace) {
                self.skip_newlines();
                if self.check(&TokenKind::RBrace) || self.at_eof() {
                    break;
                }
                if let Some(s) = self.parse_stmt() {
                    stmts.push(s);
                } else {
                    self.sync_line();
                }
            }
            self.expect(TokenKind::RBrace, "Expected '}' to close block")?;
            return Some(stmts);
        }

        if self.check(&TokenKind::Colon) {
            self.advance();
        }
        self.skip_newlines();
        if self.check(&TokenKind::Indent) {
            self.advance();
            let mut stmts = Vec::new();
            while !self.at_eof() && !self.check(&TokenKind::Dedent) {
                self.skip_newlines();
                if self.check(&TokenKind::Dedent) || self.at_eof() {
                    break;
                }
                if let Some(s) = self.parse_stmt() {
                    stmts.push(s);
                } else {
                    self.sync_line();
                }
            }
            if self.check(&TokenKind::Dedent) {
                self.advance();
            }
            Some(stmts)
        } else {
            // Single inline statement after ':'.
            let s = self.parse_stmt()?;
            Some(vec![s])
        }
    }

    fn parse_stmt(&mut self) -> Option<Stmt> {
        self.skip_newlines();
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Let | TokenKind::Var => {
                let persistent = matches!(tok.kind, TokenKind::Var);
                self.advance();
                let name = match self.advance().kind {
                    TokenKind::Ident(n) => n,
                    _ => {
                        self.errors.push(Diagnostic::error(
                            "E0103",
                            "Expected variable name",
                            Some(tok.span),
                        ));
                        return None;
                    }
                };
                self.expect(TokenKind::Eq, "Expected '=' in variable declaration")?;
                let expr = self.parse_expr()?;
                self.skip_newlines();
                Some(Stmt::Let {
                    name,
                    expr,
                    persistent,
                    span: tok.span,
                })
            }
            TokenKind::If => self.parse_if(),
            TokenKind::While => {
                let kw = self.advance();
                let cond = self.parse_expr()?;
                let body = self.parse_block()?;
                Some(Stmt::While {
                    cond,
                    body,
                    span: kw.span,
                })
            }
            TokenKind::For => {
                let kw = self.advance();
                let (index_var, item_var) = if self.check(&TokenKind::LBracket) {
                    self.advance();
                    let idx_name = match self.advance().kind {
                        TokenKind::Ident(n) => n,
                        _ => {
                            self.errors.push(Diagnostic::error(
                                "E0104",
                                "Expected index variable name in for [idx, item] loop",
                                Some(kw.span),
                            ));
                            return None;
                        }
                    };
                    self.expect(TokenKind::Comma, "Expected ',' in for [idx, item] loop")?;
                    let item_name = match self.advance().kind {
                        TokenKind::Ident(n) => n,
                        _ => {
                            self.errors.push(Diagnostic::error(
                                "E0104",
                                "Expected item variable name in for [idx, item] loop",
                                Some(kw.span),
                            ));
                            return None;
                        }
                    };
                    self.expect(TokenKind::RBracket, "Expected ']' in for [idx, item] loop")?;
                    (Some(idx_name), item_name)
                } else {
                    match self.advance().kind {
                        TokenKind::Ident(n) => (None, n),
                        _ => {
                            self.errors.push(Diagnostic::error(
                                "E0104",
                                "Expected loop variable name after 'for'",
                                Some(kw.span),
                            ));
                            return None;
                        }
                    }
                };
                self.expect(TokenKind::In, "Expected 'in' in for loop")?;
                let first = self.parse_expr()?;
                if index_var.is_none() && self.check(&TokenKind::DotDot) {
                    self.advance();
                    let end = self.parse_expr()?;
                    let body = self.parse_block()?;
                    Some(Stmt::ForRange {
                        var: item_var,
                        start: first,
                        end,
                        step: None,
                        inclusive: false,
                        body,
                        span: kw.span,
                    })
                } else {
                    let body = self.parse_block()?;
                    Some(Stmt::ForEach {
                        index_var,
                        elem_var: item_var,
                        iterable: first,
                        body,
                        span: kw.span,
                    })
                }
            }
            TokenKind::Return => {
                let kw = self.advance();
                let expr = if matches!(
                    self.peek().kind,
                    TokenKind::Newline | TokenKind::Dedent | TokenKind::RBrace | TokenKind::Eof
                ) {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                self.skip_newlines();
                Some(Stmt::Return {
                    expr,
                    span: kw.span,
                })
            }
            TokenKind::Ident(ref name) => {
                let name = name.clone();
                if let Some(next) = self.peek_next() {
                    if matches!(next.kind, TokenKind::Eq | TokenKind::ColonEq) {
                        let is_reassign = matches!(next.kind, TokenKind::ColonEq);
                        self.advance();
                        self.advance();
                        let expr = self.parse_expr()?;
                        self.skip_newlines();
                        return Some(if is_reassign {
                            Stmt::Assign {
                                name,
                                expr,
                                span: tok.span,
                            }
                        } else {
                            Stmt::Let {
                                name,
                                expr,
                                persistent: false,
                                span: tok.span,
                            }
                        });
                    }
                    if matches!(next.kind, TokenKind::LParen) {
                        if let Some(stmt) = self.try_parse_special_call(&name, tok.span) {
                            self.skip_newlines();
                            return Some(stmt);
                        }
                    }
                }
                let expr = self.parse_expr()?;
                self.skip_newlines();
                Some(Stmt::ExprStmt {
                    expr,
                    span: tok.span,
                })
            }
            _ => {
                let expr = self.parse_expr()?;
                self.skip_newlines();
                Some(Stmt::ExprStmt {
                    expr,
                    span: tok.span,
                })
            }
        }
    }

    fn parse_if(&mut self) -> Option<Stmt> {
        let kw = self.advance();
        let cond = self.parse_expr()?;
        let then_body = self.parse_block()?;
        self.skip_newlines();
        let else_body = if self.check(&TokenKind::Elif) {
            vec![self.parse_if()?]
        } else if self.check(&TokenKind::Else) {
            self.advance();
            if self.check(&TokenKind::If) {
                vec![self.parse_if()?]
            } else {
                self.parse_block()?
            }
        } else {
            Vec::new()
        };
        Some(Stmt::If {
            cond,
            then_body,
            else_body,
            span: kw.span,
        })
    }

    fn try_parse_special_call(&mut self, name: &str, span: Span) -> Option<Stmt> {
        let lower = name.to_ascii_lowercase();
        let is_special = matches!(
            lower.as_str(),
            "plot"
                | "hline"
                | "alert"
                | "buy"
                | "entry_long"
                | "sell"
                | "entry_short"
                | "close"
                | "exit"
        );
        if !is_special {
            return None;
        }
        self.advance(); // ident
        let args = self.parse_call_args()?;

        match lower.as_str() {
            "plot" => {
                let expr = args.first()?.expr.clone();
                let mut title = format!("plot@{}:{}", span.line, span.col);
                let mut color = "#2962ff".to_string();
                for arg in args.iter().skip(1) {
                    if let Some(k) = arg.name.as_deref() {
                        if let Expr::Str(s, _) = &arg.expr {
                            match k {
                                "title" => title = s.clone(),
                                "color" => color = s.clone(),
                                _ => {}
                            }
                        }
                    }
                }
                Some(Stmt::Plot {
                    expr,
                    title,
                    color,
                    span,
                })
            }
            "hline" => {
                let value = args.first()?.expr.clone();
                let mut title = "Level".to_string();
                let mut color = "#9aa0ae".to_string();
                for arg in args.iter().skip(1) {
                    if let Expr::Str(s, _) = &arg.expr {
                        match arg.name.as_deref() {
                            Some("title") | None => title = s.clone(),
                            Some("color") => color = s.clone(),
                            _ => {}
                        }
                    }
                }
                Some(Stmt::HLine {
                    value,
                    title,
                    color,
                    span,
                })
            }
            "alert" => {
                let message = args
                    .first()
                    .map(|a| a.expr.clone())
                    .unwrap_or(Expr::Str("Alert triggered".into(), span));
                Some(Stmt::EmitAlert { message, span })
            }
            "buy" | "entry_long" | "sell" | "entry_short" | "close" | "exit" => {
                let action = match lower.as_str() {
                    "buy" | "entry_long" => SignalAction::Buy,
                    "sell" | "entry_short" => SignalAction::Sell,
                    _ => SignalAction::Close,
                };
                let mut qty = None;
                let mut stop_loss = None;
                let mut take_profit = None;
                let mut comment = None;
                for (idx, arg) in args.iter().enumerate() {
                    match arg.name.as_deref() {
                        Some("qty") | Some("size") => qty = Some(arg.expr.clone()),
                        Some("sl") | Some("stop") | Some("stop_loss") => {
                            stop_loss = Some(arg.expr.clone())
                        }
                        Some("tp") | Some("limit") | Some("take_profit") => {
                            take_profit = Some(arg.expr.clone())
                        }
                        Some("comment") => {
                            if let Expr::Str(s, _) = &arg.expr {
                                comment = Some(s.clone());
                            }
                        }
                        None if idx == 0 && action != SignalAction::Close => {
                            qty = Some(arg.expr.clone());
                        }
                        _ => {}
                    }
                }
                Some(Stmt::EmitSignal {
                    action,
                    qty,
                    stop_loss,
                    take_profit,
                    comment,
                    span,
                })
            }
            _ => None,
        }
    }

    fn parse_call_args(&mut self) -> Option<Vec<CallArg>> {
        self.expect(TokenKind::LParen, "Expected '('")?;
        let mut args = Vec::new();
        while !self.at_eof() && !self.check(&TokenKind::RParen) {
            let named = if let TokenKind::Ident(name) = self.peek().kind.clone() {
                if self.peek_next().is_some_and(|t| matches!(t.kind, TokenKind::Eq)) {
                    self.advance();
                    self.advance();
                    Some(name)
                } else {
                    None
                }
            } else {
                None
            };
            let expr = self.parse_expr()?;
            args.push(CallArg { name: named, expr });
            if self.check(&TokenKind::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        self.expect(TokenKind::RParen, "Expected ')' after arguments")?;
        Some(args)
    }

    fn parse_expr(&mut self) -> Option<Expr> {
        let cond = self.parse_binary(0)?;
        if self.check(&TokenKind::Question) {
            let q = self.advance();
            let then_expr = self.parse_expr()?;
            self.expect(TokenKind::Colon, "Expected ':' in ternary expression")?;
            let else_expr = self.parse_expr()?;
            return Some(Expr::Ternary {
                cond: Box::new(cond),
                then_expr: Box::new(then_expr),
                else_expr: Box::new(else_expr),
                span: q.span,
            });
        }
        Some(cond)
    }

    fn parse_binary(&mut self, min_prec: u8) -> Option<Expr> {
        let mut lhs = self.parse_unary()?;
        while let Some((op, prec)) = binary_prec(&self.peek().kind) {
            if prec < min_prec {
                break;
            }
            let op_tok = self.advance();
            let rhs = self.parse_binary(prec + 1)?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span: op_tok.span,
            };
        }
        Some(lhs)
    }

    fn parse_unary(&mut self) -> Option<Expr> {
        match self.peek().kind {
            TokenKind::Minus => {
                let tok = self.advance();
                let expr = self.parse_unary()?;
                Some(Expr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(expr),
                    span: tok.span,
                })
            }
            TokenKind::Not | TokenKind::Bang => {
                let tok = self.advance();
                let expr = self.parse_unary()?;
                Some(Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(expr),
                    span: tok.span,
                })
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        let tok = self.advance();
        match tok.kind {
            TokenKind::Number(n) => Some(Expr::Number(n, tok.span)),
            TokenKind::Str(s) => Some(Expr::Str(s, tok.span)),
            TokenKind::True => Some(Expr::Bool(true, tok.span)),
            TokenKind::False => Some(Expr::Bool(false, tok.span)),
            TokenKind::Na => Some(Expr::Na(tok.span)),
            TokenKind::LParen => {
                let inner = self.parse_expr()?;
                self.expect(TokenKind::RParen, "Expected ')'")?;
                Some(inner)
            }
            TokenKind::LBracket => {
                let mut items = Vec::new();
                while !self.at_eof() && !self.check(&TokenKind::RBracket) {
                    items.push(self.parse_expr()?);
                    if self.check(&TokenKind::Comma) {
                        self.advance();
                    } else {
                        break;
                    }
                }
                self.expect(TokenKind::RBracket, "Expected ']' to close array literal")?;
                Some(Expr::ArrayLit(items, tok.span))
            }
            TokenKind::Ident(name) => {
                if self.check(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    if is_dsl_host_call(&name) {
                        Some(Expr::HostCall {
                            callee: name,
                            args,
                            span: tok.span,
                        })
                    } else if let Some((obj, method)) = name.rsplit_once('.') {
                        if piavm_ir::TaOp::from_name(&name).is_some()
                            || piavm_ir::MathOp::from_name(&name).is_some()
                        {
                            if args.iter().any(|a| a.name.is_some()) {
                                Some(Expr::CallKw {
                                    callee: name,
                                    args,
                                    span: tok.span,
                                })
                            } else {
                                Some(Expr::Call {
                                    callee: name,
                                    args: args.into_iter().map(|a| a.expr).collect(),
                                    span: tok.span,
                                })
                            }
                        } else {
                            Some(Expr::MethodCall {
                                object: Box::new(Expr::Var(obj.to_string(), tok.span)),
                                method: method.to_string(),
                                args,
                                span: tok.span,
                            })
                        }
                    } else if args.iter().any(|a| a.name.is_some()) {
                        Some(Expr::CallKw {
                            callee: name,
                            args,
                            span: tok.span,
                        })
                    } else {
                        Some(Expr::Call {
                            callee: name,
                            args: args.into_iter().map(|a| a.expr).collect(),
                            span: tok.span,
                        })
                    }
                } else if self.check(&TokenKind::LBracket) {
                    self.advance();
                    let offset = self.parse_expr()?;
                    self.expect(TokenKind::RBracket, "Expected ']' after series offset")?;
                    Some(Expr::SeriesIndex {
                        target: name,
                        offset: Box::new(offset),
                        span: tok.span,
                    })
                } else if let Some(sym) = resolve_dsl_constant(&name) {
                    Some(Expr::Str(sym.to_string(), tok.span))
                } else if name.contains('.')
                    && piavm_ir::BuiltinSeries::from_name(&name).is_none()
                {
                    let (obj, field) = name.rsplit_once('.').unwrap();
                    Some(Expr::Field {
                        object: Box::new(Expr::Var(obj.to_string(), tok.span)),
                        field: field.to_string(),
                        span: tok.span,
                    })
                } else {
                    Some(Expr::Var(name, tok.span))
                }
            }
            other => {
                self.errors.push(Diagnostic::error(
                    "E0105",
                    format!("Unexpected token {other:?} in expression"),
                    Some(tok.span),
                ));
                None
            }
        }
    }
}

fn is_dsl_host_call(name: &str) -> bool {
    name.starts_with("orca.")
        || name.starts_with("draw.")
        || name.starts_with("line.")
        || name.starts_with("box.")
        || name.starts_with("label.")
        || name.starts_with("array.")
        || name.starts_with("chart.point.")
        || name.starts_with("color.")
        || name.starts_with("str.")
        || name.starts_with("timeframe.")
        || name == "pt"
        || name == "pt_bar"
}

fn resolve_dsl_constant(name: &str) -> Option<&'static str> {
    match name {
        // Xloc
        "xloc.bar_index" => Some("bar_index"),
        "xloc.bar_time" => Some("bar_time"),
        // Extend
        "extend.none" => Some("none"),
        "extend.right" => Some("right"),
        "extend.left" => Some("left"),
        "extend.both" => Some("both"),
        // Line styles
        "line.style_solid" => Some("solid"),
        "line.style_dashed" => Some("dashed"),
        "line.style_dotted" => Some("dotted"),
        // Label styles
        "label.style_none" => Some("none"),
        "label.style_label_up" | "label.style_triangleup" | "label.style_arrowup" => Some("up"),
        "label.style_label_down" | "label.style_triangledown" | "label.style_arrowdown" => {
            Some("down")
        }
        "label.style_label_left" => Some("left"),
        "label.style_label_right" => Some("right"),
        "label.style_label_center" | "label.style_circle" | "label.style_cross" => Some("center"),
        // Sizes
        "size.auto" | "size.tiny" => Some("tiny"),
        "size.small" => Some("small"),
        "size.normal" => Some("normal"),
        "size.large" => Some("large"),
        "size.huge" => Some("huge"),
        // Colors
        "color.green" => Some("#089981"),
        "color.red" => Some("#f23645"),
        "color.blue" => Some("#2962ff"),
        "color.orange" => Some("#ff9800"),
        "color.purple" => Some("#9c27b0"),
        "color.yellow" => Some("#ffeb3b"),
        "color.white" => Some("#ffffff"),
        "color.black" => Some("#131722"),
        "color.gray" | "color.grey" => Some("#787b86"),
        "color.aqua" => Some("#00bcd4"),
        "color.lime" => Some("#00e676"),
        "color.teal" => Some("#00897b"),
        "color.silver" => Some("#b2b5be"),
        "color.navy" => Some("#1a237e"),
        "color.maroon" => Some("#880e4f"),
        _ => None,
    }
}

fn binary_prec(kind: &TokenKind) -> Option<(BinaryOp, u8)> {
    Some(match kind {
        TokenKind::Or => (BinaryOp::Or, 1),
        TokenKind::And => (BinaryOp::And, 2),
        TokenKind::EqEq => (BinaryOp::Eq, 3),
        TokenKind::BangEq => (BinaryOp::Ne, 3),
        TokenKind::Lt => (BinaryOp::Lt, 4),
        TokenKind::Le => (BinaryOp::Le, 4),
        TokenKind::Gt => (BinaryOp::Gt, 4),
        TokenKind::Ge => (BinaryOp::Ge, 4),
        TokenKind::Plus => (BinaryOp::Add, 5),
        TokenKind::Minus => (BinaryOp::Sub, 5),
        TokenKind::Star => (BinaryOp::Mul, 6),
        TokenKind::Slash => (BinaryOp::Div, 6),
        TokenKind::Percent => (BinaryOp::Mod, 6),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use crate::compile;
    use piavm_abi::{BacktestConfig, Bar, ExecutionLimits};
    use piavm_vm::run_bars;

    fn sample_wave_bars() -> Vec<Bar> {
        let prices = [
            100.0, 99.0, 98.0, 97.0, 99.0, 102.0, 106.0, 110.0, 108.0, 104.0, 100.0, 96.0, 95.0,
            98.0, 103.0, 109.0, 114.0, 118.0, 115.0, 110.0, 104.0, 99.0, 97.0, 101.0, 107.0,
            113.0, 119.0, 124.0, 118.0, 108.0, 98.0, 94.0,
        ];
        prices
            .iter()
            .enumerate()
            .map(|(i, &p)| Bar {
                timestamp: 1_700_000_000 + (i as i64) * 900,
                open: p - 0.5,
                high: p + 1.5,
                low: p - 1.5,
                close: p,
                volume: 1000.0,
            })
            .collect()
    }

    #[test]
    fn executes_legacy_indented_piascript_ea() {
        let script = r##"
            # Volatility Breakout & Trend Confirmation EA
            atr_val = atr(14)
            upper_band = bb_upper(close, 20, 2.0)
            lower_band = bb_lower(close, 20, 2.0)
            trend_filter = ema(close, 10)
            macd_val = macd(close, 12, 26)
            macd_sig = macd_signal(close, 12, 26, 9)

            plot(upper_band, color="#e91e63", title="BB Upper")
            plot(lower_band, color="#00bcd4", title="BB Lower")
            plot(trend_filter, color="#ffeb3b", title="EMA Trend")

            if crossover(close, trend_filter) and close > close[1]:
                buy(1, sl=close - 2.0 * atr_val, tp=close + 3.0 * atr_val)

            if crossunder(macd_val, macd_sig):
                close()
        "##;
        let bc = compile(script).expect("compile legacy script");
        let res = run_bars(
            &bc,
            &sample_wave_bars(),
            &ExecutionLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(res.success, "exec failed: {:?}", res.diagnostics);
        assert_eq!(res.plots.len(), 3);
        assert_eq!(res.plots[0].title, "BB Upper");
        assert!(res.backtest.is_some());
    }

    #[test]
    fn supports_user_functions_loops_and_persistent_var() {
        let script = r##"
fn mid_ema(src, fast_n, slow_n) {
    return (ema(src, fast_n) + ema(src, slow_n)) / 2
}

var count = 0
for i in 0..3 {
    count := count + 1
}
m = mid_ema(close, 3, 6)
plot(m, title="MidEMA", color="#08a88a")
plot(count, title="Count", color="#2962ff")
"##;
        let bc = compile(script).expect("compile modern script");
        let res = run_bars(
            &bc,
            &sample_wave_bars(),
            &ExecutionLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(res.success, "exec failed: {:?}", res.diagnostics);
        assert_eq!(res.plots[1].values.last().copied().flatten(), Some(96.0));
    }

    #[test]
    fn rejects_lookahead_in_piascript() {
        let errs = compile("x = close[-1]\nplot(x)").expect_err("must reject lookahead");
        assert!(errs.iter().any(|d| d.code == "E1001"));
    }

    #[test]
    fn supports_native_draw_tools_arrays_and_foreach() {
        let script = r##"
var zones = array.new()
if bar_index == 5:
    z = draw.zone(pt(time[3], high), pt(time, low), fill=color.new("#3179f5", 75), extend=extend.right, text="OB")
    zones.push(z)
    draw.fib(pt(time[4], low[2]), pt(time, high), color=color.blue)
    orca.draw("parallel_channel", [pt(time[5], low), pt(time[2], high), pt(time[3], high + 1.0)], color=color.green)
    draw.hline(close, color=color.orange, style=line.style_dashed)
    draw.vline(time, color=color.gray)
for [idx, item] in zones:
    if idx > 10:
        item.delete()
"##;
        let bc = compile(script).expect("compile dsl draw tools");
        let res = run_bars(
            &bc,
            &sample_wave_bars(),
            &ExecutionLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(res.success, "exec failed: {:?}", res.diagnostics);
        assert_eq!(res.drawings.len(), 5);
        assert_eq!(res.drawings[0].tool, "rect");
        assert_eq!(res.drawings[0].fill_color.as_deref(), Some("#3179f540"));
        assert_eq!(res.drawings[0].text.as_deref(), Some("OB"));
        assert_eq!(res.drawings[1].tool, "fibonacci_retracement");
        assert_eq!(res.drawings[2].tool, "parallel_channel");
        assert_eq!(res.drawings[3].tool, "horizontal_line");
        assert_eq!(res.drawings[4].tool, "vertical_line");
    }
}
