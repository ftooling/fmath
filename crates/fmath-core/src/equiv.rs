// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Equivalence checking, deterministic numerical spot checks and counterexample
//! discovery.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::FmathError;
use crate::expr::Expr;
use crate::poly::RationalFunction;
use crate::rational::Rational;
use crate::sympy_adapter;

const DEFAULT_RANDOM_SAMPLES: usize = 256;
const MAX_GRID_SAMPLES: usize = 2_000;
const TOLERANCE: f64 = 1e-9;

/// One concrete counterexample found by deterministic numerical sampling.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Counterexample {
    /// Variable assignment as exact rational strings.
    pub assignment: BTreeMap<String, String>,
    /// Left-hand numeric value rendered as text.
    pub lhs: String,
    /// Right-hand numeric value rendered as text.
    pub rhs: String,
    /// Difference `lhs - rhs` rendered as text.
    pub difference: String,
    /// Zero-based sample index within the deterministic sequence.
    pub sample_index: u64,
}

/// Result of deterministic numerical sampling.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SpotCheckResult {
    /// Number of sample points where both sides evaluated to finite values.
    pub tested: u64,
    /// Number of sample points skipped because one side hit a domain hole.
    pub skipped: u64,
    /// First mismatch, if any.
    pub counterexample: Option<Counterexample>,
}

/// Options for equivalence checking.
#[derive(Debug, Clone, Copy, Default)]
pub struct EquivalenceOptions {
    /// Opt in to the optional SymPy adapter when native normalization is not
    /// enough. It is still only used when `python3` and SymPy are installed.
    pub use_sympy: bool,
}

/// Outcome of checking whether `lhs` and `rhs` are equivalent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EquivalenceResult {
    /// Original left-hand expression.
    pub lhs: String,
    /// Original right-hand expression.
    pub rhs: String,
    /// `Some(true)` when proven equivalent, `Some(false)` when refuted, `None`
    /// when neither was established.
    pub equivalent: Option<bool>,
    /// `equivalent`, `not_equivalent`, `refuted`, or `unknown`.
    pub status: String,
    /// Which method produced the verdict.
    pub method: String,
    /// Explicit caveats attached to the verdict.
    pub assumptions: Vec<String>,
    /// Variables appearing in either expression.
    pub variables: Vec<String>,
    /// Numerical samples compared (zero when pure normalization was enough).
    pub samples_tested: u64,
    /// First mismatch, when sampling found one.
    pub counterexample: Option<Counterexample>,
    /// Additional context, especially for unknown or unavailable backends.
    pub note: Option<String>,
}

/// Result of a successful exact evaluation request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExactEvalResult {
    /// Original expression text.
    pub expression: String,
    /// Exact rational result in lowest terms.
    pub canonical: String,
    /// Exact numerator.
    pub numerator: String,
    /// Exact positive denominator.
    pub denominator: String,
    /// Best-effort finite floating-point approximation.
    pub approximate: Option<f64>,
    /// Bindings used for evaluation.
    pub variables: BTreeMap<String, String>,
}

/// Parse and evaluate an expression over exact rationals.
///
/// # Errors
///
/// Returns parse, missing-variable, division-by-zero, unsupported-exact or
/// limit errors.
pub fn evaluate_exact(
    expression: &str,
    variables: &BTreeMap<String, String>,
) -> Result<ExactEvalResult, FmathError> {
    let expr = Expr::parse(expression)?;
    let mut env = BTreeMap::new();
    for (name, value) in variables {
        env.insert(name.clone(), Rational::parse(value)?);
    }
    let value = expr.eval_exact(&env)?;
    let approximate = value.to_f64();
    Ok(ExactEvalResult {
        expression: expression.to_string(),
        canonical: value.to_string(),
        numerator: value.numerator().to_string(),
        denominator: value.denominator().to_string(),
        approximate: approximate.is_finite().then_some(approximate),
        variables: variables.clone(),
    })
}

