//! Generic interpolation with explicit extrapolation and derivative-preserving coefficients.

use serde::{Deserialize, Serialize};

use crate::linalg::{get, set, solve_tridiagonal};
use crate::{BSpline, Error, Real, Result};

/// Behaviour outside the first or last interpolation node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Extrapolation {
    /// Return an error.
    Error,
    /// Use the endpoint value.
    Flat,
    /// Use the first or last discrete continuously compounded forward rate.
    FlatForward,
}

#[derive(Debug, Clone, Copy)]
enum Scheme {
    Linear,
    LogLinear,
    LinearZeroRate,
    FlatForward,
    MonotoneConvex,
}

/// Immutable interpolation nodes. Construct them through [`Interpolation`] constructors.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct Nodes<T: Real> {
    x: Vec<f64>,
    y: Vec<T>,
    extrapolation: Extrapolation,
}

impl<T: Real> Nodes<T> {
    fn new(x: Vec<f64>, y: Vec<T>, extrapolation: Extrapolation) -> Result<Self> {
        if x.len() != y.len() || x.len() < 2 {
            return Err(Error::Interpolation(
                "at least two matching x and y nodes are required".into(),
            ));
        }
        if x.iter().any(|value| !value.is_finite())
            || x.windows(2).any(|pair| pair.first() >= pair.last())
            || y.iter().any(|value| !value.value().is_finite())
        {
            return Err(Error::Interpolation(
                "x nodes must be finite and strictly increasing; y nodes must be finite".into(),
            ));
        }
        Ok(Self {
            x,
            y,
            extrapolation,
        })
    }

    fn first(&self) -> Result<(f64, &T)> {
        Ok((
            *self.x.first().ok_or_else(node_error)?,
            self.y.first().ok_or_else(node_error)?,
        ))
    }

    fn last(&self) -> Result<(f64, &T)> {
        Ok((
            *self.x.last().ok_or_else(node_error)?,
            self.y.last().ok_or_else(node_error)?,
        ))
    }

    fn interval(&self, value: f64) -> Result<(usize, usize)> {
        let upper = self.x.partition_point(|node| *node <= value);
        let lower = upper.checked_sub(1).ok_or_else(node_error)?;
        if upper >= self.x.len() {
            return Err(node_error());
        }
        Ok((lower, upper))
    }

    fn pair(&self, index: usize) -> Result<(f64, &T)> {
        Ok((
            *self.x.get(index).ok_or_else(node_error)?,
            self.y.get(index).ok_or_else(node_error)?,
        ))
    }
}

/// A scalar interpolation method over a shared set of nodes.
#[derive(Debug, Clone)]
pub enum Interpolation<T: Real> {
    /// Piecewise linear values.
    Linear(Nodes<T>),
    /// Piecewise linear log discount factors.
    LogLinear(Nodes<T>),
    /// Piecewise linear continuously compounded zero rates.
    LinearZeroRate(Nodes<T>),
    /// Piecewise constant instantaneous forwards between discount-factor nodes.
    FlatForward(Nodes<T>),
    /// Hagan–West quadratic instantaneous forwards with the positivity collar.
    MonotoneConvex(Nodes<T>),
    /// Natural cubic spline values.
    NaturalCubic(CubicSpline<T>),
    /// Cubic spline values with supplied endpoint slopes.
    ClampedCubic(CubicSpline<T>),
    /// Least-squares or directly specified cubic B-spline values.
    BSpline(BSpline<T>),
}

impl<T: Real> Interpolation<T> {
    /// Creates piecewise linear interpolation.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid nodes.
    pub fn linear(x: Vec<f64>, y: Vec<T>, extrapolation: Extrapolation) -> Result<Self> {
        Ok(Self::Linear(Nodes::new(x, y, extrapolation)?))
    }

    /// Creates log-linear discount-factor interpolation. Discount factors must be positive.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid nodes or non-positive discount factors.
    pub fn log_linear(x: Vec<f64>, y: Vec<T>, extrapolation: Extrapolation) -> Result<Self> {
        require_positive(&y)?;
        Ok(Self::LogLinear(Nodes::new(x, y, extrapolation)?))
    }

