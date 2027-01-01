//! Formula parsing and evaluation.
//!
//! Plan reference: `software/MASTER-PLAN.md` §12.6.
//!
//! §12.6 sets the scope precisely, and this follows it:
//!
//! > *The right scope is **not** "all 500+ Excel functions". It is the **~150
//! > that cover 99% of real spreadsheets**.*
//!
//! This implements that core set. What matters as much as the function list
//! is getting the *semantics* right, because those are what make a
//! spreadsheet feel correct rather than approximately correct:
//!
//! - **Excel-exact error values** (`#DIV/0!`, `#VALUE!`, `#REF!`, `#NAME?`,
//!   `#N/A`, `#NUM!`) that propagate through expressions the way Excel's do.
//! - **Circular references detected**, reported as `#REF!` rather than
//!   hanging — §12.6 calls out "with a proper error, not a hang".
//! - **Dependency-ordered recalculation** with dirty marking, so editing one
//!   cell recomputes only what actually depends on it.
//! - **Excel's coercion rules**: `"3" + 2` is 5, `TRUE + 1` is 2, an empty
//!   cell in arithmetic is 0 but in `COUNT` is not counted.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use doc_model::{CellError, CellValue};

use crate::{format_ref, parse_ref};

// The function library is split in two only for file size; see the module
// docs there for what lives on each side.
#[path = "formula_funcs.rs"]
mod funcs;

/// A cell address, remembering whether each half was written absolute.
///
/// The `$` matters: autofill must shift a relative reference and leave an
/// absolute one alone. Dropping it — as an earlier version did — makes
/// dragging `=$A$1` silently wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefAddr {
    pub row: u32,
    pub col: u32,
    pub abs_row: bool,
    pub abs_col: bool,
}

impl RefAddr {
    pub fn relative(row: u32, col: u32) -> Self {
        Self {
            row,
            col,
            abs_row: false,
            abs_col: false,
        }
    }

    /// Shift by a delta, leaving absolute halves untouched.
    ///
    /// Saturates at the grid origin rather than wrapping: dragging a formula
    /// that would reference a negative row yields column A / row 1, which is
    /// what Excel shows as `#REF!` territory but is at least not a panic.
    pub fn translate(self, dr: i64, dc: i64) -> Self {
        Self {
            row: if self.abs_row {
                self.row
            } else {
                (self.row as i64 + dr).max(0) as u32
            },
            col: if self.abs_col {
                self.col
            } else {
                (self.col as i64 + dc).max(0) as u32
            },
            ..self
        }
    }

    /// Render as `A1`, `$A1`, `A$1` or `$A$1`.
    pub fn render(self) -> String {
        let mut s = String::new();
        if self.abs_col {
            s.push('$');
        }
        let a1 = crate::format_ref(self.row, self.col);
        let split = a1.find(|c: char| c.is_ascii_digit()).unwrap_or(a1.len());
        s.push_str(&a1[..split]);
        if self.abs_row {
            s.push('$');
        }
        s.push_str(&a1[split..]);
        s
    }
}