fn format_value(value: f64) -> String {
    let mut text = format!("{value:.12}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" { "0".to_string() } else { text }
}

fn sample_pool(wide: bool) -> Vec<Rational> {
    let texts: &[&str] = if wide {
        &[
            "-7", "-3", "-2", "-3/2", "-1", "-2/3", "-1/2", "-1/3", "0", "1/3", "1/2", "2/3", "1",
            "3/2", "2", "3", "7", "5/4",
        ]
    } else {
        &[
            "-3", "-2", "-1", "-1/2", "-1/3", "0", "1/3", "1/2", "1", "2", "3", "5", "-2/3", "2/3",
        ]
    };
    texts
        .iter()
        .map(|text| Rational::parse(text).expect("static sample pool must parse"))
        .collect()
}

fn cartesian(
    pools: &[Vec<Rational>],
    variables: &[String],
    limit: usize,
) -> Vec<BTreeMap<String, Rational>> {
    let mut points = vec![BTreeMap::new()];
    for (variable, pool) in variables.iter().zip(pools) {
        let mut next = Vec::new();
        for point in &points {
            for value in pool {
                if next.len() >= limit {
                    break;
                }
                let mut extended = point.clone();
                extended.insert(variable.clone(), value.clone());
                next.push(extended);
            }
        }
        points = next;
    }
    points
}

fn deterministic_points(
    variables: &[String],
    max_samples: usize,
) -> Vec<BTreeMap<String, Rational>> {
    let count = variables.len();
    if count == 0 {
        return vec![BTreeMap::new()];
    }
    let small_pool = sample_pool(false);
    let grid: Option<Vec<BTreeMap<String, Rational>>> = match count {
        1 => Some(cartesian(
            std::slice::from_ref(&small_pool),
            variables,
            MAX_GRID_SAMPLES,
        )),
        2 => Some(cartesian(
            &[sample_pool(false), sample_pool(false)],
            variables,
            MAX_GRID_SAMPLES,
        )),
        3 => {
            let pool = vec![
                Rational::from_i64(-2),
                Rational::from_i64(-1),
                Rational::parse("-1/2").expect("static"),
                Rational::zero(),
                Rational::parse("1/2").expect("static"),
                Rational::one(),
                Rational::from_i64(2),
            ];
            Some(cartesian(
                &[pool.clone(), pool.clone(), pool],
                variables,
                MAX_GRID_SAMPLES,
            ))
        }
        _ => None,
    };
    if let Some(points) = grid {
        return points.into_iter().take(max_samples.max(1)).collect();
    }
    let wide = sample_pool(true);
    let mut state = 0x9E37_79B9_7F4A_7C15_u64 ^ (count as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let mut points = Vec::with_capacity(max_samples.max(1));
    for _ in 0..max_samples.max(1) {
        let mut point = BTreeMap::new();
        for variable in variables {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let index = usize::try_from((state >> 17) % wide.len() as u64).unwrap_or(0);
            point.insert(variable.clone(), wide[index].clone());
        }
        points.push(point);
    }
    points
}

/// Run a deterministic numerical spot check for `lhs == rhs`.
#[must_use]
pub fn spot_check(
    lhs: &Expr,
    rhs: &Expr,
    variables: &[String],
    max_samples: Option<usize>,
) -> SpotCheckResult {
    let limit = max_samples
        .unwrap_or(DEFAULT_RANDOM_SAMPLES)
        .min(MAX_GRID_SAMPLES);
    let points = deterministic_points(variables, limit);
    let mut tested = 0u64;
    let mut skipped = 0u64;
    for (index, point) in points.iter().enumerate() {
        let env: BTreeMap<String, f64> = point
            .iter()
            .map(|(name, value)| (name.clone(), value.to_f64()))
            .collect();
        let Ok(left) = lhs.eval_f64(&env) else {
            skipped += 1;
            continue;
        };
        let Ok(right) = rhs.eval_f64(&env) else {
            skipped += 1;
            continue;
        };
        tested += 1;
        let scale = 1.0 + left.abs().max(right.abs());
        let difference = left - right;
        if difference.abs() > TOLERANCE * scale {
            let assignment = point
                .iter()
                .map(|(name, value)| (name.clone(), value.to_string()))
                .collect();
            return SpotCheckResult {
                tested,
                skipped,
                counterexample: Some(Counterexample {
                    assignment,
                    lhs: format_value(left),
                    rhs: format_value(right),
                    difference: format_value(difference),
                    sample_index: index as u64,
                }),
            };
        }
    }
    SpotCheckResult {
        tested,
        skipped,
        counterexample: None,
    }
}

fn cannot_normalize(error: &FmathError) -> bool {
    matches!(error, FmathError::UnsupportedExact(_))
}

/// Check equivalence using exact rational-function normalization, deterministic
/// sampling and optionally the read-only SymPy adapter.
///
/// # Errors
///
/// Returns parse/domain errors from the input expressions. Optional SymPy
/// failures are reported in the result note instead of being hidden.
pub fn check_equivalence(
    lhs_text: &str,
    rhs_text: &str,
    options: EquivalenceOptions,
) -> Result<EquivalenceResult, FmathError> {
    let lhs = Expr::parse(lhs_text)?;
    let rhs = Expr::parse(rhs_text)?;
    let variable_set: BTreeSet<String> =
        lhs.variables().into_iter().chain(rhs.variables()).collect();
    let variables: Vec<String> = variable_set.into_iter().collect();

    let lhs_rf = RationalFunction::from_expr(&lhs);
    let rhs_rf = RationalFunction::from_expr(&rhs);
    let normalization_note = match (lhs_rf, rhs_rf) {
        (Ok(left), Ok(right)) => {
            if left.equivalent_to(&right)? {
                return Ok(EquivalenceResult {
                    lhs: lhs_text.to_string(),
                    rhs: rhs_text.to_string(),
                    equivalent: Some(true),
                    status: "equivalent".to_string(),
                    method: "rational_function_normalization".to_string(),
                    assumptions: vec![
                        "Proven as an identity of rational functions on the common domain where both denominators are non-zero."
                            .to_string(),
                    ],
                    variables,
                    samples_tested: 0,
                    counterexample: None,
                    note: None,
                });
            }
            let spot = spot_check(&lhs, &rhs, &variables, None);
            return Ok(EquivalenceResult {
                lhs: lhs_text.to_string(),
                rhs: rhs_text.to_string(),
                equivalent: Some(false),
                status: "not_equivalent".to_string(),
                method: "rational_function_normalization".to_string(),
                assumptions: vec![
                    "Cross-multiplied numerator difference is a non-zero polynomial, so the rational functions differ."
                        .to_string(),
                ],
                variables,
                samples_tested: spot.tested,
                counterexample: spot.counterexample,
                note: None,
            });
        }
        (left_result, right_result) => {
            for result in [&left_result, &right_result] {
                if let Err(error) = result
                    && !cannot_normalize(error)
                {
                    return Err(error.clone());
                }
            }
            Some(
                "Native rational-function normalization does not cover every function or non-integer power in these expressions; a numerical counterexample is conclusive, agreement is not."
                    .to_string(),
            )
        }
    };

    let spot = spot_check(&lhs, &rhs, &variables, None);
    if let Some(counterexample) = spot.counterexample.clone() {
        return Ok(EquivalenceResult {
            lhs: lhs_text.to_string(),
            rhs: rhs_text.to_string(),
            equivalent: Some(false),
            status: "refuted".to_string(),
            method: "numeric_spot_check".to_string(),
            assumptions: vec![
                "A single deterministic rational sample where both sides are defined and differ refutes the identity."
                    .to_string(),
            ],
            variables,
            samples_tested: spot.tested,
            counterexample: Some(counterexample),
            note: normalization_note,
        });
    }

    if options.use_sympy {
        match sympy_adapter::check_equivalence_sympy(&lhs, &rhs) {
            Ok(outcome) if outcome.equivalent => {
                return Ok(EquivalenceResult {
                    lhs: lhs_text.to_string(),
                    rhs: rhs_text.to_string(),
                    equivalent: Some(true),
                    status: "equivalent".to_string(),
                    method: format!("sympy_simplify:{}", outcome.sympy_version),
                    assumptions: vec![
                        "SymPy simplify(lhs - rhs) == 0 was evaluated in an isolated read-only subprocess from a whitelisted AST."
                            .to_string(),
                    ],
                    variables,
                    samples_tested: spot.tested,
                    counterexample: None,
                    note: outcome
                        .simplified
                        .map(|text| format!("simplified difference: {text}")),
                });
            }
            Ok(outcome) => {
                return Ok(EquivalenceResult {
                    lhs: lhs_text.to_string(),
                    rhs: rhs_text.to_string(),
                    equivalent: None,
                    status: "unknown".to_string(),
                    method: "numeric_spot_check+sympy_simplify".to_string(),
                    assumptions: vec![
                        "SymPy did not reduce lhs - rhs to zero; incomplete simplification is not a refutation."
                            .to_string(),
                    ],
                    variables,
                    samples_tested: spot.tested,
                    counterexample: None,
                    note: Some(format!(
                        "{} SymPy {} left a non-zero difference: {}",
                        normalization_note.unwrap_or_default(),
                        outcome.sympy_version,
                        outcome.simplified.as_deref().unwrap_or("(unavailable)")
                    )),
                });
            }
            Err(error) => {
                return Ok(EquivalenceResult {
                    lhs: lhs_text.to_string(),
                    rhs: rhs_text.to_string(),
                    equivalent: None,
                    status: "unknown".to_string(),
                    method: "numeric_spot_check".to_string(),
                    assumptions: vec![],
                    variables,
                    samples_tested: spot.tested,
                    counterexample: None,
                    note: Some(format!(
                        "{} Numerical samples agreed, but SymPy was unavailable or failed: {error}",
                        normalization_note.unwrap_or_default()
                    )),
                });
            }
        }
    }

    Ok(EquivalenceResult {
        lhs: lhs_text.to_string(),
        rhs: rhs_text.to_string(),
        equivalent: None,
        status: "unknown".to_string(),
        method: "numeric_spot_check".to_string(),
        assumptions: vec![format!(
            "{0} deterministic rational samples agreed; universal equivalence is not proven.",
            spot.tested
        )],
        variables,
        samples_tested: spot.tested,
        counterexample: None,
        note: normalization_note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_proves_and_refutes_identities() {
        let proven = check_equivalence("(x + 1)^2", "x^2 + 2*x + 1", EquivalenceOptions::default())
            .expect("check");
        assert_eq!(proven.status, "equivalent");
        assert_eq!(proven.equivalent, Some(true));
        assert_eq!(proven.method, "rational_function_normalization");

        let refuted = check_equivalence("(x + 1)^2", "x^2 + 1", EquivalenceOptions::default())
            .expect("check");
        assert_eq!(refuted.status, "not_equivalent");
        assert_eq!(refuted.equivalent, Some(false));
        assert!(refuted.counterexample.is_some());
    }

    #[test]
    fn spot_check_finds_counterexample_for_transcendental_identity() {
        let result = check_equivalence("sin(x)^2 + cos(x)^2", "1", EquivalenceOptions::default())
            .expect("check");
        assert_eq!(result.status, "unknown");
        assert_eq!(result.equivalent, None);
        assert!(result.samples_tested > 0);

        let bad =
            check_equivalence("sin(x) + 1", "1", EquivalenceOptions::default()).expect("check");
        assert_eq!(bad.status, "refuted");
        assert_eq!(bad.equivalent, Some(false));
        let counterexample = bad.counterexample.expect("counterexample");
        assert!(counterexample.assignment.contains_key("x"));
    }

    #[test]
    fn exact_evaluation_reports_canonical_fraction() {
        let vars = BTreeMap::from([("x".to_string(), "1/3".to_string())]);
        let result = evaluate_exact("(x + 1/6) / 2", &vars).expect("eval");
        assert_eq!(result.canonical, "1/4");
        assert_eq!(result.numerator, "1");
        assert_eq!(result.denominator, "4");
        assert!(evaluate_exact("1/(x - 1/3)", &vars).is_err());
    }
}