    /// Creates linear-zero-rate interpolation from positive discount factors and positive times.
    /// An optional origin node `(0, 1)` is supported.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid nodes or discount factors.
    pub fn linear_zero_rate(x: Vec<f64>, y: Vec<T>, extrapolation: Extrapolation) -> Result<Self> {
        require_positive(&y)?;
        require_discount_times(&x)?;
        Ok(Self::LinearZeroRate(Nodes::new(x, y, extrapolation)?))
    }

    /// Creates piecewise-flat-forward interpolation from positive discount factors.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid nodes or discount factors.
    pub fn flat_forward(x: Vec<f64>, y: Vec<T>, extrapolation: Extrapolation) -> Result<Self> {
        require_positive(&y)?;
        require_discount_times(&x)?;
        Ok(Self::FlatForward(Nodes::new(x, y, extrapolation)?))
    }

    /// Creates Hagan–West monotone-convex interpolation.
    ///
    /// The first node must be `(0, 1)`. Every discrete forward must be positive.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid nodes or non-positive discount factors and forwards.
    pub fn monotone_convex(x: Vec<f64>, y: Vec<T>, extrapolation: Extrapolation) -> Result<Self> {
        require_positive(&y)?;
        require_discount_times(&x)?;
        let nodes = Nodes::new(x, y, extrapolation)?;
        let (first_x, first_y) = nodes.first()?;
        if first_x != 0.0 || (first_y.value() - 1.0).abs() > 1e-14 {
            return Err(Error::Interpolation(
                "monotone-convex interpolation requires an origin node (0, 1)".into(),
            ));
        }
        let _ = monotone_forwards(&nodes)?;
        Ok(Self::MonotoneConvex(nodes))
    }

    /// Creates a natural cubic spline.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid nodes or a singular spline system.
    pub fn natural_cubic(x: Vec<f64>, y: Vec<T>, extrapolation: Extrapolation) -> Result<Self> {
        Ok(Self::NaturalCubic(CubicSpline::new(
            x,
            y,
            None,
            extrapolation,
        )?))
    }

    /// Creates a clamped cubic spline with endpoint first derivatives.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid nodes or a singular spline system.
    pub fn clamped_cubic(
        x: Vec<f64>,
        y: Vec<T>,
        slope_start: f64,
        slope_end: f64,
        extrapolation: Extrapolation,
    ) -> Result<Self> {
        Ok(Self::ClampedCubic(CubicSpline::new(
            x,
            y,
            Some((slope_start, slope_end)),
            extrapolation,
        )?))
    }

    /// Creates an interpolation from a B-spline.
    pub fn from_b_spline(spline: BSpline<T>) -> Self {
        Self::BSpline(spline)
    }

    /// Evaluates the interpolation at `value`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid domains, extrapolation set to [`Extrapolation::Error`], or a
    /// non-positive discrete forward in monotone-convex construction.
    pub fn value(&self, value: f64) -> Result<T> {
        if !value.is_finite() {
            return Err(Error::Interpolation("query must be finite".into()));
        }
        match self {
            Self::Linear(nodes) => node_value(Scheme::Linear, nodes, value),
            Self::LogLinear(nodes) => node_value(Scheme::LogLinear, nodes, value),
            Self::LinearZeroRate(nodes) => node_value(Scheme::LinearZeroRate, nodes, value),
            Self::FlatForward(nodes) => node_value(Scheme::FlatForward, nodes, value),
            Self::MonotoneConvex(nodes) => node_value(Scheme::MonotoneConvex, nodes, value),
            Self::NaturalCubic(spline) | Self::ClampedCubic(spline) => spline.value(value),
            Self::BSpline(spline) => spline.value(value),
        }
    }

