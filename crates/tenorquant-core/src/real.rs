//! The scalar interface shared by ordinary and differentiated calculations.

use std::fmt::Debug;
use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::{Error, Result};

/// A scalar supported by generic TenorQuant calculations.
///
/// The trait is sealed while type-erased instruments support a fixed scalar set. Implementations
/// are `f64`, [`Dual`](crate::Dual), [`Dual2`](crate::Dual2), [`DenseDual`](crate::DenseDual), and
/// [`Adjoint`](crate::Adjoint). Comparisons use the scalar's value; derivative coefficients do not
/// affect branching.
pub trait Real:
    crate::sealed::Sealed
    + Sized
    + Clone
    + Debug
    + PartialOrd
    + Send
    + Sync
    + 'static
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    /// Creates a constant with no derivative coefficients.
    fn from_f64(value: f64) -> Self;

    /// Returns the scalar's value without derivative coefficients.
    fn value(&self) -> f64;

    /// Returns the exponential and its propagated derivatives.
    fn exp(self) -> Self;

    /// Returns the natural logarithm and its propagated derivatives.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDomain`] when the value is not strictly positive.
    fn ln(self) -> Result<Self>;

    /// Returns the square root and its propagated derivatives.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDomain`] when the value is negative.
    fn sqrt(self) -> Result<Self>;

    /// Raises the value to a constant power and propagates derivatives.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDomain`] when the result is not a real number.
    fn powf(self, exponent: f64) -> Result<Self>;

    /// Returns the absolute value. The derivative at zero is defined as zero.
    fn abs(self) -> Self;

    /// Returns the error function and its propagated derivatives.
    fn erf(self) -> Self;

    /// Returns the standard normal probability density and its derivatives.
    fn normal_pdf(self) -> Self;

    /// Returns the standard normal cumulative distribution and its derivatives.
    fn normal_cdf(self) -> Self;

    /// Returns the sine $\sin(x)$ and its propagated derivatives.
    fn sin(self) -> Self;

    /// Returns the cosine $\cos(x)$ and its propagated derivatives.
    fn cos(self) -> Self;

    /// Returns the two-argument quadrant-preserving arctangent $\operatorname{atan2}(y, x)$ and its derivatives.
    fn atan2(self, other: Self) -> Self;

    /// Returns the minimum of `self` and `other` by primal value, preserving the selected branch's derivatives.
    fn min(self, other: Self) -> Self {
        if self.value() <= other.value() {
            self
        } else {
            other
        }
    }

    /// Returns the maximum of `self` and `other` by primal value, preserving the selected branch's derivatives.
    fn max(self, other: Self) -> Self {
        if self.value() >= other.value() {
            self
        } else {
            other
        }
    }
}

/// A scalar that can seed independent variables and expose derivatives for least squares.
pub trait ResidualScalar: Real {
    /// Whether second-order derivatives are available.
    const SECOND_ORDER: bool;

    /// Creates an independent variable with unit first derivative with respect to `id`.
    fn variable(id: crate::VariableId, value: f64) -> Self;

    /// Returns the first derivative with respect to `id`, or zero when absent.
    fn derivative(&self, id: &crate::VariableId) -> f64;

    /// Returns the mixed second derivative, or zero when absent or unsupported.
    fn second_derivative(&self, first: &crate::VariableId, second: &crate::VariableId) -> f64;
}

impl crate::sealed::Sealed for f64 {}

impl Real for f64 {
    fn from_f64(value: f64) -> Self {
        value
    }

    fn value(&self) -> f64 {
        *self
    }

    fn exp(self) -> Self {
        libm::exp(self)
    }

    fn ln(self) -> Result<Self> {
        if self > 0.0 {
            Ok(libm::log(self))
        } else {
            Err(Error::InvalidDomain(format!(
                "natural logarithm requires a positive value, found {self}"
            )))
        }
    }

    fn sqrt(self) -> Result<Self> {
        if self >= 0.0 {
            Ok(libm::sqrt(self))
        } else {
            Err(Error::InvalidDomain(format!(
                "square root requires a non-negative value, found {self}"
            )))
        }
    }

    fn powf(self, exponent: f64) -> Result<Self> {
        let result = libm::pow(self, exponent);
        if result.is_nan() && !self.is_nan() && !exponent.is_nan() {
            Err(Error::InvalidDomain(format!(
                "{self} raised to {exponent} is not real"
            )))
        } else {
            Ok(result)
        }
    }

    fn abs(self) -> Self {
        libm::fabs(self)
    }

    fn erf(self) -> Self {
        libm::erf(self)
    }

    fn normal_pdf(self) -> Self {
        libm::exp(-0.5 * self * self) / std::f64::consts::TAU.sqrt()
    }

    fn normal_cdf(self) -> Self {
        0.5 * (1.0 + libm::erf(self / std::f64::consts::SQRT_2))
    }

    fn sin(self) -> Self {
        libm::sin(self)
    }

    fn cos(self) -> Self {
        libm::cos(self)
    }

    fn atan2(self, other: Self) -> Self {
        libm::atan2(self, other)
    }
}
