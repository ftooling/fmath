// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Small arbitrary-precision signed integer used by the exact rational engine.
//!
//! Limbs are stored little-endian in base 10^9. The implementation is deliberately
//! dependency-free so exact arithmetic works without a CAS or Python runtime.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use crate::error::FmathError;

const BASE: u32 = 1_000_000_000;
const BASE_U64: u64 = 1_000_000_000;
const MAX_POW_EXP: u32 = 100_000;
const MAX_POW_DIGITS: usize = 100_000;

/// Arbitrary-precision signed integer.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct BigInt {
    sign: i8,
    limbs: Vec<u32>,
}

impl fmt::Debug for BigInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BigInt({self})")
    }
}

impl fmt::Display for BigInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.sign == 0 {
            return f.write_str("0");
        }
        if self.sign < 0 {
            f.write_str("-")?;
        }
        let mut iter = self.limbs.iter().rev();
        if let Some(top) = iter.next() {
            write!(f, "{top}")?;
        }
        for limb in iter {
            write!(f, "{limb:09}")?;
        }
        Ok(())
    }
}

impl BigInt {
    /// Zero.
    #[must_use]
    pub fn zero() -> Self {
        Self {
            sign: 0,
            limbs: Vec::new(),
        }
    }

    /// One.
    #[must_use]
    pub fn one() -> Self {
        Self::from_u64(1)
    }

    /// Construct from an unsigned 64-bit integer.
    #[must_use]
    pub fn from_u64(mut value: u64) -> Self {
        let mut limbs = Vec::new();
        while value > 0 {
            limbs.push((value % BASE_U64) as u32);
            value /= BASE_U64;
        }
        let sign = if limbs.is_empty() { 0 } else { 1 };
        Self { sign, limbs }
    }

    /// Construct from a signed 64-bit integer.
    #[must_use]
    pub fn from_i64(value: i64) -> Self {
        if value == 0 {
            return Self::zero();
        }
        let mut out = Self::from_u64(value.unsigned_abs());
        if value < 0 {
            out.sign = -1;
        }
        out
    }

    fn normalize(&mut self) {
        while self.limbs.last() == Some(&0) {
            self.limbs.pop();
        }
        if self.limbs.is_empty() {
            self.sign = 0;
        } else if self.sign == 0 {
            self.sign = 1;
        }
    }

    /// Parse a decimal integer with an optional leading sign.
    ///
    /// # Errors
    ///
    /// Returns a parse error for empty, non-decimal or sign-only input.
    pub fn parse(input: &str) -> Result<Self, FmathError> {
        input.parse()
    }