    /// Evaluates the continuously compounded instantaneous forward rate `-d/dt ln D(t)` at
    /// `value` for discount-factor interpolation schemes.
    ///
    /// # Errors
    ///
    /// Returns an error for non-discount schemes, non-finite queries, or disallowed extrapolation.
    pub fn instantaneous_forward(&self, value: f64) -> Result<T> {
        if !value.is_finite() {
            return Err(Error::Interpolation("query must be finite".into()));
        }
        match self {
            Self::LogLinear(nodes) | Self::FlatForward(nodes) => discrete_forward_at(nodes, value),
            Self::LinearZeroRate(nodes) => linear_zero_instantaneous_forward(nodes, value),
            Self::MonotoneConvex(nodes) => monotone_convex_instantaneous_forward(nodes, value),
            Self::Linear(_) | Self::NaturalCubic(_) | Self::ClampedCubic(_) | Self::BSpline(_) => {
                Err(Error::Interpolation(
                    "instantaneous forward applies only to discount-factor interpolators".into(),
                ))
            }
        }
    }
}

fn node_value<T: Real>(scheme: Scheme, nodes: &Nodes<T>, value: f64) -> Result<T> {
    let (first_x, first_y) = nodes.first()?;
    if value == first_x {
        return Ok(first_y.clone());
    }
    let (last_x, last_y) = nodes.last()?;
    if value == last_x {
        return Ok(last_y.clone());
    }
    if value < first_x || value > last_x {
        return extrapolate(scheme, nodes, value);
    }
    let (lower, upper) = nodes.interval(value)?;
    let (x0, y0) = nodes.pair(lower)?;
    let (x1, y1) = nodes.pair(upper)?;
    let width = x1 - x0;
    let ratio = (value - x0) / width;
    let fraction = T::from_f64(ratio);
    match scheme {
        Scheme::Linear => Ok(y0.clone() + (y1.clone() - y0.clone()) * fraction),
        Scheme::LogLinear => {
            let log_value = y0.clone().ln()? + (y1.clone().ln()? - y0.clone().ln()?) * fraction;
            Ok(log_value.exp())
        }
        Scheme::LinearZeroRate => {
            let z0 = zero_rate(y0, x0)?;
            let z1 = zero_rate(y1, x1)?;
            let zero = z0.clone() + (z1 - z0) * fraction;
            Ok((-zero * T::from_f64(value)).exp())
        }
        Scheme::FlatForward => {
            let integrated0 = -y0.clone().ln()?;
            let integrated1 = -y1.clone().ln()?;
            let forward = (integrated1 - integrated0.clone()) / T::from_f64(width);
            Ok((-(integrated0 + forward * T::from_f64(value - x0))).exp())
        }
        Scheme::MonotoneConvex => monotone_convex_value(nodes, lower, value),
    }
}

fn extrapolate<T: Real>(scheme: Scheme, nodes: &Nodes<T>, value: f64) -> Result<T> {
    let (first_x, first_y) = nodes.first()?;
    let (last_x, last_y) = nodes.last()?;
    match nodes.extrapolation {
        Extrapolation::Error => Err(Error::Interpolation(format!(
            "query {value} is outside [{first_x}, {last_x}]"
        ))),
        Extrapolation::Flat => Ok(if value < first_x {
            first_y.clone()
        } else {
            last_y.clone()
        }),
        Extrapolation::FlatForward => {
            if matches!(scheme, Scheme::Linear) {
                return Err(Error::Interpolation(
                    "flat-forward extrapolation applies only to discount curves".into(),
                ));
            }
            let integrated_first = -first_y.clone().ln()?;
            let integrated_last = -last_y.clone().ln()?;
            let (forward, integrated) = if value < first_x {
                let (next_x, next_y) = nodes.pair(1)?;
                let integrated_next = -next_y.clone().ln()?;
                (
                    (integrated_next - integrated_first.clone()) / T::from_f64(next_x - first_x),
                    integrated_first,
                )
            } else {
                let previous = nodes.x.len().checked_sub(2).ok_or_else(node_error)?;
                let (previous_x, previous_y) = nodes.pair(previous)?;
                let integrated_previous = -previous_y.clone().ln()?;
                (
                    (integrated_last.clone() - integrated_previous)
                        / T::from_f64(last_x - previous_x),
                    integrated_last,
                )
            };
            let base_x = if value < first_x { 0.0 } else { last_x };
            Ok((-(integrated + forward * T::from_f64(value - base_x))).exp())
        }
    }
}

