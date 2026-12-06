//! Small dense linear systems with checked access and deterministic partial pivoting.

use crate::{Error, Real, Result};

/// Solves a square dense system `a x = b` using Gaussian elimination with partial pivoting.
///
/// # Errors
///
/// Returns an error for mismatched dimensions, an empty system, or a numerically singular pivot.
pub fn solve_dense<T: Real>(mut a: Vec<Vec<T>>, mut b: Vec<T>) -> Result<Vec<T>> {
    let size = b.len();
    if size == 0 || a.len() != size || a.iter().any(|row| row.len() != size) {
        return Err(Error::Solver(
            "dense solve requires a non-empty square matrix and matching right-hand side".into(),
        ));
    }
    for pivot in 0..size {
        let mut pivot_row = pivot;
        let mut pivot_size = 0.0_f64;
        for row in pivot..size {
            let candidate = get(a.get(row).ok_or_else(matrix_error)?, pivot)?
                .value()
                .abs();
            if candidate > pivot_size {
                pivot_size = candidate;
                pivot_row = row;
            }
        }
        if pivot_size <= 1e-14 || !pivot_size.is_finite() {
            return Err(Error::Solver(format!(
                "matrix is singular or ill-conditioned at column {pivot}"
            )));
        }
        a.swap(pivot, pivot_row);
        b.swap(pivot, pivot_row);
        for row in (pivot + 1)..size {
            let factor = get(a.get(row).ok_or_else(matrix_error)?, pivot)?.clone()
                / get(a.get(pivot).ok_or_else(matrix_error)?, pivot)?.clone();
            set(
                a.get_mut(row).ok_or_else(matrix_error)?,
                pivot,
                T::from_f64(0.0),
            )?;
            for column in (pivot + 1)..size {
                let updated = get(a.get(row).ok_or_else(matrix_error)?, column)?.clone()
                    - factor.clone() * get(a.get(pivot).ok_or_else(matrix_error)?, column)?.clone();
                set(a.get_mut(row).ok_or_else(matrix_error)?, column, updated)?;
            }
            let updated = b.get(row).ok_or_else(matrix_error)?.clone()
                - factor * b.get(pivot).ok_or_else(matrix_error)?.clone();
            *b.get_mut(row).ok_or_else(matrix_error)? = updated;
        }
    }
    let mut solution = vec![T::from_f64(0.0); size];
    for row in (0..size).rev() {
        let mut value = b.get(row).ok_or_else(matrix_error)?.clone();
        for column in (row + 1)..size {
            value = value
                - get(a.get(row).ok_or_else(matrix_error)?, column)?.clone()
                    * solution.get(column).ok_or_else(matrix_error)?.clone();
        }
        let pivot = get(a.get(row).ok_or_else(matrix_error)?, row)?.clone();
        if pivot.value().abs() <= 1e-14 {
            return Err(Error::Solver(format!("singular pivot at row {row}")));
        }
        *solution.get_mut(row).ok_or_else(matrix_error)? = value / pivot;
    }
    Ok(solution)
}

/// Solves a tridiagonal system in `O(n)` operations using the Thomas algorithm.
///
/// `lower` has `n - 1` sub-diagonal entries (`A[i, i-1]` for `i = 1..n`), `diagonal` and
/// `right_hand_side` have `n` entries, and `upper` has `n - 1` super-diagonal entries
/// (`A[i, i+1]` for `i = 0..n-1`). Generic over [`Real`] so tridiagonal PDE and spline solves
/// propagate exact forward (`Dual`, `Dual2`, `DenseDual`) and reverse (`Adjoint`) derivatives.
///
/// # Errors
///
/// Returns an error for invalid dimensions or a zero/near-zero pivot.
pub fn solve_tridiagonal<T: Real>(
    lower: &[T],
    diagonal: &[T],
    upper: &[T],
    right_hand_side: &[T],
) -> Result<Vec<T>> {
    let n = diagonal.len();
    if n == 0
        || lower.len() != n.saturating_sub(1)
        || upper.len() != n.saturating_sub(1)
        || right_hand_side.len() != n
    {
        return Err(Error::Solver("invalid tridiagonal dimensions".into()));
    }
    let d0 = get(diagonal, 0)?.clone();
    if !d0.value().is_finite() || d0.value().abs() <= 1e-14 {
        return Err(Error::Solver(
            "singular or non-finite pivot at row 0 in tridiagonal solve".into(),
        ));
    }
    if n == 1 {
        return Ok(vec![get(right_hand_side, 0)?.clone() / d0]);
    }

    let mut c_prime = Vec::with_capacity(n - 1);
    let mut d_prime = Vec::with_capacity(n);
    c_prime.push(get(upper, 0)?.clone() / d0.clone());
    d_prime.push(get(right_hand_side, 0)?.clone() / d0);

    for i in 1..n {
        let a_i = get(lower, i - 1)?.clone();
        let b_i = get(diagonal, i)?.clone();
        let prev_c = get(&c_prime, i - 1)?.clone();
        let denom = b_i - a_i.clone() * prev_c;
        if !denom.value().is_finite() || denom.value().abs() <= 1e-14 {
            return Err(Error::Solver(format!(
                "singular or non-finite pivot at row {i} in tridiagonal solve"
            )));
        }
        if i + 1 < n {
            c_prime.push(get(upper, i)?.clone() / denom.clone());
        }
        let prev_d = get(&d_prime, i - 1)?.clone();
        let rhs_i = get(right_hand_side, i)?.clone();
        d_prime.push((rhs_i - a_i * prev_d) / denom);
    }

    let mut x = vec![T::from_f64(0.0); n];
    set(&mut x, n - 1, get(&d_prime, n - 1)?.clone())?;
    for i in (0..(n - 1)).rev() {
        let dp = get(&d_prime, i)?.clone();
        let cp = get(&c_prime, i)?.clone();
        let x_next = get(&x, i + 1)?.clone();
        set(&mut x, i, dp - cp * x_next)?;
    }
    Ok(x)
}

