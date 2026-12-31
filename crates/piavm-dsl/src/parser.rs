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
                let var = match self.advance().kind {
                    TokenKind::Ident(n) => n,
                    _ => {
                        self.errors.push(Diagnostic::error(
                            "E0104",
                            "Expected loop variable name after 'for'",
                            Some(kw.span),
                        ));
                        return None;
                    }
                };
                self.expect(TokenKind::In, "Expected 'in' in for loop")?;
                let start = self.parse_expr()?;
                self.expect(TokenKind::DotDot, "Expected '..' range operator in for loop")?;
                let end = self.parse_expr()?;
                let body = self.parse_block()?;
                Some(Stmt::ForRange {
                    var,
                    start,
                    end,
                    step: None,
                    inclusive: false,
                    body,
                    span: kw.span,
                })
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
            TokenKind::Ident(name) => {
                if self.check(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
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
}
