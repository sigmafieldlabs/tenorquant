//! Owned checked matrices and one-sided Jacobi SVD for quote sensitivity.

use crate::{Error, Real, Result};

/// A row-major matrix with checked accessors.
#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    rows: usize,
    columns: usize,
    values: Vec<f64>,
}

impl Matrix {
    /// Creates a matrix from row-major values.
    ///
    /// # Errors
    ///
    /// Returns an error when dimensions or data length are inconsistent.
    pub fn new(rows: usize, columns: usize, values: Vec<f64>) -> Result<Self> {
        if rows.checked_mul(columns) != Some(values.len()) {
            return Err(Error::InvalidInput(format!(
                "matrix dimensions {rows}×{columns} do not match {} values",
                values.len()
            )));
        }
        if values.iter().any(|value| !value.is_finite()) {
            return Err(Error::InvalidInput(
                "matrix contains a non-finite value".into(),
            ));
        }
        Ok(Self {
            rows,
            columns,
            values,
        })
    }

    /// Creates a matrix from rows.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or non-rectangular input.
    pub fn from_rows(rows: Vec<Vec<f64>>) -> Result<Self> {
        let row_count = rows.len();
        let columns = rows.first().map_or(0, Vec::len);
        if row_count == 0 || columns == 0 || rows.iter().any(|row| row.len() != columns) {
            return Err(Error::InvalidInput(
                "matrix rows must be non-empty and rectangular".into(),
            ));
        }
        Self::new(row_count, columns, rows.into_iter().flatten().collect())
    }

    /// Creates a zero matrix.
    pub fn zeros(rows: usize, columns: usize) -> Self {
        Self {
            rows,
            columns,
            values: vec![0.0; rows.saturating_mul(columns)],
        }
    }

    /// Creates an identity matrix.
    pub fn identity(size: usize) -> Self {
        let mut result = Self::zeros(size, size);
        for index in 0..size {
            let offset = index * size + index;
            if let Some(value) = result.values.get_mut(offset) {
                *value = 1.0;
            }
        }
        result
    }

    /// Returns the number of rows.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Returns the number of columns.
    pub fn columns(&self) -> usize {
        self.columns
    }

    /// Returns a value by row and column.
    ///
    /// # Errors
    ///
    /// Returns an error for an out-of-range coordinate.
    pub fn get(&self, row: usize, column: usize) -> Result<f64> {
        if row >= self.rows || column >= self.columns {
            return Err(Error::InvalidInput(format!(
                "matrix coordinate ({row}, {column}) is outside {}×{}",
                self.rows, self.columns
            )));
        }
        self.values
            .get(row * self.columns + column)
            .copied()
            .ok_or_else(|| Error::InvalidInput("matrix offset is invalid".into()))
    }

    /// Sets a value by row and column.
    ///
    /// # Errors
    ///
    /// Returns an error for an out-of-range coordinate or non-finite value.
    pub fn set(&mut self, row: usize, column: usize, value: f64) -> Result<()> {
        if row >= self.rows || column >= self.columns || !value.is_finite() {
            return Err(Error::InvalidInput(format!(
                "cannot set matrix coordinate ({row}, {column}) to {value}"
            )));
        }
        let offset = row * self.columns + column;
        *self
            .values
            .get_mut(offset)
            .ok_or_else(|| Error::InvalidInput("matrix offset is invalid".into()))? = value;
        Ok(())
    }

    /// Returns the transpose.
    pub fn transpose(&self) -> Self {
        let mut result = Self::zeros(self.columns, self.rows);
        for row in 0..self.rows {
            for column in 0..self.columns {
                if let Ok(value) = self.get(row, column) {
                    let _ = result.set(column, row, value);
                }
            }
        }
        result
    }

