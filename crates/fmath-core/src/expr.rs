// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Expression AST, recursive-descent parser, exact evaluator and numeric evaluator.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::error::FmathError;
use crate::rational::Rational;

/// Whitelisted elementary functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Func {
    /// Sine.
    Sin,
    /// Cosine.
    Cos,
    /// Tangent.
    Tan,
    /// Natural exponential.
    Exp,
    /// Natural logarithm.
    Ln,
    /// Square root.
    Sqrt,
    /// Absolute value.
    Abs,
    /// Floor.
    Floor,
    /// Ceiling.
    Ceil,
    /// Minimum of all arguments.
    Min,
    /// Maximum of all arguments.
    Max,
}

impl Func {
    /// Canonical lowercase function name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sin => "sin",
            Self::Cos => "cos",
            Self::Tan => "tan",
            Self::Exp => "exp",
            Self::Ln => "ln",
            Self::Sqrt => "sqrt",
            Self::Abs => "abs",
            Self::Floor => "floor",
            Self::Ceil => "ceil",
            Self::Min => "min",
            Self::Max => "max",
        }
    }

    /// Parse a function name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "sin" => Some(Self::Sin),
            "cos" => Some(Self::Cos),
            "tan" => Some(Self::Tan),
            "exp" => Some(Self::Exp),
            "ln" => Some(Self::Ln),
            "sqrt" => Some(Self::Sqrt),
            "abs" => Some(Self::Abs),
            "floor" => Some(Self::Floor),
            "ceil" => Some(Self::Ceil),
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            _ => None,
        }
    }

    /// Expected argument count range.
    fn arity_ok(self, count: usize) -> bool {
        match self {
            Self::Min | Self::Max => count >= 1,
            _ => count == 1,
        }
    }
}

/// Symbolic expression tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// Exact rational literal.
    Num(Rational),
    /// Named variable.
    Var(String),
    /// Unary negation.
    Neg(Box<Self>),
    /// Sum of two or more terms.
    Add(Vec<Self>),
    /// Product of two or more factors.
    Mul(Vec<Self>),
    /// Division; the denominator must be non-zero.
    Div(Box<Self>, Box<Self>),
    /// Power with an arbitrary exponent expression.
    Pow(Box<Self>, Box<Self>),
    /// Whitelisted function call.
    Func(Func, Vec<Self>),
}

impl Expr {
    /// Parse an expression string.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::Parse`] for lexical or grammatical errors.
    pub fn parse(input: &str) -> Result<Self, FmathError> {
        if input.len() > 64 * 1024 {
            return Err(FmathError::LimitExceeded(
                "expression exceeds 64 KiB".to_string(),
            ));
        }
        let tokens = Lexer::new(input).tokenize()?;
        validate_token_structure(&tokens)?;
        let mut parser = Parser { tokens, index: 0 };
        let expr = parser.parse_addsub()?;
        if parser.peek() != &Token::End {
            return Err(FmathError::Parse(format!(
                "unexpected token at end of expression `{input}`"
            )));
        }
        if expr.node_count() > 4096 || expr.depth() > 256 {
            return Err(FmathError::LimitExceeded(
                "expression AST exceeds complexity bounds".to_string(),
            ));
        }
        Ok(expr)
    }

    /// Collect variables in sorted order.
    #[must_use]
    pub fn variables(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        self.collect_variables(&mut out);
        out
    }