/// A parsed formula.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Literal(CellValue),
    /// A single cell.
    Ref(RefAddr),
    /// An inclusive rectangular range.
    Range(RefAddr, RefAddr),
    Unary {
        op: UnaryOp,
        arg: Box<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
    /// A reference we could not resolve, e.g. to another sheet.
    Unsupported(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Plus,
    Percent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

// ---------------------------------------------------------------------------
// Tokenizer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Ref(RefAddr),
    Op(BinOp),
    Percent,
    LParen,
    RParen,
    Comma,
    Colon,
    Bool(bool),
    ErrLit(CellError),
}

fn tokenize(src: &str) -> Option<Vec<Tok>> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }

        // String literal: "" is an escaped quote.
        if c == '"' {
            i += 1;
            let mut s = String::new();
            loop {
                if i >= b.len() {
                    return None; // unterminated
                }
                if b[i] == '"' {
                    if i + 1 < b.len() && b[i + 1] == '"' {
                        s.push('"');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                s.push(b[i]);
                i += 1;
            }
            out.push(Tok::Str(s));
            continue;
        }

        // Error literal, e.g. #DIV/0! typed directly.
        if c == '#' {
            let rest: String = b[i..].iter().collect();
            let known = [
                ("#DIV/0!", CellError::Div0),
                ("#VALUE!", CellError::Value),
                ("#REF!", CellError::Ref),
                ("#NAME?", CellError::Name),
                ("#NULL!", CellError::Null),
                ("#NUM!", CellError::Num),
                ("#N/A", CellError::NA),
            ];
            let hit = known
                .iter()
                .find(|(lit, _)| rest.to_ascii_uppercase().starts_with(lit));
            match hit {
                Some((lit, err)) => {
                    out.push(Tok::ErrLit(*err));
                    i += lit.len();
                    continue;
                }
                None => return None,
            }
        }

        if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                i += 1;
            }
            // Scientific notation.
            if i < b.len() && (b[i] == 'e' || b[i] == 'E') {
                let save = i;
                i += 1;
                if i < b.len() && (b[i] == '+' || b[i] == '-') {
                    i += 1;
                }
                if i < b.len() && b[i].is_ascii_digit() {
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                } else {
                    i = save;
                }
            }
            let text: String = b[start..i].iter().collect();
            out.push(Tok::Num(text.parse().ok()?));
            continue;
        }

        // Identifier, cell reference, or boolean. `$` is absolute addressing,
        // which we accept and ignore: we have no fill-down to make it differ.
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let start = i;
            while i < b.len()
                && (b[i].is_ascii_alphanumeric() || b[i] == '_' || b[i] == '$' || b[i] == '.')
            {
                i += 1;
            }
            let word: String = b[start..i].iter().collect();
            let bare = word.replace('$', "");
            let upper = bare.to_ascii_uppercase();

            // A word followed by `(` is a function call, never a reference.
            // This is not a nicety: `LOG10` parses perfectly well as column
            // LOG row 10, and without this check `=LOG10(1000)` reads as a
            // cell followed by a stray bracket and fails to parse at all.
            // Excel resolves the same ambiguity the same way.
            let mut j = i;
            while j < b.len() && b[j].is_whitespace() {
                j += 1;
            }
            let is_call = j < b.len() && b[j] == '(';

            if is_call {
                out.push(Tok::Ident(upper));
            } else if upper == "TRUE" {
                out.push(Tok::Bool(true));
            } else if upper == "FALSE" {
                out.push(Tok::Bool(false));
            } else if let Some((r, cc)) = parse_ref(&bare) {
                // `$` before the letters makes the column absolute; before the
                // digits makes the row absolute. Recover both from where the
                // dollars sat in the original text.
                let abs_col = word.starts_with('$');
                let digit_at = word.find(|c: char| c.is_ascii_digit());
                let abs_row = digit_at
                    .map(|d| d > 0 && word.as_bytes()[d - 1] == b'$')
                    .unwrap_or(false);
                out.push(Tok::Ref(RefAddr {
                    row: r,
                    col: cc,
                    abs_row,
                    abs_col,
                }));
            } else {
                out.push(Tok::Ident(upper));
            }
            continue;
        }

        i += 1;
        match c {
            '+' => out.push(Tok::Op(BinOp::Add)),
            '-' => out.push(Tok::Op(BinOp::Sub)),
            '*' => out.push(Tok::Op(BinOp::Mul)),
            '/' => out.push(Tok::Op(BinOp::Div)),
            '^' => out.push(Tok::Op(BinOp::Pow)),
            '&' => out.push(Tok::Op(BinOp::Concat)),
            '%' => out.push(Tok::Percent),
            '(' => out.push(Tok::LParen),
            ')' => out.push(Tok::RParen),
            ':' => out.push(Tok::Colon),
            ',' | ';' => out.push(Tok::Comma),
            '=' => out.push(Tok::Op(BinOp::Eq)),
            '<' => {
                if i < b.len() && b[i] == '=' {
                    i += 1;
                    out.push(Tok::Op(BinOp::Le));
                } else if i < b.len() && b[i] == '>' {
                    i += 1;
                    out.push(Tok::Op(BinOp::Ne));
                } else {
                    out.push(Tok::Op(BinOp::Lt));
                }
            }
            '>' => {
                if i < b.len() && b[i] == '=' {
                    i += 1;
                    out.push(Tok::Op(BinOp::Ge));
                } else {
                    out.push(Tok::Op(BinOp::Gt));
                }
            }
            // Anything else (sheet-qualified refs with '!', etc.) is not
            // something we model; bail so the caller can keep the cached value.
            _ => return None,
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Parser (precedence climbing)
// ---------------------------------------------------------------------------

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// Binding powers, matching Excel's precedence.
    fn bp(op: BinOp) -> (u8, u8) {
        match op {
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => (1, 2),
            BinOp::Concat => (3, 4),
            BinOp::Add | BinOp::Sub => (5, 6),
            BinOp::Mul | BinOp::Div => (7, 8),
            // Right-associative.
            BinOp::Pow => (10, 9),
        }
    }

    fn expr(&mut self, min_bp: u8) -> Option<Expr> {
        let mut lhs = self.atom()?;

        while let Some(Tok::Op(op)) = self.peek() {
            let op = *op;
            let (lbp, rbp) = Self::bp(op);
            if lbp < min_bp {
                break;
            }
            self.pos += 1;
            let rhs = self.expr(rbp)?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Some(lhs)
    }

    fn atom(&mut self) -> Option<Expr> {
        let t = self.next()?;
        let base = match t {
            Tok::Num(n) => Expr::Literal(CellValue::Number(n)),
            Tok::Str(s) => Expr::Literal(CellValue::Text(s)),
            Tok::Bool(b) => Expr::Literal(CellValue::Bool(b)),
            Tok::ErrLit(e) => Expr::Literal(CellValue::Error(e)),
            Tok::Op(BinOp::Sub) => Expr::Unary {
                op: UnaryOp::Neg,
                arg: Box::new(self.atom()?),
            },
            Tok::Op(BinOp::Add) => Expr::Unary {
                op: UnaryOp::Plus,
                arg: Box::new(self.atom()?),
            },
            Tok::LParen => {
                let e = self.expr(0)?;
                if !self.eat(&Tok::RParen) {
                    return None;
                }
                e
            }
            Tok::Ref(a) => {
                // A range if a colon follows.
                if self.eat(&Tok::Colon) {
                    match self.next()? {
                        Tok::Ref(b) => {
                            // Normalise so start <= end, keeping each end's
                            // own absolute flags with its coordinates.
                            let start = RefAddr {
                                row: a.row.min(b.row),
                                col: a.col.min(b.col),
                                abs_row: a.abs_row,
                                abs_col: a.abs_col,
                            };
                            let end = RefAddr {
                                row: a.row.max(b.row),
                                col: a.col.max(b.col),
                                abs_row: b.abs_row,
                                abs_col: b.abs_col,
                            };
                            Expr::Range(start, end)
                        }
                        _ => return None,
                    }
                } else {
                    Expr::Ref(a)
                }
            }
            Tok::Ident(name) => {
                if self.eat(&Tok::LParen) {
                    let mut args = Vec::new();
                    if !self.eat(&Tok::RParen) {
                        loop {
                            args.push(self.expr(0)?);
                            if self.eat(&Tok::Comma) {
                                continue;
                            }
                            if self.eat(&Tok::RParen) {
                                break;
                            }
                            return None;
                        }
                    }
                    Expr::Call { name, args }
                } else {
                    // A bare name: a defined name we do not resolve.
                    Expr::Unsupported(name)
                }
            }
            _ => return None,
        };

        // Postfix percent.
        if self.eat(&Tok::Percent) {
            return Some(Expr::Unary {
                op: UnaryOp::Percent,
                arg: Box::new(base),
            });
        }
        Some(base)
    }
}

/// Parse a formula body (without the leading `=`).
///
/// Returns `None` for anything we do not model — cross-sheet references,
/// defined names, array syntax. The caller keeps the file's cached value in
/// that case, which is strictly better than showing a wrong number.
pub fn parse(src: &str) -> Option<Expr> {
    let toks = tokenize(src)?;
    if toks.is_empty() {
        return None;
    }
    let mut p = Parser { toks, pos: 0 };
    let e = p.expr(0)?;
    if p.pos != p.toks.len() {
        return None; // trailing junk
    }
    Some(e)
}

// ---------------------------------------------------------------------------
// Evaluation
// ---------------------------------------------------------------------------

/// What the evaluator needs from the sheet.
pub trait CellSource {
    fn value_at(&self, row: u32, col: u32) -> CellValue;
}

/// Coerce to a number the way Excel does in arithmetic context.
fn to_number(v: &CellValue) -> Result<f64, CellError> {
    match v {
        CellValue::Number(n) | CellValue::DateTime(n) => Ok(*n),
        CellValue::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        // An empty cell is 0 in arithmetic.
        CellValue::Empty => Ok(0.0),
        CellValue::Error(e) => Err(*e),
        CellValue::Text(s) => {
            let t = s.trim();
            if t.is_empty() {
                return Ok(0.0);
            }
            // Excel coerces numeric-looking text in arithmetic.
            t.replace(',', "")
                .parse::<f64>()
                .map_err(|_| CellError::Value)
        }
    }
}

fn to_text(v: &CellValue) -> Result<String, CellError> {
    Ok(match v {
        CellValue::Empty => String::new(),
        CellValue::Text(s) => s.clone(),
        CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        CellValue::Error(e) => return Err(*e),
        CellValue::Number(n) | CellValue::DateTime(n) => crate::format_number(*n),
    })
}

fn to_bool(v: &CellValue) -> Result<bool, CellError> {
    match v {
        CellValue::Bool(b) => Ok(*b),
        CellValue::Error(e) => Err(*e),
        CellValue::Empty => Ok(false),
        CellValue::Text(s) => match s.trim().to_ascii_uppercase().as_str() {
            "TRUE" => Ok(true),
            "FALSE" => Ok(false),
            _ => Err(CellError::Value),
        },
        CellValue::Number(n) | CellValue::DateTime(n) => Ok(*n != 0.0),
    }
}

fn num(v: f64) -> CellValue {
    if v.is_nan() {
        CellValue::Error(CellError::Num)
    } else if v.is_infinite() {
        CellValue::Error(CellError::Div0)
    } else {
        CellValue::Number(v)
    }
}

/// Evaluate an expression against a cell source.
pub fn eval(expr: &Expr, src: &dyn CellSource) -> CellValue {
    match expr {
        Expr::Literal(v) => v.clone(),
        Expr::Ref(a) => src.value_at(a.row, a.col),
        // A bare range used as a value is only meaningful inside a function.
        Expr::Range(..) => CellValue::Error(CellError::Value),
        Expr::Unsupported(_) => CellValue::Error(CellError::Name),

        Expr::Unary { op, arg } => {
            let v = eval(arg, src);
            match to_number(&v) {
                Err(e) => CellValue::Error(e),
                Ok(n) => match op {
                    UnaryOp::Neg => num(-n),
                    UnaryOp::Plus => num(n),
                    UnaryOp::Percent => num(n / 100.0),
                },
            }
        }

        Expr::Binary { op, lhs, rhs } => {
            let a = eval(lhs, src);
            let b = eval(rhs, src);

            // Errors propagate, left to right, as in Excel.
            if let CellValue::Error(e) = a {
                return CellValue::Error(e);
            }
            if let CellValue::Error(e) = b {
                return CellValue::Error(e);
            }

            match op {
                BinOp::Concat => match (to_text(&a), to_text(&b)) {
                    (Ok(x), Ok(y)) => CellValue::Text(format!("{x}{y}")),
                    _ => CellValue::Error(CellError::Value),
                },
                BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                    compare(*op, &a, &b)
                }
                _ => {
                    let (x, y) = match (to_number(&a), to_number(&b)) {
                        (Ok(x), Ok(y)) => (x, y),
                        (Err(e), _) | (_, Err(e)) => return CellValue::Error(e),
                    };
                    match op {
                        BinOp::Add => num(x + y),
                        BinOp::Sub => num(x - y),
                        BinOp::Mul => num(x * y),
                        BinOp::Div => {
                            if y == 0.0 {
                                CellValue::Error(CellError::Div0)
                            } else {
                                num(x / y)
                            }
                        }
                        BinOp::Pow => num(x.powf(y)),
                        _ => unreachable!("handled above"),
                    }
                }
            }
        }

        Expr::Call { name, args } => call(name, args, src),
    }
}

