//! Clean-room Pine Script v5/v6 subset parser lowering directly into PiaVM IR.

use piavm_abi::{Diagnostic, SignalAction, SourceLanguage, Span};
use piavm_ir::{BinaryOp, CallArg, Expr, FnDef, Program, ScriptKind, ScriptMeta, Stmt, UnaryOp};

use crate::lexer::{Token, TokenKind};

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    meta: ScriptMeta,
    functions: Vec<FnDef>,
    errors: Vec<Diagnostic>,
}

pub fn parse_tokens(tokens: &[Token]) -> Result<Program, Vec<Diagnostic>> {
    let mut p = Parser {
        tokens,
        pos: 0,
        meta: ScriptMeta {
            title: "Pine Script".to_string(),
            kind: ScriptKind::Indicator,
            overlay: true,
            language: SourceLanguage::Pine,
        },
        functions: Vec::new(),
        errors: Vec::new(),
    };
    let mut body = Vec::new();

    while !p.at_eof() {
        p.skip_newlines();
        if p.at_eof() {
            break;
        }
        if p.is_arrow_fn_def() {
            if let Some(f) = p.parse_arrow_fn() {
                p.functions.push(f);
            }
            continue;
        }
        if let Some(stmts) = p.parse_stmt_multi() {
            body.extend(stmts);
        } else {
            p.sync_line();
        }
    }

    if !p.errors.is_empty() {
        return Err(p.errors);
    }

    Ok(Program {
        meta: p.meta,
        functions: p.functions,
        body,
    })
}

fn is_pine_type(name: &str) -> bool {
    matches!(
        name,
        "int" | "float" | "bool" | "string" | "color" | "series"
    )
}

fn map_pine_color(name: &str) -> Option<&'static str> {
    match name {
        "color.blue" => Some("#2962ff"),
        "color.red" => Some("#f7525f"),
        "color.green" => Some("#08a88a"),
        "color.orange" => Some("#ff9800"),
        "color.yellow" => Some("#ffeb3b"),
        "color.purple" => Some("#9c27b0"),
        "color.aqua" | "color.teal" => Some("#00bcd4"),
        "color.white" => Some("#ffffff"),
        "color.gray" | "color.silver" => Some("#9aa0ae"),
        "color.black" => Some("#131722"),
        _ => None,
    }
}

