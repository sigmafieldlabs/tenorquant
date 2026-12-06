//! Deterministic scalar root finding.

use crate::{Dual, Error, Result, VariableId};

/// A converged root and its stopping diagnostics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RootResult {
    /// The estimated root.
    pub root: f64,
    /// The absolute residual at the root.
    pub residual: f64,
    /// The number of function iterations used.
    pub iterations: usize,
}

/// Finds a bracketed root using Brent's method.
///
/// # Errors
///
/// Returns an error for invalid bounds, missing sign change, invalid function values, or
/// non-convergence.
pub fn brent<F>(
    mut left: f64,
    mut right: f64,
    tolerance: f64,
    max_iterations: usize,
    function: F,
) -> Result<RootResult>
where
    F: Fn(f64) -> Result<f64>,
{
    if !left.is_finite()
        || !right.is_finite()
        || left >= right
        || !tolerance.is_finite()
        || tolerance <= 0.0
        || max_iterations == 0
    {
        return Err(Error::Solver("invalid Brent bracket or options".into()));
    }
    let mut f_left = function(left)?;
    let mut f_right = function(right)?;
    if !f_left.is_finite() || !f_right.is_finite() || f_left.signum() == f_right.signum() {
        return Err(Error::Solver(
            "Brent method requires finite endpoint values with opposite signs".into(),
        ));
    }
    if f_left.abs() < f_right.abs() {
        std::mem::swap(&mut left, &mut right);
        std::mem::swap(&mut f_left, &mut f_right);
    }
    let mut other = left;
    let mut f_other = f_left;
    let mut previous = right;
    let mut bisect = true;
    for iteration in 1..=max_iterations {
        let midpoint = 0.5 * (left + right);
        if f_right.abs() <= tolerance || (right - left).abs() <= tolerance {
            return Ok(RootResult {
                root: right,
                residual: f_right.abs(),
                iterations: iteration,
            });
        }
        let mut next = if f_left != f_other && f_other != f_right {
            let first = left * f_other * f_right / ((f_left - f_other) * (f_left - f_right));
            let second = other * f_left * f_right / ((f_other - f_left) * (f_other - f_right));
            let third = right * f_left * f_other / ((f_right - f_left) * (f_right - f_other));
            first + second + third
        } else {
            midpoint
        };
        let invalid = (next - right).abs() >= 0.5 * (right - previous).abs()
            || (next - midpoint).abs() > (right - left).abs()
            || !next.is_finite();
        if invalid {
            next = midpoint;
            bisect = true;
        } else {
            bisect = !bisect;
        }
        let f_next = function(next)?;
        if !f_next.is_finite() {
            return Err(Error::Solver(
                "Brent function returned a non-finite value".into(),
            ));
        }
        previous = next;
        if f_left.signum() == f_next.signum() {
            left = next;
            f_left = f_next;
        } else {
            right = next;
            f_right = f_next;
        }
        if f_left.abs() < f_right.abs() {
            std::mem::swap(&mut left, &mut right);
            std::mem::swap(&mut f_left, &mut f_right);
        }
        other = left;
        f_other = f_left;
        let _ = bisect;
    }
    Err(Error::NotConverged(format!(
        "Brent method exceeded {max_iterations} iterations"
    )))
}

/// Finds a root using Newton steps with an AD-supplied first derivative.
///
/// # Errors
///
/// Returns an error for a zero derivative, invalid function value, or non-convergence.
pub fn newton<F>(
    initial: f64,
    variable: VariableId,
    tolerance: f64,
    max_iterations: usize,
    function: F,
) -> Result<RootResult>
where
    F: Fn(Dual) -> Result<Dual>,
{
    if !initial.is_finite() || tolerance <= 0.0 || !tolerance.is_finite() || max_iterations == 0 {
        return Err(Error::Solver("invalid Newton options".into()));
    }
    let mut current = initial;
    for iteration in 1..=max_iterations {
        let value = function(Dual::variable(variable.clone(), current))?;
        let derivative = value.derivative(&variable);
        if !value.value().is_finite() || !derivative.is_finite() {
            return Err(Error::Solver(
                "Newton function returned a non-finite value".into(),
            ));
        }
        if value.value().abs() <= tolerance {
            return Ok(RootResult {
                root: current,
                residual: value.value().abs(),
                iterations: iteration,
            });
        }
        if derivative.abs() <= 1e-14 {
            return Err(Error::Solver("Newton derivative is zero".into()));
        }
        let step = value.value() / derivative;
        current -= step;
        if !current.is_finite() {
            return Err(Error::Solver("Newton step left the real domain".into()));
        }
        if step.abs() <= tolerance * (1.0 + current.abs()) {
            return Ok(RootResult {
                root: current,
                residual: value.value().abs(),
                iterations: iteration,
            });
        }
    }
    Err(Error::NotConverged(format!(
        "Newton method exceeded {max_iterations} iterations"
    )))
}