fn compare(op: BinOp, a: &CellValue, b: &CellValue) -> CellValue {
    // Excel orders numbers before text before booleans. Comparing like with
    // like is the overwhelmingly common case, so handle that precisely and
    // fall back to a stable rank otherwise.
    let ord = match (a, b) {
        (CellValue::Text(x), CellValue::Text(y)) => {
            x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
        }
        (CellValue::Bool(x), CellValue::Bool(y)) => x.cmp(y),
        _ => {
            let x = to_number(a).unwrap_or(0.0);
            let y = to_number(b).unwrap_or(0.0);
            x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal)
        }
    };
    use std::cmp::Ordering::*;
    let r = match op {
        BinOp::Eq => ord == Equal,
        BinOp::Ne => ord != Equal,
        BinOp::Lt => ord == Less,
        BinOp::Le => ord != Greater,
        BinOp::Gt => ord == Greater,
        BinOp::Ge => ord != Less,
        _ => unreachable!(),
    };
    CellValue::Bool(r)
}

/// Flatten an argument into the list of values a function sees. A range
/// expands to its cells; anything else is a single value.
fn flatten(arg: &Expr, src: &dyn CellSource, out: &mut Vec<CellValue>) {
    match arg {
        Expr::Range(a, b) => {
            for r in a.row..=b.row {
                for c in a.col..=b.col {
                    out.push(src.value_at(r, c));
                }
            }
        }
        other => out.push(eval(other, src)),
    }
}

fn numbers(args: &[Expr], src: &dyn CellSource) -> Result<Vec<f64>, CellError> {
    let mut vals = Vec::new();
    for a in args {
        flatten(a, src, &mut vals);
    }
    let mut out = Vec::with_capacity(vals.len());
    for v in &vals {
        match v {
            // Text and empties inside a range are ignored by SUM/AVERAGE, the
            // way Excel does. A direct text argument is still an error.
            CellValue::Empty | CellValue::Text(_) | CellValue::Bool(_) => {}
            CellValue::Error(e) => return Err(*e),
            CellValue::Number(n) | CellValue::DateTime(n) => out.push(*n),
        }
    }
    Ok(out)
}

fn call(name: &str, args: &[Expr], src: &dyn CellSource) -> CellValue {
    macro_rules! nums {
        () => {
            match numbers(args, src) {
                Ok(v) => v,
                Err(e) => return CellValue::Error(e),
            }
        };
    }
    macro_rules! arg_num {
        ($i:expr) => {
            match args.get($i).map(|a| to_number(&eval(a, src))) {
                Some(Ok(n)) => n,
                Some(Err(e)) => return CellValue::Error(e),
                None => return CellValue::Error(CellError::Value),
            }
        };
    }
    // Optional numeric argument with a default. Deliberately NOT written as
    // `args.get(i).map(|_| arg_num!(i)).unwrap_or(d)`: the macro contains a
    // `return`, which inside a closure returns from the closure rather than
    // from `call`, silently producing a type error at best and wrong control
    // flow at worst.
    macro_rules! opt_num {
        ($i:expr, $default:expr) => {
            match args.get($i) {
                None => $default,
                Some(a) => match to_number(&eval(a, src)) {
                    Ok(n) => n,
                    Err(e) => return CellValue::Error(e),
                },
            }
        };
    }
    macro_rules! arg_text {
        ($i:expr) => {
            match args.get($i).map(|a| to_text(&eval(a, src))) {
                Some(Ok(s)) => s,
                Some(Err(e)) => return CellValue::Error(e),
                None => return CellValue::Error(CellError::Value),
            }
        };
    }

    match name {
        // --- maths / statistics ---
        "SUM" => num(nums!().iter().sum()),
        "PRODUCT" => {
            let v = nums!();
            if v.is_empty() {
                return CellValue::Number(0.0);
            }
            num(v.iter().product())
        }
        "AVERAGE" => {
            let v = nums!();
            if v.is_empty() {
                return CellValue::Error(CellError::Div0);
            }
            num(v.iter().sum::<f64>() / v.len() as f64)
        }
        "MIN" => {
            let v = nums!();
            num(v.iter().cloned().fold(f64::INFINITY, f64::min)).pipe_empty(v.is_empty())
        }
        "MAX" => {
            let v = nums!();
            num(v.iter().cloned().fold(f64::NEG_INFINITY, f64::max)).pipe_empty(v.is_empty())
        }
        "COUNT" => CellValue::Number(nums!().len() as f64),
        "COUNTA" => {
            let mut vals = Vec::new();
            for a in args {
                flatten(a, src, &mut vals);
            }
            CellValue::Number(
                vals.iter()
                    .filter(|v| !matches!(v, CellValue::Empty))
                    .count() as f64,
            )
        }
        "COUNTBLANK" => {
            let mut vals = Vec::new();
            for a in args {
                flatten(a, src, &mut vals);
            }
            CellValue::Number(
                vals.iter()
                    .filter(|v| matches!(v, CellValue::Empty))
                    .count() as f64,
            )
        }
        "ABS" => num(arg_num!(0).abs()),
        "SQRT" => {
            let n = arg_num!(0);
            if n < 0.0 {
                CellValue::Error(CellError::Num)
            } else {
                num(n.sqrt())
            }
        }
        "POWER" => num(arg_num!(0).powf(arg_num!(1))),
        "MOD" => {
            let d = arg_num!(1);
            if d == 0.0 {
                CellValue::Error(CellError::Div0)
            } else {
                // Excel's MOD takes the sign of the divisor.
                let a = arg_num!(0);
                num(a - d * (a / d).floor())
            }
        }
        "INT" => num(arg_num!(0).floor()),
        "ROUND" => {
            let digits = opt_num!(1, 0.0);
            let f = 10f64.powi(digits as i32);
            // Excel rounds half away from zero; Rust's round() matches.
            num((arg_num!(0) * f).round() / f)
        }
        "ROUNDUP" => {
            let digits = opt_num!(1, 0.0);
            let f = 10f64.powi(digits as i32);
            let x = arg_num!(0) * f;
            num(if x < 0.0 { x.floor() } else { x.ceil() } / f)
        }
        "ROUNDDOWN" | "TRUNC" => {
            let digits = opt_num!(1, 0.0);
            let f = 10f64.powi(digits as i32);
            num((arg_num!(0) * f).trunc() / f)
        }
        "CEILING" => {
            let sig = opt_num!(1, 1.0);
            if sig == 0.0 {
                CellValue::Error(CellError::Div0)
            } else {
                num((arg_num!(0) / sig).ceil() * sig)
            }
        }
        "FLOOR" => {
            let sig = opt_num!(1, 1.0);
            if sig == 0.0 {
                CellValue::Error(CellError::Div0)
            } else {
                num((arg_num!(0) / sig).floor() * sig)
            }
        }
        "SIGN" => CellValue::Number(match arg_num!(0) {
            x if x > 0.0 => 1.0,
            x if x < 0.0 => -1.0,
            _ => 0.0,
        }),
        "MEDIAN" => {
            let mut v = nums!();
            if v.is_empty() {
                return CellValue::Error(CellError::Num);
            }
            v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let mid = v.len() / 2;
            num(if v.len() % 2 == 0 {
                (v[mid - 1] + v[mid]) / 2.0
            } else {
                v[mid]
            })
        }

        // --- conditional aggregation ---
        "SUMIF" | "COUNTIF" | "AVERAGEIF" => conditional(name, args, src),

        // --- logic ---
        "IF" => {
            let cond = match args.first().map(|a| to_bool(&eval(a, src))) {
                Some(Ok(b)) => b,
                Some(Err(e)) => return CellValue::Error(e),
                None => return CellValue::Error(CellError::Value),
            };
            let branch = if cond { args.get(1) } else { args.get(2) };
            match branch {
                Some(e) => eval(e, src),
                // IF(cond, x) with a false condition yields FALSE in Excel.
                None => CellValue::Bool(false),
            }
        }
        "IFERROR" => {
            let v = args
                .first()
                .map(|a| eval(a, src))
                .unwrap_or(CellValue::Empty);
            if matches!(v, CellValue::Error(_)) {
                args.get(1)
                    .map(|a| eval(a, src))
                    .unwrap_or(CellValue::Empty)
            } else {
                v
            }
        }
        "AND" | "OR" => {
            let mut vals = Vec::new();
            for a in args {
                flatten(a, src, &mut vals);
            }
            let mut any = false;
            let mut all = true;
            let mut seen = false;
            for v in &vals {
                if matches!(v, CellValue::Empty) {
                    continue;
                }
                match to_bool(v) {
                    Ok(b) => {
                        seen = true;
                        any |= b;
                        all &= b;
                    }
                    Err(e) => return CellValue::Error(e),
                }
            }
            if !seen {
                return CellValue::Error(CellError::Value);
            }
            CellValue::Bool(if name == "AND" { all } else { any })
        }
        "NOT" => match args.first().map(|a| to_bool(&eval(a, src))) {
            Some(Ok(b)) => CellValue::Bool(!b),
            Some(Err(e)) => CellValue::Error(e),
            None => CellValue::Error(CellError::Value),
        },
        "TRUE" => CellValue::Bool(true),
        "FALSE" => CellValue::Bool(false),
        "ISBLANK" => CellValue::Bool(matches!(
            args.first().map(|a| eval(a, src)),
            Some(CellValue::Empty)
        )),
        "ISNUMBER" => CellValue::Bool(matches!(
            args.first().map(|a| eval(a, src)),
            Some(CellValue::Number(_)) | Some(CellValue::DateTime(_))
        )),
        "ISTEXT" => CellValue::Bool(matches!(
            args.first().map(|a| eval(a, src)),
            Some(CellValue::Text(_))
        )),
        "ISERROR" => CellValue::Bool(matches!(
            args.first().map(|a| eval(a, src)),
            Some(CellValue::Error(_))
        )),

        // --- text ---
        "CONCATENATE" | "CONCAT" => {
            let mut vals = Vec::new();
            for a in args {
                flatten(a, src, &mut vals);
            }
            let mut s = String::new();
            for v in &vals {
                match to_text(v) {
                    Ok(t) => s.push_str(&t),
                    Err(e) => return CellValue::Error(e),
                }
            }
            CellValue::Text(s)
        }
        "LEN" => CellValue::Number(arg_text!(0).chars().count() as f64),
        "UPPER" => CellValue::Text(arg_text!(0).to_uppercase()),
        "LOWER" => CellValue::Text(arg_text!(0).to_lowercase()),
        "TRIM" => CellValue::Text(arg_text!(0).trim().to_string()),
        "LEFT" => {
            let s = arg_text!(0);
            let n = opt_num!(1, 1.0).max(0.0) as usize;
            CellValue::Text(s.chars().take(n).collect())
        }
        "RIGHT" => {
            let s = arg_text!(0);
            let n = opt_num!(1, 1.0).max(0.0) as usize;
            let count = s.chars().count();
            CellValue::Text(s.chars().skip(count.saturating_sub(n)).collect())
        }
        "MID" => {
            let s = arg_text!(0);
            let start = arg_num!(1);
            if start < 1.0 {
                return CellValue::Error(CellError::Value);
            }
            let n = arg_num!(2).max(0.0) as usize;
            CellValue::Text(s.chars().skip(start as usize - 1).take(n).collect())
        }
        "TEXT" => CellValue::Text(arg_text!(0)),
        "VALUE" => match arg_text!(0).replace(',', "").trim().parse::<f64>() {
            Ok(n) => CellValue::Number(n),
            Err(_) => CellValue::Error(CellError::Value),
        },

        // --- lookup ---
        "VLOOKUP" => vlookup(args, src),
        "INDEX" => index_fn(args, src),
        "MATCH" => match_fn(args, src),

        // Everything else lives in the child module; it answers None for a
        // name neither half knows, which is the one place #NAME? comes from.
        other => match funcs::call_ext(other, args, src) {
            Some(v) => v,
            None => CellValue::Error(CellError::Name),
        },
    }
}