    /// Whether the value is zero.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.sign == 0
    }

    /// Whether the value is one.
    #[must_use]
    pub fn is_one(&self) -> bool {
        self.sign == 1 && self.limbs.len() == 1 && self.limbs[0] == 1
    }

    /// Whether the value is strictly negative.
    #[must_use]
    pub fn is_negative(&self) -> bool {
        self.sign < 0
    }

    /// Sign as `-1`, `0` or `1`.
    #[must_use]
    pub const fn signum(&self) -> i8 {
        self.sign
    }

    /// Absolute value.
    #[must_use]
    pub fn abs(&self) -> Self {
        let mut out = self.clone();
        if out.sign < 0 {
            out.sign = 1;
        }
        out
    }

    /// Additive inverse.
    #[must_use]
    pub fn neg(&self) -> Self {
        let mut out = self.clone();
        out.sign = -out.sign;
        if out.limbs.is_empty() {
            out.sign = 0;
        }
        out
    }

    fn cmp_abs(&self, other: &Self) -> Ordering {
        match self.limbs.len().cmp(&other.limbs.len()) {
            Ordering::Equal => {
                for (a, b) in self.limbs.iter().rev().zip(other.limbs.iter().rev()) {
                    match a.cmp(b) {
                        Ordering::Equal => {}
                        non_equal => return non_equal,
                    }
                }
                Ordering::Equal
            }
            non_equal => non_equal,
        }
    }

    fn add_abs(&self, other: &Self) -> Self {
        let len = self.limbs.len().max(other.limbs.len());
        let mut limbs = Vec::with_capacity(len + 1);
        let mut carry = 0u64;
        for index in 0..len {
            let a = u64::from(*self.limbs.get(index).unwrap_or(&0));
            let b = u64::from(*other.limbs.get(index).unwrap_or(&0));
            let sum = a + b + carry;
            limbs.push((sum % BASE_U64) as u32);
            carry = sum / BASE_U64;
        }
        if carry > 0 {
            limbs.push(carry as u32);
        }
        let mut out = Self { sign: 1, limbs };
        out.normalize();
        out
    }

    /// Absolute subtraction; caller guarantees `self.abs() >= other.abs()`.
    fn sub_abs(&self, other: &Self) -> Self {
        let mut limbs = Vec::with_capacity(self.limbs.len());
        let mut borrow = 0i64;
        for (index, limb) in self.limbs.iter().enumerate() {
            let a = i64::from(*limb);
            let b = i64::from(*other.limbs.get(index).unwrap_or(&0));
            let mut diff = a - b - borrow;
            if diff < 0 {
                diff += i64::from(BASE);
                borrow = 1;
            } else {
                borrow = 0;
            }
            limbs.push(diff as u32);
        }
        let mut out = Self { sign: 1, limbs };
        out.normalize();
        out
    }

    /// Add two integers.
    #[must_use]
    pub fn add(&self, other: &Self) -> Self {
        if self.sign == 0 {
            return other.clone();
        }
        if other.sign == 0 {
            return self.clone();
        }
        if self.sign == other.sign {
            let mut out = self.add_abs(other);
            out.sign = self.sign;
            return out;
        }
        match self.cmp_abs(other) {
            Ordering::Equal => Self::zero(),
            Ordering::Greater => {
                let mut out = self.sub_abs(other);
                out.sign = self.sign;
                out
            }
            Ordering::Less => {
                let mut out = other.sub_abs(self);
                out.sign = other.sign;
                out
            }
        }
    }

    /// Subtract two integers.
    #[must_use]
    pub fn sub(&self, other: &Self) -> Self {
        self.add(&other.neg())
    }

    fn mul_small_abs(&self, factor: u32) -> Self {
        if self.sign == 0 || factor == 0 {
            return Self::zero();
        }
        let mut limbs = Vec::with_capacity(self.limbs.len() + 1);
        let mut carry = 0u64;
        for limb in &self.limbs {
            let cur = u64::from(*limb) * u64::from(factor) + carry;
            limbs.push((cur % BASE_U64) as u32);
            carry = cur / BASE_U64;
        }
        if carry > 0 {
            limbs.push(carry as u32);
        }
        let mut out = Self { sign: 1, limbs };
        out.normalize();
        out
    }

    /// Multiply two integers.
    #[must_use]
    pub fn mul(&self, other: &Self) -> Self {
        if self.sign == 0 || other.sign == 0 {
            return Self::zero();
        }
        let mut acc = vec![0u64; self.limbs.len() + other.limbs.len()];
        for (i, a) in self.limbs.iter().enumerate() {
            let mut carry = 0u64;
            for (j, b) in other.limbs.iter().enumerate() {
                let cur = acc[i + j] + u64::from(*a) * u64::from(*b) + carry;
                acc[i + j] = cur % BASE_U64;
                carry = cur / BASE_U64;
            }
            let mut k = i + other.limbs.len();
            while carry > 0 {
                if k == acc.len() {
                    acc.push(0);
                }
                let cur = acc[k] + carry;
                acc[k] = cur % BASE_U64;
                carry = cur / BASE_U64;
                k += 1;
            }
        }
        let limbs: Vec<u32> = acc.into_iter().map(|value| value as u32).collect();
        let mut out = Self {
            sign: self.sign * other.sign,
            limbs,
        };
        out.normalize();
        out
    }

    fn mul_base_add(&self, limb: u32) -> Self {
        if self.sign == 0 && limb == 0 {
            return Self::zero();
        }
        let mut limbs = Vec::with_capacity(self.limbs.len() + 1);
        limbs.push(limb);
        limbs.extend_from_slice(&self.limbs);
        let mut out = Self {
            sign: if self.sign == 0 { 1 } else { self.sign },
            limbs,
        };
        out.normalize();
        out
    }

    fn div_rem_abs(&self, rhs: &Self) -> Result<(Self, Self), FmathError> {
        debug_assert!(rhs.sign > 0);
        if rhs.sign == 0 {
            return Err(FmathError::DivisionByZero);
        }
        if self.cmp_abs(rhs) == Ordering::Less {
            let rem = self.abs();
            return Ok((Self::zero(), rem));
        }
        let mut quotient = vec![0u32; self.limbs.len()];
        let mut remainder = Self::zero();
        for index in (0..self.limbs.len()).rev() {
            remainder = remainder.mul_base_add(self.limbs[index]);
            let mut low = 0u32;
            let mut high = BASE - 1;
            let mut best = 0u32;
            while low <= high {
                let mid = low + (high - low) / 2;
                let product = rhs.mul_small_abs(mid);
                match product.cmp_abs(&remainder) {
                    Ordering::Greater => {
                        if mid == 0 {
                            break;
                        }
                        high = mid - 1;
                    }
                    Ordering::Equal | Ordering::Less => {
                        best = mid;
                        if mid == BASE - 1 {
                            break;
                        }
                        low = mid + 1;
                    }
                }
            }
            quotient[index] = best;
            if best > 0 {
                let product = rhs.mul_small_abs(best);
                remainder = remainder.sub_abs(&product);
            }
        }
        let mut q = Self {
            sign: 1,
            limbs: quotient,
        };
        q.normalize();
        Ok((q, remainder))
    }

    /// Truncating division with remainder.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::DivisionByZero`] when `rhs` is zero.
    pub fn div_rem(&self, rhs: &Self) -> Result<(Self, Self), FmathError> {
        if rhs.sign == 0 {
            return Err(FmathError::DivisionByZero);
        }
        let (mut q, mut r) = self.abs().div_rem_abs(&rhs.abs())?;
        if q.sign != 0 {
            q.sign = self.sign * rhs.sign;
        }
        if r.sign != 0 {
            r.sign = self.sign;
        }
        Ok((q, r))
    }

    /// Approximate count of decimal digits, used to bound power results.
    fn decimal_digits(&self) -> usize {
        if self.limbs.is_empty() {
            return 1;
        }
        let top = *self.limbs.last().unwrap_or(&0);
        let top_digits = top.to_string().len();
        (self.limbs.len() - 1) * 9 + top_digits
    }

    /// Non-negative integer power with bounded exponent and result size.
    ///
    /// # Errors
    ///
    /// Returns a limit error when `exponent` exceeds 100,000 or the estimated
    /// result exceeds 100,000 decimal digits.
    pub fn pow_u32(&self, exponent: u32) -> Result<Self, FmathError> {
        if exponent > MAX_POW_EXP {
            return Err(FmathError::LimitExceeded(format!(
                "integer exponent {exponent} exceeds {MAX_POW_EXP}"
            )));
        }
        if exponent > 0 && !self.is_zero() && !self.is_one() {
            // Safe upper bound: a number with `d` decimal digits is below 10^d,
            // so its `e`-th power has at most `d * e` decimal digits.
            let upper_digits = self
                .decimal_digits()
                .saturating_mul(usize::try_from(exponent).unwrap_or(usize::MAX));
            if upper_digits > MAX_POW_DIGITS {
                return Err(FmathError::LimitExceeded(format!(
                    "power result could exceed {MAX_POW_DIGITS} decimal digits"
                )));
            }
        }
        let mut result = Self::one();
        let mut base = self.clone();
        let mut exp = exponent;
        while exp > 0 {
            if exp & 1 == 1 {
                result = result.mul(&base);
            }
            exp >>= 1;
            if exp > 0 {
                base = base.mul(&base);
            }
        }
        Ok(result)
    }

    /// Greatest common divisor of absolute values.
    ///
    /// # Errors
    ///
    /// Propagates internal division errors (unreachable for non-zero divisors).
    pub fn gcd(&self, other: &Self) -> Result<Self, FmathError> {
        let mut a = self.abs();
        let mut b = other.abs();
        while !b.is_zero() {
            let (_, r) = a.div_rem_abs(&b)?;
            a = b;
            b = r;
        }
        Ok(a)
    }

    /// Approximate floating-point value, useful for numerical spot checks.
    #[must_use]
    pub fn to_f64(&self) -> f64 {
        self.to_string().parse::<f64>().unwrap_or_else(|_| {
            if self.is_negative() {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            }
        })
    }
}

