// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Exact normalized rational numbers built on [`BigInt`].

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use crate::bigint::BigInt;
use crate::error::FmathError;

const MAX_DECIMAL_PLACES: usize = 200;
const MAX_POW_EXPONENT: u64 = 100_000;

/// Exact rational number with a positive denominator and `gcd(|num|, den) = 1`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Rational {
    num: BigInt,
    den: BigInt,
}

impl fmt::Debug for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rational({self})")
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den.is_one() {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

impl Rational {
    /// Zero.
    #[must_use]
    pub fn zero() -> Self {
        Self {
            num: BigInt::zero(),
            den: BigInt::one(),
        }
    }

    /// One.
    #[must_use]
    pub fn one() -> Self {
        Self {
            num: BigInt::one(),
            den: BigInt::one(),
        }
    }

    /// Build a normalized rational.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::DivisionByZero`] when `den` is zero.
    pub fn new(mut num: BigInt, mut den: BigInt) -> Result<Self, FmathError> {
        if den.is_zero() {
            return Err(FmathError::DivisionByZero);
        }
        if num.is_zero() {
            return Ok(Self::zero());
        }
        if den.is_negative() {
            num = num.neg();
            den = den.neg();
        }
        let gcd = num.abs().gcd(&den)?;
        if !gcd.is_one() {
            let (reduced_num, rem) = num.div_rem(&gcd)?;
            let (reduced_den, rem_den) = den.div_rem(&gcd)?;
            debug_assert!(rem.is_zero() && rem_den.is_zero());
            num = reduced_num;
            den = reduced_den;
        }
        Ok(Self { num, den })
    }

    /// Construct from a signed 64-bit integer.
    #[must_use]
    pub fn from_i64(value: i64) -> Self {
        Self {
            num: BigInt::from_i64(value),
            den: BigInt::one(),
        }
    }

    /// Parse an integer, decimal (`-12.5`) or fraction (`-25/2`).
    ///
    /// # Errors
    ///
    /// Returns a parse error for malformed text or a zero denominator.
    pub fn parse(input: &str) -> Result<Self, FmathError> {
        input.parse()
    }

    /// Numerator in lowest terms.
    #[must_use]
    pub fn numerator(&self) -> &BigInt {
        &self.num
    }

    /// Positive denominator in lowest terms.
    #[must_use]
    pub fn denominator(&self) -> &BigInt {
        &self.den
    }

    /// Whether the value is zero.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.num.is_zero()
    }

    /// Whether the value is negative.
    #[must_use]
    pub fn is_negative(&self) -> bool {
        self.num.is_negative()
    }

    /// Whether the value is an integer.
    #[must_use]
    pub fn is_integer(&self) -> bool {
        self.den.is_one()
    }

    /// Sign as `-1`, `0` or `1`.
    #[must_use]
    pub fn signum(&self) -> i8 {
        self.num.signum()
    }

    /// Additive inverse.
    #[must_use]
    pub fn neg(&self) -> Self {
        Self {
            num: self.num.neg(),
            den: self.den.clone(),
        }
    }

    /// Absolute value.
    #[must_use]
    pub fn abs(&self) -> Self {
        Self {
            num: self.num.abs(),
            den: self.den.clone(),
        }
    }

    fn combine(a: &Self, b: &Self, op: fn(&BigInt, &BigInt) -> BigInt) -> Result<Self, FmathError> {
        let left = op(&a.num, &b.den);
        let right = op(&b.num, &a.den);
        let num = left.add(&right);
        let den = a.den.mul(&b.den);
        Self::new(num, den)
    }

    /// Exact sum.
    ///
    /// # Errors
    ///
    /// Propagates normalization failure (only possible on zero denominator).
    pub fn add(&self, other: &Self) -> Result<Self, FmathError> {
        Self::combine(self, other, |x, y| x.mul(y))
    }

    /// Exact difference.
    ///
    /// # Errors
    ///
    /// Propagates normalization failure.
    pub fn sub(&self, other: &Self) -> Result<Self, FmathError> {
        let left = self.num.mul(&other.den);
        let right = other.num.mul(&self.den);
        let num = left.sub(&right);
        let den = self.den.mul(&other.den);
        Self::new(num, den)
    }

    /// Exact product.
    ///
    /// # Errors
    ///
    /// Propagates normalization failure.
    pub fn mul(&self, other: &Self) -> Result<Self, FmathError> {
        let num = self.num.mul(&other.num);
        let den = self.den.mul(&other.den);
        Self::new(num, den)
    }

    /// Exact quotient.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::DivisionByZero`] when `other` is zero.
    pub fn div(&self, other: &Self) -> Result<Self, FmathError> {
        if other.is_zero() {
            return Err(FmathError::DivisionByZero);
        }
        let num = self.num.mul(&other.den);
        let den = self.den.mul(&other.num);
        Self::new(num, den)
    }

    /// Multiplicative inverse.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::DivisionByZero`] when the value is zero.
    pub fn reciprocal(&self) -> Result<Self, FmathError> {
        Self::new(self.den.clone(), self.num.clone())
    }

    /// Integer power, including negative exponents for non-zero bases.
    ///
    /// # Errors
    ///
    /// Returns a division-by-zero error for `0` to a negative power and a limit
    /// error when the magnitude of the exponent exceeds 100,000.
    pub fn pow_i64(&self, exponent: i64) -> Result<Self, FmathError> {
        if exponent == 0 {
            return Ok(Self::one());
        }
        let magnitude = exponent.unsigned_abs();
        if magnitude > MAX_POW_EXPONENT {
            return Err(FmathError::LimitExceeded(format!(
                "exponent {exponent} exceeds {MAX_POW_EXPONENT}"
            )));
        }
        if exponent < 0 && self.is_zero() {
            return Err(FmathError::DivisionByZero);
        }
        let exp = u32::try_from(magnitude)
            .map_err(|_| FmathError::LimitExceeded("exponent out of range".to_string()))?;
        let num = self.num.pow_u32(exp)?;
        let den = self.den.pow_u32(exp)?;
        let positive = Self::new(num, den)?;
        if exponent < 0 {
            positive.reciprocal()
        } else {
            Ok(positive)
        }
    }

    /// Greatest integer less than or equal to this value.
    ///
    /// # Errors
    ///
    /// Propagates integer division errors.
    pub fn floor(&self) -> Result<BigInt, FmathError> {
        let (quotient, remainder) = self.num.div_rem(&self.den)?;
        if !remainder.is_zero() && remainder.is_negative() {
            Ok(quotient.sub(&BigInt::one()))
        } else {
            Ok(quotient)
        }
    }

    /// Smallest integer greater than or equal to this value.
    ///
    /// # Errors
    ///
    /// Propagates integer division errors.
    pub fn ceil(&self) -> Result<BigInt, FmathError> {
        let (quotient, remainder) = self.num.div_rem(&self.den)?;
        if !remainder.is_zero() && !remainder.is_negative() {
            Ok(quotient.add(&BigInt::one()))
        } else {
            Ok(quotient)
        }
    }

    /// Approximate floating-point value for numeric spot checks.
    #[must_use]
    pub fn to_f64(&self) -> f64 {
        self.num.to_f64() / self.den.to_f64()
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> Ordering {
        let left = self.num.mul(&other.den);
        let right = other.num.mul(&self.den);
        left.cmp(&right)
    }
}

impl FromStr for Rational {
    type Err = FmathError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let text = input.trim();
        if text.is_empty() {
            return Err(FmathError::Parse("empty rational".to_string()));
        }
        if let Some((num_text, den_text)) = text.split_once('/') {
            if den_text.contains('/') {
                return Err(FmathError::Parse(format!("invalid rational `{input}`")));
            }
            let num = BigInt::parse(num_text)?;
            let den = BigInt::parse(den_text)?;
            return Self::new(num, den);
        }
        if !text.contains('.') {
            return Ok(Self {
                num: BigInt::parse(text)?,
                den: BigInt::one(),
            });
        }
        let (negative, unsigned) = match text.as_bytes()[0] {
            b'-' => (true, &text[1..]),
            b'+' => (false, &text[1..]),
            _ => (false, text),
        };
        let Some((integer_part, fractional_part)) = unsigned.split_once('.') else {
            return Err(FmathError::Parse(format!("invalid rational `{input}`")));
        };
        if fractional_part.contains('.') || fractional_part.is_empty() {
            return Err(FmathError::Parse(format!("invalid rational `{input}`")));
        }
        if fractional_part.len() > MAX_DECIMAL_PLACES {
            return Err(FmathError::LimitExceeded(format!(
                "decimal places exceed {MAX_DECIMAL_PLACES}"
            )));
        }
        let integer_digits = if integer_part.is_empty() {
            "0"
        } else {
            integer_part
        };
        let combined = format!("{integer_digits}{fractional_part}");
        let mut num = BigInt::parse(&combined)?;
        if negative {
            num = num.neg();
        }
        let scale = BigInt::from_u64(10)
            .pow_u32(u32::try_from(fractional_part.len()).unwrap_or(u32::MAX))?;
        Self::new(num, scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_and_fraction_parsing_normalize() {
        assert_eq!(
            Rational::parse("-0.125").expect("parse").to_string(),
            "-1/8"
        );
        assert_eq!(Rational::parse("6/8").expect("parse").to_string(), "3/4");
        assert_eq!(Rational::parse("12.50").expect("parse").to_string(), "25/2");
        assert!(Rational::parse("1/0").is_err());
        assert!(Rational::parse("1.2.3").is_err());
    }

    #[test]
    fn exact_arithmetic_never_rounds() {
        let a = Rational::parse("1/3").expect("a");
        let b = Rational::parse("1/6").expect("b");
        assert_eq!(a.add(&b).expect("add").to_string(), "1/2");
        assert_eq!(a.sub(&b).expect("sub").to_string(), "1/6");
        assert_eq!(a.mul(&b).expect("mul").to_string(), "1/18");
        assert_eq!(a.div(&b).expect("div").to_string(), "2");
        let third = Rational::parse("1/3").expect("third");
        let cubed = third.pow_i64(3).expect("pow");
        assert_eq!(cubed.to_string(), "1/27");
        assert_eq!(
            Rational::parse("2")
                .expect("2")
                .pow_i64(-3)
                .expect("pow")
                .to_string(),
            "1/8"
        );
        assert!(Rational::zero().pow_i64(-1).is_err());
    }

    #[test]
    fn floor_and_ceil_round_correctly() {
        assert_eq!(
            Rational::parse("7/2")
                .expect("r")
                .floor()
                .expect("floor")
                .to_string(),
            "3"
        );
        assert_eq!(
            Rational::parse("7/2")
                .expect("r")
                .ceil()
                .expect("ceil")
                .to_string(),
            "4"
        );
        assert_eq!(
            Rational::parse("-7/2")
                .expect("r")
                .floor()
                .expect("floor")
                .to_string(),
            "-4"
        );
        assert_eq!(
            Rational::parse("-7/2")
                .expect("r")
                .ceil()
                .expect("ceil")
                .to_string(),
            "-3"
        );
        assert_eq!(
            Rational::parse("-4")
                .expect("r")
                .floor()
                .expect("floor")
                .to_string(),
            "-4"
        );
    }

    #[test]
    fn ordering_is_cross_multiplication_exact() {
        let a = Rational::parse("1/3").expect("a");
        let b = Rational::parse("0.333333333333333333").expect("b");
        assert!(b < a);
        let mut values = [
            Rational::from_i64(2),
            Rational::parse("-1/2").expect("v"),
            Rational::zero(),
            Rational::parse("1/3").expect("v"),
        ];
        values.sort();
        let rendered: Vec<String> = values.iter().map(ToString::to_string).collect();
        assert_eq!(rendered, ["-1/2", "0", "1/3", "2"]);
    }
}
