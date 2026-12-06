//! First-order forward-mode automatic differentiation.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::{Error, Real, Result, VariableId};

/// A value and its sparse gradient, keyed by independent-variable identifiers.
#[derive(Debug, Clone, PartialEq)]
pub struct Dual {
    value: f64,
    gradient: BTreeMap<VariableId, f64>,
}

impl Dual {
    /// Creates a constant with an empty gradient.
    pub fn constant(value: f64) -> Self {
        Self {
            value,
            gradient: BTreeMap::new(),
        }
    }

    /// Creates an independent variable whose derivative with respect to `id` is one.
    pub fn variable(id: VariableId, value: f64) -> Self {
        Self {
            value,
            gradient: BTreeMap::from([(id, 1.0)]),
        }
    }

    /// Returns the value without its gradient.
    pub fn value(&self) -> f64 {
        self.value
    }

    /// Returns the sparse gradient in identifier order.
    pub fn gradient(&self) -> &BTreeMap<VariableId, f64> {
        &self.gradient
    }

    /// Returns the partial derivative with respect to `id`, or zero when it is absent.
    pub fn derivative(&self, id: &VariableId) -> f64 {
        self.gradient.get(id).copied().unwrap_or(0.0)
    }

    /// Returns the exponential and its propagated gradient.
    pub fn exp(self) -> Self {
        let value = libm::exp(self.value);
        self.unary(value, value)
    }

    /// Returns the natural logarithm and its propagated gradient.
    ///
    /// # Errors
    ///
    /// Returns an error when the value is not strictly positive.
    pub fn ln(self) -> Result<Self> {
        if self.value <= 0.0 {
            return Err(Error::InvalidDomain(format!(
                "natural logarithm requires a positive value, found {}",
                self.value
            )));
        }
        Ok(self.unary(libm::log(self.value), 1.0 / self.value))
    }

    /// Returns the square root and its propagated gradient.
    ///
    /// # Errors
    ///
    /// Returns an error when the value is negative.
    pub fn sqrt(self) -> Result<Self> {
        if self.value < 0.0 {
            return Err(Error::InvalidDomain(format!(
                "square root requires a non-negative value, found {}",
                self.value
            )));
        }
        let value = libm::sqrt(self.value);
        let derivative = if value == 0.0 {
            f64::INFINITY
        } else {
            0.5 / value
        };
        Ok(self.unary(value, derivative))
    }

    /// Raises the value to a constant power and propagates derivatives.
    ///
    /// # Errors
    ///
    /// Returns an error when the result or its derivative is not real.
    pub fn powf(self, exponent: f64) -> Result<Self> {
        let value = libm::pow(self.value, exponent);
        if value.is_nan() && !self.value.is_nan() && !exponent.is_nan() {
            return Err(Error::InvalidDomain(format!(
                "{} raised to {exponent} is not real",
                self.value
            )));
        }
        let derivative = exponent * libm::pow(self.value, exponent - 1.0);
        Ok(self.unary(value, derivative))
    }

    /// Returns the absolute value, with zero derivative at zero.
    pub fn abs(self) -> Self {
        let derivative = if self.value > 0.0 {
            1.0
        } else if self.value < 0.0 {
            -1.0
        } else {
            0.0
        };
        self.unary(libm::fabs(self.value), derivative)
    }

    /// Returns the error function and its propagated gradient.
    pub fn erf(self) -> Self {
        let derivative = 2.0 / std::f64::consts::PI.sqrt() * libm::exp(-self.value * self.value);
        self.unary(libm::erf(self.value), derivative)
    }

    /// Returns the standard normal density and its propagated gradient.
    pub fn normal_pdf(self) -> Self {
        let value = libm::exp(-0.5 * self.value * self.value) / std::f64::consts::TAU.sqrt();
        self.unary(value, -self.value * value)
    }

    /// Returns the standard normal cumulative distribution and its propagated gradient.
    pub fn normal_cdf(self) -> Self {
        let value = 0.5 * (1.0 + libm::erf(self.value / std::f64::consts::SQRT_2));
        let derivative = libm::exp(-0.5 * self.value * self.value) / std::f64::consts::TAU.sqrt();
        self.unary(value, derivative)
    }

    /// Returns $\sin(x)$ and its propagated gradient.
    pub fn sin(self) -> Self {
        self.unary(libm::sin(self.value), libm::cos(self.value))
    }