    /// Multiplies two matrices with checked dimensions.
    ///
    /// # Errors
    ///
    /// Returns an error for incompatible dimensions.
    pub fn try_mul(&self, rhs: &Self) -> Result<Self> {
        if self.columns != rhs.rows {
            return Err(Error::InvalidInput(format!(
                "cannot multiply {}×{} by {}×{}",
                self.rows, self.columns, rhs.rows, rhs.columns
            )));
        }
        let mut result = Self::zeros(self.rows, rhs.columns);
        for row in 0..self.rows {
            for column in 0..rhs.columns {
                let mut value = 0.0;
                for inner in 0..self.columns {
                    value += self.get(row, inner)? * rhs.get(inner, column)?;
                }
                result.set(row, column, value)?;
            }
        }
        Ok(result)
    }

    /// Scales each row by the corresponding weight.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid weights or dimensions.
    pub fn scale_rows(&self, weights: &[f64]) -> Result<Self> {
        if weights.len() != self.rows
            || weights
                .iter()
                .any(|value| !value.is_finite() || *value < 0.0)
        {
            return Err(Error::InvalidInput(
                "row weights must be finite, non-negative, and match matrix rows".into(),
            ));
        }
        let mut result = self.clone();
        for (row, weight) in weights.iter().enumerate() {
            for column in 0..self.columns {
                result.set(row, column, self.get(row, column)? * weight)?;
            }
        }
        Ok(result)
    }

    /// Computes a one-sided Jacobi singular-value decomposition.
    ///
    /// # Errors
    ///
    /// Returns an error if the orthogonalisation does not converge.
    pub fn svd(&self) -> Result<Svd> {
        let mut left = self.clone();
        let mut right = Self::identity(self.columns);
        for _ in 0..1_000 {
            let mut changed = false;
            for first in 0..self.columns {
                for second in (first + 1)..self.columns {
                    let alpha = column_norm_squared(&left, first)?;
                    let beta = column_norm_squared(&left, second)?;
                    let gamma = column_dot(&left, first, second)?;
                    if alpha == 0.0 || beta == 0.0 || gamma.abs() <= 1e-14 * alpha.max(beta) {
                        continue;
                    }
                    changed = true;
                    let zeta = (beta - alpha) / (2.0 * gamma);
                    let sign = if zeta >= 0.0 { 1.0 } else { -1.0 };
                    let tangent = sign / (zeta.abs() + (1.0 + zeta * zeta).sqrt());
                    let cosine = 1.0 / (1.0 + tangent * tangent).sqrt();
                    let sine = tangent * cosine;
                    rotate_columns(&mut left, first, second, cosine, sine)?;
                    rotate_columns(&mut right, first, second, cosine, sine)?;
                }
            }
            if !changed {
                let mut order: Vec<usize> = (0..self.columns).collect();
                let mut singular = Vec::with_capacity(self.columns);
                for column in 0..self.columns {
                    singular.push(column_norm_squared(&left, column)?.sqrt());
                }
                order.sort_by(|first, second| {
                    let a = singular.get(*first).copied().unwrap_or(0.0);
                    let b = singular.get(*second).copied().unwrap_or(0.0);
                    b.total_cmp(&a)
                });
                let mut u = Self::zeros(self.rows, self.columns);
                let mut v = Self::zeros(self.columns, self.columns);
                let mut sorted_singular = Vec::with_capacity(self.columns);
                for (new_column, old_column) in order.into_iter().enumerate() {
                    let sigma = singular.get(old_column).copied().unwrap_or(0.0);
                    sorted_singular.push(sigma);
                    for row in 0..self.rows {
                        let value = left.get(row, old_column)?;
                        if sigma > 0.0 {
                            u.set(row, new_column, value / sigma)?;
                        }
                    }
                    for row in 0..self.columns {
                        v.set(row, new_column, right.get(row, old_column)?)?;
                    }
                }
                let maximum = sorted_singular.first().copied().unwrap_or(0.0);
                let tolerance = self.rows.max(self.columns) as f64 * maximum * 1e-12;
                let rank = sorted_singular
                    .iter()
                    .filter(|value| **value > tolerance)
                    .count();
                let minimum = sorted_singular
                    .iter()
                    .filter(|value| **value > tolerance)
                    .next_back()
                    .copied()
                    .unwrap_or(0.0);
                let condition_number = if rank < self.columns || minimum == 0.0 {
                    f64::INFINITY
                } else {
                    maximum / minimum
                };
                return Ok(Svd {
                    u,
                    singular_values: sorted_singular,
                    v,
                    rank,
                    condition_number,
                });
            }
        }
        Err(Error::NotConverged(
            "Jacobi SVD exceeded 1000 sweeps".into(),
        ))
    }