impl PartialOrd for BigInt {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for BigInt {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.sign != other.sign {
            return self.sign.cmp(&other.sign);
        }
        if self.sign == 0 {
            return Ordering::Equal;
        }
        let abs = self.cmp_abs(other);
        if self.sign < 0 { abs.reverse() } else { abs }
    }
}

impl FromStr for BigInt {
    type Err = FmathError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let text = input.trim();
        if text.is_empty() {
            return Err(FmathError::Parse("empty integer".to_string()));
        }
        let (sign, digits) = match text.as_bytes()[0] {
            b'-' => (-1i8, &text[1..]),
            b'+' => (1i8, &text[1..]),
            _ => (1i8, text),
        };
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(FmathError::Parse(format!("invalid integer `{input}`")));
        }
        let trimmed = digits.trim_start_matches('0');
        if trimmed.is_empty() {
            return Ok(Self::zero());
        }
        let bytes = trimmed.as_bytes();
        let mut limbs = Vec::with_capacity(bytes.len().div_ceil(9));
        let mut end = bytes.len();
        loop {
            let start = end.saturating_sub(9);
            let chunk = &trimmed[start..end];
            let value = chunk
                .parse::<u32>()
                .map_err(|_| FmathError::Parse(format!("invalid integer `{input}`")))?;
            limbs.push(value);
            if start == 0 {
                break;
            }
            end = start;
        }
        let mut out = Self { sign, limbs };
        out.normalize();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_large_values() {
        let value = BigInt::parse("123456789012345678901234567890").expect("parse");
        assert_eq!(value.to_string(), "123456789012345678901234567890");
        assert_eq!(BigInt::parse("-0000").expect("zero").signum(), 0);
        assert!(BigInt::parse("12x").is_err());
    }

    #[test]
    fn arithmetic_and_division_are_exact() {
        let a = BigInt::parse("1000000000000000000000000000001").expect("a");
        let b = BigInt::parse("999999999999999999999999999999").expect("b");
        let sum = a.add(&b);
        assert_eq!(sum.sub(&b), a);
        let product = a.mul(&b);
        let (q, r) = product.div_rem(&b).expect("div");
        assert_eq!(q, a);
        assert_eq!(r, BigInt::zero());
        let (q, r) = BigInt::from_i64(-7)
            .div_rem(&BigInt::from_i64(3))
            .expect("div");
        assert_eq!(q, BigInt::from_i64(-2));
        assert_eq!(r, BigInt::from_i64(-1));
    }

    #[test]
    fn gcd_and_powers_work() {
        let gcd = BigInt::from_i64(48)
            .gcd(&BigInt::from_i64(18))
            .expect("gcd");
        assert_eq!(gcd, BigInt::from_i64(6));
        let pow = BigInt::from_i64(2).pow_u32(100).expect("pow");
        assert_eq!(pow.to_string(), "1267650600228229401496703205376");
        assert!(BigInt::from_i64(2).pow_u32(1_000_000).is_err());
        assert!(BigInt::from_i64(10).pow_u32(100_000).is_err());
    }

    #[test]
    fn ordering_handles_signs_and_magnitudes() {
        let mut values = [
            BigInt::from_i64(10),
            BigInt::from_i64(-3),
            BigInt::zero(),
            BigInt::from_i64(2),
            BigInt::from_i64(-100),
        ];
        values.sort();
        let rendered: Vec<String> = values.iter().map(ToString::to_string).collect();
        assert_eq!(rendered, ["-100", "-3", "0", "2", "10"]);
    }
}
