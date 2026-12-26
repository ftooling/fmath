// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Exact rational interval arithmetic and rigorous expression bounds.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::FmathError;
use crate::expr::{Expr, Func};
use crate::rational::Rational;

/// Closed rational interval `[lo, hi]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interval {
    /// Lower bound.
    pub lo: Rational,
    /// Upper bound.
    pub hi: Rational,
}

impl Interval {
    /// Build a closed interval, rejecting `lo > hi`.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::Validation`] when `lo > hi`.
    pub fn new(lo: Rational, hi: Rational) -> Result<Self, FmathError> {
        if lo > hi {
            return Err(FmathError::Validation(format!(
                "interval lower bound {lo} exceeds upper bound {hi}"
            )));
        }
        Ok(Self { lo, hi })
    }

    /// Point interval `[value, value]`.
    #[must_use]
    pub fn point(value: Rational) -> Self {
        Self {
            lo: value.clone(),
            hi: value,
        }
    }

    /// Whether the interval contains `value`.
    #[must_use]
    pub fn contains(&self, value: &Rational) -> bool {
        self.lo <= *value && *value <= self.hi
    }

    /// Interval addition.
    ///
    /// # Errors
    ///
    /// Propagates rational arithmetic errors.
    pub fn add(&self, other: &Self) -> Result<Self, FmathError> {
        Ok(Self {
            lo: self.lo.add(&other.lo)?,
            hi: self.hi.add(&other.hi)?,
        })
    }

    /// Interval subtraction.
    ///
    /// # Errors
    ///
    /// Propagates rational arithmetic errors.
    pub fn sub(&self, other: &Self) -> Result<Self, FmathError> {
        Ok(Self {
            lo: self.lo.sub(&other.hi)?,
            hi: self.hi.sub(&other.lo)?,
        })
    }

    /// Additive inverse.
    #[must_use]
    pub fn neg(&self) -> Self {
        Self {
            lo: self.hi.neg(),
            hi: self.lo.neg(),
        }
    }

    /// Interval multiplication using all four endpoint products.
    ///
    /// # Errors
    ///
    /// Propagates rational arithmetic errors.
    pub fn mul(&self, other: &Self) -> Result<Self, FmathError> {
        let products = [
            self.lo.mul(&other.lo)?,
            self.lo.mul(&other.hi)?,
            self.hi.mul(&other.lo)?,
            self.hi.mul(&other.hi)?,
        ];
        let mut lo = products[0].clone();
        let mut hi = products[0].clone();
        for product in &products[1..] {
            if *product < lo {
                lo = product.clone();
            }
            if *product > hi {
                hi = product.clone();
            }
        }
        Ok(Self { lo, hi })
    }

    /// Interval division; the divisor must not contain zero.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::DivisionByZero`] when zero lies in `other`.
    pub fn div(&self, other: &Self) -> Result<Self, FmathError> {
        if other.lo <= Rational::zero() && Rational::zero() <= other.hi {
            return Err(FmathError::DivisionByZero);
        }
        let reciprocal = Self {
            lo: other.hi.reciprocal()?,
            hi: other.lo.reciprocal()?,
        };
        self.mul(&reciprocal)
    }

    /// Exact interval range for a non-negative integer exponent.
    ///
    /// Handles even exponents spanning zero tightly (`[0, max(lo^n, hi^n)]`)
    /// and odd exponents monotonically (`[lo^n, hi^n]`) instead of naive
    /// repeated multiplication, which loses sign correlation.
    ///
    /// # Errors
    ///
    /// Returns a validation error for excessive exponents or propagates
    /// arithmetic errors.
    pub fn pow_u32(&self, exponent: u32) -> Result<Self, FmathError> {
        if exponent > 64 {
            return Err(FmathError::LimitExceeded(format!(
                "interval exponent {exponent} exceeds 64"
            )));
        }
        if exponent == 0 {
            return Ok(Self::point(Rational::one()));
        }
        if exponent == 1 {
            return Ok(self.clone());
        }
        let lo_pow = rational_pow_u32(&self.lo, exponent)?;
        let hi_pow = rational_pow_u32(&self.hi, exponent)?;
        if exponent.is_multiple_of(2) {
            let zero = Rational::zero();
            if self.lo <= zero && self.hi >= zero {
                Ok(Self {
                    lo: zero,
                    hi: lo_pow.max(hi_pow),
                })
            } else {
                let (lo, hi) = if lo_pow <= hi_pow {
                    (lo_pow, hi_pow)
                } else {
                    (hi_pow, lo_pow)
                };
                Ok(Self { lo, hi })
            }
        } else {
            Ok(Self {
                lo: lo_pow,
                hi: hi_pow,
            })
        }
    }