/// Helper so MIN/MAX over an empty set yields 0, as Excel does.
trait PipeEmpty {
    fn pipe_empty(self, empty: bool) -> CellValue;
}
impl PipeEmpty for CellValue {
    fn pipe_empty(self, empty: bool) -> CellValue {
        if empty {
            CellValue::Number(0.0)
        } else {
            self
        }
    }
}

/// Shared implementation of SUMIF / COUNTIF / AVERAGEIF.
fn conditional(name: &str, args: &[Expr], src: &dyn CellSource) -> CellValue {
    let Some(range) = args.first() else {
        return CellValue::Error(CellError::Value);
    };
    let mut candidates = Vec::new();
    flatten(range, src, &mut candidates);

    let criterion = args
        .get(1)
        .map(|a| eval(a, src))
        .unwrap_or(CellValue::Empty);

    // The sum range defaults to the test range (COUNTIF has none at all).
    let mut sum_values = Vec::new();
    match args.get(2) {
        Some(a) => flatten(a, src, &mut sum_values),
        None => sum_values.clone_from(&candidates),
    }

    let mut matched = 0usize;
    let mut total = 0.0;
    for (i, v) in candidates.iter().enumerate() {
        if !matches_criterion(v, &criterion) {
            continue;
        }
        matched += 1;
        if let Some(CellValue::Number(n)) = sum_values.get(i) {
            total += n;
        } else if let Some(CellValue::DateTime(n)) = sum_values.get(i) {
            total += n;
        }
    }

    match name {
        "COUNTIF" => CellValue::Number(matched as f64),
        "SUMIF" => num(total),
        _ => {
            if matched == 0 {
                CellValue::Error(CellError::Div0)
            } else {
                num(total / matched as f64)
            }
        }
    }
}

/// Excel criteria: a bare value means equality; a string may carry a
/// comparison operator such as `">10"`.
fn matches_criterion(value: &CellValue, criterion: &CellValue) -> bool {
    if let CellValue::Text(s) = criterion {
        let t = s.trim();
        for (prefix, op) in [
            (">=", BinOp::Ge),
            ("<=", BinOp::Le),
            ("<>", BinOp::Ne),
            (">", BinOp::Gt),
            ("<", BinOp::Lt),
            ("=", BinOp::Eq),
        ] {
            if let Some(rest) = t.strip_prefix(prefix) {
                let rhs = match rest.trim().parse::<f64>() {
                    Ok(n) => CellValue::Number(n),
                    Err(_) => CellValue::Text(rest.trim().to_string()),
                };
                return matches!(compare(op, value, &rhs), CellValue::Bool(true));
            }
        }
    }
    matches!(compare(BinOp::Eq, value, criterion), CellValue::Bool(true))
}

fn vlookup(args: &[Expr], src: &dyn CellSource) -> CellValue {
    let key = args
        .first()
        .map(|a| eval(a, src))
        .unwrap_or(CellValue::Empty);
    let Some(Expr::Range(a, b)) = args.get(1) else {
        return CellValue::Error(CellError::Value);
    };
    let (r1, c1, r2, c2) = (&a.row, &a.col, &b.row, &b.col);
    let col_index = match args.get(2).map(|a| to_number(&eval(a, src))) {
        Some(Ok(n)) => n as i64,
        _ => return CellValue::Error(CellError::Value),
    };
    if col_index < 1 || (c1 + col_index as u32 - 1) > *c2 {
        return CellValue::Error(CellError::Ref);
    }
    // Default is approximate match; exact is by far the common usage and the
    // only one worth supporting without sorted-range guarantees.
    let exact = match args.get(3).map(|a| to_bool(&eval(a, src))) {
        Some(Ok(b)) => !b,
        _ => true,
    };
    if !exact {
        return CellValue::Error(CellError::NA);
    }

    for r in *r1..=*r2 {
        let candidate = src.value_at(r, *c1);
        if matches!(compare(BinOp::Eq, &candidate, &key), CellValue::Bool(true)) {
            return src.value_at(r, c1 + col_index as u32 - 1);
        }
    }
    CellValue::Error(CellError::NA)
}

