//! Deterministic recursive-descent parser and canonical formatter for the [`Payoff`] DSL (`PR02`).
//!
//! Grammar overview:
//! ```text
//! payoff "NAME" currency USD collateral USD {
//!   state paid = 0.0;
//!   event 2026-06-15 {
//!     let s = observe("FX.EURUSD", 2026-06-15);
//!     if between(s, 1.05, 1.15) {
//!       set paid = paid + 1000.0;
//!       pay 1000.0 USD on 2026-06-17;
//!     } else {
//!       terminate;
//!     }
//!   }
//! }
//! ```

use std::collections::BTreeMap;
use std::str::FromStr;

use tenorquant_core::{Currency, Date};
use tenorquant_market::{Error, Result};

use crate::payoff::{
    BinaryOp, CompareOp, Cond, Expr, PAYOFF_SCHEMA_VERSION, Payoff, PayoffEvent, Stmt, UnaryOp,
};

/// Line-and-column diagnostic returned when [`parse_payoff`] encounters invalid DSL syntax (`PR02`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("payoff parse error at line {line}, column {column}: {message}")]
pub struct PayoffParseError {
    /// 1-based line number.
    pub line: usize,
    /// 1-based UTF-8 character column.
    pub column: usize,
    /// Human-readable description of the syntax error.
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
enum TokKind {
    Ident(String),
    Str(String),
    Number(f64),
    DateLit(Date),
    LBrace,
    RBrace,
    LParen,
    RParen,
    Comma,
    Semi,
    Plus,
    Minus,
    Star,
    Slash,
    Assign,
    Lt,
    Le,
    Gt,
    Ge,
    AndAnd,
    OrOr,
    Bang,
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokKind,
    line: usize,
    col: usize,
}

const MAX_AST_DEPTH: usize = 64;

fn tokenize(input: &str) -> std::result::Result<Vec<Token>, PayoffParseError> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut i = 0_usize;
    let mut line = 1_usize;
    let mut col = 1_usize;
    let mut out = Vec::new();

    while i < n {
        let ch = chars[i];
        if ch == '\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if ch.is_whitespace() {
            i += 1;
            col += 1;
            continue;
        }
        // Line comments `# ...` or `// ...`
        if ch == '#' || (ch == '/' && i + 1 < n && chars[i + 1] == '/') {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        let start_line = line;
        let start_col = col;

        if ch == '"' {
            i += 1;
            col += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < n {
                let c = chars[i];
                if c == '"' {
                    i += 1;
                    col += 1;
                    closed = true;
                    break;
                }
                if c == '\n' {
                    return Err(PayoffParseError {
                        line: start_line,
                        column: start_col,
                        message: "unterminated string literal".into(),
                    });
                }
                s.push(c);
                i += 1;
                col += 1;
            }
            if !closed {
                return Err(PayoffParseError {
                    line: start_line,
                    column: start_col,
                    message: "unterminated string literal".into(),
                });
            }
            out.push(Token {
                kind: TokKind::Str(s),
                line: start_line,
                col: start_col,
            });
            continue;
        }

        if ch.is_ascii_digit() {
            // Check ISO date `YYYY-MM-DD` first (`10` chars: `dddd-dd-dd`)
            if i + 10 <= n
                && chars[i..i + 4].iter().all(char::is_ascii_digit)
                && chars[i + 4] == '-'
                && chars[i + 5..i + 7].iter().all(char::is_ascii_digit)
                && chars[i + 7] == '-'
                && chars[i + 8..i + 10].iter().all(char::is_ascii_digit)
                && (i + 10 == n || !chars[i + 10].is_ascii_alphanumeric())
            {
                let date_str: String = chars[i..i + 10].iter().collect();
                let d = Date::from_str(&date_str).map_err(|e| PayoffParseError {
                    line: start_line,
                    column: start_col,
                    message: format!("invalid date literal {date_str:?}: {e}"),
                })?;
                i += 10;
                col += 10;
                out.push(Token {
                    kind: TokKind::DateLit(d),
                    line: start_line,
                    col: start_col,
                });
                continue;
            }
            let mut num_str = String::new();
            while i < n
                && (chars[i].is_ascii_digit()
                    || chars[i] == '.'
                    || chars[i] == 'e'
                    || chars[i] == 'E'
                    || ((chars[i] == '+' || chars[i] == '-') && num_str.ends_with(['e', 'E'])))
            {
                num_str.push(chars[i]);
                i += 1;
                col += 1;
            }
            let val = num_str.parse::<f64>().map_err(|_| PayoffParseError {
                line: start_line,
                column: start_col,
                message: format!("invalid numeric literal {num_str:?}"),
            })?;
            if !val.is_finite() {
                return Err(PayoffParseError {
                    line: start_line,
                    column: start_col,
                    message: format!("non-finite numeric literal {num_str:?}"),
                });
            }
            out.push(Token {
                kind: TokKind::Number(val),
                line: start_line,
                col: start_col,
            });
            continue;
        }

        if ch.is_ascii_alphabetic() || ch == '_' {
            let mut ident = String::new();
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                ident.push(chars[i]);
                i += 1;
                col += 1;
            }
            out.push(Token {
                kind: TokKind::Ident(ident),
                line: start_line,
                col: start_col,
            });
            continue;
        }