    fn collect_variables(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::Num(_) => {}
            Self::Var(name) => {
                out.insert(name.clone());
            }
            Self::Neg(inner) => inner.collect_variables(out),
            Self::Add(items) | Self::Mul(items) => {
                for item in items {
                    item.collect_variables(out);
                }
            }
            Self::Div(left, right) | Self::Pow(left, right) => {
                left.collect_variables(out);
                right.collect_variables(out);
            }
            Self::Func(_, args) => {
                for arg in args {
                    arg.collect_variables(out);
                }
            }
        }
    }

    /// Number of AST nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        match self {
            Self::Num(_) | Self::Var(_) => 1,
            Self::Neg(inner) => 1 + inner.node_count(),
            Self::Add(items) | Self::Mul(items) | Self::Func(_, items) => {
                1 + items.iter().map(Self::node_count).sum::<usize>()
            }
            Self::Div(left, right) | Self::Pow(left, right) => {
                1 + left.node_count() + right.node_count()
            }
        }
    }

    /// AST depth.
    #[must_use]
    pub fn depth(&self) -> usize {
        match self {
            Self::Num(_) | Self::Var(_) => 1,
            Self::Neg(inner) => 1 + inner.depth(),
            Self::Add(items) | Self::Mul(items) | Self::Func(_, items) => {
                1 + items.iter().map(Self::depth).max().unwrap_or(0)
            }
            Self::Div(left, right) | Self::Pow(left, right) => 1 + left.depth().max(right.depth()),
        }
    }

    /// Exact evaluation over the rationals.
    ///
    /// # Errors
    ///
    /// Returns missing-variable, division-by-zero, unsupported exact operation
    /// or limit errors.
    pub fn eval_exact(&self, env: &BTreeMap<String, Rational>) -> Result<Rational, FmathError> {
        match self {
            Self::Num(value) => Ok(value.clone()),
            Self::Var(name) => env
                .get(name)
                .cloned()
                .ok_or_else(|| FmathError::MissingVariable(name.clone())),
            Self::Neg(inner) => Ok(inner.eval_exact(env)?.neg()),
            Self::Add(items) => {
                let mut total = Rational::zero();
                for item in items {
                    total = total.add(&item.eval_exact(env)?)?;
                }
                Ok(total)
            }
            Self::Mul(items) => {
                let mut total = Rational::one();
                for item in items {
                    total = total.mul(&item.eval_exact(env)?)?;
                }
                Ok(total)
            }
            Self::Div(left, right) => {
                let l = left.eval_exact(env)?;
                let r = right.eval_exact(env)?;
                l.div(&r)
            }
            Self::Pow(base, exponent) => {
                let b = base.eval_exact(env)?;
                let e = exponent.eval_exact(env)?;
                if !e.is_integer() {
                    return Err(FmathError::UnsupportedExact(format!(
                        "non-integer exponent {e} is not exact over the rationals"
                    )));
                }
                let exp =
                    e.numerator().to_string().parse::<i64>().map_err(|_| {
                        FmathError::LimitExceeded(format!("exponent {e} is too large"))
                    })?;
                b.pow_i64(exp)
            }
            Self::Func(func, args) => {
                let values: Result<Vec<_>, _> =
                    args.iter().map(|arg| arg.eval_exact(env)).collect();
                let values = values?;
                match func {
                    Func::Abs => Ok(values[0].abs()),
                    Func::Floor => {
                        let integer = values[0].floor()?;
                        Ok(Rational::new(integer, crate::bigint::BigInt::one())?)
                    }
                    Func::Ceil => {
                        let integer = values[0].ceil()?;
                        Ok(Rational::new(integer, crate::bigint::BigInt::one())?)
                    }
                    Func::Min => Ok(values.into_iter().min().unwrap_or_else(Rational::zero)),
                    Func::Max => Ok(values.into_iter().max().unwrap_or_else(Rational::zero)),
                    other => Err(FmathError::UnsupportedExact(format!(
                        "function `{}` has no exact rational evaluator",
                        other.name()
                    ))),
                }
            }
        }
    }

    /// Floating-point evaluation for deterministic spot checks.
    ///
    /// # Errors
    ///
    /// Returns missing-variable or domain errors when an intermediate value is
    /// not finite.
    pub fn eval_f64(&self, env: &BTreeMap<String, f64>) -> Result<f64, FmathError> {
        let value = match self {
            Self::Num(value) => value.to_f64(),
            Self::Var(name) => *env
                .get(name)
                .ok_or_else(|| FmathError::MissingVariable(name.clone()))?,
            Self::Neg(inner) => -inner.eval_f64(env)?,
            Self::Add(items) => {
                let mut total = 0.0;
                for item in items {
                    total += item.eval_f64(env)?;
                }
                total
            }
            Self::Mul(items) => {
                let mut total = 1.0;
                for item in items {
                    total *= item.eval_f64(env)?;
                }
                total
            }
            Self::Div(left, right) => {
                let l = left.eval_f64(env)?;
                let r = right.eval_f64(env)?;
                if r == 0.0 {
                    return Err(FmathError::DivisionByZero);
                }
                l / r
            }
            Self::Pow(base, exponent) => {
                let b = base.eval_f64(env)?;
                let e = exponent.eval_f64(env)?;
                if b == 0.0 && e < 0.0 {
                    return Err(FmathError::DivisionByZero);
                }
                if b < 0.0 && e.fract() != 0.0 {
                    return Err(FmathError::Eval(format!(
                        "negative base {b} with non-integer exponent {e}"
                    )));
                }
                b.powf(e)
            }
            Self::Func(func, args) => {
                let values: Result<Vec<_>, _> = args.iter().map(|arg| arg.eval_f64(env)).collect();
                let values = values?;
                match func {
                    Func::Sin => values[0].sin(),
                    Func::Cos => values[0].cos(),
                    Func::Tan => values[0].tan(),
                    Func::Exp => values[0].exp(),
                    Func::Ln => {
                        if values[0] <= 0.0 {
                            return Err(FmathError::Eval(format!(
                                "ln domain requires a positive argument, got {}",
                                values[0]
                            )));
                        }
                        values[0].ln()
                    }
                    Func::Sqrt => {
                        if values[0] < 0.0 {
                            return Err(FmathError::Eval(format!(
                                "sqrt domain requires a non-negative argument, got {}",
                                values[0]
                            )));
                        }
                        values[0].sqrt()
                    }
                    Func::Abs => values[0].abs(),
                    Func::Floor => values[0].floor(),
                    Func::Ceil => values[0].ceil(),
                    Func::Min => values.into_iter().fold(f64::INFINITY, f64::min),
                    Func::Max => values.into_iter().fold(f64::NEG_INFINITY, f64::max),
                }
            }
        };
        if value.is_finite() {
            Ok(value)
        } else {
            Err(FmathError::Eval(format!(
                "expression evaluated to a non-finite value ({value})"
            )))
        }
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Num(value) => write!(f, "{value}"),
            Self::Var(name) => f.write_str(name),
            Self::Neg(inner) => write!(f, "(-{inner})"),
            Self::Add(items) => {
                let parts: Vec<String> = items.iter().map(ToString::to_string).collect();
                write!(f, "({})", parts.join(" + "))
            }
            Self::Mul(items) => {
                let parts: Vec<String> = items.iter().map(ToString::to_string).collect();
                write!(f, "({})", parts.join(" * "))
            }
            Self::Div(left, right) => write!(f, "({left} / {right})"),
            Self::Pow(base, exponent) => write!(f, "({base}^{exponent})"),
            Self::Func(func, args) => {
                let parts: Vec<String> = args.iter().map(ToString::to_string).collect();
                write!(f, "{}({})", func.name(), parts.join(", "))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Number(String),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    LParen,
    RParen,
    Comma,
    End,
}

struct Lexer {
    chars: Vec<char>,
    index: usize,
}

impl Lexer {
    fn new(input: &str) -> Self {
        Self {
            chars: input.chars().collect(),
            index: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.index).copied()
    }

    fn tokenize(mut self) -> Result<Vec<Token>, FmathError> {
        let mut tokens = Vec::new();
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() {
                self.index += 1;
                continue;
            }
            match ch {
                '+' => {
                    tokens.push(Token::Plus);
                    self.index += 1;
                }
                '-' => {
                    tokens.push(Token::Minus);
                    self.index += 1;
                }
                '*' => {
                    if self.chars.get(self.index + 1) == Some(&'*') {
                        tokens.push(Token::Caret);
                        self.index += 2;
                    } else {
                        tokens.push(Token::Star);
                        self.index += 1;
                    }
                }
                '/' => {
                    tokens.push(Token::Slash);
                    self.index += 1;
                }
                '^' => {
                    tokens.push(Token::Caret);
                    self.index += 1;
                }
                '(' => {
                    tokens.push(Token::LParen);
                    self.index += 1;
                }
                ')' => {
                    tokens.push(Token::RParen);
                    self.index += 1;
                }
                ',' => {
                    tokens.push(Token::Comma);
                    self.index += 1;
                }
                '0'..='9' => {
                    let start = self.index;
                    while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                        self.index += 1;
                    }
                    if self.peek() == Some('.') {
                        self.index += 1;
                        let frac_start = self.index;
                        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                            self.index += 1;
                        }
                        if self.index == frac_start {
                            return Err(FmathError::Parse(
                                "decimal point must be followed by digits".to_string(),
                            ));
                        }
                    }
                    tokens.push(Token::Number(
                        self.chars[start..self.index].iter().collect(),
                    ));
                }
                c if c.is_ascii_alphabetic() || c == '_' => {
                    let start = self.index;
                    while self
                        .peek()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '\'')
                    {
                        self.index += 1;
                    }
                    tokens.push(Token::Ident(self.chars[start..self.index].iter().collect()));
                }
                other => {
                    return Err(FmathError::Parse(format!(
                        "unexpected character `{other}` at position {}",
                        self.index
                    )));
                }
            }
        }
        tokens.push(Token::End);
        Ok(tokens)
    }
}