fn is_unsupported_pine_call(callee: &str) -> Option<&'static str> {
    if callee.starts_with("table.")
        || callee.starts_with("box.")
        || callee.starts_with("line.")
        || callee.starts_with("label.")
        || callee.starts_with("polyline.")
    {
        return Some("Chart drawing/table UI objects are TradingView-specific and not implemented in PiaVM v0.1");
    }
    if callee == "request.security" || callee == "request.security_lower_tf" {
        return Some("Cross-timeframe request.security is not yet supported in PiaVM v0.1");
    }
    if callee == "library" {
        return Some("Closed external Pine libraries are not supported in PiaVM");
    }
    None
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn peek_at(&self, offset: usize) -> Option<&Token> {
        self.tokens.get(self.pos + offset)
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
        while !self.at_eof() && !matches!(self.peek().kind, TokenKind::Newline | TokenKind::Dedent)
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
            self.errors.push(Diagnostic::error("E0200", msg, Some(sp)));
            None
        }
    }

    fn is_arrow_fn_def(&self) -> bool {
        let Some(Token {
            kind: TokenKind::Ident(_),
            ..
        }) = self.peek_at(0)
        else {
            return false;
        };
        if !matches!(self.peek_at(1).map(|t| &t.kind), Some(TokenKind::LParen)) {
            return false;
        }
        let mut idx = 2;
        let mut depth = 1usize;
        while let Some(tok) = self.peek_at(idx) {
            match tok.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return matches!(
                            self.peek_at(idx + 1).map(|t| &t.kind),
                            Some(TokenKind::FatArrow)
                        );
                    }
                }
                TokenKind::Newline | TokenKind::Eof => return false,
                _ => {}
            }
            idx += 1;
        }
        false
    }

    fn parse_arrow_fn(&mut self) -> Option<FnDef> {
        let name_tok = self.advance();
        let name = match name_tok.kind {
            TokenKind::Ident(n) => n,
            _ => return None,
        };
        self.expect(TokenKind::LParen, "Expected '('")?;
        let mut params = Vec::new();
        while !self.at_eof() && !self.check(&TokenKind::RParen) {
            let tok = self.advance();
            if let TokenKind::Ident(mut pn) = tok.kind {
                // Skip optional Pine parameter type annotation (`float x`)
                if is_pine_type(&pn) {
                    if let TokenKind::Ident(actual) = self.peek().kind.clone() {
                        self.advance();
                        pn = actual;
                    }
                }
                params.push(pn);
            }
            if self.check(&TokenKind::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        self.expect(TokenKind::RParen, "Expected ')'")?;
        self.expect(TokenKind::FatArrow, "Expected '=>'")?;
        let mut body = if self.check(&TokenKind::Newline) {
            self.parse_block()?
        } else {
            let expr = self.parse_expr()?;
            let sp = expr.span();
            self.skip_newlines();
            vec![Stmt::Return {
                expr: Some(expr),
                span: sp,
            }]
        };
        // Auto-return the trailing expression statement in multi-line Pine functions.
        if let Some(Stmt::ExprStmt { expr, span }) = body.last().cloned() {
            body.pop();
            body.push(Stmt::Return {
                expr: Some(expr),
                span,
            });
        }
        Some(FnDef {
            name,
            params,
            body,
            span: name_tok.span,
        })
    }

    fn parse_block(&mut self) -> Option<Vec<Stmt>> {
        self.skip_newlines();
        if self.check(&TokenKind::Indent) {
            self.advance();
            let mut stmts = Vec::new();
            while !self.at_eof() && !self.check(&TokenKind::Dedent) {
                self.skip_newlines();
                if self.check(&TokenKind::Dedent) || self.at_eof() {
                    break;
                }
                if let Some(parsed) = self.parse_stmt_multi() {
                    stmts.extend(parsed);
                } else {
                    self.sync_line();
                }
            }
            if self.check(&TokenKind::Dedent) {
                self.advance();
            }
            Some(stmts)
        } else {
            let s = self.parse_stmt_multi()?;
            Some(s)
        }
    }

    fn parse_stmt_multi(&mut self) -> Option<Vec<Stmt>> {
        self.skip_newlines();
        let tok = self.peek().clone();

        // Tuple destructuring: [a, b, c] = ta.macd(...) / ta.bb(...)
        if matches!(tok.kind, TokenKind::LBracket) {
            return Some(self.parse_tuple_destructure());
        }

        // Persistent variable: `var [type] name = expr`
        if matches!(tok.kind, TokenKind::Var) {
            self.advance();
            let (name, name_span) = self.parse_typed_ident()?;
            self.expect(TokenKind::Eq, "Expected '=' after var name")?;
            let expr = self.parse_expr()?;
            self.skip_newlines();
            return Some(vec![Stmt::Let {
                name,
                expr,
                persistent: true,
                span: name_span,
            }]);
        }

        if matches!(tok.kind, TokenKind::If) {
            return Some(vec![self.parse_if()?]);
        }

        if matches!(tok.kind, TokenKind::While) {
            self.advance();
            let cond = self.parse_expr()?;
            let body = self.parse_block()?;
            return Some(vec![Stmt::While {
                cond,
                body,
                span: tok.span,
            }]);
        }

        if matches!(tok.kind, TokenKind::For) {
            self.advance();
            let (var, _) = self.parse_typed_ident()?;
            self.expect(TokenKind::Eq, "Expected '=' in Pine for loop")?;
            let start = self.parse_expr()?;
            self.expect(TokenKind::To, "Expected 'to' in Pine for loop")?;
            let end = self.parse_expr()?;
            let step = if self.check(&TokenKind::By) {
                self.advance();
                self.parse_expr()
            } else {
                None
            };
            let body = self.parse_block()?;
            return Some(vec![Stmt::ForRange {
                var,
                start,
                end,
                step,
                inclusive: true,
                body,
                span: tok.span,
            }]);
        }

        if let TokenKind::Ident(first) = tok.kind.clone() {
            // Typed declaration: `float fast = ta.ema(close, 9)`
            if is_pine_type(&first) {
                if let Some(Token {
                    kind: TokenKind::Ident(var_name),
                    span: var_span,
                }) = self.peek_at(1).cloned()
                {
                    if matches!(self.peek_at(2).map(|t| &t.kind), Some(TokenKind::Eq)) {
                        self.advance();
                        self.advance();
                        self.advance();
                        let expr = self.parse_expr()?;
                        self.skip_newlines();
                        return Some(vec![Stmt::Let {
                            name: var_name,
                            expr,
                            persistent: false,
                            span: var_span,
                        }]);
                    }
                }
            }

            // Assignment / reassignment
            if matches!(
                self.peek_at(1).map(|t| &t.kind),
                Some(TokenKind::Eq | TokenKind::ColonEq)
            ) {
                let is_reassign = matches!(
                    self.peek_at(1).map(|t| &t.kind),
                    Some(TokenKind::ColonEq)
                );
                self.advance();
                self.advance();
                let expr = self.parse_expr()?;
                self.skip_newlines();
                return Some(vec![if is_reassign {
                    Stmt::Assign {
                        name: first,
                        expr,
                        span: tok.span,
                    }
                } else {
                    Stmt::Let {
                        name: first,
                        expr,
                        persistent: false,
                        span: tok.span,
                    }
                }]);
            }

            // Directives, plots, alerts, strategy calls, or unsupported TradingView calls
            if matches!(self.peek_at(1).map(|t| &t.kind), Some(TokenKind::LParen)) {
                if let Some(reason) = is_unsupported_pine_call(&first) {
                    self.errors.push(
                        Diagnostic::error("E4001", format!("{first}: {reason}"), Some(tok.span))
                            .with_hint("Remove or replace TradingView-specific UI/network calls."),
                    );
                    return None;
                }
                if let Some(stmts) = self.try_parse_pine_stmt_call(&first, tok.span) {
                    self.skip_newlines();
                    return Some(stmts);
                }
            }
        }

        let expr = self.parse_expr()?;
        self.skip_newlines();
        Some(vec![Stmt::ExprStmt {
            expr,
            span: tok.span,
        }])
    }

    fn parse_typed_ident(&mut self) -> Option<(String, Span)> {
        let tok = self.advance();
        let TokenKind::Ident(name) = tok.kind else {
            self.errors.push(Diagnostic::error(
                "E0201",
                "Expected identifier",
                Some(tok.span),
            ));
            return None;
        };
        if is_pine_type(&name) {
            if let TokenKind::Ident(real) = self.peek().kind.clone() {
                let real_sp = self.advance().span;
                return Some((real, real_sp));
            }
        }
        Some((name, tok.span))
    }

    fn parse_tuple_destructure(&mut self) -> Vec<Stmt> {
        let start = self.advance(); // '['
        let mut names = Vec::new();
        while !self.at_eof() && !self.check(&TokenKind::RBracket) {
            let tok = self.advance();
            if let TokenKind::Ident(n) = tok.kind {
                names.push((n, tok.span));
            }
            if self.check(&TokenKind::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        if self
            .expect(TokenKind::RBracket, "Expected ']' in tuple assignment")
            .is_none()
            || self
                .expect(TokenKind::Eq, "Expected '=' in tuple assignment")
                .is_none()
        {
            return Vec::new();
        }
        let Some(expr) = self.parse_expr() else {
            return Vec::new();
        };
        self.skip_newlines();

        let Expr::Call {
            callee, args, span, ..
        } = expr
        else {
            self.errors.push(Diagnostic::error(
                "E4002",
                "Tuple destructuring is supported for ta.macd(...) and ta.bb(...) calls",
                Some(start.span),
            ));
            return Vec::new();
        };

        let mut out = Vec::new();
        match callee.as_str() {
            "ta.macd" if args.len() == 4 && names.len() >= 3 => {
                let src = args[0].clone();
                let fast = args[1].clone();
                let slow = args[2].clone();
                let sig = args[3].clone();
                out.push(Stmt::Let {
                    name: names[0].0.clone(),
                    expr: Expr::Call {
                        callee: "ta.macd".into(),
                        args: vec![src.clone(), fast.clone(), slow.clone()],
                        span,
                    },
                    persistent: false,
                    span: names[0].1,
                });
                out.push(Stmt::Let {
                    name: names[1].0.clone(),
                    expr: Expr::Call {
                        callee: "ta.macd_signal".into(),
                        args: vec![src.clone(), fast.clone(), slow.clone(), sig.clone()],
                        span,
                    },
                    persistent: false,
                    span: names[1].1,
                });
                out.push(Stmt::Let {
                    name: names[2].0.clone(),
                    expr: Expr::Call {
                        callee: "ta.macd_hist".into(),
                        args: vec![src, fast, slow, sig],
                        span,
                    },
                    persistent: false,
                    span: names[2].1,
                });
            }
            "ta.bb" if args.len() == 3 && names.len() >= 3 => {
                let src = args[0].clone();
                let len = args[1].clone();
                let mult = args[2].clone();
                out.push(Stmt::Let {
                    name: names[0].0.clone(),
                    expr: Expr::Call {
                        callee: "ta.sma".into(),
                        args: vec![src.clone(), len.clone()],
                        span,
                    },
                    persistent: false,
                    span: names[0].1,
                });
                out.push(Stmt::Let {
                    name: names[1].0.clone(),
                    expr: Expr::Call {
                        callee: "ta.bb_upper".into(),
                        args: vec![src.clone(), len.clone(), mult.clone()],
                        span,
                    },
                    persistent: false,
                    span: names[1].1,
                });
                out.push(Stmt::Let {
                    name: names[2].0.clone(),
                    expr: Expr::Call {
                        callee: "ta.bb_lower".into(),
                        args: vec![src, len, mult],
                        span,
                    },
                    persistent: false,
                    span: names[2].1,
                });
            }
            _ => {
                self.errors.push(Diagnostic::error(
                    "E4002",
                    format!("Unsupported tuple destructuring target '{callee}'"),
                    Some(span),
                ));
            }
        }
        out
    }

    fn parse_if(&mut self) -> Option<Stmt> {
        let kw = self.advance();
        let cond = self.parse_expr()?;
        let then_body = self.parse_block()?;
        self.skip_newlines();
        let else_body = if self.check(&TokenKind::Else) {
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

    fn try_parse_pine_stmt_call(&mut self, name: &str, span: Span) -> Option<Vec<Stmt>> {
        match name {
            "indicator" | "strategy" => {
                self.advance();
                let args = self.parse_call_args()?;
                self.meta.kind = if name == "strategy" {
                    ScriptKind::Strategy
                } else {
                    ScriptKind::Indicator
                };
                if let Some(first) = args.first() {
                    if let Expr::Str(t, _) = &first.expr {
                        self.meta.title = t.clone();
                    }
                }
                for a in &args {
                    if a.name.as_deref() == Some("overlay") {
                        if let Expr::Bool(b, _) = a.expr {
                            self.meta.overlay = b;
                        }
                    }
                }
                Some(Vec::new())
            }
            "plot" => {
                self.advance();
                let args = self.parse_call_args()?;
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
                Some(vec![Stmt::Plot {
                    expr,
                    title,
                    color,
                    span,
                }])
            }
            "hline" => {
                self.advance();
                let args = self.parse_call_args()?;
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
                Some(vec![Stmt::HLine {
                    value,
                    title,
                    color,
                    span,
                }])
            }
            "plotshape" => {
                self.advance();
                let args = self.parse_call_args()?;
                let cond = args.first()?.expr.clone();
                let mut title = "Shape".to_string();
                let mut color = "#08a88a".to_string();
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
                Some(vec![Stmt::Plot {
                    expr: Expr::Ternary {
                        cond: Box::new(cond),
                        then_expr: Box::new(Expr::Number(1.0, span)),
                        else_expr: Box::new(Expr::Na(span)),
                        span,
                    },
                    title,
                    color,
                    span,
                }])
            }
            "alert" | "alertcondition" => {
                self.advance();
                let args = self.parse_call_args()?;
                if name == "alertcondition" {
                    let cond = args.first()?.expr.clone();
                    let msg = args
                        .iter()
                        .find(|a| a.name.as_deref() == Some("message"))
                        .or_else(|| args.get(2))
                        .map(|a| a.expr.clone())
                        .unwrap_or_else(|| Expr::Str("Alert condition triggered".into(), span));
                    Some(vec![Stmt::If {
                        cond,
                        then_body: vec![Stmt::EmitAlert { message: msg, span }],
                        else_body: Vec::new(),
                        span,
                    }])
                } else {
                    let msg = args
                        .first()
                        .map(|a| a.expr.clone())
                        .unwrap_or_else(|| Expr::Str("Alert".into(), span));
                    Some(vec![Stmt::EmitAlert { message: msg, span }])
                }
            }
            "strategy.entry" => {
                self.advance();
                let args = self.parse_call_args()?;
                let comment = args.first().and_then(|a| match &a.expr {
                    Expr::Str(s, _) => Some(s.clone()),
                    _ => None,
                });
                let dir = args
                    .iter()
                    .find(|a| a.name.as_deref() == Some("direction"))
                    .or_else(|| args.get(1))
                    .map(|a| &a.expr);
                let action = match dir {
                    Some(Expr::Var(s, _)) if s == "strategy.short" => SignalAction::Sell,
                    Some(Expr::Str(s, _)) if s == "strategy.short" => SignalAction::Sell,
                    _ => SignalAction::Buy,
                };
                let qty = args
                    .iter()
                    .find(|a| a.name.as_deref() == Some("qty"))
                    .map(|a| a.expr.clone());
                Some(vec![Stmt::EmitSignal {
                    action,
                    qty,
                    stop_loss: None,
                    take_profit: None,
                    comment,
                    span,
                }])
            }
            "strategy.exit" => {
                self.advance();
                let args = self.parse_call_args()?;
                let stop_loss = args
                    .iter()
                    .find(|a| a.name.as_deref() == Some("stop"))
                    .map(|a| a.expr.clone());
                let take_profit = args
                    .iter()
                    .find(|a| a.name.as_deref() == Some("limit"))
                    .map(|a| a.expr.clone());
                let comment = args.first().and_then(|a| match &a.expr {
                    Expr::Str(s, _) => Some(s.clone()),
                    _ => None,
                });
                Some(vec![Stmt::EmitSignal {
                    action: SignalAction::UpdateBracket,
                    qty: None,
                    stop_loss,
                    take_profit,
                    comment,
                    span,
                }])
            }
            "strategy.close" | "strategy.close_all" => {
                self.advance();
                let args = self.parse_call_args()?;
                let comment = args.first().and_then(|a| match &a.expr {
                    Expr::Str(s, _) => Some(s.clone()),
                    _ => None,
                });
                Some(vec![Stmt::EmitSignal {
                    action: SignalAction::Close,
                    qty: None,
                    stop_loss: None,
                    take_profit: None,
                    comment,
                    span,
                }])
            }
            _ => None,
        }
    }

    fn parse_call_args(&mut self) -> Option<Vec<CallArg>> {
        self.expect(TokenKind::LParen, "Expected '('")?;
        let mut args = Vec::new();
        while !self.at_eof() && !self.check(&TokenKind::RParen) {
            let named = if let TokenKind::Ident(name) = self.peek().kind.clone() {
                if matches!(self.peek_at(1).map(|t| &t.kind), Some(TokenKind::Eq)) {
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
            TokenKind::Not => {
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
            TokenKind::Ident(name) => {
                if self.check(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    // Resolve input.* to default value expression
                    if name == "input" || name.starts_with("input.") {
                        let def = args
                            .iter()
                            .find(|a| a.name.as_deref() == Some("defval"))
                            .or_else(|| args.first())
                            .map(|a| a.expr.clone())
                            .unwrap_or(Expr::Na(tok.span));
                        return Some(def);
                    }
                    // Resolve color.new(col, transp) -> col
                    if name == "color.new" {
                        return Some(
                            args.first()
                                .map(|a| a.expr.clone())
                                .unwrap_or_else(|| Expr::Str("#2962ff".into(), tok.span)),
                        );
                    }
                    if let Some(reason) = is_unsupported_pine_call(&name) {
                        self.errors.push(Diagnostic::error(
                            "E4001",
                            format!("{name}: {reason}"),
                            Some(tok.span),
                        ));
                        return None;
                    }
                    let expr_args = args.into_iter().map(|a| a.expr).collect();
                    Some(Expr::Call {
                        callee: name,
                        args: expr_args,
                        span: tok.span,
                    })
                } else if self.check(&TokenKind::LBracket) {
                    self.advance();
                    let offset = self.parse_expr()?;
                    self.expect(TokenKind::RBracket, "Expected ']' after series offset")?;
                    Some(Expr::SeriesIndex {
                        target: name,
                        offset: Box::new(offset),
                        span: tok.span,
                    })
                } else if let Some(hex) = map_pine_color(&name) {
                    Some(Expr::Str(hex.to_string(), tok.span))
                } else if name == "strategy.long" || name == "strategy.short" {
                    Some(Expr::Str(name, tok.span))
                } else {
                    Some(Expr::Var(name, tok.span))
                }
            }
            other => {
                self.errors.push(Diagnostic::error(
                    "E0205",
                    format!("Unexpected token {other:?} in Pine expression"),
                    Some(tok.span),
                ));
                None
            }
        }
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

    fn sample_bars() -> Vec<Bar> {
        (0..60)
            .map(|i| {
                let p = 100.0 + (i as f64 * 0.45).sin() * 14.0 + i as f64 * 0.15;
                Bar {
                    timestamp: 1_700_000_000 + i * 3600,
                    open: p - 0.5,
                    high: p + 2.0,
                    low: p - 2.0,
                    close: p,
                    volume: 500.0,
                }
            })
            .collect()
    }

    #[test]
    fn executes_pine_v5_rsi_strategy_with_brackets() {
        let src = r#"
//@version=5
strategy("RSI Mean Reversion", overlay=false)

len = input.int(7, "RSI Length")
oversold = input.float(35.0, "Oversold")
overbought = input.float(65.0, "Overbought")

r = ta.rsi(close, len)
plot(r, title="RSI", color=color.blue)
hline(oversold, title="Oversold", color=color.green)
hline(overbought, title="Overbought", color=color.red)

if ta.crossover(r, oversold)
    strategy.entry("Long", strategy.long, qty=2)
    strategy.exit("Exit", "Long", stop=close - 5.0, limit=close + 10.0)

if ta.crossunder(r, overbought)
    strategy.close("Long")
"#;
        let bc = compile(src).expect("pine compiles");
        assert_eq!(bc.meta.title, "RSI Mean Reversion");
        assert!(!bc.meta.overlay);
        let res = run_bars(
            &bc,
            &sample_bars(),
            &ExecutionLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(res.success, "exec failed: {:?}", res.diagnostics);
        assert_eq!(res.plots.len(), 1);
        assert_eq!(res.hlines.len(), 2);
        assert!(res.backtest.is_some());
    }

    #[test]
    fn supports_tuple_destructuring_arrow_fn_and_var() {
        let src = r#"
//@version=5
indicator("MACD + BB", overlay=true)
mid(a, b) => (a + b) / 2
[macdLine, sigLine, histLine] = ta.macd(close, 5, 10, 4)
[basis, upper, lower] = ta.bb(close, 10, 2.0)
var int bars_seen = 0
bars_seen := bars_seen + 1
plot(mid(upper, lower), title="Mid", color=color.orange)
plot(macdLine, title="MACD", color=color.aqua)
plot(histLine, title="Hist", color=color.purple)
plot(bars_seen, title="Seen", color=color.white)
"#;
        let bc = compile(src).expect("pine compiles");
        let res = run_bars(
            &bc,
            &sample_bars(),
            &ExecutionLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(res.success, "exec failed: {:?}", res.diagnostics);
        assert_eq!(res.plots[3].values.last().copied().flatten(), Some(60.0));
    }

    #[test]
    fn reports_clear_error_for_unsupported_table_api() {
        let src = r#"
//@version=5
indicator("UI")
t = table.new(0, 0, 1, 1)
plot(close)
"#;
        let errs = compile(src).expect_err("must reject table.new");
        assert!(errs.iter().any(|d| d.code == "E4001"));
    }
}
