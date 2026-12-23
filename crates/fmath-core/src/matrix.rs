// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Exact rational matrix operations.

use crate::error::FmathError;
use crate::rational::Rational;

const MAX_DIMENSION: usize = 64;

/// Dense matrix of exact rationals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matrix {
    rows: usize,
    cols: usize,
    data: Vec<Vec<Rational>>,
}

impl Matrix {
    /// Build a rectangular matrix.
    ///
    /// # Errors
    ///
    /// Returns a validation error when empty, ragged or larger than 64x64.
    pub fn from_rows(data: Vec<Vec<Rational>>) -> Result<Self, FmathError> {
        let rows = data.len();
        if rows == 0 || rows > MAX_DIMENSION {
            return Err(FmathError::Validation(format!(
                "matrix row count must be 1..={MAX_DIMENSION}"
            )));
        }
        let cols = data[0].len();
        if cols == 0 || cols > MAX_DIMENSION {
            return Err(FmathError::Validation(format!(
                "matrix column count must be 1..={MAX_DIMENSION}"
            )));
        }
        if data.iter().any(|row| row.len() != cols) {
            return Err(FmathError::Validation(
                "matrix rows must all have the same length".to_string(),
            ));
        }
        Ok(Self { rows, cols, data })
    }

    /// Parse a JSON array of arrays. Elements may be exact rational strings
    /// (`"1/2"`) or JSON integers.
    ///
    /// # Errors
    ///
    /// Returns a parse or validation error for malformed input.
    pub fn from_json(text: &str) -> Result<Self, FmathError> {
        let value: serde_json::Value = serde_json::from_str(text)?;
        let outer = value
            .as_array()
            .ok_or_else(|| FmathError::Parse("matrix JSON must be an array of rows".to_string()))?;
        let mut rows = Vec::with_capacity(outer.len());
        for row in outer {
            let cells = row
                .as_array()
                .ok_or_else(|| FmathError::Parse("each matrix row must be an array".to_string()))?;
            let mut parsed = Vec::with_capacity(cells.len());
            for cell in cells {
                let rational = match cell {
                    serde_json::Value::String(text) => Rational::parse(text)?,
                    serde_json::Value::Number(number) => {
                        Rational::from_i64(number.as_i64().ok_or_else(|| {
                            FmathError::Parse("matrix numbers must be integers".to_string())
                        })?)
                    }
                    _ => {
                        return Err(FmathError::Parse(
                            "matrix cells must be strings or integers".to_string(),
                        ));
                    }
                };
                parsed.push(rational);
            }
            rows.push(parsed);
        }
        Self::from_rows(rows)
    }

    /// Number of rows.
    #[must_use]
    pub const fn rows(&self) -> usize {
        self.rows
    }

    /// Number of columns.
    #[must_use]
    pub const fn cols(&self) -> usize {
        self.cols
    }

    /// Read-only cell access.
    #[must_use]
    pub fn get(&self, row: usize, col: usize) -> Option<&Rational> {
        self.data.get(row).and_then(|line| line.get(col))
    }

    /// Matrix product.
    ///
    /// # Errors
    ///
    /// Returns a validation error when dimensions do not match.
    pub fn multiply(&self, other: &Self) -> Result<Self, FmathError> {
        if self.cols != other.rows {
            return Err(FmathError::Validation(format!(
                "cannot multiply {}x{} by {}x{}",
                self.rows, self.cols, other.rows, other.cols
            )));
        }
        let mut out = vec![vec![Rational::zero(); other.cols]; self.rows];
        for row in 0..self.rows {
            for col in 0..other.cols {
                let mut total = Rational::zero();
                for k in 0..self.cols {
                    let product = self.data[row][k].mul(&other.data[k][col])?;
                    total = total.add(&product)?;
                }
                out[row][col] = total;
            }
        }
        Self::from_rows(out)
    }