fn monotone_convex_value<T: Real>(nodes: &Nodes<T>, interval: usize, value: f64) -> Result<T> {
    let (x0, df0) = nodes.pair(interval)?;
    let (x1, df1) = nodes.pair(interval + 1)?;
    let y0 = -df0.clone().ln()?;
    let y1 = -df1.clone().ln()?;
    let width = x1 - x0;
    let discrete = (y1 - y0.clone()) / T::from_f64(width);
    if discrete.value() <= 0.0 {
        return Err(Error::Interpolation(
            "monotone-convex interpolation requires positive discrete forwards".into(),
        ));
    }
    let forwards = monotone_forwards(nodes)?;
    let g0 = get(&forwards, interval)?.clone() - discrete.clone();
    let g1 = get(&forwards, interval + 1)?.clone() - discrete.clone();
    let ratio = (value - x0) / width;
    let integrated_deviation = monotone_convex_integrated_deviation(&g0, &g1, ratio);
    let integrated =
        y0 + discrete * T::from_f64(value - x0) + integrated_deviation * T::from_f64(width);
    Ok((-integrated).exp())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MonotoneConvexZone {
    Flat,
    BasicQuadratic,
    FlatLeft,
    FlatRight,
    HumpedExtremum,
}

fn classify_monotone_convex_zone(g0: f64, g1: f64) -> MonotoneConvexZone {
    if g0 == 0.0 && g1 == 0.0 {
        MonotoneConvexZone::Flat
    } else if (g0 > 0.0 && g1 > 0.0) || (g0 < 0.0 && g1 < 0.0) {
        MonotoneConvexZone::HumpedExtremum
    } else if (g0 >= 0.0 && g1 <= 0.0 && (g0 == 0.0 || -g1 > 2.0 * g0))
        || (g0 <= 0.0 && g1 >= 0.0 && (g0 == 0.0 || g1 > -2.0 * g0))
    {
        MonotoneConvexZone::FlatLeft
    } else if (g0 > 0.0 && g1 <= 0.0 && (g1 == 0.0 || g0 > -2.0 * g1))
        || (g0 < 0.0 && g1 >= 0.0 && (g1 == 0.0 || -g0 > 2.0 * g1))
    {
        MonotoneConvexZone::FlatRight
    } else {
        MonotoneConvexZone::BasicQuadratic
    }
}

fn monotone_convex_integrated_deviation<T: Real>(g0: &T, g1: &T, ratio: f64) -> T {
    let x = T::from_f64(ratio);
    match classify_monotone_convex_zone(g0.value(), g1.value()) {
        MonotoneConvexZone::Flat => T::from_f64(0.0),
        MonotoneConvexZone::BasicQuadratic => {
            let sq = ratio * ratio;
            let cu = sq * ratio;
            g0.clone() * T::from_f64(ratio - 2.0 * sq + cu) + g1.clone() * T::from_f64(cu - sq)
        }
        MonotoneConvexZone::FlatLeft => {
            let eta = (g1.clone() + g0.clone() * T::from_f64(2.0)) / (g1.clone() - g0.clone());
            if ratio <= eta.value() {
                g0.clone() * x
            } else {
                let dx = x.clone() - eta.clone();
                let one_minus_eta = T::from_f64(1.0) - eta;
                g0.clone() * x
                    + (g1.clone() - g0.clone()) * dx.clone() * dx.clone() * dx
                        / (one_minus_eta.clone() * one_minus_eta * T::from_f64(3.0))
            }
        }
        MonotoneConvexZone::FlatRight => {
            let eta = g1.clone() * T::from_f64(3.0) / (g1.clone() - g0.clone());
            if ratio <= eta.value() && eta.value() > 0.0 {
                let x_sq = ratio * ratio;
                let x_cu = x_sq * ratio;
                let poly = x.clone() - T::from_f64(x_sq) / eta.clone()
                    + T::from_f64(x_cu / 3.0) / (eta.clone() * eta);
                g1.clone() * x + (g0.clone() - g1.clone()) * poly
            } else {
                g1.clone() * x + (g0.clone() - g1.clone()) * eta / T::from_f64(3.0)
            }
        }
        MonotoneConvexZone::HumpedExtremum => {
            let sum = g0.clone() + g1.clone();
            let eta = g1.clone() / sum.clone();
            let a = -(g0.clone() * g1.clone()) / sum;
            if ratio <= eta.value() {
                let x_sq = ratio * ratio;
                let x_cu = x_sq * ratio;
                let poly = x.clone() - T::from_f64(x_sq) / eta.clone()
                    + T::from_f64(x_cu / 3.0) / (eta.clone() * eta);
                a.clone() * x + (g0.clone() - a) * poly
            } else {
                let dx = x.clone() - eta.clone();
                let one_minus_eta = T::from_f64(1.0) - eta.clone();
                a.clone() * x
                    + (g0.clone() - a.clone()) * eta / T::from_f64(3.0)
                    + (g1.clone() - a) * dx.clone() * dx.clone() * dx
                        / (one_minus_eta.clone() * one_minus_eta * T::from_f64(3.0))
            }
        }
    }
}

fn monotone_convex_deviation<T: Real>(g0: &T, g1: &T, ratio: f64) -> T {
    let x = T::from_f64(ratio);
    match classify_monotone_convex_zone(g0.value(), g1.value()) {
        MonotoneConvexZone::Flat => T::from_f64(0.0),
        MonotoneConvexZone::BasicQuadratic => {
            let sq = ratio * ratio;
            g0.clone() * T::from_f64(1.0 - 4.0 * ratio + 3.0 * sq)
                + g1.clone() * T::from_f64(-2.0 * ratio + 3.0 * sq)
        }
        MonotoneConvexZone::FlatLeft => {
            let eta = (g1.clone() + g0.clone() * T::from_f64(2.0)) / (g1.clone() - g0.clone());
            if ratio <= eta.value() {
                g0.clone()
            } else {
                let u = (x - eta.clone()) / (T::from_f64(1.0) - eta);
                g0.clone() + (g1.clone() - g0.clone()) * u.clone() * u
            }
        }
        MonotoneConvexZone::FlatRight => {
            let eta = g1.clone() * T::from_f64(3.0) / (g1.clone() - g0.clone());
            if ratio <= eta.value() && eta.value() > 0.0 {
                let u = (eta.clone() - x) / eta;
                g1.clone() + (g0.clone() - g1.clone()) * u.clone() * u
            } else {
                g1.clone()
            }
        }
        MonotoneConvexZone::HumpedExtremum => {
            let sum = g0.clone() + g1.clone();
            let eta = g1.clone() / sum.clone();
            let a = -(g0.clone() * g1.clone()) / sum;
            if ratio <= eta.value() {
                let u = (eta.clone() - x) / eta;
                a.clone() + (g0.clone() - a) * u.clone() * u
            } else {
                let u = (x - eta.clone()) / (T::from_f64(1.0) - eta);
                a.clone() + (g1.clone() - a) * u.clone() * u
            }
        }
    }
}

fn discrete_forward_at<T: Real>(nodes: &Nodes<T>, value: f64) -> Result<T> {
    let (first_x, _) = nodes.first()?;
    let (last_x, _) = nodes.last()?;
    if value < first_x || value > last_x {
        return match nodes.extrapolation {
            Extrapolation::Error => Err(Error::Interpolation(format!(
                "query {value} is outside [{first_x}, {last_x}]"
            ))),
            Extrapolation::Flat => Ok(T::from_f64(0.0)),
            Extrapolation::FlatForward => {
                let interval = if value < first_x {
                    0
                } else {
                    nodes.x.len().saturating_sub(2)
                };
                interval_discrete_forward(nodes, interval)
            }
        };
    }
    let interval = if value == last_x {
        nodes.x.len().saturating_sub(2)
    } else {
        nodes.interval(value)?.0
    };
    interval_discrete_forward(nodes, interval)
}

fn interval_discrete_forward<T: Real>(nodes: &Nodes<T>, interval: usize) -> Result<T> {
    let (x0, df0) = nodes.pair(interval)?;
    let (x1, df1) = nodes.pair(interval + 1)?;
    Ok((-df1.clone().ln()? + df0.clone().ln()?) / T::from_f64(x1 - x0))
}

fn linear_zero_instantaneous_forward<T: Real>(nodes: &Nodes<T>, value: f64) -> Result<T> {
    let (first_x, _) = nodes.first()?;
    let (last_x, _) = nodes.last()?;
    if value < first_x || value > last_x {
        return discrete_forward_at(nodes, value);
    }
    let interval = if value == last_x {
        nodes.x.len().saturating_sub(2)
    } else {
        nodes.interval(value)?.0
    };
    let (x0, y0) = nodes.pair(interval)?;
    let (x1, y1) = nodes.pair(interval + 1)?;
    let z0 = zero_rate(y0, x0)?;
    let z1 = zero_rate(y1, x1)?;
    let slope = (z1 - z0.clone()) / T::from_f64(x1 - x0);
    let zero = z0 + slope.clone() * T::from_f64(value - x0);
    Ok(zero + slope * T::from_f64(value))
}

fn monotone_convex_instantaneous_forward<T: Real>(nodes: &Nodes<T>, value: f64) -> Result<T> {
    let (first_x, _) = nodes.first()?;
    let (last_x, _) = nodes.last()?;
    let forwards = monotone_forwards(nodes)?;
    if value == first_x {
        return Ok(get(&forwards, 0)?.clone());
    }
    if value == last_x {
        return Ok(get(&forwards, forwards.len() - 1)?.clone());
    }
    if value < first_x || value > last_x {
        return discrete_forward_at(nodes, value);
    }
    let (interval, _) = nodes.interval(value)?;
    let (x0, _) = nodes.pair(interval)?;
    let (x1, _) = nodes.pair(interval + 1)?;
    let discrete = interval_discrete_forward(nodes, interval)?;
    let g0 = get(&forwards, interval)?.clone() - discrete.clone();
    let g1 = get(&forwards, interval + 1)?.clone() - discrete.clone();
    let ratio = (value - x0) / (x1 - x0);
    Ok(discrete + monotone_convex_deviation(&g0, &g1, ratio))
}

fn monotone_forwards<T: Real>(nodes: &Nodes<T>) -> Result<Vec<T>> {
    let count = nodes.x.len();
    let mut discrete = Vec::with_capacity(count.saturating_sub(1));
    for interval in 0..count.saturating_sub(1) {
        let (x0, df0) = nodes.pair(interval)?;
        let (x1, df1) = nodes.pair(interval + 1)?;
        let y0 = -df0.clone().ln()?;
        let y1 = -df1.clone().ln()?;
        let forward = (y1 - y0) / T::from_f64(x1 - x0);
        if forward.value() <= 0.0 {
            return Err(Error::Interpolation(
                "monotone-convex interpolation requires positive discrete forwards".into(),
            ));
        }
        discrete.push(forward);
    }
    let mut forwards = vec![T::from_f64(0.0); count];
    for index in 1..count.saturating_sub(1) {
        let previous_x = *nodes.x.get(index - 1).ok_or_else(node_error)?;
        let current_x = *nodes.x.get(index).ok_or_else(node_error)?;
        let next_x = *nodes.x.get(index + 1).ok_or_else(node_error)?;
        let previous_width = current_x - previous_x;
        let next_width = next_x - current_x;
        let current = (get(&discrete, index)?.clone() * T::from_f64(previous_width)
            + get(&discrete, index - 1)?.clone() * T::from_f64(next_width))
            / T::from_f64(previous_width + next_width);
        let maximum = if get(&discrete, index - 1)?.value() <= get(&discrete, index)?.value() {
            get(&discrete, index - 1)?.clone() * T::from_f64(2.0)
        } else {
            get(&discrete, index)?.clone() * T::from_f64(2.0)
        };
        *forwards.get_mut(index).ok_or_else(node_error)? = clamp_positive(current, maximum);
    }
    if count > 2 {
        let first = get(&discrete, 0)?.clone()
            - (get(&forwards, 1)?.clone() - get(&discrete, 0)?.clone()) * T::from_f64(0.5);
        *forwards.first_mut().ok_or_else(node_error)? =
            clamp_positive(first, get(&discrete, 0)?.clone() * T::from_f64(2.0));
        let last_index = count - 1;
        let last_discrete = discrete.len() - 1;
        let last = get(&discrete, last_discrete)?.clone()
            - (get(&forwards, last_index - 1)?.clone() - get(&discrete, last_discrete)?.clone())
                * T::from_f64(0.5);
        *forwards.get_mut(last_index).ok_or_else(node_error)? = clamp_positive(
            last,
            get(&discrete, last_discrete)?.clone() * T::from_f64(2.0),
        );
    } else {
        *forwards.first_mut().ok_or_else(node_error)? = get(&discrete, 0)?.clone();
        *forwards.last_mut().ok_or_else(node_error)? = get(&discrete, 0)?.clone();
    }
    Ok(forwards)
}

fn clamp_positive<T: Real>(value: T, maximum: T) -> T {
    if value.value() < 0.0 {
        T::from_f64(0.0)
    } else if value.value() > maximum.value() {
        maximum
    } else {
        value
    }
}

/// A natural or clamped cubic spline with derivative-preserving second derivatives.
#[derive(Debug, Clone)]
pub struct CubicSpline<T: Real> {
    nodes: Nodes<T>,
    second: Vec<T>,
}

impl<T: Real> CubicSpline<T> {
    fn new(
        x: Vec<f64>,
        y: Vec<T>,
        slopes: Option<(f64, f64)>,
        extrapolation: Extrapolation,
    ) -> Result<Self> {
        if extrapolation == Extrapolation::FlatForward {
            return Err(Error::Interpolation(
                "flat-forward extrapolation is not defined for value splines".into(),
            ));
        }
        let nodes = Nodes::new(x, y, extrapolation)?;
        let count = nodes.x.len();
        let mut lower = vec![T::from_f64(0.0); count.saturating_sub(1)];
        let mut diagonal = vec![T::from_f64(0.0); count];
        let mut upper = vec![T::from_f64(0.0); count.saturating_sub(1)];
        let mut right = vec![T::from_f64(0.0); count];
        for index in 1..count.saturating_sub(1) {
            let previous_width = *nodes.x.get(index).ok_or_else(node_error)?
                - *nodes.x.get(index - 1).ok_or_else(node_error)?;
            let next_width = *nodes.x.get(index + 1).ok_or_else(node_error)?
                - *nodes.x.get(index).ok_or_else(node_error)?;
            set(&mut lower, index - 1, T::from_f64(previous_width))?;
            set(
                &mut diagonal,
                index,
                T::from_f64(2.0 * (previous_width + next_width)),
            )?;
            set(&mut upper, index, T::from_f64(next_width))?;
            let next_slope = (nodes.y.get(index + 1).ok_or_else(node_error)?.clone()
                - nodes.y.get(index).ok_or_else(node_error)?.clone())
                / T::from_f64(next_width);
            let previous_slope = (nodes.y.get(index).ok_or_else(node_error)?.clone()
                - nodes.y.get(index - 1).ok_or_else(node_error)?.clone())
                / T::from_f64(previous_width);
            set(
                &mut right,
                index,
                (next_slope - previous_slope) * T::from_f64(6.0),
            )?;
        }
        let last = count - 1;
        if let Some((slope_start, slope_end)) = slopes {
            let first_width = *nodes.x.get(1).ok_or_else(node_error)?
                - *nodes.x.first().ok_or_else(node_error)?;
            set(&mut diagonal, 0, T::from_f64(2.0 * first_width))?;
            set(&mut upper, 0, T::from_f64(first_width))?;
            let first_slope = (nodes.y.get(1).ok_or_else(node_error)?.clone()
                - nodes.y.first().ok_or_else(node_error)?.clone())
                / T::from_f64(first_width);
            set(
                &mut right,
                0,
                (first_slope - T::from_f64(slope_start)) * T::from_f64(6.0),
            )?;
            let last_width = *nodes.x.get(last).ok_or_else(node_error)?
                - *nodes.x.get(last - 1).ok_or_else(node_error)?;
            set(&mut lower, last - 1, T::from_f64(last_width))?;
            set(&mut diagonal, last, T::from_f64(2.0 * last_width))?;
            let last_slope = (nodes.y.get(last).ok_or_else(node_error)?.clone()
                - nodes.y.get(last - 1).ok_or_else(node_error)?.clone())
                / T::from_f64(last_width);
            set(
                &mut right,
                last,
                (T::from_f64(slope_end) - last_slope) * T::from_f64(6.0),
            )?;
        } else {
            set(&mut diagonal, 0, T::from_f64(1.0))?;
            set(&mut diagonal, last, T::from_f64(1.0))?;
        }
        let second = solve_tridiagonal(&lower, &diagonal, &upper, &right)?;
        Ok(Self { nodes, second })
    }

    /// Evaluates the spline.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid query or disallowed extrapolation.
    pub fn value(&self, value: f64) -> Result<T> {
        if !value.is_finite() {
            return Err(Error::Interpolation("query must be finite".into()));
        }
        let (first_x, first_y) = self.nodes.first()?;
        if value == first_x {
            return Ok(first_y.clone());
        }
        let (last_x, last_y) = self.nodes.last()?;
        if value == last_x {
            return Ok(last_y.clone());
        }
        if value < first_x || value > last_x {
            return match self.nodes.extrapolation {
                Extrapolation::Error => Err(Error::Interpolation(format!(
                    "query {value} is outside [{first_x}, {last_x}]"
                ))),
                Extrapolation::Flat => Ok(if value < first_x {
                    first_y.clone()
                } else {
                    last_y.clone()
                }),
                Extrapolation::FlatForward => Err(Error::Interpolation(
                    "flat-forward extrapolation is not defined for cubic splines".into(),
                )),
            };
        }
        let (lower, upper) = self.nodes.interval(value)?;
        let (x0, y0) = self.nodes.pair(lower)?;
        let (x1, y1) = self.nodes.pair(upper)?;
        let width = x1 - x0;
        let left = (x1 - value) / width;
        let right = (value - x0) / width;
        let left_cubic = (left * left * left - left) * width * width / 6.0;
        let right_cubic = (right * right * right - right) * width * width / 6.0;
        Ok(y0.clone() * T::from_f64(left)
            + y1.clone() * T::from_f64(right)
            + get(&self.second, lower)?.clone() * T::from_f64(left_cubic)
            + get(&self.second, upper)?.clone() * T::from_f64(right_cubic))
    }
}

fn require_positive<T: Real>(values: &[T]) -> Result<()> {
    if values.iter().any(|value| value.value() <= 0.0) {
        Err(Error::Interpolation(
            "discount factors must be strictly positive".into(),
        ))
    } else {
        Ok(())
    }
}

fn require_discount_times(values: &[f64]) -> Result<()> {
    if values.iter().any(|value| *value < 0.0) {
        Err(Error::Interpolation(
            "discount-curve times cannot be negative".into(),
        ))
    } else {
        Ok(())
    }
}

fn zero_rate<T: Real>(discount: &T, time: f64) -> Result<T> {
    if time == 0.0 {
        Ok(T::from_f64(0.0))
    } else {
        Ok(-discount.clone().ln()? / T::from_f64(time))
    }
}

fn node_error() -> Error {
    Error::Interpolation("interpolation node is missing".into())
}
