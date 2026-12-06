//! Explicit numerical comparison and deterministic summation.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Relative and absolute tolerances for a floating-point comparison.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Tolerance {
    /// Relative tolerance, at least zero and less than one.
    pub relative: f64,
    /// Absolute tolerance, at least zero.
    pub absolute: f64,
}

impl Tolerance {
    /// Creates a validated tolerance. At least one component must be positive.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidTolerance`] for NaN, infinite, negative, or all-zero tolerances, or
    /// when the relative tolerance is at least one.
    pub fn new(relative: f64, absolute: f64) -> Result<Self> {
        let valid = relative.is_finite()
            && absolute.is_finite()
            && (0.0..1.0).contains(&relative)
            && absolute >= 0.0
            && (relative > 0.0 || absolute > 0.0);
        if valid {
            Ok(Self { relative, absolute })
        } else {
            Err(Error::InvalidTolerance { relative, absolute })
        }
    }
}

/// Whether two values agree within `tolerance`. NaN is never close to anything.
pub fn is_close(left: f64, right: f64, tolerance: Tolerance) -> bool {
    if left == right {
        return true;
    }
    if !left.is_finite() || !right.is_finite() {
        return false;
    }
    let difference = (left - right).abs();
    difference <= tolerance.absolute
        || difference <= tolerance.relative * left.abs().max(right.abs())
}

/// The sum of `values` in input order with Neumaier compensation.
pub fn compensated_sum(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut sum = 0.0;
    let mut compensation = 0.0;
    for value in values {
        let next = sum + value;
        if sum.abs() >= value.abs() {
            compensation += (sum - next) + value;
        } else {
            compensation += (value - next) + sum;
        }
        sum = next;
    }
    sum + compensation
}