    /// Returns $\cos(x)$ and its propagated gradient.
    pub fn cos(self) -> Self {
        self.unary(libm::cos(self.value), -libm::sin(self.value))
    }

    /// Returns $\operatorname{atan2}(y, x)$ and its propagated gradient.
    pub fn atan2(self, other: Self) -> Self {
        let denom = self.value * self.value + other.value * other.value;
        let v = libm::atan2(self.value, other.value);
        if denom == 0.0 {
            return Self::constant(v);
        }
        Self {
            value: v,
            gradient: merge(
                &self.gradient,
                &other.gradient,
                other.value / denom,
                -self.value / denom,
            ),
        }
    }

    fn unary(&self, value: f64, derivative: f64) -> Self {
        let gradient = scale(&self.gradient, derivative);
        Self { value, gradient }
    }
}

fn scale(entries: &BTreeMap<VariableId, f64>, factor: f64) -> BTreeMap<VariableId, f64> {
    entries
        .iter()
        .map(|(id, value)| (id.clone(), value * factor))
        .collect()
}

fn merge(
    left: &BTreeMap<VariableId, f64>,
    right: &BTreeMap<VariableId, f64>,
    left_scale: f64,
    right_scale: f64,
) -> BTreeMap<VariableId, f64> {
    let mut result = scale(left, left_scale);
    for (id, value) in right {
        let increment = value * right_scale;
        result
            .entry(id.clone())
            .and_modify(|current| *current += increment)
            .or_insert(increment);
    }
    result
}

impl crate::sealed::Sealed for Dual {}

impl crate::ResidualScalar for Dual {
    const SECOND_ORDER: bool = false;

    fn variable(id: VariableId, value: f64) -> Self {
        Self::variable(id, value)
    }

    fn derivative(&self, id: &VariableId) -> f64 {
        self.derivative(id)
    }

    fn second_derivative(&self, _first: &VariableId, _second: &VariableId) -> f64 {
        0.0
    }
}

impl PartialOrd for Dual {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.value.partial_cmp(&other.value)
    }
}

impl Real for Dual {
    fn from_f64(value: f64) -> Self {
        Self::constant(value)
    }

    fn value(&self) -> f64 {
        self.value
    }

    fn exp(self) -> Self {
        Self::exp(self)
    }

    fn ln(self) -> Result<Self> {
        Self::ln(self)
    }

    fn sqrt(self) -> Result<Self> {
        Self::sqrt(self)
    }

    fn powf(self, exponent: f64) -> Result<Self> {
        Self::powf(self, exponent)
    }

    fn abs(self) -> Self {
        Self::abs(self)
    }

    fn erf(self) -> Self {
        Self::erf(self)
    }

    fn normal_pdf(self) -> Self {
        Self::normal_pdf(self)
    }

    fn normal_cdf(self) -> Self {
        Self::normal_cdf(self)
    }

    fn sin(self) -> Self {
        Self::sin(self)
    }

    fn cos(self) -> Self {
        Self::cos(self)
    }

    fn atan2(self, other: Self) -> Self {
        Self::atan2(self, other)
    }
}

impl Add for Dual {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self {
            value: self.value + rhs.value,
            gradient: merge(&self.gradient, &rhs.gradient, 1.0, 1.0),
        }
    }
}

impl Sub for Dual {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        Self {
            value: self.value - rhs.value,
            gradient: merge(&self.gradient, &rhs.gradient, 1.0, -1.0),
        }
    }
}

impl Mul for Dual {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self::Output {
        Self {
            value: self.value * rhs.value,
            gradient: merge(&self.gradient, &rhs.gradient, rhs.value, self.value),
        }
    }
}

impl Div for Dual {
    type Output = Self;

    fn div(self, rhs: Self) -> Self::Output {
        let denominator = rhs.value * rhs.value;
        Self {
            value: self.value / rhs.value,
            gradient: merge(
                &self.gradient,
                &rhs.gradient,
                1.0 / rhs.value,
                -self.value / denominator,
            ),
        }
    }
}

impl Neg for Dual {
    type Output = Self;

    fn neg(self) -> Self::Output {
        Self {
            value: -self.value,
            gradient: scale(&self.gradient, -1.0),
        }
    }
}