/// Solves a square banded linear system `A x = b` with `lower_bw` sub-diagonals and `upper_bw`
/// super-diagonals using banded Gaussian elimination with partial pivoting (`O(n * (k_l + k_u)^2)`).
///
/// `rows` is an `n x n` row-oriented slice (entries outside `[i - lower_bw, i + upper_bw]` are
/// ignored), or callers can construct banded PDE boundary rows directly.
///
/// # Errors
///
/// Returns an error for mismatched dimensions or singular pivots.
pub fn solve_banded<T: Real>(
    mut a: Vec<Vec<T>>,
    mut b: Vec<T>,
    lower_bw: usize,
    upper_bw: usize,
) -> Result<Vec<T>> {
    let n = b.len();
    if n == 0 || a.len() != n || a.iter().any(|r| r.len() != n) {
        return Err(Error::Solver(
            "banded solve requires a non-empty square matrix and matching right-hand side".into(),
        ));
    }
    let max_upper = (lower_bw + upper_bw).min(n.saturating_sub(1));
    for k in 0..n {
        let search_end = (k + lower_bw + 1).min(n);
        let mut pivot_row = k;
        let mut pivot_abs = 0.0_f64;
        for (r, row_vals) in a.iter().enumerate().take(search_end).skip(k) {
            let v = get(row_vals, k)?.value().abs();
            if v > pivot_abs {
                pivot_abs = v;
                pivot_row = r;
            }
        }
        if !pivot_abs.is_finite() || pivot_abs <= 1e-14 {
            return Err(Error::Solver(format!(
                "banded matrix is singular at column {k}"
            )));
        }
        if pivot_row != k {
            a.swap(k, pivot_row);
            b.swap(k, pivot_row);
        }
        let col_end = (k + max_upper + 1).min(n);
        let piv = get(a.get(k).ok_or_else(matrix_error)?, k)?.clone();
        for r in (k + 1)..search_end {
            let factor = get(a.get(r).ok_or_else(matrix_error)?, k)?.clone() / piv.clone();
            set(a.get_mut(r).ok_or_else(matrix_error)?, k, T::from_f64(0.0))?;
            if factor.value() != 0.0 {
                for c in (k + 1)..col_end {
                    let cur = get(a.get(r).ok_or_else(matrix_error)?, c)?.clone();
                    let top = get(a.get(k).ok_or_else(matrix_error)?, c)?.clone();
                    set(
                        a.get_mut(r).ok_or_else(matrix_error)?,
                        c,
                        cur - factor.clone() * top,
                    )?;
                }
                let br = get(&b, r)?.clone();
                let bk = get(&b, k)?.clone();
                set(&mut b, r, br - factor * bk)?;
            }
        }
    }
    let mut x = vec![T::from_f64(0.0); n];
    for r in (0..n).rev() {
        let col_end = (r + max_upper + 1).min(n);
        let mut acc = get(&b, r)?.clone();
        for c in (r + 1)..col_end {
            let arc = get(a.get(r).ok_or_else(matrix_error)?, c)?.clone();
            let xc = get(&x, c)?.clone();
            acc = acc - arc * xc;
        }
        let piv = get(a.get(r).ok_or_else(matrix_error)?, r)?.clone();
        set(&mut x, r, acc / piv)?;
    }
    Ok(x)
}

pub(crate) fn get<T>(values: &[T], index: usize) -> Result<&T> {
    values.get(index).ok_or_else(matrix_error)
}

pub(crate) fn set<T>(values: &mut [T], index: usize, value: T) -> Result<()> {
    *values.get_mut(index).ok_or_else(matrix_error)? = value;
    Ok(())
}

fn matrix_error() -> Error {
    Error::Solver("matrix or vector index is out of bounds".into())
}