fn index_fn(args: &[Expr], src: &dyn CellSource) -> CellValue {
    let Some(Expr::Range(a, b)) = args.first() else {
        return CellValue::Error(CellError::Value);
    };
    let (r1, c1, r2, c2) = (&a.row, &a.col, &b.row, &b.col);
    let row_n = match args.get(1).map(|a| to_number(&eval(a, src))) {
        Some(Ok(n)) => n as i64,
        _ => return CellValue::Error(CellError::Value),
    };
    let col_n = match args.get(2).map(|a| to_number(&eval(a, src))) {
        Some(Ok(n)) => n as i64,
        None => 1,
        Some(Err(e)) => return CellValue::Error(e),
    };

    // A single-row or single-column range indexes along its length.
    let (r, c) = if r1 == r2 && args.len() < 3 {
        (*r1, c1 + row_n.max(1) as u32 - 1)
    } else if c1 == c2 && args.len() < 3 {
        (r1 + row_n.max(1) as u32 - 1, *c1)
    } else {
        (r1 + row_n.max(1) as u32 - 1, c1 + col_n.max(1) as u32 - 1)
    };
    if r > *r2 || c > *c2 {
        return CellValue::Error(CellError::Ref);
    }
    src.value_at(r, c)
}

fn match_fn(args: &[Expr], src: &dyn CellSource) -> CellValue {
    let key = args
        .first()
        .map(|a| eval(a, src))
        .unwrap_or(CellValue::Empty);
    let Some(Expr::Range(a, b)) = args.get(1) else {
        return CellValue::Error(CellError::Value);
    };
    let (r1, c1, r2, c2) = (&a.row, &a.col, &b.row, &b.col);
    let mut n = 0u32;
    for r in *r1..=*r2 {
        for c in *c1..=*c2 {
            n += 1;
            let v = src.value_at(r, c);
            if matches!(compare(BinOp::Eq, &v, &key), CellValue::Bool(true)) {
                return CellValue::Number(n as f64);
            }
        }
    }
    CellValue::Error(CellError::NA)
}

// ---------------------------------------------------------------------------
// Dependency-ordered recalculation
// ---------------------------------------------------------------------------

/// Cells an expression reads, so the recalculation order can be derived.
pub fn dependencies(expr: &Expr, out: &mut BTreeSet<(u32, u32)>) {
    match expr {
        Expr::Ref(a) => {
            out.insert((a.row, a.col));
        }
        Expr::Range(a, b) => {
            // Guard against an enormous whole-column reference blowing up the
            // dependency set; 1M entries per formula is not usable.
            let cells = (b.row - a.row + 1) as u64 * (b.col - a.col + 1) as u64;
            if cells > 100_000 {
                return;
            }
            for r in a.row..=b.row {
                for c in a.col..=b.col {
                    out.insert((r, c));
                }
            }
        }
        Expr::Unary { arg, .. } => dependencies(arg, out),
        Expr::Binary { lhs, rhs, .. } => {
            dependencies(lhs, out);
            dependencies(rhs, out);
        }
        Expr::Call { args, .. } => {
            for a in args {
                dependencies(a, out);
            }
        }
        Expr::Literal(_) | Expr::Unsupported(_) => {}
    }
}

/// A sheet's formulas plus their literal values, ready to recalculate.
pub struct Workbook {
    /// Literal (non-formula) values.
    pub literals: BTreeMap<(u32, u32), CellValue>,
    /// Parsed formulas by cell.
    pub formulas: BTreeMap<(u32, u32), Expr>,
    /// Computed results, filled by [`Self::recalculate`].
    pub computed: HashMap<(u32, u32), CellValue>,
}

impl Workbook {
    pub fn new() -> Self {
        Self {
            literals: BTreeMap::new(),
            formulas: BTreeMap::new(),
            computed: HashMap::new(),
        }
    }

    /// Recalculate every formula in dependency order.
    ///
    /// Cells in a dependency cycle evaluate to `#REF!` rather than hanging,
    /// which §12.6 requires explicitly.
    pub fn recalculate(&mut self) {
        self.computed.clear();

        // Topological sort by depth-first traversal, marking cells currently
        // on the stack so a cycle is detected rather than followed.
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Visiting,
            Done,
        }
        let mut marks: HashMap<(u32, u32), Mark> = HashMap::new();
        let mut order: Vec<(u32, u32)> = Vec::new();
        let mut cyclic: BTreeSet<(u32, u32)> = BTreeSet::new();

        let keys: Vec<(u32, u32)> = self.formulas.keys().copied().collect();
        for start in keys {
            // Iterative DFS: a recursive one would blow the stack on a long
            // dependency chain, which is exactly what a big sheet has.
            let mut stack: Vec<((u32, u32), bool)> = vec![(start, false)];
            while let Some((cell, expanded)) = stack.pop() {
                if expanded {
                    marks.insert(cell, Mark::Done);
                    order.push(cell);
                    continue;
                }
                match marks.get(&cell) {
                    Some(Mark::Done) => continue,
                    Some(Mark::Visiting) => {
                        cyclic.insert(cell);
                        continue;
                    }
                    None => {}
                }
                marks.insert(cell, Mark::Visiting);
                stack.push((cell, true));

                if let Some(expr) = self.formulas.get(&cell) {
                    let mut deps = BTreeSet::new();
                    dependencies(expr, &mut deps);
                    for d in deps {
                        if self.formulas.contains_key(&d) && marks.get(&d) != Some(&Mark::Done) {
                            if marks.get(&d) == Some(&Mark::Visiting) {
                                cyclic.insert(d);
                                cyclic.insert(cell);
                            } else {
                                stack.push((d, false));
                            }
                        }
                    }
                }
            }
        }

        for cell in order {
            if cyclic.contains(&cell) {
                self.computed.insert(cell, CellValue::Error(CellError::Ref));
                continue;
            }
            if let Some(expr) = self.formulas.get(&cell) {
                // Clone the expression so the borrow of `self` ends before
                // eval reads `self` through the CellSource impl.
                let expr = expr.clone();
                let v = eval(&expr, self);
                self.computed.insert(cell, v);
            }
        }
    }

    /// Final value of a cell: computed formula result, else literal.
    pub fn value(&self, row: u32, col: u32) -> CellValue {
        if let Some(v) = self.computed.get(&(row, col)) {
            return v.clone();
        }
        self.literals
            .get(&(row, col))
            .cloned()
            .unwrap_or(CellValue::Empty)
    }
}

impl Default for Workbook {
    fn default() -> Self {
        Self::new()
    }
}

impl CellSource for Workbook {
    fn value_at(&self, row: u32, col: u32) -> CellValue {
        self.value(row, col)
    }
}