    /// Computes the Moore–Penrose pseudo-inverse through [`Matrix::svd`].
    ///
    /// # Errors
    ///
    /// Propagates SVD and matrix-dimension errors.
    pub fn pseudo_inverse(&self) -> Result<Self> {
        let decomposition = self.svd()?;
        self.pseudo_inverse_from_svd(&decomposition)
    }

    fn pseudo_inverse_from_svd(&self, decomposition: &Svd) -> Result<Self> {
        let maximum = decomposition
            .singular_values
            .first()
            .copied()
            .unwrap_or(0.0);
        let tolerance = self.rows.max(self.columns) as f64 * maximum * 1e-12;
        let mut inverse = Self::zeros(self.columns, self.rows);
        for column in 0..self.columns {
            let sigma = decomposition
                .singular_values
                .get(column)
                .copied()
                .unwrap_or(0.0);
            if sigma <= tolerance {
                continue;
            }
            for row in 0..self.rows {
                let left = decomposition.u.get(row, column)?;
                for inner in 0..self.columns {
                    let current = inverse.get(inner, row)?;
                    inverse.set(
                        inner,
                        row,
                        current + decomposition.v.get(inner, column)? * left / sigma,
                    )?;
                }
            }
        }
        Ok(inverse)
    }
}

/// A singular-value decomposition with rank and condition diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct Svd {
    /// Left singular vectors.
    pub u: Matrix,
    /// Singular values in descending order.
    pub singular_values: Vec<f64>,
    /// Right singular vectors.
    pub v: Matrix,
    /// Numerical rank using the SVD tolerance.
    pub rank: usize,
    /// Ratio of largest to smallest retained singular value, or infinity when rank-deficient.
    pub condition_number: f64,
}

/// A full-column-rank least-squares solution and its numerical diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct LeastSquaresSolution<T: Real> {
    /// Fitted coefficients in design-column order.
    pub coefficients: Vec<T>,
    /// Numerical rank using the SVD tolerance.
    pub rank: usize,
    /// Ratio of largest to smallest retained singular value.
    pub condition_number: f64,
    /// Euclidean norm of `design × coefficients - observations`.
    pub residual_norm: f64,
}

/// Solves `design × coefficients ≈ observations` without forming normal equations.
///
/// The SVD path avoids squaring the design matrix's condition number. Full column rank is required
/// so a rank-deficient problem cannot silently return a minimum-norm fit presented as unique.
/// Coefficients preserve the scalar's AD derivatives.
///
/// # Errors
///
/// Returns an error for mismatched dimensions, non-finite observations, rank deficiency, or an SVD
/// failure.
pub fn least_squares_svd<T: Real>(
    design: &Matrix,
    observations: &[T],
) -> Result<LeastSquaresSolution<T>> {
    if design.rows() != observations.len()
        || observations.is_empty()
        || observations.iter().any(|value| !value.value().is_finite())
    {
        return Err(Error::InvalidInput(
            "least-squares observations must be finite and match design rows".into(),
        ));
    }
    let decomposition = design.svd()?;
    if decomposition.rank < design.columns() {
        return Err(Error::Solver(format!(
            "least-squares design is rank deficient: rank {} of {} columns",
            decomposition.rank,
            design.columns()
        )));
    }
    let inverse = design.pseudo_inverse_from_svd(&decomposition)?;
    let mut coefficients = Vec::with_capacity(design.columns());
    for column in 0..design.columns() {
        let mut coefficient = T::from_f64(0.0);
        for (row, observation) in observations.iter().enumerate() {
            coefficient =
                coefficient + observation.clone() * T::from_f64(inverse.get(column, row)?);
        }
        coefficients.push(coefficient);
    }
    let mut residual_squared = 0.0;
    for (row, observation) in observations.iter().enumerate() {
        let mut fitted = 0.0;
        for (column, coefficient) in coefficients.iter().enumerate() {
            fitted += design.get(row, column)? * coefficient.value();
        }
        let residual = fitted - observation.value();
        residual_squared += residual * residual;
    }
    Ok(LeastSquaresSolution {
        coefficients,
        rank: decomposition.rank,
        condition_number: decomposition.condition_number,
        residual_norm: residual_squared.sqrt(),
    })
}

