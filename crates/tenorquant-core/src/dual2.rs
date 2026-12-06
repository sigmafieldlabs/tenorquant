//! Second-order forward-mode automatic differentiation.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::{Error, Real, Result, VariableId};

/// A value, sparse gradient, and sparse symmetric Hessian, keyed by variable identifiers.
#[derive(Debug, Clone, PartialEq)]
pub struct Dual2 {
    value: f64,
    gradient: BTreeMap<VariableId, f64>,
    hessian: BTreeMap<(VariableId, VariableId), f64>,
}

impl Dual2 {
    /// Creates a constant with empty first- and second-order derivatives.
    pub fn constant(value: f64) -> Self {
        Self {
            value,
            gradient: BTreeMap::new(),
            hessian: BTreeMap::new(),
        }
    }

    /// Creates an independent variable whose derivative with respect to `id` is one.
    pub fn variable(id: VariableId, value: f64) -> Self {
        Self {
            value,
            gradient: BTreeMap::from([(id, 1.0)]),
            hessian: BTreeMap::new(),
        }
    }

    /// Returns the value without derivative coefficients.
    pub fn value(&self) -> f64 {
        self.value
    }

    /// Returns the sparse gradient in identifier order.
    pub fn gradient(&self) -> &BTreeMap<VariableId, f64> {
        &self.gradient
    }

    /// Returns the sparse Hessian, with each variable pair in sorted order.
    pub fn hessian(&self) -> &BTreeMap<(VariableId, VariableId), f64> {
        &self.hessian
    }

    /// Returns the partial derivative with respect to `id`, or zero when it is absent.
    pub fn derivative(&self, id: &VariableId) -> f64 {
        self.gradient.get(id).copied().unwrap_or(0.0)
    }

    /// Returns a mixed second partial derivative, or zero when it is absent.
    pub fn second_derivative(&self, first: &VariableId, second: &VariableId) -> f64 {
        self.hessian
            .get(&ordered_pair(first, second))
            .copied()
            .unwrap_or(0.0)
    }

    /// Returns the exponential and its propagated derivatives.
    pub fn exp(self) -> Self {
        let value = libm::exp(self.value);
        self.unary(value, value, value)
    }

    /// Returns the natural logarithm and its propagated derivatives.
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
        let first = 1.0 / self.value;
        Ok(self.unary(libm::log(self.value), first, -first * first))
    }

    /// Returns the square root and its propagated derivatives.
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
        let first = if value == 0.0 {
            f64::INFINITY
        } else {
            0.5 / value
        };
        let second = if self.value == 0.0 {
            f64::NEG_INFINITY
        } else {
            -0.25 / (self.value * value)
        };
        Ok(self.unary(value, first, second))
    }

    /// Raises the value to a constant power and propagates derivatives.
    ///
    /// # Errors
    ///
    /// Returns an error when the result is not real.
    pub fn powf(self, exponent: f64) -> Result<Self> {
        let value = libm::pow(self.value, exponent);
        if value.is_nan() && !self.value.is_nan() && !exponent.is_nan() {
            return Err(Error::InvalidDomain(format!(
                "{} raised to {exponent} is not real",
                self.value
            )));
        }
        let first = exponent * libm::pow(self.value, exponent - 1.0);
        let second = exponent * (exponent - 1.0) * libm::pow(self.value, exponent - 2.0);
        Ok(self.unary(value, first, second))
    }

    /// Returns the absolute value, with zero first and second derivatives at zero.
    pub fn abs(self) -> Self {
        let first = if self.value > 0.0 {
            1.0
        } else if self.value < 0.0 {
            -1.0
        } else {
            0.0
        };
        self.unary(libm::fabs(self.value), first, 0.0)
    }

    /// Returns the error function and its propagated derivatives.
    pub fn erf(self) -> Self {
        let first = 2.0 / std::f64::consts::PI.sqrt() * libm::exp(-self.value * self.value);
        let second = -2.0 * self.value * first;
        self.unary(libm::erf(self.value), first, second)
    }

    /// Returns the standard normal density and its propagated derivatives.
    pub fn normal_pdf(self) -> Self {
        let value = libm::exp(-0.5 * self.value * self.value) / std::f64::consts::TAU.sqrt();
        self.unary(
            value,
            -self.value * value,
            (self.value * self.value - 1.0) * value,
        )
    }

    /// Returns the standard normal cumulative distribution and its propagated derivatives.
    pub fn normal_cdf(self) -> Self {
        let value = 0.5 * (1.0 + libm::erf(self.value / std::f64::consts::SQRT_2));
        let density = libm::exp(-0.5 * self.value * self.value) / std::f64::consts::TAU.sqrt();
        self.unary(value, density, -self.value * density)
    }

    /// Returns $\sin(x)$ and its propagated first and second derivatives.
    pub fn sin(self) -> Self {
        let s = libm::sin(self.value);
        let c = libm::cos(self.value);
        self.unary(s, c, -s)
    }

    /// Returns $\cos(x)$ and its propagated first and second derivatives.
    pub fn cos(self) -> Self {
        let s = libm::sin(self.value);
        let c = libm::cos(self.value);
        self.unary(c, -s, -c)
    }

    /// Returns $\operatorname{atan2}(y, x)$ and its propagated first and second derivatives.
    pub fn atan2(self, other: Self) -> Self {
        let y = self.value;
        let x = other.value;
        let r2 = x * x + y * y;
        let v = libm::atan2(y, x);
        if r2 == 0.0 {
            return Self::constant(v);
        }
        let fy = x / r2;
        let fx = -y / r2;
        let r4 = r2 * r2;
        let fyy = -2.0 * x * y / r4;
        let fxx = 2.0 * x * y / r4;
        let fyx = (y * y - x * x) / r4;

        let mut hessian = merge(&self.hessian, &other.hessian, fy, fx);
        let mut variables = self.variables();
        variables.extend(other.variables());
        for first in &variables {
            for second in variables.range(first..) {
                let y1 = self.derivative(first);
                let y2 = self.derivative(second);
                let x1 = other.derivative(first);
                let x2 = other.derivative(second);
                let term = fyy * y1 * y2 + fyx * (y1 * x2 + y2 * x1) + fxx * x1 * x2;
                hessian
                    .entry(ordered_pair(first, second))
                    .and_modify(|current| *current += term)
                    .or_insert(term);
            }
        }
        Self {
            value: v,
            gradient: merge(&self.gradient, &other.gradient, fy, fx),
            hessian,
        }
    }

    fn unary(&self, value: f64, first: f64, second: f64) -> Self {
        let variables = self.variables();
        let gradient = scale(&self.gradient, first);
        let mut hessian = BTreeMap::new();
        for left in &variables {
            for right in variables.range(left..) {
                let current = self.second_derivative(left, right);
                let outer = self.derivative(left) * self.derivative(right);
                hessian.insert(ordered_pair(left, right), first * current + second * outer);
            }
        }
        Self {
            value,
            gradient,
            hessian,
        }
    }

    fn variables(&self) -> BTreeSet<VariableId> {
        let mut variables: BTreeSet<_> = self.gradient.keys().cloned().collect();
        for (first, second) in self.hessian.keys() {
            variables.insert(first.clone());
            variables.insert(second.clone());
        }
        variables
    }
}