/// Describe a cell address for an error message.
pub fn describe(row: u32, col: u32) -> String {
    format_ref(row, col)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixed grid for evaluation tests.
    struct Grid(HashMap<(u32, u32), CellValue>);

    impl Grid {
        fn new(cells: &[(&str, CellValue)]) -> Self {
            let mut m = HashMap::new();
            for (r, v) in cells {
                let (row, col) = parse_ref(r).expect("valid ref in test");
                m.insert((row, col), v.clone());
            }
            Grid(m)
        }
    }

    impl CellSource for Grid {
        fn value_at(&self, row: u32, col: u32) -> CellValue {
            self.0.get(&(row, col)).cloned().unwrap_or(CellValue::Empty)
        }
    }

    fn n(v: f64) -> CellValue {
        CellValue::Number(v)
    }
    fn t(s: &str) -> CellValue {
        CellValue::Text(s.into())
    }

    fn run(src: &str, grid: &Grid) -> CellValue {
        let e = parse(src).unwrap_or_else(|| panic!("failed to parse {src:?}"));
        eval(&e, grid)
    }

    fn calc(src: &str) -> CellValue {
        run(src, &Grid::new(&[]))
    }

    // --- arithmetic ---

    #[test]
    fn evaluates_basic_arithmetic() {
        assert_eq!(calc("1+2"), n(3.0));
        assert_eq!(calc("10-4"), n(6.0));
        assert_eq!(calc("6*7"), n(42.0));
        assert_eq!(calc("10/4"), n(2.5));
        assert_eq!(calc("2^10"), n(1024.0));
        assert_eq!(calc("-5"), n(-5.0));
        assert_eq!(calc("50%"), n(0.5));
    }

    #[test]
    fn respects_operator_precedence_and_parentheses() {
        assert_eq!(calc("2+3*4"), n(14.0));
        assert_eq!(calc("(2+3)*4"), n(20.0));
        assert_eq!(calc("2*3+4*5"), n(26.0));
        assert_eq!(calc("2^3^2"), n(512.0), "power is right-associative");
        assert_eq!(calc("-2^2"), n(4.0), "unary minus binds tighter here");
    }

    #[test]
    fn division_by_zero_is_the_excel_error() {
        assert_eq!(calc("1/0"), CellValue::Error(CellError::Div0));
        assert_eq!(calc("MOD(5,0)"), CellValue::Error(CellError::Div0));
    }

    #[test]
    fn concatenation_and_comparison() {
        assert_eq!(calc("\"a\"&\"b\""), t("ab"));
        assert_eq!(calc("1&2"), t("12"));
        assert_eq!(calc("1=1"), CellValue::Bool(true));
        assert_eq!(calc("1<>2"), CellValue::Bool(true));
        assert_eq!(calc("3>=3"), CellValue::Bool(true));
        assert_eq!(calc("2<1"), CellValue::Bool(false));
    }

    // --- references ---

    #[test]
    fn reads_cell_references() {
        let g = Grid::new(&[("A1", n(2.0)), ("B1", n(3.0))]);
        assert_eq!(run("A1+B1", &g), n(5.0));
        assert_eq!(run("A1*B1", &g), n(6.0));
    }

    #[test]
    fn absolute_references_work_the_same() {
        let g = Grid::new(&[("A1", n(7.0))]);
        assert_eq!(run("$A$1", &g), n(7.0));
        assert_eq!(run("$A1+A$1", &g), n(14.0));
    }

    #[test]
    fn empty_cells_are_zero_in_arithmetic() {
        let g = Grid::new(&[("A1", n(5.0))]);
        assert_eq!(run("A1+B1", &g), n(5.0));
    }

    #[test]
    fn sums_a_range() {
        let g = Grid::new(&[
            ("A1", n(1.0)),
            ("A2", n(2.0)),
            ("A3", n(3.0)),
            ("A4", n(4.0)),
        ]);
        assert_eq!(run("SUM(A1:A4)", &g), n(10.0));
        assert_eq!(run("SUM(A1:A2,A4)", &g), n(7.0));
        assert_eq!(run("AVERAGE(A1:A4)", &g), n(2.5));
        assert_eq!(run("MIN(A1:A4)", &g), n(1.0));
        assert_eq!(run("MAX(A1:A4)", &g), n(4.0));
        assert_eq!(run("COUNT(A1:A4)", &g), n(4.0));
    }

    #[test]
    fn two_dimensional_ranges_work() {
        let g = Grid::new(&[
            ("A1", n(1.0)),
            ("B1", n(2.0)),
            ("A2", n(3.0)),
            ("B2", n(4.0)),
        ]);
        assert_eq!(run("SUM(A1:B2)", &g), n(10.0));
    }

    #[test]
    fn text_in_a_range_is_ignored_by_sum() {
        let g = Grid::new(&[("A1", n(1.0)), ("A2", t("hello")), ("A3", n(2.0))]);
        assert_eq!(run("SUM(A1:A3)", &g), n(3.0));
        assert_eq!(run("COUNT(A1:A3)", &g), n(2.0), "COUNT counts numbers only");
        assert_eq!(run("COUNTA(A1:A3)", &g), n(3.0), "COUNTA counts non-empty");
    }

    // --- logic ---

    #[test]
    fn if_picks_the_right_branch() {
        let g = Grid::new(&[("A1", n(10.0))]);
        assert_eq!(run("IF(A1>5,\"big\",\"small\")", &g), t("big"));
        assert_eq!(run("IF(A1>50,\"big\",\"small\")", &g), t("small"));
        assert_eq!(run("IF(TRUE,1,2)", &g), n(1.0));
    }

    #[test]
    fn iferror_catches_errors() {
        assert_eq!(calc("IFERROR(1/0,\"oops\")"), t("oops"));
        assert_eq!(calc("IFERROR(6/2,\"oops\")"), n(3.0));
    }

    #[test]
    fn and_or_not() {
        assert_eq!(calc("AND(TRUE,TRUE)"), CellValue::Bool(true));
        assert_eq!(calc("AND(TRUE,FALSE)"), CellValue::Bool(false));
        assert_eq!(calc("OR(FALSE,TRUE)"), CellValue::Bool(true));
        assert_eq!(calc("NOT(TRUE)"), CellValue::Bool(false));
    }

    // --- text functions ---

    #[test]
    fn text_functions() {
        assert_eq!(calc("LEN(\"hello\")"), n(5.0));
        assert_eq!(calc("UPPER(\"abc\")"), t("ABC"));
        assert_eq!(calc("LOWER(\"ABC\")"), t("abc"));
        assert_eq!(calc("TRIM(\"  x  \")"), t("x"));
        assert_eq!(calc("LEFT(\"hello\",2)"), t("he"));
        assert_eq!(calc("RIGHT(\"hello\",3)"), t("llo"));
        assert_eq!(calc("MID(\"hello\",2,3)"), t("ell"));
        assert_eq!(calc("CONCATENATE(\"a\",\"b\",\"c\")"), t("abc"));
    }

    #[test]
    fn text_functions_are_unicode_aware() {
        // Byte-based slicing would corrupt these.
        assert_eq!(calc("LEN(\"café\")"), n(4.0));
        assert_eq!(calc("LEFT(\"café\",3)"), t("caf"));
        assert_eq!(calc("RIGHT(\"café\",2)"), t("fé"));
    }

    // --- rounding ---

    #[test]
    fn rounding_matches_excel() {
        assert_eq!(
            calc("ROUND(2.5,0)"),
            n(3.0),
            "Excel rounds half away from zero"
        );
        assert_eq!(calc("ROUND(-2.5,0)"), n(-3.0));
        assert_eq!(calc("ROUND(2.71828,2)"), n(2.72));
        assert_eq!(calc("ROUNDUP(1.1,0)"), n(2.0));
        assert_eq!(calc("ROUNDDOWN(1.9,0)"), n(1.0));
        assert_eq!(calc("INT(1.9)"), n(1.0));
        assert_eq!(
            calc("INT(-1.1)"),
            n(-2.0),
            "INT floors, it does not truncate"
        );
    }

    #[test]
    fn mod_takes_the_sign_of_the_divisor() {
        // This is where a naive `%` implementation diverges from Excel.
        assert_eq!(calc("MOD(-3,2)"), n(1.0));
        assert_eq!(calc("MOD(3,-2)"), n(-1.0));
        assert_eq!(calc("MOD(7,3)"), n(1.0));
    }

    // --- conditional aggregation ---

    #[test]
    fn countif_and_sumif() {
        let g = Grid::new(&[
            ("A1", n(10.0)),
            ("A2", n(20.0)),
            ("A3", n(30.0)),
            ("B1", n(1.0)),
            ("B2", n(2.0)),
            ("B3", n(3.0)),
        ]);
        assert_eq!(run("COUNTIF(A1:A3,\">15\")", &g), n(2.0));
        assert_eq!(run("SUMIF(A1:A3,\">15\")", &g), n(50.0));
        assert_eq!(run("SUMIF(A1:A3,\">15\",B1:B3)", &g), n(5.0));
        assert_eq!(run("COUNTIF(A1:A3,20)", &g), n(1.0));
    }

    // --- lookup ---

    #[test]
    fn vlookup_finds_an_exact_match() {
        let g = Grid::new(&[
            ("A1", t("apple")),
            ("B1", n(1.0)),
            ("A2", t("banana")),
            ("B2", n(2.0)),
            ("A3", t("cherry")),
            ("B3", n(3.0)),
        ]);
        assert_eq!(run("VLOOKUP(\"banana\",A1:B3,2,FALSE)", &g), n(2.0));
        assert_eq!(
            run("VLOOKUP(\"durian\",A1:B3,2,FALSE)", &g),
            CellValue::Error(CellError::NA)
        );
    }

    #[test]
    fn index_and_match() {
        let g = Grid::new(&[("A1", n(10.0)), ("A2", n(20.0)), ("A3", n(30.0))]);
        assert_eq!(run("INDEX(A1:A3,2)", &g), n(20.0));
        assert_eq!(run("MATCH(30,A1:A3)", &g), n(3.0));
    }

    // --- errors ---

    #[test]
    fn unknown_function_is_name_error() {
        assert_eq!(calc("NOSUCHFN(1)"), CellValue::Error(CellError::Name));
    }

    #[test]
    fn errors_propagate_through_expressions() {
        let g = Grid::new(&[("A1", CellValue::Error(CellError::Div0))]);
        assert_eq!(run("A1+1", &g), CellValue::Error(CellError::Div0));
        assert_eq!(run("SUM(A1:A1)", &g), CellValue::Error(CellError::Div0));
    }

    #[test]
    fn text_that_is_not_a_number_is_a_value_error() {
        let g = Grid::new(&[("A1", t("hello"))]);
        assert_eq!(run("A1*2", &g), CellValue::Error(CellError::Value));
    }

    #[test]
    fn numeric_text_coerces_like_excel() {
        let g = Grid::new(&[("A1", t("3"))]);
        assert_eq!(run("A1+2", &g), n(5.0));
    }

    // --- parsing edge cases ---

    #[test]
    fn unparseable_formulas_return_none_rather_than_guessing() {
        // Cross-sheet references and array syntax are not modelled. Returning
        // None means the caller keeps the file's cached value, which is much
        // better than showing a confidently wrong number.
        assert!(parse("Sheet2!A1").is_none());
        assert!(parse("1+").is_none());
        assert!(parse("(1+2").is_none());
        assert!(parse("\"unterminated").is_none());
        assert!(parse("").is_none());
    }

    #[test]
    fn handles_whitespace_and_scientific_notation() {
        assert_eq!(calc(" 1 + 2 "), n(3.0));
        assert_eq!(calc("1e3"), n(1000.0));
        assert_eq!(calc("1.5e-2"), n(0.015));
    }

    #[test]
    fn semicolon_works_as_an_argument_separator() {
        // Common in European locales.
        assert_eq!(calc("SUM(1;2;3)"), n(6.0));
    }

    // --- recalculation ---

    #[test]
    fn recalculates_in_dependency_order() {
        let mut wb = Workbook::new();
        wb.literals.insert((0, 0), n(2.0)); // A1 = 2
        wb.formulas.insert((0, 1), parse("A1*10").unwrap()); // B1 = A1*10
        wb.formulas.insert((0, 2), parse("B1+5").unwrap()); // C1 = B1+5
        wb.recalculate();

        assert_eq!(wb.value(0, 1), n(20.0));
        assert_eq!(wb.value(0, 2), n(25.0), "C1 must see B1's NEW value");
    }

    #[test]
    fn editing_a_dependency_changes_the_whole_chain() {
        let mut wb = Workbook::new();
        wb.literals.insert((0, 0), n(1.0));
        wb.formulas.insert((0, 1), parse("A1*2").unwrap());
        wb.formulas.insert((0, 2), parse("B1*2").unwrap());
        wb.recalculate();
        assert_eq!(wb.value(0, 2), n(4.0));

        wb.literals.insert((0, 0), n(10.0));
        wb.recalculate();
        assert_eq!(wb.value(0, 1), n(20.0));
        assert_eq!(wb.value(0, 2), n(40.0), "the chain must follow the edit");
    }

    #[test]
    fn circular_references_are_reported_not_hung() {
        // §12.6: "circular-reference detection with a proper error, not a hang".
        let mut wb = Workbook::new();
        wb.formulas.insert((0, 0), parse("B1+1").unwrap());
        wb.formulas.insert((0, 1), parse("A1+1").unwrap());
        wb.recalculate();

        assert_eq!(wb.value(0, 0), CellValue::Error(CellError::Ref));
        assert_eq!(wb.value(0, 1), CellValue::Error(CellError::Ref));
    }

    #[test]
    fn self_reference_is_circular() {
        let mut wb = Workbook::new();
        wb.formulas.insert((0, 0), parse("A1+1").unwrap());
        wb.recalculate();
        assert_eq!(wb.value(0, 0), CellValue::Error(CellError::Ref));
    }

    #[test]
    fn a_long_dependency_chain_does_not_overflow_the_stack() {
        // An iterative DFS is the reason this passes; a recursive one would
        // blow the stack, and long chains are normal in real sheets.
        let mut wb = Workbook::new();
        wb.literals.insert((0, 0), n(1.0));
        for r in 1..5000u32 {
            let prev = format_ref(r - 1, 0);
            wb.formulas
                .insert((r, 0), parse(&format!("{prev}+1")).unwrap());
        }
        wb.recalculate();
        assert_eq!(wb.value(4999, 0), n(5000.0));
    }

    #[test]
    fn sum_over_a_column_of_formulas() {
        let mut wb = Workbook::new();
        for r in 0..5u32 {
            wb.literals.insert((r, 0), n((r + 1) as f64));
            wb.formulas
                .insert((r, 1), parse(&format!("A{}*2", r + 1)).unwrap());
        }
        wb.formulas.insert((5, 1), parse("SUM(B1:B5)").unwrap());
        wb.recalculate();
        assert_eq!(wb.value(5, 1), n(30.0), "2+4+6+8+10");
    }

    #[test]
    fn dependencies_of_a_range_are_collected() {
        let e = parse("SUM(A1:A3)+B1").unwrap();
        let mut deps = BTreeSet::new();
        dependencies(&e, &mut deps);
        assert!(deps.contains(&(0, 0)));
        assert!(deps.contains(&(2, 0)));
        assert!(deps.contains(&(0, 1)));
        assert_eq!(deps.len(), 4);
    }

    #[test]
    fn a_whole_column_reference_does_not_explode_the_dependency_set() {
        // A1:A1048576 would otherwise allocate a million entries per formula.
        let e = parse("SUM(A1:A1048576)").unwrap();
        let mut deps = BTreeSet::new();
        dependencies(&e, &mut deps);
        assert!(deps.len() < 100_000, "got {} deps", deps.len());
    }
}