    /// Exact range for `abs(self)`.
    ///
    /// # Errors
    ///
    /// Propagates rational arithmetic errors.
    pub fn abs(&self) -> Result<Self, FmathError> {
        if self.lo >= Rational::zero() {
            return Ok(self.clone());
        }
        if self.hi <= Rational::zero() {
            return Ok(self.neg());
        }
        Ok(Self {
            lo: Rational::zero(),
            hi: self.lo.neg().max(self.hi.clone()),
        })
    }

    fn render(&self) -> IntervalView {
        IntervalView {
            lo: self.lo.to_string(),
            hi: self.hi.to_string(),
        }
    }
}

/// Serializable interval view.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IntervalView {
    /// Lower bound as a rational string.
    pub lo: String,
    /// Upper bound as a rational string.
    pub hi: String,
}

/// Counterexample to a proposed bound.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BoundsCounterexample {
    /// Variable assignment as exact rational strings.
    pub assignment: BTreeMap<String, String>,
    /// Evaluated value rendered as text.
    pub value: String,
}

/// Result of a rigorous interval bounds check.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BoundsResult {
    /// Original expression.
    pub expression: String,
    /// `proven`, `refuted`, or `unknown`.
    pub status: String,
    /// Whether the interval certificate proved the bounds.
    pub proven: bool,
    /// Requested lower bound, if any.
    pub lower: Option<String>,
    /// Requested upper bound, if any.
    pub upper: Option<String>,
    /// Enclosure computed by interval arithmetic.
    pub interval: IntervalView,
    /// Counterexample when a deterministic sample violated a bound.
    pub counterexample: Option<BoundsCounterexample>,
    /// Additional context for `unknown`.
    pub note: Option<String>,
}

/// Evaluate an expression with exact rational interval arithmetic.
///
/// # Errors
///
/// Returns missing-variable, division-by-zero, unsupported-function or limit
/// errors.
pub fn eval_interval(
    expr: &Expr,
    env: &BTreeMap<String, Interval>,
) -> Result<Interval, FmathError> {
    match expr {
        Expr::Num(value) => Ok(Interval::point(value.clone())),
        Expr::Var(name) => env
            .get(name)
            .cloned()
            .ok_or_else(|| FmathError::MissingVariable(name.clone())),
        Expr::Neg(inner) => Ok(eval_interval(inner, env)?.neg()),
        Expr::Add(items) => {
            let mut total = Interval::point(Rational::zero());
            for item in items {
                total = total.add(&eval_interval(item, env)?)?;
            }
            Ok(total)
        }
        Expr::Mul(items) => {
            let mut total = Interval::point(Rational::one());
            for item in items {
                total = total.mul(&eval_interval(item, env)?)?;
            }
            Ok(total)
        }
        Expr::Div(left, right) => {
            let left = eval_interval(left, env)?;
            let right = eval_interval(right, env)?;
            left.div(&right)
        }
        Expr::Pow(base, exponent) => {
            let base_interval = eval_interval(base, env)?;
            let exp_expr = eval_interval(exponent, env)?;
            let exp_lo = exp_expr.lo.numerator().to_string().parse::<i64>().ok();
            let exp_hi = exp_expr.hi.numerator().to_string().parse::<i64>().ok();
            let (Some(exp_lo), Some(exp_hi)) = (exp_lo, exp_hi) else {
                return Err(FmathError::UnsupportedExact(
                    "interval power requires a constant non-negative integer exponent".to_string(),
                ));
            };
            if exp_lo != exp_hi
                || exp_lo < 0
                || !exp_expr.lo.is_integer()
                || !exp_expr.hi.is_integer()
            {
                return Err(FmathError::UnsupportedExact(
                    "interval power requires a constant non-negative integer exponent".to_string(),
                ));
            }
            let exponent = u32::try_from(exp_lo).map_err(|_| {
                FmathError::LimitExceeded("interval exponent is out of range".to_string())
            })?;
            base_interval.pow_u32(exponent)
        }
        Expr::Func(func, args) => {
            let intervals: Result<Vec<_>, _> =
                args.iter().map(|arg| eval_interval(arg, env)).collect();
            let intervals = intervals?;
            match func {
                Func::Abs => intervals[0].abs(),
                Func::Floor => Ok(Interval::new(
                    Rational::new(intervals[0].lo.floor()?, crate::bigint::BigInt::one())?,
                    Rational::new(intervals[0].hi.floor()?, crate::bigint::BigInt::one())?,
                )?),
                Func::Ceil => Ok(Interval::new(
                    Rational::new(intervals[0].lo.ceil()?, crate::bigint::BigInt::one())?,
                    Rational::new(intervals[0].hi.ceil()?, crate::bigint::BigInt::one())?,
                )?),
                Func::Min => {
                    let mut lo = intervals[0].lo.clone();
                    let mut hi = intervals[0].hi.clone();
                    for interval in &intervals[1..] {
                        if interval.lo < lo {
                            lo = interval.lo.clone();
                        }
                        if interval.hi < hi {
                            hi = interval.hi.clone();
                        }
                    }
                    Interval::new(lo, hi)
                }
                Func::Max => {
                    let mut lo = intervals[0].lo.clone();
                    let mut hi = intervals[0].hi.clone();
                    for interval in &intervals[1..] {
                        if interval.lo > lo {
                            lo = interval.lo.clone();
                        }
                        if interval.hi > hi {
                            hi = interval.hi.clone();
                        }
                    }
                    Interval::new(lo, hi)
                }
                other => Err(FmathError::UnsupportedExact(format!(
                    "interval arithmetic does not support `{}`; only rational operations, abs, floor, ceil, min and max are rigorous here",
                    other.name()
                ))),
            }
        }
    }
}

