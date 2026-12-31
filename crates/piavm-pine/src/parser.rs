//! Clean-room Pine Script v5/v6 parser lowering directly into PiaVM IR.

use std::collections::HashSet;

use piavm_abi::{Diagnostic, SignalAction, SourceLanguage, Span};
use piavm_ir::{
    BinaryOp, CallArg, Expr, FnDef, FnParam, Program, ScriptKind, ScriptMeta, Stmt, TypeDef,
    UnaryOp,
};

use crate::lexer::{Token, TokenKind};

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    meta: ScriptMeta,
    known_types: HashSet<String>,
    known_udts: HashSet<String>,
    types: Vec<TypeDef>,
    functions: Vec<FnDef>,
    errors: Vec<Diagnostic>,
}

const BUILTIN_TYPES: &[&str] = &[
    "int", "float", "bool", "string", "color", "series", "simple", "const", "line", "label", "box",
    "table", "linefill", "polyline", "array", "matrix", "map",
];

const STATIC_NAMESPACES: &[&str] = &[
    "ta",
    "math",
    "color",
    "input",
    "strategy",
    "array",
    "line",
    "box",
    "label",
    "chart",
    "str",
    "barstate",
    "timeframe",
    "syminfo",
    "barmerge",
    "xloc",
    "extend",
    "size",
    "request",
    "table",
    "polyline",
    "orca",
    "draw",
];

pub fn parse_tokens(tokens: &[Token]) -> Result<Program, Vec<Diagnostic>> {
    let known_types: HashSet<String> = BUILTIN_TYPES.iter().map(|s| (*s).to_string()).collect();
    let mut p = Parser {
        tokens,
        pos: 0,
        meta: ScriptMeta {
            title: "Pine Script".to_string(),
            kind: ScriptKind::Indicator,
            overlay: true,
            language: SourceLanguage::Pine,
            max_lines_count: 500,
            max_boxes_count: 500,
            max_labels_count: 500,
            max_drawings_count: 500,
        },
        known_types,
        known_udts: HashSet::new(),
        types: Vec::new(),
        functions: Vec::new(),
        errors: Vec::new(),
    };
    let mut body = Vec::new();

    // First pass: register all top-level `type` names so functions & vars can reference UDTs
    // regardless of declaration order.
    for i in 0..tokens.len().saturating_sub(1) {
        if matches!(tokens[i].kind, TokenKind::Type) {
            if let TokenKind::Ident(name) = &tokens[i + 1].kind {
                p.known_types.insert(name.clone());
                p.known_udts.insert(name.clone());
            }
        }
    }

    while !p.at_eof() {
        p.skip_newlines();
        if p.at_eof() {
            break;
        }
        if p.check(&TokenKind::Type) {
            if let Some(ty) = p.parse_type_def() {
                p.types.push(ty);
            } else {
                p.sync_line();
            }
            continue;
        }
        if p.is_arrow_fn_def() {
            if let Some(f) = p.parse_arrow_fn() {
                p.functions.push(f);
            } else {
                p.sync_line();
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
        types: p.types,
        functions: p.functions,
        body,
    })
}

fn map_pine_const(name: &str) -> Option<&'static str> {
    match name {
        // Colors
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
        "color.lime" => Some("#00e676"),
        "color.fuchsia" => Some("#e91e63"),
        "color.maroon" => Some("#880e4f"),
        "color.navy" => Some("#1a237e"),
        "color.olive" => Some("#808000"),
        // Sizes
        "size.auto" | "size.tiny" => Some("tiny"),
        "size.small" => Some("small"),
        "size.normal" => Some("normal"),
        "size.large" => Some("large"),
        "size.huge" => Some("huge"),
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
        "line.style_arrow_left" | "line.style_arrow_right" | "line.style_arrow_both" => {
            Some("solid")
        }
        // Label styles
        "label.style_none" => Some("none"),
        "label.style_label_up" | "label.style_triangleup" | "label.style_arrowup" => Some("up"),
        "label.style_label_down" | "label.style_triangledown" | "label.style_arrowdown" => {
            Some("down")
        }
        "label.style_label_left" => Some("left"),
        "label.style_label_right" => Some("right"),
        "label.style_label_center" | "label.style_circle" | "label.style_cross" => Some("center"),
        // Barmerge
        "barmerge.lookahead_on" => Some("lookahead_on"),
        "barmerge.lookahead_off" => Some("lookahead_off"),
        "barmerge.gaps_on" => Some("gaps_on"),
        "barmerge.gaps_off" => Some("gaps_off"),
        // Strategy directions
        "strategy.long" => Some("strategy.long"),
        "strategy.short" => Some("strategy.short"),
        _ => None,
    }
}