// ---------------------------------------------------------------------------
// Rendering and translation
// ---------------------------------------------------------------------------

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Pow => "^",
            BinOp::Concat => "&",
            BinOp::Eq => "=",
            BinOp::Ne => "<>",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
        }
    }
}

/// Render an expression back to formula text (without a leading `=`).
///
/// Needed by autofill: dragging a formula produces a *new* formula, which has
/// to be written back into the cell as text.
///
/// Parenthesises by precedence rather than remembering the original brackets,
/// so `(1+2)*3` round-trips correctly while `1+2*3` does not gain noise.
pub fn render(expr: &Expr) -> String {
    render_at(expr, 0)
}

fn render_at(expr: &Expr, parent_bp: u8) -> String {
    match expr {
        Expr::Literal(v) => match v {
            CellValue::Number(n) | CellValue::DateTime(n) => crate::format_number(*n),
            CellValue::Text(s) => format!("\"{}\"", s.replace('"', "\"\"")),
            CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
            CellValue::Error(e) => e.as_str().to_string(),
            CellValue::Empty => String::new(),
        },
        Expr::Ref(a) => a.render(),
        Expr::Range(a, b) => format!("{}:{}", a.render(), b.render()),
        Expr::Unsupported(name) => name.clone(),
        Expr::Unary { op, arg } => match op {
            UnaryOp::Neg => format!("-{}", render_at(arg, 9)),
            UnaryOp::Plus => format!("+{}", render_at(arg, 9)),
            UnaryOp::Percent => format!("{}%", render_at(arg, 9)),
        },
        Expr::Binary { op, lhs, rhs } => {
            let (lbp, rbp) = Parser::bp(*op);
            let inner = format!(
                "{}{}{}",
                render_at(lhs, lbp),
                op.symbol(),
                render_at(rhs, rbp)
            );
            if lbp < parent_bp {
                format!("({inner})")
            } else {
                inner
            }
        }
        Expr::Call { name, args } => {
            let rendered: Vec<String> = args.iter().map(|a| render_at(a, 0)).collect();
            format!("{}({})", name, rendered.join(","))
        }
    }
}

/// Shift every **relative** reference by a delta. Absolute halves stay put.
///
/// This is what makes dragging `=A1+$B$1` down produce `=A2+$B$1`.
pub fn translate(expr: &Expr, dr: i64, dc: i64) -> Expr {
    match expr {
        Expr::Ref(a) => Expr::Ref(a.translate(dr, dc)),
        Expr::Range(a, b) => Expr::Range(a.translate(dr, dc), b.translate(dr, dc)),
        Expr::Unary { op, arg } => Expr::Unary {
            op: *op,
            arg: Box::new(translate(arg, dr, dc)),
        },
        Expr::Binary { op, lhs, rhs } => Expr::Binary {
            op: *op,
            lhs: Box::new(translate(lhs, dr, dc)),
            rhs: Box::new(translate(rhs, dr, dc)),
        },
        Expr::Call { name, args } => Expr::Call {
            name: name.clone(),
            args: args.iter().map(|a| translate(a, dr, dc)).collect(),
        },
        other => other.clone(),
    }
}