fn bound_samples(domain: &BTreeMap<String, Interval>) -> Vec<BTreeMap<String, Rational>> {
    let names: Vec<&String> = domain.keys().collect();
    if names.is_empty() {
        return vec![BTreeMap::new()];
    }
    let fractions = [
        Rational::zero(),
        Rational::parse("1/4").expect("static"),
        Rational::parse("1/2").expect("static"),
        Rational::parse("3/4").expect("static"),
        Rational::one(),
    ];
    let mut points = vec![BTreeMap::new()];
    for name in names {
        let interval = &domain[name];
        let width = interval.hi.sub(&interval.lo).expect("interval ordering");
        let mut next = Vec::new();
        for point in &points {
            for fraction in &fractions {
                let offset = width.mul(fraction).expect("static fraction");
                let value = interval.lo.add(&offset).expect("interval arithmetic");
                let mut extended = point.clone();
                extended.insert(name.clone(), value);
                next.push(extended);
            }
        }
        points = next.into_iter().take(625).collect();
    }
    points
}

/// Rigorously check `lower <= expr <= upper` over a rational box.
///
/// Interval arithmetic can prove the bounds for all points. When it cannot, a
/// deterministic sample inside the box can refute them. Agreement without an
/// interval certificate stays `unknown`.
///
/// # Errors
///
/// Returns parse, validation, missing-variable, division-by-zero or
/// unsupported-operation errors.
pub fn check_bounds(
    expression: &str,
    domain: &BTreeMap<String, Interval>,
    lower: Option<Rational>,
    upper: Option<Rational>,
) -> Result<BoundsResult, FmathError> {
    if lower.is_none() && upper.is_none() {
        return Err(FmathError::Validation(
            "at least one of lower or upper must be provided".to_string(),
        ));
    }
    if let (Some(lo), Some(hi)) = (&lower, &upper)
        && lo > hi
    {
        return Err(FmathError::Validation(format!(
            "lower bound {lo} exceeds upper bound {hi}"
        )));
    }
    let expr = Expr::parse(expression)?;
    let enclosure = eval_interval(&expr, domain)?;
    let lower_ok = lower.as_ref().is_none_or(|bound| bound <= &enclosure.lo);
    let upper_ok = upper.as_ref().is_none_or(|bound| &enclosure.hi <= bound);
    let base = BoundsResult {
        expression: expression.to_string(),
        status: String::new(),
        proven: false,
        lower: lower.as_ref().map(ToString::to_string),
        upper: upper.as_ref().map(ToString::to_string),
        interval: enclosure.render(),
        counterexample: None,
        note: None,
    };
    if lower_ok && upper_ok {
        return Ok(BoundsResult {
            status: "proven".to_string(),
            proven: true,
            ..base
        });
    }
    for point in bound_samples(domain) {
        let env: BTreeMap<String, f64> = point
            .iter()
            .map(|(name, value)| (name.clone(), value.to_f64()))
            .collect();
        let Ok(value) = expr.eval_f64(&env) else {
            continue;
        };
        let violated_lower = lower
            .as_ref()
            .is_some_and(|bound| value < bound.to_f64() - TOLERANCE * (1.0 + bound.to_f64().abs()));
        let violated_upper = upper
            .as_ref()
            .is_some_and(|bound| value > bound.to_f64() + TOLERANCE * (1.0 + bound.to_f64().abs()));
        if violated_lower || violated_upper {
            let assignment = point
                .iter()
                .map(|(name, value)| (name.clone(), value.to_string()))
                .collect();
            return Ok(BoundsResult {
                status: "refuted".to_string(),
                counterexample: Some(BoundsCounterexample {
                    assignment,
                    value: format!("{value:.12}"),
                }),
                note: Some(
                    "A deterministic sample inside the box violates the requested bound."
                        .to_string(),
                ),
                ..base
            });
        }
    }
    Ok(BoundsResult {
        status: "unknown".to_string(),
        note: Some(
            "Interval arithmetic could not prove the bound (over-approximation) and sampling inside the box found no violation."
                .to_string(),
        ),
        ..base
    })
}