fn ordered_pair(first: &VariableId, second: &VariableId) -> (VariableId, VariableId) {
    if first <= second {
        (first.clone(), second.clone())
    } else {
        (second.clone(), first.clone())
    }
}

fn scale<K: Clone + Ord>(entries: &BTreeMap<K, f64>, factor: f64) -> BTreeMap<K, f64> {
    entries
        .iter()
        .map(|(key, value)| (key.clone(), value * factor))
        .collect()
}

fn merge<K: Clone + Ord>(
    left: &BTreeMap<K, f64>,
    right: &BTreeMap<K, f64>,
    left_scale: f64,
    right_scale: f64,
) -> BTreeMap<K, f64> {
    let mut result = scale(left, left_scale);
    for (key, value) in right {
        let increment = value * right_scale;
        result
            .entry(key.clone())
            .and_modify(|current| *current += increment)
            .or_insert(increment);
    }
    result
}

impl crate::sealed::Sealed for Dual2 {}

impl crate::ResidualScalar for Dual2 {
    const SECOND_ORDER: bool = true;

    fn variable(id: VariableId, value: f64) -> Self {
        Self::variable(id, value)
    }

    fn derivative(&self, id: &VariableId) -> f64 {
        self.derivative(id)
    }

    fn second_derivative(&self, first: &VariableId, second: &VariableId) -> f64 {
        self.second_derivative(first, second)
    }
}

impl PartialOrd for Dual2 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.value.partial_cmp(&other.value)
    }
}

impl Real for Dual2 {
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

impl Add for Dual2 {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self {
            value: self.value + rhs.value,
            gradient: merge(&self.gradient, &rhs.gradient, 1.0, 1.0),
            hessian: merge(&self.hessian, &rhs.hessian, 1.0, 1.0),
        }
    }
}

impl Sub for Dual2 {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        Self {
            value: self.value - rhs.value,
            gradient: merge(&self.gradient, &rhs.gradient, 1.0, -1.0),
            hessian: merge(&self.hessian, &rhs.hessian, 1.0, -1.0),
        }
    }
}

impl Mul for Dual2 {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self::Output {
        let mut hessian = merge(&self.hessian, &rhs.hessian, rhs.value, self.value);
        let mut variables = self.variables();
        variables.extend(rhs.variables());
        for first in &variables {
            for second in variables.range(first..) {
                let cross = self.derivative(first) * rhs.derivative(second)
                    + rhs.derivative(first) * self.derivative(second);
                hessian
                    .entry(ordered_pair(first, second))
                    .and_modify(|current| *current += cross)
                    .or_insert(cross);
            }
        }
        Self {
            value: self.value * rhs.value,
            gradient: merge(&self.gradient, &rhs.gradient, rhs.value, self.value),
            hessian,
        }
    }
}

impl Div for Dual2 {
    type Output = Self;

    fn div(self, rhs: Self) -> Self::Output {
        let denominator = rhs.value * rhs.value;
        let mut hessian = merge(
            &self.hessian,
            &rhs.hessian,
            1.0 / rhs.value,
            -self.value / denominator,
        );
        let mut variables = self.variables();
        variables.extend(rhs.variables());
        for first in &variables {
            for second in variables.range(first..) {
                let cross = (self.derivative(first) * rhs.derivative(second)
                    + self.derivative(second) * rhs.derivative(first))
                    / denominator
                    - 2.0 * self.value * rhs.derivative(first) * rhs.derivative(second)
                        / (denominator * rhs.value);
                hessian
                    .entry(ordered_pair(first, second))
                    .and_modify(|current| *current -= cross)
                    .or_insert(-cross);
            }
        }
        Self {
            value: self.value / rhs.value,
            gradient: merge(
                &self.gradient,
                &rhs.gradient,
                1.0 / rhs.value,
                -self.value / denominator,
            ),
            hessian,
        }
    }
}

impl Neg for Dual2 {
    type Output = Self;

    fn neg(self) -> Self::Output {
        Self {
            value: -self.value,
            gradient: scale(&self.gradient, -1.0),
            hessian: scale(&self.hessian, -1.0),
        }
    }
}
