// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Multivariate polynomials over exact rationals and rational-function conversion.
//!
//! Equivalence of two rational expressions `lhs` and `rhs` is decided by checking
//! whether `lhs.num * rhs.den - rhs.num * lhs.den` is the zero polynomial. This
//! proves every polynomial/rational identity over the rationals without sampling.

use std::collections::BTreeMap;
use std::fmt;

use crate::error::FmathError;
use crate::expr::Expr;
use crate::rational::Rational;

const MAX_SYMBOLIC_POWER: u32 = 64;
const MAX_POLY_TERMS: usize = 50_000;

/// Monomial exponent vector keyed by variable name.
pub type Monomial = BTreeMap<String, u32>;

/// Sparse multivariate polynomial with exact rational coefficients.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Poly {
    terms: BTreeMap<Monomial, Rational>,
}

impl Poly {
    /// Zero polynomial.
    #[must_use]
    pub fn zero() -> Self {
        Self::default()
    }

    /// Constant polynomial.
    #[must_use]
    pub fn constant(value: Rational) -> Self {
        let mut terms = BTreeMap::new();
        if !value.is_zero() {
            terms.insert(BTreeMap::new(), value);
        }
        Self { terms }
    }

    /// One.
    #[must_use]
    pub fn one() -> Self {
        Self::constant(Rational::one())
    }

    /// Single variable polynomial `name`.
    #[must_use]
    pub fn var(name: &str) -> Self {
        let mut monomial = BTreeMap::new();
        monomial.insert(name.to_string(), 1);
        let mut terms = BTreeMap::new();
        terms.insert(monomial, Rational::one());
        Self { terms }
    }

    /// Whether the polynomial is identically zero.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.terms.is_empty()
    }

    /// Additive inverse.
    #[must_use]
    pub fn neg(&self) -> Self {
        Self {
            terms: self
                .terms
                .iter()
                .map(|(monomial, coefficient)| (monomial.clone(), coefficient.neg()))
                .collect(),
        }
    }

    fn insert_term(&mut self, monomial: Monomial, coefficient: Rational) -> Result<(), FmathError> {
        if coefficient.is_zero() {
            return Ok(());
        }
        if !self.terms.contains_key(&monomial) && self.terms.len() >= MAX_POLY_TERMS {
            return Err(FmathError::LimitExceeded(format!(
                "polynomial exceeds {MAX_POLY_TERMS} terms"
            )));
        }
        let entry = self.terms.entry(monomial);
        match entry {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(coefficient);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                let sum = slot.get().add(&coefficient)?;
                if sum.is_zero() {
                    slot.remove();
                } else {
                    slot.insert(sum);
                }
            }
        }
        Ok(())
    }

    /// Polynomial sum.
    ///
    /// # Errors
    ///
    /// Propagates exact-rational normalization failures.
    pub fn add(&self, other: &Self) -> Result<Self, FmathError> {
        let mut out = self.clone();
        for (monomial, coefficient) in &other.terms {
            out.insert_term(monomial.clone(), coefficient.clone())?;
        }
        Ok(out)
    }

    /// Polynomial difference.
    ///
    /// # Errors
    ///
    /// Propagates exact-rational normalization failures.
    pub fn sub(&self, other: &Self) -> Result<Self, FmathError> {
        self.add(&other.neg())
    }

    /// Polynomial product.
    ///
    /// # Errors
    ///
    /// Propagates exact-rational normalization failures.
    pub fn mul(&self, other: &Self) -> Result<Self, FmathError> {
        let mut out = Self::zero();
        for (left_mono, left_coeff) in &self.terms {
            for (right_mono, right_coeff) in &other.terms {
                let mut monomial = left_mono.clone();
                for (name, power) in right_mono {
                    *monomial.entry(name.clone()).or_insert(0) += power;
                }
                let coefficient = left_coeff.mul(right_coeff)?;
                out.insert_term(monomial, coefficient)?;
            }
        }
        Ok(out)
    }

    /// Polynomial power with a bounded exponent.
    ///
    /// # Errors
    ///
    /// Returns a limit error above 64 or propagates arithmetic errors.
    pub fn pow_u32(&self, exponent: u32) -> Result<Self, FmathError> {
        if exponent > MAX_SYMBOLIC_POWER {
            return Err(FmathError::LimitExceeded(format!(
                "symbolic exponent {exponent} exceeds {MAX_SYMBOLIC_POWER}"
            )));
        }
        let mut result = Self::one();
        let mut base = self.clone();
        let mut exp = exponent;
        while exp > 0 {
            if exp & 1 == 1 {
                result = result.mul(&base)?;
            }
            exp >>= 1;
            if exp > 0 {
                base = base.mul(&base)?;
            }
        }
        Ok(result)
    }

    /// Pretty-print for diagnostics.
    #[must_use]
    pub fn render(&self) -> String {
        if self.terms.is_empty() {
            return "0".to_string();
        }
        let mut parts = Vec::new();
        for (monomial, coefficient) in &self.terms {
            let mut part = coefficient.to_string();
            for (name, power) in monomial {
                if *power == 1 {
                    part.push('*');
                    part.push_str(name);
                } else {
                    part.push('*');
                    part.push_str(name);
                    part.push('^');
                    part.push_str(&power.to_string());
                }
            }
            parts.push(part);
        }
        parts.join(" + ")
    }
}

impl fmt::Display for Poly {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

/// Rational function `num / den` in polynomial form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RationalFunction {
    /// Numerator polynomial.
    pub num: Poly,
    /// Denominator polynomial; non-zero for valid expressions.
    pub den: Poly,
}

