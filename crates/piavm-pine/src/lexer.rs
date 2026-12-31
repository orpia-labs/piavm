//! Clean-room indentation-aware tokenizer for Pine Script v5/v6.

use piavm_abi::{Diagnostic, Span};

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Ident(String),
    Number(f64),
    Str(String),
    // Keywords
    Type,
    Var,
    VarIp,
    If,
    Else,
    For,
    In,
    To,
    By,
    While,
    Switch,
    And,
    Or,
    Not,
    True,
    False,
    Na,
    // Operators & punctuation
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Eq,
    ColonEq,
    EqEq,
    BangEq,
    Lt,
    Le,
    Gt,
    Ge,
    FatArrow,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Dot,
    Question,
    Colon,
    // Layout
    Newline,
    Indent,
    Dedent,
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub fn tokenize(source: &str) -> Result<Vec<Token>, Vec<Diagnostic>> {
    let mut tokens = Vec::new();
    let mut errors = Vec::new();
    let mut indent_stack: Vec<usize> = Vec::new();
    let mut paren_depth: usize = 0;

    for (line_idx, raw_line) in source.lines().enumerate() {
        let line_no = line_idx + 1;
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let bytes = line.as_bytes();
        let mut i = 0usize;
        let mut indent = 0usize;

        while i < bytes.len() {
            match bytes[i] {
                b' ' => {
                    indent += 1;
                    i += 1;
                }
                b'\t' => {
                    indent += 4;
                    i += 1;
                }
                _ => break,
            }
        }

        if i >= bytes.len() || (bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/')) {
            continue;
        }

        if paren_depth == 0 {
            if let Some(&top) = indent_stack.last() {
                if indent > top {
                    indent_stack.push(indent);
                    tokens.push(Token {
                        kind: TokenKind::Indent,
                        span: Span::new(line_no, 1, indent),
                    });
                } else if indent < top {
                    while let Some(&cur) = indent_stack.last() {
                        if indent < cur {
                            indent_stack.pop();
                            tokens.push(Token {
                                kind: TokenKind::Dedent,
                                span: Span::new(line_no, 1, indent),
                            });
                        } else {
                            break;
                        }
                    }
                    if indent_stack.last().copied() != Some(indent) {
                        errors.push(Diagnostic::error(
                            "E0001",
                            "Inconsistent indentation in Pine script",
                            Some(Span::new(line_no, 1, indent.max(1))),
                        ));
                    }
                }
            } else {
                indent_stack.push(indent);
            }
        }

        while i < bytes.len() {
            let b = bytes[i];
            let col = i + 1;
            match b {
                b' ' | b'\t' => {
                    i += 1;
                }
                b'/' if bytes.get(i + 1) == Some(&b'/') => break,
                b'#' => {
                    let start = i;
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                        i += 1;
                    }
                    tokens.push(Token {
                        kind: TokenKind::Str(line[start..i].to_string()),
                        span: Span::new(line_no, col, i - start),
                    });
                }
                b'"' | b'\'' => {
                    let quote = b;
                    i += 1;
                    let start = i;
                    let mut s = String::new();
                    let mut closed = false;
                    while i < bytes.len() {
                        let ch = bytes[i];
                        if ch == b'\\' && i + 1 < bytes.len() {
                            match bytes[i + 1] {
                                b'n' => s.push('\n'),
                                b't' => s.push('\t'),
                                b'"' => s.push('"'),
                                b'\'' => s.push('\''),
                                b'\\' => s.push('\\'),
                                other => s.push(other as char),
                            }
                            i += 2;
                        } else if ch == quote {
                            i += 1;
                            closed = true;
                            break;
                        } else {
                            let rest = &line[i..];
                            let c = rest.chars().next().unwrap();
                            s.push(c);
                            i += c.len_utf8();
                        }
                    }
                    if !closed {
                        errors.push(Diagnostic::error(
                            "E0002",
                            "Unterminated string literal",
                            Some(Span::new(line_no, col, i.saturating_sub(start) + 1)),
                        ));
                    }
                    tokens.push(Token {
                        kind: TokenKind::Str(s),
                        span: Span::new(line_no, col, i.saturating_sub(col - 1)),
                    });
                }
                b'0'..=b'9' => {
                    let start = i;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                    if bytes.get(i) == Some(&b'.')
                        && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
                    {
                        i += 1;
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                    let slice = &line[start..i];
                    if let Ok(n) = slice.parse::<f64>() {
                        tokens.push(Token {
                            kind: TokenKind::Number(n),
                            span: Span::new(line_no, col, i - start),
                        });
                    } else {
                        errors.push(Diagnostic::error(
                            "E0003",
                            format!("Invalid number literal '{slice}'"),
                            Some(Span::new(line_no, col, i - start)),
                        ));
                    }
                }
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                    let start = i;
                    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                        i += 1;
                    }
                    let ident = &line[start..i];
                    let kind = match ident {
                        "type" => TokenKind::Type,
                        "var" => TokenKind::Var,
                        "varip" => TokenKind::VarIp,
                        "if" => TokenKind::If,
                        "else" => TokenKind::Else,
                        "for" => TokenKind::For,
                        "in" => TokenKind::In,
                        "to" => TokenKind::To,
                        "by" => TokenKind::By,
                        "while" => TokenKind::While,
                        "switch" => TokenKind::Switch,
                        "and" => TokenKind::And,
                        "or" => TokenKind::Or,
                        "not" => TokenKind::Not,
                        "true" => TokenKind::True,
                        "false" => TokenKind::False,
                        "na" => TokenKind::Na,
                        _ => TokenKind::Ident(ident.to_string()),
                    };
                    tokens.push(Token {
                        kind,
                        span: Span::new(line_no, col, i - start),
                    });
                }
                b'.' => {
                    tokens.push(Token {
                        kind: TokenKind::Dot,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b'+' => {
                    tokens.push(Token {
                        kind: TokenKind::Plus,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b'-' => {
                    tokens.push(Token {
                        kind: TokenKind::Minus,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b'*' => {
                    tokens.push(Token {
                        kind: TokenKind::Star,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b'/' => {
                    tokens.push(Token {
                        kind: TokenKind::Slash,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b'%' => {
                    tokens.push(Token {
                        kind: TokenKind::Percent,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b'=' => {
                    if bytes.get(i + 1) == Some(&b'=') {
                        tokens.push(Token {
                            kind: TokenKind::EqEq,
                            span: Span::new(line_no, col, 2),
                        });
                        i += 2;
                    } else if bytes.get(i + 1) == Some(&b'>') {
                        tokens.push(Token {
                            kind: TokenKind::FatArrow,
                            span: Span::new(line_no, col, 2),
                        });
                        i += 2;
                    } else {
                        tokens.push(Token {
                            kind: TokenKind::Eq,
                            span: Span::new(line_no, col, 1),
                        });
                        i += 1;
                    }
                }
                b'!' if bytes.get(i + 1) == Some(&b'=') => {
                    tokens.push(Token {
                        kind: TokenKind::BangEq,
                        span: Span::new(line_no, col, 2),
                    });
                    i += 2;
                }
                b'<' => {
                    if bytes.get(i + 1) == Some(&b'=') {
                        tokens.push(Token {
                            kind: TokenKind::Le,
                            span: Span::new(line_no, col, 2),
                        });
                        i += 2;
                    } else {
                        tokens.push(Token {
                            kind: TokenKind::Lt,
                            span: Span::new(line_no, col, 1),
                        });
                        i += 1;
                    }
                }
                b'>' => {
                    if bytes.get(i + 1) == Some(&b'=') {
                        tokens.push(Token {
                            kind: TokenKind::Ge,
                            span: Span::new(line_no, col, 2),
                        });
                        i += 2;
                    } else {
                        tokens.push(Token {
                            kind: TokenKind::Gt,
                            span: Span::new(line_no, col, 1),
                        });
                        i += 1;
                    }
                }
                b':' => {
                    if bytes.get(i + 1) == Some(&b'=') {
                        tokens.push(Token {
                            kind: TokenKind::ColonEq,
                            span: Span::new(line_no, col, 2),
                        });
                        i += 2;
                    } else {
                        tokens.push(Token {
                            kind: TokenKind::Colon,
                            span: Span::new(line_no, col, 1),
                        });
                        i += 1;
                    }
                }
                b'(' => {
                    paren_depth += 1;
                    tokens.push(Token {
                        kind: TokenKind::LParen,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b')' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    tokens.push(Token {
                        kind: TokenKind::RParen,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b'[' => {
                    paren_depth += 1;
                    tokens.push(Token {
                        kind: TokenKind::LBracket,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b']' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    tokens.push(Token {
                        kind: TokenKind::RBracket,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b',' => {
                    tokens.push(Token {
                        kind: TokenKind::Comma,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                b'?' => {
                    tokens.push(Token {
                        kind: TokenKind::Question,
                        span: Span::new(line_no, col, 1),
                    });
                    i += 1;
                }
                other => {
                    errors.push(Diagnostic::error(
                        "E0004",
                        format!("Unexpected character '{}'", other as char),
                        Some(Span::new(line_no, col, 1)),
                    ));
                    i += 1;
                }
            }
        }

        if paren_depth == 0 {
            tokens.push(Token {
                kind: TokenKind::Newline,
                span: Span::new(line_no, line.len() + 1, 0),
            });
        }
    }

    let last_line = source.lines().count().max(1);
    while indent_stack.len() > 1 {
        indent_stack.pop();
        tokens.push(Token {
            kind: TokenKind::Dedent,
            span: Span::new(last_line, 1, 0),
        });
    }
    tokens.push(Token {
        kind: TokenKind::Eof,
        span: Span::new(last_line, 1, 0),
    });

    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(tokens)
}