        let (tok, advance) = match ch {
            '{' => (TokKind::LBrace, 1),
            '}' => (TokKind::RBrace, 1),
            '(' => (TokKind::LParen, 1),
            ')' => (TokKind::RParen, 1),
            ',' => (TokKind::Comma, 1),
            ';' => (TokKind::Semi, 1),
            '+' => (TokKind::Plus, 1),
            '-' => (TokKind::Minus, 1),
            '*' => (TokKind::Star, 1),
            '/' => (TokKind::Slash, 1),
            '=' => (TokKind::Assign, 1),
            '<' if i + 1 < n && chars[i + 1] == '=' => (TokKind::Le, 2),
            '<' => (TokKind::Lt, 1),
            '>' if i + 1 < n && chars[i + 1] == '=' => (TokKind::Ge, 2),
            '>' => (TokKind::Gt, 1),
            '&' if i + 1 < n && chars[i + 1] == '&' => (TokKind::AndAnd, 2),
            '|' if i + 1 < n && chars[i + 1] == '|' => (TokKind::OrOr, 2),
            '!' => (TokKind::Bang, 1),
            _ => {
                return Err(PayoffParseError {
                    line: start_line,
                    column: start_col,
                    message: format!("unexpected character {ch:?}"),
                });
            }
        };
        i += advance;
        col += advance;
        out.push(Token {
            kind: tok,
            line: start_line,
            col: start_col,
        });
    }

    out.push(Token {
        kind: TokKind::Eof,
        line,
        col,
    });
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or(&self.tokens[self.tokens.len() - 1])
    }

    fn bump(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn err<T>(&self, msg: impl Into<String>) -> std::result::Result<T, PayoffParseError> {
        let tok = self.peek();
        Err(PayoffParseError {
            line: tok.line,
            column: tok.col,
            message: msg.into(),
        })
    }

    fn expect_kw(&mut self, kw: &str) -> std::result::Result<(), PayoffParseError> {
        match &self.peek().kind {
            TokKind::Ident(s) if s == kw => {
                let _ = self.bump();
                Ok(())
            }
            other => self.err(format!("expected keyword {kw:?}, found {other:?}")),
        }
    }

    fn expect_ident(&mut self) -> std::result::Result<String, PayoffParseError> {
        match self.peek().kind.clone() {
            TokKind::Ident(s) => {
                let _ = self.bump();
                Ok(s)
            }
            other => self.err(format!("expected identifier, found {other:?}")),
        }
    }

    fn expect_currency(&mut self) -> std::result::Result<Currency, PayoffParseError> {
        let tok = self.peek().clone();
        let code = self.expect_ident()?;
        Currency::from_str(&code).map_err(|e| PayoffParseError {
            line: tok.line,
            column: tok.col,
            message: format!("invalid currency {code:?}: {e}"),
        })
    }

    fn expect_str(&mut self) -> std::result::Result<String, PayoffParseError> {
        match self.peek().kind.clone() {
            TokKind::Str(s) => {
                let _ = self.bump();
                Ok(s)
            }
            other => self.err(format!("expected quoted string, found {other:?}")),
        }
    }

    fn expect_date(&mut self) -> std::result::Result<Date, PayoffParseError> {
        match self.peek().kind {
            TokKind::DateLit(d) => {
                let _ = self.bump();
                Ok(d)
            }
            ref other => self.err(format!("expected YYYY-MM-DD date literal, found {other:?}")),
        }
    }

    fn expect_punct(&mut self, expected: &TokKind) -> std::result::Result<(), PayoffParseError> {
        if &self.peek().kind == expected {
            let _ = self.bump();
            Ok(())
        } else {
            self.err(format!(
                "expected {expected:?}, found {:?}",
                self.peek().kind
            ))
        }
    }

    fn parse_program(&mut self) -> std::result::Result<Payoff, PayoffParseError> {
        self.expect_kw("payoff")?;
        let name = self.expect_str()?;
        self.expect_kw("currency")?;
        let reporting_currency = self.expect_currency()?;
        let collateral_currency = if matches!(&self.peek().kind, TokKind::Ident(s) if s == "collateral")
        {
            let _ = self.bump();
            self.expect_currency()?
        } else {
            reporting_currency
        };
        self.expect_punct(&TokKind::LBrace)?;

        let mut initial_state = BTreeMap::new();
        while matches!(&self.peek().kind, TokKind::Ident(s) if s == "state") {
            let _ = self.bump();
            let var_name = self.expect_ident()?;
            self.expect_punct(&TokKind::Assign)?;
            let sign = if self.peek().kind == TokKind::Minus {
                let _ = self.bump();
                -1.0
            } else {
                1.0
            };
            let val = match self.peek().kind {
                TokKind::Number(x) => {
                    let _ = self.bump();
                    sign * x
                }
                ref other => {
                    return self.err(format!(
                        "expected numeric state initializer, found {other:?}"
                    ));
                }
            };
            self.expect_punct(&TokKind::Semi)?;
            initial_state.insert(var_name, val);
        }

        let mut events = Vec::new();
        while matches!(&self.peek().kind, TokKind::Ident(s) if s == "event") {
            let _ = self.bump();
            let decision_date = self.expect_date()?;
            self.expect_punct(&TokKind::LBrace)?;
            let statements = self.parse_stmt_block(0)?;
            self.expect_punct(&TokKind::RBrace)?;
            events.push(PayoffEvent {
                decision_date,
                statements,
            });
        }

        self.expect_punct(&TokKind::RBrace)?;
        self.expect_punct(&TokKind::Eof)?;

        Ok(Payoff {
            schema_version: PAYOFF_SCHEMA_VERSION,
            name,
            reporting_currency,
            collateral_currency,
            initial_state,
            events,
        })
    }

    fn parse_stmt_block(
        &mut self,
        depth: usize,
    ) -> std::result::Result<Vec<Stmt>, PayoffParseError> {
        if depth > MAX_AST_DEPTH {
            return self.err("maximum payoff block nesting depth exceeded");
        }
        let mut stmts = Vec::new();
        while self.peek().kind != TokKind::RBrace && self.peek().kind != TokKind::Eof {
            let kw = self.expect_ident()?;
            match kw.as_str() {
                "let" => {
                    let name = self.expect_ident()?;
                    self.expect_punct(&TokKind::Assign)?;
                    let value = self.parse_expr(depth + 1)?;
                    self.expect_punct(&TokKind::Semi)?;
                    stmts.push(Stmt::Let { name, value });
                }
                "set" => {
                    let name = self.expect_ident()?;
                    self.expect_punct(&TokKind::Assign)?;
                    let value = self.parse_expr(depth + 1)?;
                    self.expect_punct(&TokKind::Semi)?;
                    stmts.push(Stmt::SetState { name, value });
                }
                "pay" => {
                    let amount = self.parse_expr(depth + 1)?;
                    let currency = self.expect_currency()?;
                    self.expect_kw("on")?;
                    let payment_date = self.expect_date()?;
                    self.expect_punct(&TokKind::Semi)?;
                    stmts.push(Stmt::Pay {
                        amount,
                        currency,
                        payment_date,
                    });
                }
                "if" => {
                    let cond = self.parse_cond(depth + 1)?;
                    self.expect_punct(&TokKind::LBrace)?;
                    let then_body = self.parse_stmt_block(depth + 1)?;
                    self.expect_punct(&TokKind::RBrace)?;
                    let else_body = if matches!(&self.peek().kind, TokKind::Ident(s) if s == "else")
                    {
                        let _ = self.bump();
                        self.expect_punct(&TokKind::LBrace)?;
                        let b = self.parse_stmt_block(depth + 1)?;
                        self.expect_punct(&TokKind::RBrace)?;
                        b
                    } else {
                        Vec::new()
                    };
                    stmts.push(Stmt::If {
                        cond,
                        then_body,
                        else_body,
                    });
                }
                "terminate" => {
                    self.expect_punct(&TokKind::Semi)?;
                    stmts.push(Stmt::Terminate);
                }
                other => return self.err(format!("unexpected statement keyword {other:?}")),
            }
        }
        Ok(stmts)
    }

    fn parse_cond(&mut self, depth: usize) -> std::result::Result<Cond, PayoffParseError> {
        if depth > MAX_AST_DEPTH {
            return self.err("maximum condition nesting depth exceeded");
        }
        let mut left = self.parse_cond_and(depth)?;
        while self.peek().kind == TokKind::OrOr
            || matches!(&self.peek().kind, TokKind::Ident(s) if s == "or")
        {
            let _ = self.bump();
            let right = self.parse_cond_and(depth)?;
            left = Cond::Or {
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_cond_and(&mut self, depth: usize) -> std::result::Result<Cond, PayoffParseError> {
        let mut left = self.parse_cond_atom(depth)?;
        while self.peek().kind == TokKind::AndAnd
            || matches!(&self.peek().kind, TokKind::Ident(s) if s == "and")
        {
            let _ = self.bump();
            let right = self.parse_cond_atom(depth)?;
            left = Cond::And {
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_cond_atom(&mut self, depth: usize) -> std::result::Result<Cond, PayoffParseError> {
        if self.peek().kind == TokKind::Bang
            || matches!(&self.peek().kind, TokKind::Ident(s) if s == "not")
        {
            let _ = self.bump();
            let arg = self.parse_cond_atom(depth + 1)?;
            return Ok(Cond::Not { arg: Box::new(arg) });
        }
        if matches!(&self.peek().kind, TokKind::Ident(s) if s == "between") {
            let _ = self.bump();
            self.expect_punct(&TokKind::LParen)?;
            let value = self.parse_expr(depth + 1)?;
            self.expect_punct(&TokKind::Comma)?;
            let lower = self.parse_expr(depth + 1)?;
            self.expect_punct(&TokKind::Comma)?;
            let upper = self.parse_expr(depth + 1)?;
            self.expect_punct(&TokKind::RParen)?;
            return Ok(Cond::Between {
                value,
                lower,
                upper,
            });
        }
        // Parenthesized condition vs parenthesized arithmetic expression: try saving cursor!
        if self.peek().kind == TokKind::LParen {
            let saved = self.pos;
            let _ = self.bump();
            if let Ok(inner) = self.parse_cond(depth + 1)
                && self.peek().kind == TokKind::RParen
            {
                let _ = self.bump();
                // Check if followed by arithmetic/comparison — if not, it really was `(cond)`!
                if !matches!(
                    self.peek().kind,
                    TokKind::Plus
                        | TokKind::Minus
                        | TokKind::Star
                        | TokKind::Slash
                        | TokKind::Lt
                        | TokKind::Le
                        | TokKind::Gt
                        | TokKind::Ge
                ) {
                    return Ok(inner);
                }
            }
            self.pos = saved;
        }

        let left = self.parse_expr(depth + 1)?;
        let cmp_op = match self.peek().kind {
            TokKind::Lt => CompareOp::Lt,
            TokKind::Le => CompareOp::Le,
            TokKind::Gt => CompareOp::Gt,
            TokKind::Ge => CompareOp::Ge,
            ref other => {
                return self.err(format!(
                    "expected comparison operator (<, <=, >, >=), found {other:?}"
                ));
            }
        };
        let _ = self.bump();
        let right = self.parse_expr(depth + 1)?;
        Ok(Cond::Compare {
            cmp_op,
            left,
            right,
        })
    }

    fn parse_expr(&mut self, depth: usize) -> std::result::Result<Expr, PayoffParseError> {
        if depth > MAX_AST_DEPTH {
            return self.err("maximum expression nesting depth exceeded");
        }
        let mut left = self.parse_term(depth)?;
        while matches!(self.peek().kind, TokKind::Plus | TokKind::Minus) {
            let op = if self.bump().kind == TokKind::Plus {
                BinaryOp::Add
            } else {
                BinaryOp::Sub
            };
            let right = self.parse_term(depth)?;
            left = Expr::binary(op, left, right);
        }
        Ok(left)
    }

    fn parse_term(&mut self, depth: usize) -> std::result::Result<Expr, PayoffParseError> {
        let mut left = self.parse_unary(depth)?;
        while matches!(self.peek().kind, TokKind::Star | TokKind::Slash) {
            let op = if self.bump().kind == TokKind::Star {
                BinaryOp::Mul
            } else {
                BinaryOp::Div
            };
            let right = self.parse_unary(depth)?;
            left = Expr::binary(op, left, right);
        }
        Ok(left)
    }

    fn parse_unary(&mut self, depth: usize) -> std::result::Result<Expr, PayoffParseError> {
        if self.peek().kind == TokKind::Minus {
            let _ = self.bump();
            if let TokKind::Number(val) = self.peek().kind {
                let _ = self.bump();
                return Ok(Expr::Const { value: -val });
            }
            let arg = self.parse_unary(depth + 1)?;
            return Ok(Expr::Unary {
                unary_op: UnaryOp::Neg,
                arg: Box::new(arg),
            });
        }
        if self.peek().kind == TokKind::Plus {
            let _ = self.bump();
            return self.parse_unary(depth + 1);
        }
        self.parse_primary(depth)
    }

    fn parse_primary(&mut self, depth: usize) -> std::result::Result<Expr, PayoffParseError> {
        match self.peek().kind.clone() {
            TokKind::Number(value) => {
                let _ = self.bump();
                Ok(Expr::Const { value })
            }
            TokKind::LParen => {
                let _ = self.bump();
                let inner = self.parse_expr(depth + 1)?;
                self.expect_punct(&TokKind::RParen)?;
                Ok(inner)
            }
            TokKind::Ident(ident) => {
                let _ = self.bump();
                if self.peek().kind != TokKind::LParen {
                    return Ok(Expr::Var { name: ident });
                }
                let _ = self.bump(); // consume `(`
                match ident.as_str() {
                    "observe" => {
                        let observable = self.expect_str()?;
                        self.expect_punct(&TokKind::Comma)?;
                        let date = self.expect_date()?;
                        self.expect_punct(&TokKind::RParen)?;
                        Ok(Expr::Observe { observable, date })
                    }
                    "abs" | "exp" | "ln" | "sqrt" => {
                        let unary_op = match ident.as_str() {
                            "abs" => UnaryOp::Abs,
                            "exp" => UnaryOp::Exp,
                            "ln" => UnaryOp::Ln,
                            _ => UnaryOp::Sqrt,
                        };
                        let arg = self.parse_expr(depth + 1)?;
                        self.expect_punct(&TokKind::RParen)?;
                        Ok(Expr::Unary {
                            unary_op,
                            arg: Box::new(arg),
                        })
                    }
                    "min" | "max" | "pow" => {
                        let binary_op = match ident.as_str() {
                            "min" => BinaryOp::Min,
                            "max" => BinaryOp::Max,
                            _ => BinaryOp::Pow,
                        };
                        let left = self.parse_expr(depth + 1)?;
                        self.expect_punct(&TokKind::Comma)?;
                        let right = self.parse_expr(depth + 1)?;
                        self.expect_punct(&TokKind::RParen)?;
                        Ok(Expr::binary(binary_op, left, right))
                    }
                    "select" => {
                        let cond = self.parse_cond(depth + 1)?;
                        self.expect_punct(&TokKind::Comma)?;
                        let then_expr = self.parse_expr(depth + 1)?;
                        self.expect_punct(&TokKind::Comma)?;
                        let else_expr = self.parse_expr(depth + 1)?;
                        self.expect_punct(&TokKind::RParen)?;
                        Ok(Expr::Select {
                            cond: Box::new(cond),
                            then_expr: Box::new(then_expr),
                            else_expr: Box::new(else_expr),
                        })
                    }
                    other => self.err(format!("unknown built-in payoff function {other:?}")),
                }
            }
            other => self.err(format!("expected expression, found {other:?}")),
        }
    }
}

/// Parses a structured-payoff DSL source string into a validated [`Payoff`] AST (`PR02`).
///
/// Runs [`crate::payoff::analyse_payoff`] automatically so returned ASTs are guaranteed causally
/// valid and well-scoped.
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] wrapping line/column syntax or causal-analysis errors.
pub fn parse_payoff(source: &str) -> Result<Payoff> {
    let tokens = tokenize(source).map_err(|e| Error::InvalidSpecification(e.to_string()))?;
    let mut parser = Parser { tokens, pos: 0 };
    let payoff = parser
        .parse_program()
        .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
    let _ = crate::payoff::analyse_payoff(&payoff)?;
    Ok(payoff)
}

/// Formats a [`Payoff`] AST into canonical, deterministic DSL source text (`PR02`).
///
/// Satisfies `parse_payoff(&format_payoff(&payoff)) == Ok(payoff)` for every valid [`Payoff`].
pub fn format_payoff(payoff: &Payoff) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "payoff {:?} currency {} collateral {} {{",
        payoff.name, payoff.reporting_currency, payoff.collateral_currency
    );
    for (k, v) in &payoff.initial_state {
        let _ = writeln!(out, "  state {k} = {};", fmt_num(*v));
    }
    for ev in &payoff.events {
        let _ = writeln!(out, "  event {} {{", ev.decision_date);
        fmt_stmts(&ev.statements, 4, &mut out);
        let _ = writeln!(out, "  }}");
    }
    let _ = writeln!(out, "}}");
    out
}

fn fmt_num(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{x:.1}")
    } else {
        format!("{x}")
    }
}

fn fmt_stmts(stmts: &[Stmt], indent: usize, out: &mut String) {
    use std::fmt::Write as _;
    let pad = " ".repeat(indent);
    for stmt in stmts {
        match stmt {
            Stmt::Let { name, value } => {
                let _ = writeln!(out, "{pad}let {name} = {};", fmt_expr(value));
            }
            Stmt::SetState { name, value } => {
                let _ = writeln!(out, "{pad}set {name} = {};", fmt_expr(value));
            }
            Stmt::Pay {
                amount,
                currency,
                payment_date,
            } => {
                let _ = writeln!(
                    out,
                    "{pad}pay {} {currency} on {payment_date};",
                    fmt_expr(amount)
                );
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let _ = writeln!(out, "{pad}if {} {{", fmt_cond(cond));
                fmt_stmts(then_body, indent + 2, out);
                if else_body.is_empty() {
                    let _ = writeln!(out, "{pad}}}");
                } else {
                    let _ = writeln!(out, "{pad}}} else {{");
                    fmt_stmts(else_body, indent + 2, out);
                    let _ = writeln!(out, "{pad}}}");
                }
            }
            Stmt::Terminate => {
                let _ = writeln!(out, "{pad}terminate;");
            }
        }
    }
}

fn fmt_cond(cond: &Cond) -> String {
    match cond {
        Cond::Compare {
            cmp_op,
            left,
            right,
        } => {
            let op = match cmp_op {
                CompareOp::Lt => "<",
                CompareOp::Le => "<=",
                CompareOp::Gt => ">",
                CompareOp::Ge => ">=",
            };
            format!("{} {op} {}", fmt_expr(left), fmt_expr(right))
        }
        Cond::Between {
            value,
            lower,
            upper,
        } => format!(
            "between({}, {}, {})",
            fmt_expr(value),
            fmt_expr(lower),
            fmt_expr(upper)
        ),
        Cond::And { left, right } => format!("({}) && ({})", fmt_cond(left), fmt_cond(right)),
        Cond::Or { left, right } => format!("({}) || ({})", fmt_cond(left), fmt_cond(right)),
        Cond::Not { arg } => format!("!({})", fmt_cond(arg)),
    }
}

fn fmt_expr(expr: &Expr) -> String {
    match expr {
        Expr::Const { value } => {
            if *value < 0.0 {
                format!("({})", fmt_num(*value))
            } else {
                fmt_num(*value)
            }
        }
        Expr::Var { name } => name.clone(),
        Expr::Observe { observable, date } => format!("observe({observable:?}, {date})"),
        Expr::Unary { unary_op, arg } => match unary_op {
            UnaryOp::Neg => format!("-({})", fmt_expr(arg)),
            UnaryOp::Abs => format!("abs({})", fmt_expr(arg)),
            UnaryOp::Exp => format!("exp({})", fmt_expr(arg)),
            UnaryOp::Ln => format!("ln({})", fmt_expr(arg)),
            UnaryOp::Sqrt => format!("sqrt({})", fmt_expr(arg)),
        },
        Expr::Binary {
            binary_op,
            left,
            right,
        } => match binary_op {
            BinaryOp::Add => format!("({} + {})", fmt_expr(left), fmt_expr(right)),
            BinaryOp::Sub => format!("({} - {})", fmt_expr(left), fmt_expr(right)),
            BinaryOp::Mul => format!("({} * {})", fmt_expr(left), fmt_expr(right)),
            BinaryOp::Div => format!("({} / {})", fmt_expr(left), fmt_expr(right)),
            BinaryOp::Min => format!("min({}, {})", fmt_expr(left), fmt_expr(right)),
            BinaryOp::Max => format!("max({}, {})", fmt_expr(left), fmt_expr(right)),
            BinaryOp::Pow => format!("pow({}, {})", fmt_expr(left), fmt_expr(right)),
        },
        Expr::Select {
            cond,
            then_expr,
            else_expr,
        } => format!(
            "select({}, {}, {})",
            fmt_cond(cond),
            fmt_expr(then_expr),
            fmt_expr(else_expr)
        ),
    }
}