const TOLERANCE: f64 = 1e-9;

fn rational_pow_u32(value: &Rational, exponent: u32) -> Result<Rational, FmathError> {
    let mut result = Rational::one();
    let mut base = value.clone();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn interval(lo: &str, hi: &str) -> Interval {
        Interval::new(
            Rational::parse(lo).expect("lo"),
            Rational::parse(hi).expect("hi"),
        )
        .expect("interval")
    }

    #[test]
    fn interval_arithmetic_is_sound() {
        let a = interval("-1", "2");
        let b = interval("3", "4");
        assert_eq!(a.add(&b).expect("add"), interval("2", "6"));
        assert_eq!(a.sub(&b).expect("sub"), interval("-5", "-1"));
        assert_eq!(a.mul(&b).expect("mul"), interval("-4", "8"));
        assert_eq!(a.abs().expect("abs"), interval("0", "2"));
        assert!(interval("-1", "1").div(&interval("0", "2")).is_err());
    }

    #[test]
    fn bounds_proof_and_refutation() {
        let domain = BTreeMap::from([("x".to_string(), interval("1", "2"))]);
        let proven = check_bounds(
            "x^2 + 1",
            &domain,
            Some(Rational::from_i64(2)),
            Some(Rational::from_i64(5)),
        )
        .expect("bounds");
        assert!(proven.proven);
        assert_eq!(proven.status, "proven");

        let refuted =
            check_bounds("x^2", &domain, Some(Rational::from_i64(2)), None).expect("bounds");
        assert_eq!(refuted.status, "refuted");
        let counterexample = refuted.counterexample.expect("counterexample");
        assert_eq!(
            counterexample.assignment.get("x").map(String::as_str),
            Some("1")
        );

        let unknown =
            check_bounds("x^2 - x", &domain, Some(Rational::from_i64(0)), None).expect("bounds");
        assert_eq!(unknown.status, "unknown");
    }

    #[test]
    fn pow_u32_handles_even_powers_spanning_zero_and_odd_powers() {
        let spanning = interval("-2", "3");
        assert_eq!(spanning.pow_u32(0).expect("pow0"), interval("1", "1"));
        assert_eq!(spanning.pow_u32(1).expect("pow1"), spanning);
        assert_eq!(spanning.pow_u32(2).expect("pow2"), interval("0", "9"));
        assert_eq!(spanning.pow_u32(3).expect("pow3"), interval("-8", "27"));
        assert_eq!(spanning.pow_u32(4).expect("pow4"), interval("0", "81"));

        let negative = interval("-3", "-1");
        assert_eq!(negative.pow_u32(2).expect("neg pow2"), interval("1", "9"));
        assert_eq!(
            negative.pow_u32(3).expect("neg pow3"),
            interval("-27", "-1")
        );

        let domain = BTreeMap::from([("x".to_string(), interval("-2", "3"))]);
        let proven =
            check_bounds("x^2", &domain, Some(Rational::from_i64(0)), None).expect("x^2 >= 0");
        assert!(proven.proven, "x^2 >= 0 on [-2, 3] must be proven");
        assert_eq!(proven.interval.lo, "0");
        assert_eq!(proven.interval.hi, "9");
    }
}
