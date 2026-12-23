// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Exact rational descriptive statistics and bound checks.

use serde::{Deserialize, Serialize};

use crate::error::FmathError;
use crate::rational::Rational;

/// Exact summary statistics for a non-empty finite sample.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatsSummary {
    /// Number of observations.
    pub count: usize,
    /// Exact sum.
    pub sum: String,
    /// Exact arithmetic mean.
    pub mean: String,
    /// Exact minimum.
    pub min: String,
    /// Exact maximum.
    pub max: String,
    /// Exact median (average of the middle pair for even counts).
    pub median: String,
    /// Exact population variance (denominator `n`).
    pub variance_population: String,
    /// Exact sample variance (denominator `n - 1`), when `n > 1`.
    pub variance_sample: Option<String>,
    /// Finite floating-point mean approximation.
    pub mean_approx: Option<f64>,
}

/// Result of checking every value against optional bounds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsBoundsResult {
    /// Whether every observation is inside the requested bounds.
    pub within_bounds: bool,
    /// Zero-based indices of violating observations.
    pub violations: Vec<usize>,
    /// Exact minimum.
    pub min: String,
    /// Exact maximum.
    pub max: String,
}

/// Compute exact descriptive statistics.
///
/// # Errors
///
/// Returns a validation error for an empty sample or arithmetic errors.
pub fn compute_stats(values: &[Rational]) -> Result<StatsSummary, FmathError> {
    if values.is_empty() {
        return Err(FmathError::Validation(
            "statistics require at least one value".to_string(),
        ));
    }
    let count = values.len();
    let mut sum = Rational::zero();
    for value in values {
        sum = sum.add(value)?;
    }
    let count_rat = Rational::from_i64(
        i64::try_from(count)
            .map_err(|_| FmathError::LimitExceeded("sample count exceeds i64".to_string()))?,
    );
    let mean = sum.div(&count_rat)?;
    let mut sorted = values.to_vec();
    sorted.sort();
    let min = sorted[0].clone();
    let max = sorted[count - 1].clone();
    let median = if count % 2 == 1 {
        sorted[count / 2].clone()
    } else {
        let left = &sorted[count / 2 - 1];
        let right = &sorted[count / 2];
        left.add(right)?.div(&Rational::from_i64(2))?
    };
    let mut squared = Rational::zero();
    for value in values {
        let delta = value.sub(&mean)?;
        squared = squared.add(&delta.mul(&delta)?)?;
    }
    let variance_population = squared.div(&count_rat)?;
    let variance_sample = if count > 1 {
        Some(
            squared.div(&Rational::from_i64(i64::try_from(count - 1).map_err(
                |_| FmathError::LimitExceeded("sample count exceeds i64".to_string()),
            )?))?,
        )
    } else {
        None
    };
    let mean_approx = mean.to_f64();
    Ok(StatsSummary {
        count,
        sum: sum.to_string(),
        mean: mean.to_string(),
        min: min.to_string(),
        max: max.to_string(),
        median: median.to_string(),
        variance_population: variance_population.to_string(),
        variance_sample: variance_sample.map(|value| value.to_string()),
        mean_approx: mean_approx.is_finite().then_some(mean_approx),
    })
}

/// Check that every value lies in `[lower, upper]`.
///
/// # Errors
///
/// Returns a validation error for an empty sample or inverted bounds.
pub fn check_values_bounds(
    values: &[Rational],
    lower: Option<&Rational>,
    upper: Option<&Rational>,
) -> Result<StatsBoundsResult, FmathError> {
    if values.is_empty() {
        return Err(FmathError::Validation(
            "bound check requires at least one value".to_string(),
        ));
    }
    if let (Some(lo), Some(hi)) = (lower, upper)
        && lo > hi
    {
        return Err(FmathError::Validation(
            "lower bound exceeds upper bound".to_string(),
        ));
    }
    let mut violations = Vec::new();
    for (index, value) in values.iter().enumerate() {
        let below = lower.is_some_and(|bound| value < bound);
        let above = upper.is_some_and(|bound| value > bound);
        if below || above {
            violations.push(index);
        }
    }
    let mut sorted = values.to_vec();
    sorted.sort();
    Ok(StatsBoundsResult {
        within_bounds: violations.is_empty(),
        violations,
        min: sorted[0].to_string(),
        max: sorted[sorted.len() - 1].to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(texts: &[&str]) -> Vec<Rational> {
        texts
            .iter()
            .map(|text| Rational::parse(text).expect("rational"))
            .collect()
    }

    #[test]
    fn exact_mean_variance_and_median() {
        let summary = compute_stats(&values(&["1", "2", "3", "4"])).expect("stats");
        assert_eq!(summary.count, 4);
        assert_eq!(summary.sum, "10");
        assert_eq!(summary.mean, "5/2");
        assert_eq!(summary.min, "1");
        assert_eq!(summary.max, "4");
        assert_eq!(summary.median, "5/2");
        assert_eq!(summary.variance_population, "5/4");
        assert_eq!(summary.variance_sample.as_deref(), Some("5/3"));

        let odd = compute_stats(&values(&["-1", "1/2", "2"])).expect("stats");
        assert_eq!(odd.median, "1/2");
        assert!(odd.variance_sample.is_some());
        let single = compute_stats(&values(&["7"])).expect("stats");
        assert_eq!(single.variance_population, "0");
        assert!(single.variance_sample.is_none());
    }

    #[test]
    fn value_bounds_report_violations() {
        let sample = values(&["1/2", "3", "3/2"]);
        let result = check_values_bounds(
            &sample,
            Some(&Rational::from_i64(1)),
            Some(&Rational::from_i64(2)),
        )
        .expect("bounds");
        assert!(!result.within_bounds);
        assert_eq!(result.violations, vec![0, 1]);
        assert!(compute_stats(&[]).is_err());
    }
}