/// Solves full-column-rank `design × coefficients ≈ observations` via column-pivoted Householder
/// QR (`A P = Q R`, `D8` numerical follow-up).
///
/// Propagates AD derivatives on `observations` through the orthogonal Householder reflections and
/// upper-triangular back-substitution without forming normal equations.
///
/// # Errors
///
/// Returns an error for mismatched dimensions (`rows < columns`), non-finite observations, or rank
/// deficiency.
pub fn least_squares_qr<T: Real>(
    design: &Matrix,
    observations: &[T],
) -> Result<LeastSquaresSolution<T>> {
    let m = design.rows();
    let n = design.columns();
    if m != observations.len()
        || m < n
        || n == 0
        || observations.iter().any(|value| !value.value().is_finite())
    {
        return Err(Error::InvalidInput(
            "least_squares_qr requires finite observations with rows == observations.len() >= columns >= 1"
                .into(),
        ));
    }

    let mut r_mat = design.clone();
    let mut y: Vec<T> = observations.to_vec();
    let mut perm: Vec<usize> = (0..n).collect();
    let mut max_diag = 0.0_f64;
    let mut min_diag = f64::INFINITY;

    for k in 0..n {
        let mut best_col = k;
        let mut best_norm_sq = -1.0_f64;
        for col in k..n {
            let mut sq = 0.0;
            for row in k..m {
                let v = r_mat.get(row, col)?;
                sq += v * v;
            }
            if sq > best_norm_sq {
                best_norm_sq = sq;
                best_col = col;
            }
        }
        if best_col != k {
            perm.swap(k, best_col);
            for row in 0..m {
                let a = r_mat.get(row, k)?;
                let b = r_mat.get(row, best_col)?;
                r_mat.set(row, k, b)?;
                r_mat.set(row, best_col, a)?;
            }
        }

        let norm_x = best_norm_sq.max(0.0).sqrt();
        if k == 0 {
            max_diag = norm_x;
        }
        let tol = (m.max(n) as f64) * max_diag * 1e-12;
        if norm_x <= tol || max_diag == 0.0 {
            return Err(Error::Solver(format!(
                "least-squares QR design is rank deficient at step {k} of {n} columns"
            )));
        }
        min_diag = min_diag.min(norm_x);

        let x0 = r_mat.get(k, k)?;
        let sigma = if x0 >= 0.0 { -norm_x } else { norm_x };
        let v0 = x0 - sigma;
        let mut v_sq = v0 * v0;
        for row in (k + 1)..m {
            let xr = r_mat.get(row, k)?;
            v_sq += xr * xr;
        }
        let v_norm = v_sq.sqrt();
        if v_norm > 0.0 {
            let mut v_vec = Vec::with_capacity(m - k);
            v_vec.push(v0 / v_norm);
            for row in (k + 1)..m {
                v_vec.push(r_mat.get(row, k)? / v_norm);
            }
            r_mat.set(k, k, sigma)?;
            for row in (k + 1)..m {
                r_mat.set(row, k, 0.0)?;
            }
            for col in (k + 1)..n {
                let mut dot = 0.0;
                for (offset, &vi) in v_vec.iter().enumerate() {
                    dot += vi * r_mat.get(k + offset, col)?;
                }
                let two_dot = 2.0 * dot;
                for (offset, &vi) in v_vec.iter().enumerate() {
                    let cur = r_mat.get(k + offset, col)?;
                    r_mat.set(k + offset, col, cur - two_dot * vi)?;
                }
            }
            let mut y_dot = T::from_f64(0.0);
            for (offset, &vi) in v_vec.iter().enumerate() {
                y_dot = y_dot + y[k + offset].clone() * T::from_f64(vi);
            }
            let two_y_dot = y_dot * T::from_f64(2.0);
            for (offset, &vi) in v_vec.iter().enumerate() {
                y[k + offset] = y[k + offset].clone() - two_y_dot.clone() * T::from_f64(vi);
            }
        }
    }

    let mut z = vec![T::from_f64(0.0); n];
    for k in (0..n).rev() {
        let mut rhs = y[k].clone();
        for (col, z_col) in z.iter().enumerate().take(n).skip(k + 1) {
            rhs = rhs - z_col.clone() * T::from_f64(r_mat.get(k, col)?);
        }
        let diag = r_mat.get(k, k)?;
        z[k] = rhs / T::from_f64(diag);
    }

    let mut coefficients = vec![T::from_f64(0.0); n];
    for (piv_idx, &orig_col) in perm.iter().enumerate() {
        coefficients[orig_col] = z[piv_idx].clone();
    }

    let mut residual_squared = 0.0;
    for (row, observation) in observations.iter().enumerate() {
        let mut fitted = 0.0;
        for (column, coefficient) in coefficients.iter().enumerate() {
            fitted += design.get(row, column)? * coefficient.value();
        }
        let residual = fitted - observation.value();
        residual_squared += residual * residual;
    }

    Ok(LeastSquaresSolution {
        coefficients,
        rank: n,
        condition_number: max_diag / min_diag.max(1e-30),
        residual_norm: residual_squared.sqrt(),
    })
}