    /// Determinant by exact Gaussian elimination.
    ///
    /// # Errors
    ///
    /// Returns a validation error for a non-square matrix or arithmetic errors.
    pub fn determinant(&self) -> Result<Rational, FmathError> {
        if self.rows != self.cols {
            return Err(FmathError::Validation(
                "determinant requires a square matrix".to_string(),
            ));
        }
        let n = self.rows;
        let mut work = self.data.clone();
        let mut determinant = Rational::one();
        for col in 0..n {
            let pivot_row = (col..n).find(|row| !work[*row][col].is_zero());
            let Some(pivot_row) = pivot_row else {
                return Ok(Rational::zero());
            };
            if pivot_row != col {
                work.swap(col, pivot_row);
                determinant = determinant.neg();
            }
            let pivot = work[col][col].clone();
            determinant = determinant.mul(&pivot)?;
            for row in (col + 1)..n {
                if work[row][col].is_zero() {
                    continue;
                }
                let factor = work[row][col].div(&pivot)?;
                for index in col..n {
                    let product = factor.mul(&work[col][index])?;
                    work[row][index] = work[row][index].sub(&product)?;
                }
            }
        }
        Ok(determinant)
    }

    /// Matrix trace; requires a square matrix.
    ///
    /// # Errors
    ///
    /// Returns a validation error for a non-square matrix.
    pub fn trace(&self) -> Result<Rational, FmathError> {
        if self.rows != self.cols {
            return Err(FmathError::Validation(
                "trace requires a square matrix".to_string(),
            ));
        }
        let mut total = Rational::zero();
        for (index, row) in self.data.iter().enumerate() {
            total = total.add(&row[index])?;
        }
        Ok(total)
    }

    /// Transpose.
    ///
    /// # Errors
    ///
    /// Propagates matrix construction errors (unreachable for valid matrices).
    pub fn transpose(&self) -> Result<Self, FmathError> {
        let mut out = vec![vec![Rational::zero(); self.rows]; self.cols];
        for row in 0..self.rows {
            for col in 0..self.cols {
                out[col][row] = self.data[row][col].clone();
            }
        }
        Self::from_rows(out)
    }

    /// Whether this is the identity matrix.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.rows == self.cols
            && (0..self.rows).all(|row| {
                (0..self.cols).all(|col| {
                    let expected = if row == col {
                        Rational::one()
                    } else {
                        Rational::zero()
                    };
                    self.data[row][col] == expected
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(json: &str) -> Matrix {
        Matrix::from_json(json).expect("matrix")
    }

    #[test]
    fn determinant_is_exact() {
        assert_eq!(
            matrix(r#"[["1","2"],["3","4"]]"#)
                .determinant()
                .expect("det")
                .to_string(),
            "-2"
        );
        assert_eq!(
            matrix(r#"[["2","0","1"],["1","3","2"],["1","1","1"]]"#)
                .determinant()
                .expect("det")
                .to_string(),
            "0"
        );
        assert_eq!(
            matrix(r#"[["2","0","1"],["1","3","2"],["2","1","1"]]"#)
                .determinant()
                .expect("det")
                .to_string(),
            "-3"
        );
        assert_eq!(
            matrix(r#"[["1","2"],["2","4"]]"#)
                .determinant()
                .expect("det")
                .to_string(),
            "0"
        );
        assert_eq!(
            matrix(r#"[["1/2","1/3"],["1/4","1/5"]]"#)
                .determinant()
                .expect("det")
                .to_string(),
            "1/60"
        );
    }

    #[test]
    fn multiply_trace_and_identity_work() {
        let a = matrix(r#"[["1","2"],["3","4"]]"#);
        let b = matrix(r#"[["0","1"],["1","0"]]"#);
        let product = a.multiply(&b).expect("product");
        assert_eq!(product, matrix(r#"[["2","1"],["4","3"]]"#));
        assert_eq!(a.trace().expect("trace").to_string(), "5");
        assert!(matrix(r#"[["1","0"],["0","1"]]"#).is_identity());
        assert!(a.multiply(&matrix(r#"[["1","2","3"]]"#)).is_err());
    }
}