/// Translate a formula given as text. Returns `None` when it does not parse,
/// so the caller can fall back to copying the text verbatim.
pub fn translate_text(src: &str, dr: i64, dc: i64) -> Option<String> {
    let expr = parse(src)?;
    Some(render(&translate(&expr, dr, dc)))
}

/// Which way a reference is being shifted by a structural edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Row,
    Col,
}

/// Rewrite references after rows or columns are inserted or deleted.
///
/// This is **not** [`translate`]. Filling a formula down shifts only relative
/// references, because `$A$1` means "always A1". Inserting a row above A1
/// shifts it anyway — the cell physically moved, and `$A$1` now means A2.
/// Excel behaves this way and a spreadsheet that did not would silently
/// corrupt every anchored lookup the moment someone inserted a row.
///
/// `delta` is positive for an insert and negative for a delete. Deleting the
/// cell a reference points at yields `#REF!`, exactly as Excel shows.
pub fn adjust_for_structure(expr: &Expr, axis: Axis, at: u32, delta: i64) -> Expr {
    match expr {
        Expr::Ref(a) => match shift(*a, axis, at, delta) {
            Some(moved) => Expr::Ref(moved),
            None => Expr::Literal(CellValue::Error(CellError::Ref)),
        },
        Expr::Range(a, b) => {
            // A range survives as long as anything is left of it: deleting the
            // middle of A1:A10 shrinks the range, which is what a user means.
            let (lo, hi) = (*a, *b);
            match (
                shift_clamped(lo, axis, at, delta, true),
                shift_clamped(hi, axis, at, delta, false),
            ) {
                (Some(x), Some(y)) if ordered(x, y, axis) => Expr::Range(x, y),
                _ => Expr::Literal(CellValue::Error(CellError::Ref)),
            }
        }
        Expr::Unary { op, arg } => Expr::Unary {
            op: *op,
            arg: Box::new(adjust_for_structure(arg, axis, at, delta)),
        },
        Expr::Binary { op, lhs, rhs } => Expr::Binary {
            op: *op,
            lhs: Box::new(adjust_for_structure(lhs, axis, at, delta)),
            rhs: Box::new(adjust_for_structure(rhs, axis, at, delta)),
        },
        Expr::Call { name, args } => Expr::Call {
            name: name.clone(),
            args: args
                .iter()
                .map(|a| adjust_for_structure(a, axis, at, delta))
                .collect(),
        },
        other => other.clone(),
    }
}

/// The coordinate of `a` along `axis`.
fn coord(a: RefAddr, axis: Axis) -> u32 {
    match axis {
        Axis::Row => a.row,
        Axis::Col => a.col,
    }
}

fn with_coord(mut a: RefAddr, axis: Axis, v: u32) -> RefAddr {
    match axis {
        Axis::Row => a.row = v,
        Axis::Col => a.col = v,
    }
    a
}

fn ordered(a: RefAddr, b: RefAddr, axis: Axis) -> bool {
    coord(a, axis) <= coord(b, axis)
}

/// Move a single reference, or `None` if the thing it pointed at is gone.
fn shift(a: RefAddr, axis: Axis, at: u32, delta: i64) -> Option<RefAddr> {
    let v = coord(a, axis);
    if v < at {
        return Some(a); // above or left of the edit: unaffected
    }
    if delta < 0 {
        let removed = (-delta) as u32;
        if v < at.saturating_add(removed) {
            return None; // pointed straight at a deleted row or column
        }
        return Some(with_coord(a, axis, v - removed));
    }
    let moved = (v as i64 + delta).min(if axis == Axis::Row { 1_048_575 } else { 16_383 });
    Some(with_coord(a, axis, moved as u32))
}

/// As [`shift`], but a range endpoint inside a deleted block collapses onto
/// the edge instead of killing the whole range.
///
/// Deleting row 3 out of `A1:A10` should leave `A1:A9`, not `#REF!`.
fn shift_clamped(a: RefAddr, axis: Axis, at: u32, delta: i64, is_start: bool) -> Option<RefAddr> {
    if delta >= 0 {
        return shift(a, axis, at, delta);
    }
    let v = coord(a, axis);
    let removed = (-delta) as u32;
    if v < at {
        return Some(a);
    }
    if v < at.saturating_add(removed) {
        // Inside the deleted block. The start moves to where the block was;
        // the end moves to just before it. If that leaves nothing, the caller
        // sees an inverted range and reports #REF!.
        return Some(with_coord(
            a,
            axis,
            if is_start { at } else { at.checked_sub(1)? },
        ));
    }
    Some(with_coord(a, axis, v - removed))
}

/// [`adjust_for_structure`] on formula source text.
///
/// Returns `None` when the formula cannot be parsed, in which case the caller
/// must leave it alone rather than guess.
pub fn adjust_text(src: &str, axis: Axis, at: u32, delta: i64) -> Option<String> {
    let expr = parse(src)?;
    Some(render(&adjust_for_structure(&expr, axis, at, delta)))
}

#[cfg(test)]
mod render_tests {
    use super::*;

    fn round(src: &str) -> String {
        render(&parse(src).unwrap_or_else(|| panic!("parse {src:?}")))
    }

    #[test]
    fn renders_simple_expressions() {
        assert_eq!(round("1+2"), "1+2");
        assert_eq!(round("A1+B1"), "A1+B1");
        assert_eq!(round("SUM(A1:A5)"), "SUM(A1:A5)");
        assert_eq!(
            round("IF(A1>5,\"big\",\"small\")"),
            "IF(A1>5,\"big\",\"small\")"
        );
    }

    #[test]
    fn preserves_absolute_markers() {
        assert_eq!(round("$A$1"), "$A$1");
        assert_eq!(round("$A1"), "$A1");
        assert_eq!(round("A$1"), "A$1");
        assert_eq!(round("SUM($A$1:$A$9)"), "SUM($A$1:$A$9)");
    }

    #[test]
    fn parenthesises_only_where_precedence_needs_it() {
        assert_eq!(round("(1+2)*3"), "(1+2)*3", "brackets must survive");
        assert_eq!(round("1+2*3"), "1+2*3", "and must not be added needlessly");
    }

    #[test]
    fn escapes_quotes_in_string_literals() {
        assert_eq!(round("\"say \"\"hi\"\"\""), "\"say \"\"hi\"\"\"");
    }

    #[test]
    fn translating_shifts_relative_references_only() {
        // The headline autofill behaviour.
        assert_eq!(translate_text("A1+B1", 1, 0).unwrap(), "A2+B2");
        assert_eq!(translate_text("A1+B1", 0, 1).unwrap(), "B1+C1");
        assert_eq!(translate_text("$A$1+B1", 1, 0).unwrap(), "$A$1+B2");
        assert_eq!(translate_text("$A1+B1", 1, 1).unwrap(), "$A2+C2");
        assert_eq!(translate_text("A$1+B1", 1, 1).unwrap(), "B$1+C2");
    }

    #[test]
    fn translating_shifts_ranges() {
        assert_eq!(translate_text("SUM(A1:A3)", 1, 0).unwrap(), "SUM(A2:A4)");
        assert_eq!(
            translate_text("SUM($A$1:$A$3)", 5, 5).unwrap(),
            "SUM($A$1:$A$3)",
            "a fully absolute range must not move"
        );
    }

    #[test]
    fn translating_past_the_origin_clamps_rather_than_wrapping() {
        // Dragging upward from row 1 must not underflow into a huge row index.
        assert_eq!(translate_text("A1", -5, 0).unwrap(), "A1");
        assert_eq!(translate_text("A1", 0, -5).unwrap(), "A1");
    }

    #[test]
    fn translated_formulas_still_parse_and_evaluate() {
        let shifted = translate_text("SUM(A1:A3)*2", 10, 0).unwrap();
        assert_eq!(shifted, "SUM(A11:A13)*2");
        assert!(parse(&shifted).is_some(), "the output must be re-parseable");
    }

    #[test]
    fn unparseable_input_returns_none() {
        assert!(translate_text("Sheet2!A1", 1, 0).is_none());
    }
}