fn is_builtin_dotted_var(name: &str) -> bool {
    matches!(
        name,
        "ta.tr"
            | "barstate.isfirst"
            | "barstate.islast"
            | "barstate.islastconfirmedhistory"
            | "barstate.isrealtime"
            | "barstate.isconfirmed"
            | "barstate.ishistory"
            | "timeframe.isdaily"
            | "timeframe.isweekly"
            | "timeframe.ismonthly"
            | "timeframe.isintraday"
            | "syminfo.tickerid"
            | "syminfo.ticker"
    )
}

fn is_unsupported_pine_call(callee: &str) -> Option<&'static str> {
    if callee.starts_with("table.") || callee.starts_with("polyline.") {
        return Some("TradingView table/polyline UI objects are not implemented in PiaVM v0.4");
    }
    if callee == "library" {
        return Some("Closed external Pine libraries are not supported in PiaVM");
    }
    None
}

fn is_ta_or_math(name: &str) -> bool {
    piavm_ir::TaOp::from_name(name).is_some() || piavm_ir::MathOp::from_name(name).is_some()
}

fn is_host_namespace_call(name: &str) -> bool {
    name.starts_with("array.")
        || name.starts_with("line.")
        || name.starts_with("box.")
        || name.starts_with("label.")
        || name.starts_with("chart.point.")
        || name.starts_with("str.")
        || name.starts_with("timeframe.")
        || name.starts_with("orca.")
        || name.starts_with("draw.")
        || name == "pt"
        || name == "pt_bar"
        || name == "color.new"
        || name == "color.rgb"
        || name == "color.from_gradient"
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

    fn is_type_name(&self, name: &str) -> bool {
        self.known_types.contains(name)
    }

    /// Returns token count consumed by a type annotation starting at `offset` (e.g. `float` -> 1, `array<orderBlock>` -> 4).
    fn type_annotation_len(&self, offset: usize) -> Option<usize> {
        let Some(Token {
            kind: TokenKind::Ident(name),
            ..
        }) = self.peek_at(offset)
        else {
            return None;
        };
        if !self.is_type_name(name) {
            return None;
        }
        let mut idx = offset + 1;
        if matches!(self.peek_at(idx).map(|t| &t.kind), Some(TokenKind::Lt)) {
            let mut depth = 1usize;
            idx += 1;
            while let Some(t) = self.peek_at(idx) {
                match t.kind {
                    TokenKind::Lt => depth += 1,
                    TokenKind::Gt => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(idx + 1 - offset);
                        }
                    }
                    TokenKind::Newline | TokenKind::Eof => return None,
                    _ => {}
                }
                idx += 1;
            }
            return None;
        }
        Some(1)
    }

    fn consume_type_annotation(&mut self) -> bool {
        if let Some(len) = self.type_annotation_len(0) {
            for _ in 0..len {
                self.advance();
            }
            true
        } else {
            false
        }
    }

    fn try_consume_generic_args(&mut self) {
        if !self.check(&TokenKind::Lt) {
            return;
        }
        // Only treat `<...>` as generic type arguments when followed by `(` after matching `>`.
        let mut depth = 1usize;
        let mut idx = 1usize;
        while let Some(t) = self.peek_at(idx) {
            match &t.kind {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt => {
                    depth -= 1;
                    if depth == 0 {
                        if matches!(self.peek_at(idx + 1).map(|n| &n.kind), Some(TokenKind::LParen))
                        {
                            for _ in 0..=idx {
                                self.advance();
                            }
                        }
                        return;
                    }
                }
                TokenKind::Ident(_) | TokenKind::Comma | TokenKind::Dot => {}
                _ => return,
            }
            idx += 1;
        }
    }

    fn parse_type_def(&mut self) -> Option<TypeDef> {
        let kw = self.advance(); // 'type'
        let name_tok = self.advance();
        let TokenKind::Ident(name) = name_tok.kind else {
            self.errors.push(Diagnostic::error(
                "E0201",
                "Expected type name after 'type'",
                Some(name_tok.span),
            ));
            return None;
        };
        self.known_types.insert(name.clone());
        self.known_udts.insert(name.clone());

        self.skip_newlines();
        let mut fields = Vec::new();
        if self.check(&TokenKind::Indent) {
            self.advance();
            while !self.at_eof() && !self.check(&TokenKind::Dedent) {
                self.skip_newlines();
                if self.check(&TokenKind::Dedent) || self.at_eof() {
                    break;
                }
                // Field format: `<type> <field_name> [= <default_expr>]`
                if let Some(tlen) = self.type_annotation_len(0) {
                    if matches!(self.peek_at(tlen).map(|t| &t.kind), Some(TokenKind::Ident(_))) {
                        for _ in 0..tlen {
                            self.advance();
                        }
                    }
                }
                let ftok = self.advance();
                let TokenKind::Ident(field_name) = ftok.kind else {
                    self.errors.push(Diagnostic::error(
                        "E0201",
                        "Expected field name in type definition",
                        Some(ftok.span),
                    ));
                    self.sync_line();
                    continue;
                };
                let default = if self.check(&TokenKind::Eq) {
                    self.advance();
                    self.parse_expr()
                } else {
                    None
                };
                fields.push((field_name, default));
                self.skip_newlines();
            }
            if self.check(&TokenKind::Dedent) {
                self.advance();
            }
        }
        Some(TypeDef {
            name,
            fields,
            span: kw.span,
        })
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
        let TokenKind::Ident(name) = name_tok.kind else {
            return None;
        };
        self.expect(TokenKind::LParen, "Expected '('")?;
        let mut params = Vec::new();
        while !self.at_eof() && !self.check(&TokenKind::RParen) {
            // Skip optional type annotation (`pivot`, `array<float>`, `int`, etc.)
            if let Some(tlen) = self.type_annotation_len(0) {
                if matches!(self.peek_at(tlen).map(|t| &t.kind), Some(TokenKind::Ident(_))) {
                    for _ in 0..tlen {
                        self.advance();
                    }
                }
            }
            let tok = self.advance();
            if let TokenKind::Ident(pn) = tok.kind {
                let default = if self.check(&TokenKind::Eq) {
                    self.advance();
                    self.parse_expr()
                } else {
                    None
                };
                params.push(FnParam { name: pn, default });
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
            self.parse_stmt_multi()
        }
    }

    fn parse_stmt_multi(&mut self) -> Option<Vec<Stmt>> {
        self.skip_newlines();
        let tok = self.peek().clone();

        // Tuple destructuring: `[a, b, ...] = expr`
        if matches!(tok.kind, TokenKind::LBracket) {
            return Some(self.parse_tuple_destructure());
        }

        // Persistent variable: `var [type] name = expr` or `varip [type] name = expr`
        if matches!(tok.kind, TokenKind::Var | TokenKind::VarIp) {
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
            return Some(vec![self.parse_for()?]);
        }

        // Typed declaration: `<type> name = expr` (including `array<T> name = ...` and UDTs)
        if let Some(tlen) = self.type_annotation_len(0) {
            if let Some(Token {
                kind: TokenKind::Ident(var_name),
                span: var_span,
            }) = self.peek_at(tlen).cloned()
            {
                if matches!(self.peek_at(tlen + 1).map(|t| &t.kind), Some(TokenKind::Eq)) {
                    for _ in 0..tlen {
                        self.advance();
                    }
                    self.advance(); // var_name
                    self.advance(); // '='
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

        // Simple variable declaration / reassignment
        if let TokenKind::Ident(first) = tok.kind.clone() {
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

            // Directives, plots, alerts, strategy calls
            if matches!(self.peek_at(1).map(|t| &t.kind), Some(TokenKind::LParen))
                && matches!(
                    first.as_str(),
                    "indicator"
                        | "strategy"
                        | "plot"
                        | "plotcandle"
                        | "barcolor"
                        | "hline"
                        | "plotshape"
                        | "alert"
                        | "alertcondition"
                )
            {
                self.advance();
                if let Some(stmts) = self.try_parse_pine_stmt_call(&first, tok.span) {
                    self.skip_newlines();
                    return Some(stmts);
                }
            }

            // Dotted statement calls (`strategy.entry`, `strategy.exit`, `strategy.close`, unsupported `table.*`)
            if matches!(self.peek_at(1).map(|t| &t.kind), Some(TokenKind::Dot)) {
                if let Some((dotted, consumed)) = self.peek_dotted_name(0) {
                    if matches!(self.peek_at(consumed).map(|t| &t.kind), Some(TokenKind::LParen)) {
                        if let Some(reason) = is_unsupported_pine_call(&dotted) {
                            self.errors.push(
                                Diagnostic::error(
                                    "E4001",
                                    format!("{dotted}: {reason}"),
                                    Some(tok.span),
                                )
                                .with_hint(
                                    "Remove or replace TradingView-specific UI/network calls.",
                                ),
                            );
                            return None;
                        }
                        if matches!(
                            dotted.as_str(),
                            "strategy.entry"
                                | "strategy.exit"
                                | "strategy.close"
                                | "strategy.close_all"
                        ) {
                            for _ in 0..consumed {
                                self.advance();
                            }
                            if let Some(stmts) = self.try_parse_pine_stmt_call(&dotted, tok.span) {
                                self.skip_newlines();
                                return Some(stmts);
                            }
                        }
                    }
                }
            }
        }

        // General expression or field reassignment (`p_ivot.crossed := true`)
        let expr = self.parse_expr()?;
        if self.check(&TokenKind::ColonEq) {
            let eq_tok = self.advance();
            let rhs = self.parse_expr()?;
            self.skip_newlines();
            return Some(vec![match expr {
                Expr::Var(name, _) => Stmt::Assign {
                    name,
                    expr: rhs,
                    span: eq_tok.span,
                },
                Expr::Field { object, field, .. } => Stmt::FieldAssign {
                    object: *object,
                    field,
                    expr: rhs,
                    span: eq_tok.span,
                },
                _ => {
                    self.errors.push(Diagnostic::error(
                        "E0202",
                        "Invalid assignment target for ':='",
                        Some(eq_tok.span),
                    ));
                    return None;
                }
            }]);
        }

        self.skip_newlines();
        Some(vec![Stmt::ExprStmt {
            expr,
            span: tok.span,
        }])
    }

    fn peek_dotted_name(&self, offset: usize) -> Option<(String, usize)> {
        let Some(Token {
            kind: TokenKind::Ident(first),
            ..
        }) = self.peek_at(offset)
        else {
            return None;
        };
        let mut name = first.clone();
        let mut idx = offset + 1;
        while matches!(self.peek_at(idx).map(|t| &t.kind), Some(TokenKind::Dot)) {
            if let Some(Token {
                kind: TokenKind::Ident(part),
                ..
            }) = self.peek_at(idx + 1)
            {
                name.push('.');
                name.push_str(part);
                idx += 2;
            } else {
                break;
            }
        }
        Some((name, idx - offset))
    }

    fn parse_typed_ident(&mut self) -> Option<(String, Span)> {
        let _ = self.type_annotation_len(0).and_then(|len| {
            matches!(self.peek_at(len).map(|t| &t.kind), Some(TokenKind::Ident(_))).then(|| {
                self.consume_type_annotation();
            })
        });
        let tok = self.advance();
        let TokenKind::Ident(name) = tok.kind else {
            self.errors.push(Diagnostic::error(
                "E0201",
                "Expected identifier",
                Some(tok.span),
            ));
            return None;
        };
        Some((name, tok.span))
    }

    fn parse_for(&mut self) -> Option<Stmt> {
        let kw = self.advance(); // 'for'
        if self.check(&TokenKind::LBracket) {
            // `for [index, item] in iterable`
            self.advance();
            let (first, _) = self.parse_typed_ident()?;
            let mut second = None;
            if self.check(&TokenKind::Comma) {
                self.advance();
                let (s, _) = self.parse_typed_ident()?;
                second = Some(s);
            }
            self.expect(TokenKind::RBracket, "Expected ']' in for-in loop")?;
            self.expect(TokenKind::In, "Expected 'in' in for-in loop")?;
            let iterable = self.parse_expr()?;
            let body = self.parse_block()?;
            let (index_var, elem_var) = match second {
                Some(elem) => (Some(first), elem),
                None => (None, first),
            };
            return Some(Stmt::ForEach {
                index_var,
                elem_var,
                iterable,
                body,
                span: kw.span,
            });
        }

        let (var, _) = self.parse_typed_ident()?;
        if self.check(&TokenKind::In) {
            self.advance();
            let iterable = self.parse_expr()?;
            let body = self.parse_block()?;
            return Some(Stmt::ForEach {
                index_var: None,
                elem_var: var,
                iterable,
                body,
                span: kw.span,
            });
        }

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
        Some(Stmt::ForRange {
            var,
            start,
            end,
            step,
            inclusive: true,
            body,
            span: kw.span,
        })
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

        let call_info = match &expr {
            Expr::Call { callee, args, span } => Some((callee.as_str(), args.clone(), *span)),
            Expr::CallKw { callee, args, span } => Some((
                callee.as_str(),
                args.iter().map(|a| a.expr.clone()).collect(),
                *span,
            )),
            _ => None,
        };
        if let Some((callee, args, span)) = call_info {
            let mut out = Vec::new();
            match callee {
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
                    return out;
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
                    return out;
                }
                _ => {}
            }
        }

        // General tuple destructuring (e.g. `request.security(..., [high[1], low[1], time[1], time])`)
        vec![Stmt::TupleLet {
            names: names.into_iter().map(|(n, _)| n).collect(),
            expr,
            span: start.span,
        }]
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

    fn parse_switch(&mut self) -> Option<Expr> {
        let kw = self.advance(); // 'switch'
        let subject = if !self.check(&TokenKind::Newline) && !self.at_eof() {
            Some(Box::new(self.parse_expr()?))
        } else {
            None
        };
        self.skip_newlines();
        let mut arms = Vec::new();
        if self.check(&TokenKind::Indent) {
            self.advance();
            while !self.at_eof() && !self.check(&TokenKind::Dedent) {
                self.skip_newlines();
                if self.check(&TokenKind::Dedent) || self.at_eof() {
                    break;
                }
                if self.check(&TokenKind::FatArrow) {
                    self.advance();
                    let val = self.parse_expr()?;
                    arms.push((None, val));
                } else {
                    let pat = self.parse_expr()?;
                    self.expect(TokenKind::FatArrow, "Expected '=>' in switch arm")?;
                    let val = self.parse_expr()?;
                    arms.push((Some(pat), val));
                }
                self.skip_newlines();
            }
            if self.check(&TokenKind::Dedent) {
                self.advance();
            }
        }
        Some(Expr::Switch {
            subject,
            arms,
            span: kw.span,
        })
    }

    fn try_parse_pine_stmt_call(&mut self, name: &str, span: Span) -> Option<Vec<Stmt>> {
        match name {
            "indicator" | "strategy" => {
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
                    match a.name.as_deref() {
                        Some("overlay") => {
                            if let Expr::Bool(b, _) = a.expr {
                                self.meta.overlay = b;
                            }
                        }
                        Some("max_lines_count") => {
                            if let Expr::Number(n, _) = a.expr {
                                self.meta.max_lines_count = (n.max(1.0) as usize).min(2000);
                            }
                        }
                        Some("max_boxes_count") => {
                            if let Expr::Number(n, _) = a.expr {
                                self.meta.max_boxes_count = (n.max(1.0) as usize).min(2000);
                            }
                        }
                        Some("max_labels_count") => {
                            if let Expr::Number(n, _) = a.expr {
                                self.meta.max_labels_count = (n.max(1.0) as usize).min(2000);
                            }
                        }
                        _ => {}
                    }
                }
                Some(Vec::new())
            }
            "plot" => {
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
            "plotcandle" => {
                let args = self.parse_call_args()?;
                let open_expr = args.first().map(|a| a.expr.clone())?;
                let color_expr = args
                    .iter()
                    .find(|a| a.name.as_deref() == Some("color"))
                    .map(|a| a.expr.clone())
                    .unwrap_or_else(|| Expr::Str("#08a88a".into(), span));
                let cond = Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(Expr::Call {
                        callee: "na".into(),
                        args: vec![open_expr],
                        span,
                    }),
                    span,
                };
                Some(vec![Stmt::EmitBarColor {
                    color: color_expr,
                    cond: Some(cond),
                    span,
                }])
            }
            "barcolor" => {
                let args = self.parse_call_args()?;
                let color_expr = args.first().map(|a| a.expr.clone())?;
                Some(vec![Stmt::EmitBarColor {
                    color: color_expr,
                    cond: None,
                    span,
                }])
            }
            "hline" => {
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
            TokenKind::Plus => {
                self.advance();
                self.parse_unary()
            }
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
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Option<Expr> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.check(&TokenKind::Dot) {
                self.advance();
                let field_tok = self.advance();
                let TokenKind::Ident(field) = field_tok.kind else {
                    self.errors.push(Diagnostic::error(
                        "E0201",
                        "Expected field or method name after '.'",
                        Some(field_tok.span),
                    ));
                    return None;
                };
                self.try_consume_generic_args();
                if self.check(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    expr = Expr::MethodCall {
                        object: Box::new(expr),
                        method: field,
                        args,
                        span: field_tok.span,
                    };
                } else {
                    expr = Expr::Field {
                        object: Box::new(expr),
                        field,
                        span: field_tok.span,
                    };
                }
            } else if self.check(&TokenKind::LBracket) {
                self.advance();
                let offset = self.parse_expr()?;
                self.expect(TokenKind::RBracket, "Expected ']' after series offset")?;
                match expr {
                    Expr::Var(target, span) => {
                        expr = Expr::SeriesIndex {
                            target,
                            offset: Box::new(offset),
                            span,
                        };
                    }
                    other => {
                        let sp = other.span();
                        expr = Expr::MethodCall {
                            object: Box::new(other),
                            method: "get".to_string(),
                            args: vec![CallArg {
                                name: None,
                                expr: offset,
                            }],
                            span: sp,
                        };
                    }
                }
            } else {
                break;
            }
        }
        Some(expr)
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Switch => self.parse_switch(),
            TokenKind::Number(n) => {
                self.advance();
                Some(Expr::Number(n, tok.span))
            }
            TokenKind::Str(s) => {
                self.advance();
                Some(Expr::Str(s, tok.span))
            }
            TokenKind::True => {
                self.advance();
                Some(Expr::Bool(true, tok.span))
            }
            TokenKind::False => {
                self.advance();
                Some(Expr::Bool(false, tok.span))
            }
            TokenKind::Na => {
                self.advance();
                Some(Expr::Na(tok.span))
            }
            TokenKind::LBracket => {
                self.advance();
                let mut items = Vec::new();
                while !self.at_eof() && !self.check(&TokenKind::RBracket) {
                    items.push(self.parse_expr()?);
                    if self.check(&TokenKind::Comma) {
                        self.advance();
                    } else {
                        break;
                    }
                }
                self.expect(TokenKind::RBracket, "Expected ']'")?;
                Some(Expr::ArrayLit(items, tok.span))
            }
            TokenKind::LParen => {
                self.advance();
                let inner = self.parse_expr()?;
                self.expect(TokenKind::RParen, "Expected ')'")?;
                Some(inner)
            }
            TokenKind::Ident(name) => {
                // Static dotted namespaces (only when followed by `.`)
                if matches!(self.peek_at(1).map(|t| &t.kind), Some(TokenKind::Dot))
                    && (STATIC_NAMESPACES.contains(&name.as_str()) || self.known_udts.contains(&name))
                {
                    if let Some((dotted, consumed)) = self.peek_dotted_name(0) {
                        for _ in 0..consumed {
                            self.advance();
                        }
                        self.try_consume_generic_args();

                        if self.check(&TokenKind::LParen) {
                            let args = self.parse_call_args()?;
                            if let Some(reason) = is_unsupported_pine_call(&dotted) {
                                self.errors.push(Diagnostic::error(
                                    "E4001",
                                    format!("{dotted}: {reason}"),
                                    Some(tok.span),
                                ));
                                return None;
                            }
                            if dotted == "input" || dotted.starts_with("input.") {
                                let def = args
                                    .iter()
                                    .find(|a| a.name.as_deref() == Some("defval"))
                                    .or_else(|| args.first())
                                    .map(|a| a.expr.clone())
                                    .unwrap_or(Expr::Na(tok.span));
                                return Some(def);
                            }
                            if dotted == "request.security" || dotted == "request.security_lower_tf"
                            {
                                let symbol = args
                                    .first()
                                    .map(|a| a.expr.clone())
                                    .unwrap_or_else(|| Expr::Str("".into(), tok.span));
                                let timeframe = args
                                    .get(1)
                                    .map(|a| a.expr.clone())
                                    .unwrap_or_else(|| Expr::Str("".into(), tok.span));
                                let raw_expr = args
                                    .get(2)
                                    .map(|a| a.expr.clone())
                                    .unwrap_or(Expr::Na(tok.span));
                                let body_expr = match raw_expr {
                                    Expr::ArrayLit(elems, sp) => Expr::TupleLit(elems, sp),
                                    other => other,
                                };
                                return Some(Expr::RequestSecurity {
                                    symbol: Box::new(symbol),
                                    timeframe: Box::new(timeframe),
                                    expr: Box::new(body_expr),
                                    span: tok.span,
                                });
                            }
                            if let Some(type_name) = dotted.strip_suffix(".new") {
                                if self.known_udts.contains(type_name) {
                                    return Some(Expr::NewObject {
                                        type_name: type_name.to_string(),
                                        args,
                                        span: tok.span,
                                    });
                                }
                            }
                            if is_ta_or_math(&dotted) {
                                let expr_args = args.into_iter().map(|a| a.expr).collect();
                                return Some(Expr::Call {
                                    callee: dotted,
                                    args: expr_args,
                                    span: tok.span,
                                });
                            }
                            if is_host_namespace_call(&dotted) {
                                let normalized = if dotted.starts_with("array.new_") {
                                    "array.new".to_string()
                                } else {
                                    dotted
                                };
                                return Some(Expr::HostCall {
                                    callee: normalized,
                                    args,
                                    span: tok.span,
                                });
                            }
                            return Some(Expr::CallKw {
                                callee: dotted,
                                args,
                                span: tok.span,
                            });
                        }

                        if let Some(val) = map_pine_const(&dotted) {
                            return Some(Expr::Str(val.to_string(), tok.span));
                        }
                        if is_builtin_dotted_var(&dotted) {
                            return Some(Expr::Var(dotted, tok.span));
                        }
                        // Fallback: e.g. UDT field if user shadowed a namespace name without `(`
                        return Some(Expr::Var(dotted, tok.span));
                    }
                }

                self.advance();
                self.try_consume_generic_args();

                if self.check(&TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    if name == "input" {
                        let def = args
                            .iter()
                            .find(|a| a.name.as_deref() == Some("defval"))
                            .or_else(|| args.first())
                            .map(|a| a.expr.clone())
                            .unwrap_or(Expr::Na(tok.span));
                        return Some(def);
                    }
                    if matches!(name.as_str(), "color" | "int" | "float" | "bool") {
                        return Some(args.first().map(|a| a.expr.clone()).unwrap_or(Expr::Na(tok.span)));
                    }
                    if name == "string" {
                        return Some(Expr::HostCall {
                            callee: "str.tostring".to_string(),
                            args,
                            span: tok.span,
                        });
                    }
                    if matches!(name.as_str(), "pt" | "pt_bar") {
                        return Some(Expr::HostCall {
                            callee: name,
                            args,
                            span: tok.span,
                        });
                    }
                    if is_ta_or_math(&name) {
                        let expr_args = args.into_iter().map(|a| a.expr).collect();
                        return Some(Expr::Call {
                            callee: name,
                            args: expr_args,
                            span: tok.span,
                        });
                    }
                    return Some(Expr::CallKw {
                        callee: name,
                        args,
                        span: tok.span,
                    });
                }

                Some(Expr::Var(name, tok.span))
            }
            other => {
                self.advance();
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
    fn supports_udt_arrays_drawings_switch_htf_and_persistent_fn_var() {
        let src = r##"
//@version=5
indicator("Clean Room SMC", overlay=true, max_lines_count=100, max_boxes_count=100, max_labels_count=100)

BULL = +1
BEAR = -1
SOLID = 'solid'
DASHED = 'dashed'

type pivot
    float level
    int barTime = time
    bool crossed = false

type zone
    float top
    float bottom
    box visual

var pivot swingHigh = pivot.new(na, time, false)
var array<zone> zones = array.new<zone>()
var array<float> highs = array.new<float>()
highs.push(high)

modeInput = input.string('All', 'Mode', options = ['All', 'BOS'])

getStyle(string s) =>
    switch s
        SOLID => line.style_solid
        DASHED => line.style_dashed
        => line.style_dotted

legCount(int size) =>
    var int count = 0
    if high[size] > ta.highest(size)
        count := count + 1
    count

storeZone(pivot p, bool active = true, int bias) =>
    if active and bias == BULL
        b = box.new(chart.point.new(p.barTime, na, high), chart.point.new(time, na, low), xloc=xloc.bar_time, bgcolor=color.new(#089981, 80), border_color=color(na))
        zones.unshift(zone.new(high, low, b))

swings = legCount(3)
if bar_index == 10
    swingHigh.level := high
    swingHigh.barTime := time
    storeZone(swingHigh, bias=BULL)
    l = line.new(chart.point.new(time[3], na, high[3]), chart.point.new(time, na, high), xloc=xloc.bar_time, color=color.green, style=getStyle(DASHED))
    lb = label.new(chart.point.new(time, na, high), 'BOS', xloc=xloc.bar_time, color=color(na), textcolor=color.green, style=label.style_label_down, size=size.small)
    l.set_first_point(chart.point.new(time[5], na, high[5]))
    lb.set_text(str.format('BOS {0}', 1))

[htfHigh, htfLow] = request.security(syminfo.tickerid, 'D', [high[1], low[1]], lookahead=barmerge.lookahead_on)
vol = ta.cum(ta.tr) / math.max(bar_index, 1)
plotcandle(open, high, low, close, color=BULL == 1 ? color.green : color.red)
alertcondition(bar_index == 10, 'BOS Alert', 'Structure break')

for [idx, z] in zones
    if idx > 5
        z.visual.delete()
        zones.remove(idx)

if barstate.islast
    line.new(na, na, na, na)
    _idx = highs.indexof(highs.max())
    _s = highs.slice(0, math.min(5, highs.size()))
    if _s.size() > 0 and _idx >= 0
        label.new(chart.point.new(na, last_bar_index, htfHigh), 'PDH', xloc=xloc.bar_index, textcolor=color.blue, style=label.style_label_left, size=size.tiny)

plot(swings + vol * 0, title="Swings", color=color.blue)
"##;
        let bc = compile(src).expect("clean-room SMC pine compiles");
        let res = run_bars(
            &bc,
            &sample_bars(),
            &ExecutionLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(res.success, "exec failed: {:?}", res.diagnostics);
        assert!(!res.lines.is_empty(), "expected chart lines");
        assert!(!res.boxes.is_empty(), "expected chart boxes");
        assert!(!res.labels.is_empty(), "expected chart labels");
        assert!(!res.alerts.is_empty(), "expected alerts");
        assert!(!res.bar_colors.is_empty(), "expected bar colors");
        assert_eq!(res.labels[0].text, "BOS 1");
        assert_eq!(
            res.boxes[0].bg_color.as_deref(),
            Some("#08998133"),
            "color.new(#089981, 80) must emit RGBA alpha 0x33"
        );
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

    #[test]
    fn supports_orca_and_draw_host_calls_in_pine() {
        let src = r#"
//@version=5
indicator("Hybrid", overlay=true)
if barstate.islast
    line.new(time[3], high[3], time, high, xloc=xloc.bar_time, color=color.green)
    draw.fib(pt(time[5], low[5]), pt(time, high), color=color.blue)
    orca.draw("rect", [pt(time[4], high), pt(time, low)], fill=color.new(#3179f5, 80), extend=extend.right)
"#;
        let bc = compile(src).expect("compile hybrid pine");
        let res = run_bars(
            &bc,
            &sample_bars(),
            &ExecutionLimits::default(),
            &BacktestConfig::default(),
        );
        assert!(res.success, "exec failed: {:?}", res.diagnostics);
        assert_eq!(res.lines.len(), 1);
        assert_eq!(res.drawings.len(), 2);
        assert_eq!(res.drawings[0].tool, "fibonacci_retracement");
        assert_eq!(res.drawings[1].tool, "rect");
        assert_eq!(res.drawings[1].fill_color.as_deref(), Some("#3179f533"));
    }
}