/// Computes weighted quote sensitivity `(W J)⁺ W` and its SVD diagnostics.
///
/// # Errors
///
/// Returns an error for invalid dimensions, weights, or a failed decomposition.
pub fn parameter_sensitivity(jacobian: &Matrix, weights: &[f64]) -> Result<(Matrix, Svd)> {
    let weighted = jacobian.scale_rows(weights)?;
    let decomposition = weighted.svd()?;
    let pseudo_inverse = weighted.pseudo_inverse()?;
    let diagonal = Matrix::from_rows(
        weights
            .iter()
            .enumerate()
            .map(|(row, weight)| {
                (0..weights.len())
                    .map(|column| if row == column { *weight } else { 0.0 })
                    .collect()
            })
            .collect(),
    )?;
    let sensitivity = pseudo_inverse.try_mul(&diagonal)?;
    Ok((sensitivity, decomposition))
}

impl std::ops::Neg for Matrix {
    type Output = Self;

    fn neg(self) -> Self::Output {
        let values = self.values.into_iter().map(|value| -value).collect();
        Self {
            rows: self.rows,
            columns: self.columns,
            values,
        }
    }
}

fn column_norm_squared(matrix: &Matrix, column: usize) -> Result<f64> {
    let mut result = 0.0;
    for row in 0..matrix.rows {
        let value = matrix.get(row, column)?;
        result += value * value;
    }
    Ok(result)
}

fn column_dot(matrix: &Matrix, first: usize, second: usize) -> Result<f64> {
    let mut result = 0.0;
    for row in 0..matrix.rows {
        result += matrix.get(row, first)? * matrix.get(row, second)?;
    }
    Ok(result)
}

fn rotate_columns(
    matrix: &mut Matrix,
    first: usize,
    second: usize,
    cosine: f64,
    sine: f64,
) -> Result<()> {
    for row in 0..matrix.rows {
        let left = matrix.get(row, first)?;
        let right = matrix.get(row, second)?;
        matrix.set(row, first, cosine * left - sine * right)?;
        matrix.set(row, second, sine * left + cosine * right)?;
    }
    Ok(())
}
