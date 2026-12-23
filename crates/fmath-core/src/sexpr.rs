// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Minimal S-expression parser/renderer for SMT-LIB2 commands and Z3 models.

use crate::error::FmathError;

/// S-expression node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SExpr {
    /// Bare symbol or numeric literal.
    Atom(String),
    /// Double-quoted SMT-LIB string literal (unescaped contents stored).
    Str(String),
    /// Parenthesized list.
    List(Vec<Self>),
}

impl SExpr {
    /// Interpret a list's first element as an atom.
    #[must_use]
    pub fn head(&self) -> Option<&str> {
        match self {
            Self::List(items) => match items.first() {
                Some(Self::Atom(atom)) => Some(atom),
                _ => None,
            },
            _ => None,
        }
    }

    /// Render back to SMT-LIB syntax.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        self.render_into(&mut out);
        out
    }

    fn render_into(&self, out: &mut String) {
        match self {
            Self::Atom(atom) => out.push_str(atom),
            Self::Str(text) => {
                out.push('"');
                out.push_str(&text.replace('"', "\"\""));
                out.push('"');
            }
            Self::List(items) => {
                out.push('(');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(' ');
                    }
                    item.render_into(out);
                }
                out.push(')');
            }
        }
    }
}

/// Parse zero or more top-level S-expressions.
///
/// # Errors
///
/// Returns [`FmathError::Parse`] for unbalanced parentheses, broken strings or
/// unterminated quoted symbols.
pub fn parse_all(input: &str) -> Result<Vec<SExpr>, FmathError> {
    let chars: Vec<char> = input.chars().collect();
    let mut index = 0usize;
    let mut top = Vec::new();
    let mut stack: Vec<Vec<SExpr>> = Vec::new();
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        if ch == ';' {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        match ch {
            '(' => {
                stack.push(Vec::new());
                index += 1;
            }
            ')' => {
                let Some(items) = stack.pop() else {
                    return Err(FmathError::Parse("unexpected `)`".to_string()));
                };
                let node = SExpr::List(items);
                if let Some(parent) = stack.last_mut() {
                    parent.push(node);
                } else {
                    top.push(node);
                }
                index += 1;
            }
            '"' => {
                index += 1;
                let mut text = String::new();
                let mut closed = false;
                while index < chars.len() {
                    if chars[index] == '"' {
                        if chars.get(index + 1) == Some(&'"') {
                            text.push('"');
                            index += 2;
                            continue;
                        }
                        index += 1;
                        closed = true;
                        break;
                    }
                    text.push(chars[index]);
                    index += 1;
                }
                if !closed {
                    return Err(FmathError::Parse("unterminated string literal".to_string()));
                }
                let node = SExpr::Str(text);
                if let Some(parent) = stack.last_mut() {
                    parent.push(node);
                } else {
                    top.push(node);
                }
            }
            '|' => {
                index += 1;
                let mut text = String::from("|");
                let mut closed = false;
                while index < chars.len() {
                    let current = chars[index];
                    text.push(current);
                    index += 1;
                    if current == '|' {
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return Err(FmathError::Parse("unterminated quoted symbol".to_string()));
                }
                let node = SExpr::Atom(text);
                if let Some(parent) = stack.last_mut() {
                    parent.push(node);
                } else {
                    top.push(node);
                }
            }
            _ => {
                let start = index;
                while index < chars.len()
                    && !chars[index].is_whitespace()
                    && !matches!(chars[index], '(' | ')' | ';' | '"')
                {
                    index += 1;
                }
                let atom: String = chars[start..index].iter().collect();
                let node = SExpr::Atom(atom);
                if let Some(parent) = stack.last_mut() {
                    parent.push(node);
                } else {
                    top.push(node);
                }
            }
        }
    }
    if let Some(open) = stack.last() {
        let _ = open;
        return Err(FmathError::Parse(
            "unbalanced S-expression: missing `)`".to_string(),
        ));
    }
    Ok(top)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commands_models_and_quoted_strings() {
        let forms = parse_all(
            "; comment\n(declare-fun x () Int)\n(assert (= x (- 5)))\n(check-sat)\n(model (define-fun x () Int (- 5)))\n",
        )
        .expect("parse");
        assert_eq!(forms.len(), 4);
        assert_eq!(forms[0].head(), Some("declare-fun"));
        assert_eq!(forms[1].render(), "(assert (= x (- 5)))");
        assert_eq!(
            forms[2],
            SExpr::List(vec![SExpr::Atom("check-sat".to_string())])
        );

        let quoted = parse_all("(echo \"a \"\"quoted\"\" word\")").expect("parse");
        assert_eq!(quoted[0].render(), "(echo \"a \"\"quoted\"\" word\")");
        assert!(parse_all("(assert (= x 1)").is_err());
    }
}