fn validate_token_structure(tokens: &[Token]) -> Result<(), FmathError> {
    const MAX_NESTING: usize = 256;
    let mut parenthesis_depth = 0usize;
    let mut operator_run = 0usize;
    for token in tokens {
        match token {
            Token::LParen => {
                parenthesis_depth += 1;
                operator_run = 0;
                if parenthesis_depth > MAX_NESTING {
                    return Err(FmathError::LimitExceeded(format!(
                        "expression parenthesis nesting exceeds {MAX_NESTING}"
                    )));
                }
            }
            Token::RParen => {
                parenthesis_depth = parenthesis_depth.saturating_sub(1);
                operator_run = 0;
            }
            Token::Minus | Token::Plus | Token::Caret => {
                operator_run += 1;
                if operator_run > MAX_NESTING {
                    return Err(FmathError::LimitExceeded(format!(
                        "expression operator nesting exceeds {MAX_NESTING}"
                    )));
                }
            }
            _ => operator_run = 0,
        }
    }
    Ok(())
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.index]
    }

    fn next(&mut self) -> Token {
        let token = self.tokens[self.index].clone();
        if self.index + 1 < self.tokens.len() {
            self.index += 1;
        }
        token
    }

    fn parse_addsub(&mut self) -> Result<Expr, FmathError> {
        let mut terms = vec![self.parse_muldiv()?];
        loop {
            match self.peek() {
                Token::Plus => {
                    self.next();
                    terms.push(self.parse_muldiv()?);
                }
                Token::Minus => {
                    self.next();
                    terms.push(Expr::Neg(Box::new(self.parse_muldiv()?)));
                }
                _ => break,
            }
        }
        if terms.len() == 1 {
            Ok(terms.remove(0))
        } else {
            Ok(Expr::Add(terms))
        }
    }

    fn parse_muldiv(&mut self) -> Result<Expr, FmathError> {
        let mut factors = vec![self.parse_unary()?];
        loop {
            match self.peek() {
                Token::Star => {
                    self.next();
                    factors.push(self.parse_unary()?);
                }
                Token::Slash => {
                    self.next();
                    let right = self.parse_unary()?;
                    let left = if factors.len() == 1 {
                        factors.remove(0)
                    } else {
                        Expr::Mul(std::mem::take(&mut factors))
                    };
                    return self.parse_muldiv_tail(Expr::Div(Box::new(left), Box::new(right)));
                }
                _ => break,
            }
        }
        if factors.len() == 1 {
            Ok(factors.remove(0))
        } else {
            Ok(Expr::Mul(factors))
        }
    }

    fn parse_muldiv_tail(&mut self, initial: Expr) -> Result<Expr, FmathError> {
        let mut factors = vec![initial];
        while matches!(self.peek(), Token::Star | Token::Slash) {
            if *self.peek() == Token::Star {
                self.next();
                factors.push(self.parse_unary()?);
            } else {
                self.next();
                let right = self.parse_unary()?;
                let left = if factors.len() == 1 {
                    factors.remove(0)
                } else {
                    Expr::Mul(std::mem::take(&mut factors))
                };
                factors.push(Expr::Div(Box::new(left), Box::new(right)));
            }
        }
        if factors.len() == 1 {
            Ok(factors.remove(0))
        } else {
            Ok(Expr::Mul(factors))
        }
    }

    fn parse_unary(&mut self) -> Result<Expr, FmathError> {
        match self.peek() {
            Token::Minus => {
                self.next();
                Ok(Expr::Neg(Box::new(self.parse_unary()?)))
            }
            Token::Plus => {
                self.next();
                self.parse_unary()
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> Result<Expr, FmathError> {
        let base = self.parse_primary()?;
        if *self.peek() == Token::Caret {
            self.next();
            let exponent = self.parse_unary()?;
            Ok(Expr::Pow(Box::new(base), Box::new(exponent)))
        } else {
            Ok(base)
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, FmathError> {
        match self.next() {
            Token::Number(text) => Ok(Expr::Num(Rational::parse(&text)?)),
            Token::Ident(name) => {
                if *self.peek() == Token::LParen {
                    self.next();
                    let mut args = Vec::new();
                    if *self.peek() == Token::RParen {
                        return Err(FmathError::Parse(format!(
                            "function `{name}` requires arguments"
                        )));
                    }
                    loop {
                        args.push(self.parse_addsub()?);
                        match self.peek() {
                            Token::Comma => {
                                self.next();
                            }
                            Token::RParen => {
                                self.next();
                                break;
                            }
                            _ => {
                                return Err(FmathError::Parse(format!(
                                    "expected `,` or `)` in call to `{name}`"
                                )));
                            }
                        }
                    }
                    let func = Func::from_name(&name)
                        .ok_or_else(|| FmathError::Parse(format!("unknown function `{name}`")))?;
                    if !func.arity_ok(args.len()) {
                        return Err(FmathError::Parse(format!(
                            "function `{name}` called with {} argument(s)",
                            args.len()
                        )));
                    }
                    Ok(Expr::Func(func, args))
                } else if name == "NaN" || name == "inf" {
                    Err(FmathError::Parse(format!("invalid variable name `{name}`")))
                } else {
                    Ok(Expr::Var(name))
                }
            }
            Token::LParen => {
                let inner = self.parse_addsub()?;
                if self.next() != Token::RParen {
                    return Err(FmathError::Parse("unclosed parenthesis".to_string()));
                }
                Ok(inner)
            }
            other => Err(FmathError::Parse(format!(
                "unexpected token `{other:?}` where a value was expected"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, Rational> {
        pairs
            .iter()
            .map(|(name, value)| {
                (
                    (*name).to_string(),
                    Rational::parse(value).expect("rational"),
                )
            })
            .collect()
    }

    #[test]
    fn precedence_and_associativity_are_standard() {
        let env = vars(&[("x", "3")]);
        assert_eq!(
            Expr::parse("2 + 3 * 4 ^ 2")
                .expect("parse")
                .eval_exact(&env)
                .expect("eval")
                .to_string(),
            "50"
        );
        assert_eq!(
            Expr::parse("-2^2")
                .expect("parse")
                .eval_exact(&env)
                .expect("eval")
                .to_string(),
            "-4"
        );
        assert_eq!(
            Expr::parse("2^3^2")
                .expect("parse")
                .eval_exact(&env)
                .expect("eval")
                .to_string(),
            "512"
        );
        assert_eq!(
            Expr::parse("x/2/3")
                .expect("parse")
                .eval_exact(&env)
                .expect("eval")
                .to_string(),
            "1/2"
        );
    }

    #[test]
    fn exact_rational_and_function_evaluation() {
        let env = vars(&[("x", "1/3")]);
        assert_eq!(
            Expr::parse("(x + 1/6) * 6")
                .expect("parse")
                .eval_exact(&env)
                .expect("eval")
                .to_string(),
            "3"
        );
        assert_eq!(
            Expr::parse("abs(x - 1) + floor(-7/2) + ceil(7/2)")
                .expect("parse")
                .eval_exact(&env)
                .expect("eval")
                .to_string(),
            "2/3"
        );
        assert!(matches!(
            Expr::parse("sin(x)").expect("parse").eval_exact(&env),
            Err(FmathError::UnsupportedExact(_))
        ));
        assert!(matches!(
            Expr::parse("1/(x-x)").expect("parse").eval_exact(&env),
            Err(FmathError::DivisionByZero)
        ));
    }

    #[test]
    fn numeric_evaluator_handles_transcendentals() {
        let env = BTreeMap::from([("x".to_string(), 0.0_f64)]);
        let value = Expr::parse("sin(x)^2 + cos(x)^2 + sqrt(4) + ln(exp(1))")
            .expect("parse")
            .eval_f64(&env)
            .expect("eval");
        assert!((value - 4.0).abs() < 1e-12, "value was {value}");
        assert!(Expr::parse("ln(0)").expect("parse").eval_f64(&env).is_err());
    }

    #[test]
    fn variables_and_limits_are_enforced() {
        let expr = Expr::parse("x + y * x").expect("parse");
        let names: Vec<String> = expr.variables().into_iter().collect();
        assert_eq!(names, ["x", "y"]);
        assert!(Expr::parse("unknown_fn(1)").is_err());
        assert!(Expr::parse("(1 + 2").is_err());
        let deep = format!("{}1{}", "(".repeat(300), ")".repeat(300));
        assert!(matches!(
            Expr::parse(&deep),
            Err(FmathError::LimitExceeded(_))
        ));
        let unary = format!("{}1", "-".repeat(300));
        assert!(matches!(
            Expr::parse(&unary),
            Err(FmathError::LimitExceeded(_))
        ));
    }
}