impl RationalFunction {
    /// Convert an expression using only `+`, `-`, `*`, `/` and integer powers
    /// into a rational function.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::UnsupportedExact`] for transcendental functions or
    /// non-integer powers, [`FmathError::DivisionByZero`] for a zero divisor and
    /// [`FmathError::LimitExceeded`] for oversized powers.
    pub fn from_expr(expr: &Expr) -> Result<Self, FmathError> {
        match expr {
            Expr::Num(value) => Ok(Self {
                num: Poly::constant(value.clone()),
                den: Poly::one(),
            }),
            Expr::Var(name) => Ok(Self {
                num: Poly::var(name),
                den: Poly::one(),
            }),
            Expr::Neg(inner) => {
                let inner = Self::from_expr(inner)?;
                Ok(Self {
                    num: inner.num.neg(),
                    den: inner.den,
                })
            }
            Expr::Add(items) => {
                let mut total = Self {
                    num: Poly::zero(),
                    den: Poly::one(),
                };
                for item in items {
                    let next = Self::from_expr(item)?;
                    let left = total.num.mul(&next.den)?;
                    let right = next.num.mul(&total.den)?;
                    let num = left.add(&right)?;
                    let den = total.den.mul(&next.den)?;
                    total = Self { num, den };
                }
                Ok(total)
            }
            Expr::Mul(items) => {
                let mut total = Self {
                    num: Poly::one(),
                    den: Poly::one(),
                };
                for item in items {
                    let next = Self::from_expr(item)?;
                    total = Self {
                        num: total.num.mul(&next.num)?,
                        den: total.den.mul(&next.den)?,
                    };
                }
                Ok(total)
            }
            Expr::Div(left, right) => {
                let left = Self::from_expr(left)?;
                let right = Self::from_expr(right)?;
                if right.num.is_zero() {
                    return Err(FmathError::DivisionByZero);
                }
                Ok(Self {
                    num: left.num.mul(&right.den)?,
                    den: left.den.mul(&right.num)?,
                })
            }
            Expr::Pow(base, exponent) => {
                let base = Self::from_expr(base)?;
                let Expr::Num(value) = exponent.as_ref() else {
                    return Err(FmathError::UnsupportedExact(
                        "symbolic normalization requires a constant integer exponent".to_string(),
                    ));
                };
                if !value.is_integer() {
                    return Err(FmathError::UnsupportedExact(format!(
                        "non-integer exponent {value} is not a rational function"
                    )));
                }
                let exp = value.numerator().to_string().parse::<i64>().map_err(|_| {
                    FmathError::LimitExceeded(format!("exponent {value} is too large"))
                })?;
                let magnitude = exp.unsigned_abs();
                if magnitude > u64::from(MAX_SYMBOLIC_POWER) {
                    return Err(FmathError::LimitExceeded(format!(
                        "symbolic exponent {exp} exceeds {MAX_SYMBOLIC_POWER}"
                    )));
                }
                let exp = u32::try_from(magnitude).unwrap_or(MAX_SYMBOLIC_POWER);
                if exp == 0 {
                    return Ok(Self {
                        num: Poly::one(),
                        den: Poly::one(),
                    });
                }
                let num = base.num.pow_u32(exp)?;
                let den = base.den.pow_u32(exp)?;
                if value.is_negative() {
                    if num.is_zero() {
                        return Err(FmathError::DivisionByZero);
                    }
                    Ok(Self { num: den, den: num })
                } else {
                    Ok(Self { num, den })
                }
            }
            Expr::Func(func, _) => Err(FmathError::UnsupportedExact(format!(
                "symbolic normalization does not support `{}`",
                func.name()
            ))),
        }
    }

    /// Decide rational-function equality by cross-multiplication.
    ///
    /// # Errors
    ///
    /// Returns arithmetic errors from exact polynomial expansion.
    pub fn equivalent_to(&self, other: &Self) -> Result<bool, FmathError> {
        let left = self.num.mul(&other.den)?;
        let right = other.num.mul(&self.den)?;
        Ok(left.sub(&right)?.is_zero())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rf(expr: &str) -> RationalFunction {
        RationalFunction::from_expr(&Expr::parse(expr).expect("parse")).expect("convert")
    }

    #[test]
    fn polynomial_identities_are_proven_exactly() {
        assert!(
            rf("(x + 1)^2")
                .equivalent_to(&rf("x^2 + 2*x + 1"))
                .expect("equiv")
        );
        assert!(
            rf("x^3 - 1")
                .equivalent_to(&rf("(x - 1)*(x^2 + x + 1)"))
                .expect("equiv")
        );
        assert!(
            !rf("x^2 - 1")
                .equivalent_to(&rf("(x - 1)^2"))
                .expect("equiv")
        );
        assert!(
            rf("(x^2 - 1)/(x - 1)")
                .equivalent_to(&rf("x + 1"))
                .expect("equiv")
        );
        assert!(
            rf("y*x + 2*y")
                .equivalent_to(&rf("y*(x + 2)"))
                .expect("equiv")
        );
    }

    #[test]
    fn unsupported_or_invalid_functions_are_rejected() {
        let parsed = Expr::parse("sin(x) + 1").expect("parse");
        assert!(matches!(
            RationalFunction::from_expr(&parsed),
            Err(FmathError::UnsupportedExact(_))
        ));
        let parsed = Expr::parse("x^(1/2)").expect("parse");
        assert!(matches!(
            RationalFunction::from_expr(&parsed),
            Err(FmathError::UnsupportedExact(_))
        ));
        let parsed = Expr::parse("1/(x - x)").expect("parse");
        assert!(matches!(
            RationalFunction::from_expr(&parsed),
            Err(FmathError::DivisionByZero)
        ));
    }
}
