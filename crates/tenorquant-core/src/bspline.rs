//! Clamped B-splines and least-squares fitting with generic coefficients.

use crate::{Error, Matrix, Real, Result, least_squares_svd};

/// A B-spline with explicit knots, coefficients, and polynomial degree.
#[derive(Debug, Clone)]
pub struct BSpline<T: Real> {
    knots: Vec<f64>,
    coefficients: Vec<T>,
    degree: usize,
}

impl<T: Real> BSpline<T> {
    /// Creates a B-spline from validated parts.
    ///
    /// # Errors
    ///
    /// Returns an error for inconsistent dimensions or unsorted, non-finite knots.
    pub fn new(knots: Vec<f64>, coefficients: Vec<T>, degree: usize) -> Result<Self> {
        let expected = knots
            .len()
            .checked_sub(degree + 1)
            .ok_or_else(|| Error::Interpolation("B-spline knot vector is too short".into()))?;
        if degree == 0
            || coefficients.len() != expected
            || coefficients.is_empty()
            || knots.iter().any(|value| !value.is_finite())
            || knots.windows(2).any(|pair| pair.first() > pair.last())
        {
            return Err(Error::Interpolation(
                "invalid B-spline knots, coefficients, or degree".into(),
            ));
        }
        Ok(Self {
            knots,
            coefficients,
            degree,
        })
    }

    /// Fits a clamped B-spline by ordinary least squares on a uniform knot span.
    ///
    /// # Errors
    ///
    /// Returns an error for inconsistent observations, an invalid basis size, rank deficiency, or
    /// an SVD failure. The fit does not form normal equations.
    pub fn least_squares(x: &[f64], y: &[T], degree: usize, basis_count: usize) -> Result<Self> {
        if degree == 0
            || x.len() != y.len()
            || x.len() < 2
            || basis_count < degree + 1
            || basis_count > x.len()
            || x.iter().any(|value| !value.is_finite())
        {
            return Err(Error::Interpolation(
                "invalid B-spline observations, degree, or basis size".into(),
            ));
        }
        let minimum = x.iter().copied().fold(f64::INFINITY, f64::min);
        let maximum = x.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if minimum >= maximum {
            return Err(Error::Interpolation(
                "B-spline observations need more than one distinct x value".into(),
            ));
        }
        let interior = basis_count - degree - 1;
        let mut knots = vec![minimum; degree + 1];
        for index in 1..=interior {
            let fraction = index as f64 / (interior + 1) as f64;
            knots.push(minimum + (maximum - minimum) * fraction);
        }
        knots.extend(vec![maximum; degree + 1]);
        let mut design_values = Vec::with_capacity(x.len() * basis_count);
        for observation in x {
            let basis = basis_values(&knots, degree, *observation)?;
            design_values.extend(basis);
        }
        let design = Matrix::new(x.len(), basis_count, design_values)?;
        let solution = least_squares_svd(&design, y)?;
        Self::new(knots, solution.coefficients, degree)
    }

    /// Returns the knot vector.
    pub fn knots(&self) -> &[f64] {
        &self.knots
    }

    /// Returns the coefficients.
    pub fn coefficients(&self) -> &[T] {
        &self.coefficients
    }

    /// Returns the polynomial degree.
    pub fn degree(&self) -> usize {
        self.degree
    }

    /// Evaluates the B-spline within its knot domain.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-finite query or one outside the knot domain.
    pub fn value(&self, value: f64) -> Result<T> {
        let first = *self.knots.get(self.degree).ok_or_else(bspline_error)?;
        let last = *self
            .knots
            .get(
                self.knots
                    .len()
                    .checked_sub(self.degree + 1)
                    .ok_or_else(bspline_error)?,
            )
            .ok_or_else(bspline_error)?;
        if !value.is_finite() || value < first || value > last {
            return Err(Error::Interpolation(format!(
                "B-spline query {value} is outside [{first}, {last}]"
            )));
        }
        let basis = basis_values(&self.knots, self.degree, value)?;
        let mut result = T::from_f64(0.0);
        for (coefficient, weight) in self.coefficients.iter().zip(basis) {
            result = result + coefficient.clone() * T::from_f64(weight);
        }
        Ok(result)
    }
}

fn basis_values(knots: &[f64], degree: usize, value: f64) -> Result<Vec<f64>> {
    let last = *knots.last().ok_or_else(bspline_error)?;
    let mut level = Vec::new();
    for index in 0..knots.len().saturating_sub(1) {
        let left = *knots.get(index).ok_or_else(bspline_error)?;
        let right = *knots.get(index + 1).ok_or_else(bspline_error)?;
        let inside =
            (left <= value && value < right) || (value == last && left < last && right == last);
        level.push(if inside { 1.0 } else { 0.0 });
    }
    for order in 1..=degree {
        let mut next = Vec::new();
        for index in 0..knots.len().saturating_sub(order + 1) {
            let left_denominator = *knots.get(index + order).ok_or_else(bspline_error)?
                - *knots.get(index).ok_or_else(bspline_error)?;
            let right_denominator = *knots.get(index + order + 1).ok_or_else(bspline_error)?
                - *knots.get(index + 1).ok_or_else(bspline_error)?;
            let left = if left_denominator > 0.0 {
                (value - *knots.get(index).ok_or_else(bspline_error)?) / left_denominator
                    * level.get(index).ok_or_else(bspline_error)?
            } else {
                0.0
            };
            let right = if right_denominator > 0.0 {
                (*knots.get(index + order + 1).ok_or_else(bspline_error)? - value)
                    / right_denominator
                    * level.get(index + 1).ok_or_else(bspline_error)?
            } else {
                0.0
            };
            next.push(left + right);
        }
        level = next;
    }
    Ok(level)
}

fn bspline_error() -> Error {
    Error::Interpolation("B-spline knot or basis index is out of bounds".into())
}
