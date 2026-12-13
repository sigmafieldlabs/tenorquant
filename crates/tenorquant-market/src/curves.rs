//! Curve specifications, node/line curves, and immutable curve wrappers.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{
    BSpline, Currency, Date, DayCount, DayCountContext, Extrapolation, Interpolation, Real,
};

use crate::{Curve, CurveId, Error, Result};

/// The meaning of values returned by a curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CurveValueKind {
    /// Discount factors.
    DiscountFactor,
    /// Survival probabilities.
    SurvivalProbability,
    /// Arbitrary line values such as spreads.
    Line,
}

/// Interpolation configuration held by a curve specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum InterpolationMethod {
    /// Piecewise linear values.
    Linear,
    /// Log-linear discount factors.
    LogLinear,
    /// Linear continuously compounded zero rates.
    LinearZeroRate,
    /// Piecewise-flat instantaneous forwards.
    FlatForward,
    /// Hagan–West monotone convex.
    MonotoneConvex,
    /// Natural cubic spline.
    NaturalCubic,
    /// Clamped cubic spline with endpoint slopes.
    ClampedCubic {
        /// Slope at the first node.
        start_slope: f64,
        /// Slope at the last node.
        end_slope: f64,
    },
    /// Least-squares B-spline.
    BSpline {
        /// Polynomial degree.
        degree: usize,
        /// Number of basis functions.
        basis_count: usize,
    },
}

/// A versioned node-curve specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CurveSpec {
    /// Format version, currently 1.
    pub schema_version: u32,
    /// Curve identifier.
    pub id: CurveId,
    /// Optional curve currency.
    pub currency: Option<Currency>,
    /// Valuation date used to convert node dates to times.
    pub valuation_date: Date,
    /// Node dates in strictly increasing order.
    pub nodes: Vec<Date>,
    /// Interpolation method and configuration.
    pub interpolation: InterpolationMethod,
    /// Extrapolation behaviour.
    pub extrapolation: Extrapolation,
    /// Day count used to convert dates to year fractions.
    pub day_count: DayCount,
    /// Meaning of node values.
    pub kind: CurveValueKind,
}

impl CurveSpec {
    /// Converts node dates to year fractions using the specification's day count.
    ///
    /// # Errors
    ///
    /// Propagates day-count errors.
    pub fn times(&self) -> Result<Vec<f64>> {
        self.nodes
            .iter()
            .map(|date| {
                self.day_count
                    .year_fraction(self.valuation_date, *date, DayCountContext::default())
                    .map_err(Error::from)
            })
            .collect()
    }
}

/// A curve with one continuously compounded rate.
pub struct ConstantCurve<T: Real> {
    valuation: Date,
    rate: T,
    day_count: DayCount,
}

impl<T: Real> ConstantCurve<T> {
    /// Creates a constant continuously compounded curve.
    pub fn new(valuation: Date, rate: T, day_count: DayCount) -> Self {
        Self {
            valuation,
            rate,
            day_count,
        }
    }
}

impl<T: Real> Curve<T> for ConstantCurve<T> {
    fn valuation_date(&self) -> Date {
        self.valuation
    }

    fn day_count(&self) -> Option<DayCount> {
        Some(self.day_count)
    }

    fn value(&self, date: Date) -> Result<T> {
        let fraction =
            self.day_count
                .year_fraction(self.valuation, date, DayCountContext::default())?;
        Ok((-self.rate.clone() * T::from_f64(fraction)).exp())
    }
}

/// A curve built from interpolation and a vector of node parameters.
pub struct NodeCurve<T: Real> {
    spec: CurveSpec,
    interpolation: Interpolation<T>,
}

impl<T: Real> NodeCurve<T> {
    /// Builds a node curve from a specification and matching node parameters.
    ///
    /// # Errors
    ///
    /// Returns an error for unsupported schema, inconsistent dimensions, invalid nodes, or an
    /// interpolation-domain failure.
    pub fn new(spec: CurveSpec, parameters: Vec<T>) -> Result<Self> {
        if spec.schema_version != 1 {
            return Err(Error::InvalidSpecification(format!(
                "unsupported curve schema {}",
                spec.schema_version
            )));
        }
        if spec.nodes.len() != parameters.len() {
            return Err(Error::InvalidSpecification(format!(
                "{} has {} nodes but {} parameters",
                spec.id,
                spec.nodes.len(),
                parameters.len()
            )));
        }
        let times = spec.times()?;
        let interpolation = match &spec.interpolation {
            InterpolationMethod::Linear => {
                Interpolation::linear(times, parameters, spec.extrapolation)
            }
            InterpolationMethod::LogLinear => {
                Interpolation::log_linear(times, parameters, spec.extrapolation)
            }
            InterpolationMethod::LinearZeroRate => {
                Interpolation::linear_zero_rate(times, parameters, spec.extrapolation)
            }
            InterpolationMethod::FlatForward => {
                Interpolation::flat_forward(times, parameters, spec.extrapolation)
            }
            InterpolationMethod::MonotoneConvex => {
                Interpolation::monotone_convex(times, parameters, spec.extrapolation)
            }
            InterpolationMethod::NaturalCubic => {
                Interpolation::natural_cubic(times, parameters, spec.extrapolation)
            }
            InterpolationMethod::ClampedCubic {
                start_slope,
                end_slope,
            } => Interpolation::clamped_cubic(
                times,
                parameters,
                *start_slope,
                *end_slope,
                spec.extrapolation,
            ),
            InterpolationMethod::BSpline { .. } => {
                return Err(Error::InvalidSpecification(
                    "B-spline curves are built with least_squares_curve".into(),
                ));
            }
        }?;
        Ok(Self {
            spec,
            interpolation,
        })
    }

    /// Builds a least-squares B-spline curve from a specification and observations.
    ///
    /// # Errors
    ///
    /// Propagates specification and fitting errors.
    pub fn least_squares_curve(spec: CurveSpec, parameters: Vec<T>) -> Result<Self> {
        let InterpolationMethod::BSpline {
            degree,
            basis_count,
        } = spec.interpolation
        else {
            return Err(Error::InvalidSpecification(
                "least_squares_curve requires a B-spline specification".into(),
            ));
        };
        if spec.nodes.len() != parameters.len() {
            return Err(Error::InvalidSpecification(
                "B-spline nodes and parameters have different lengths".into(),
            ));
        }
        let times = spec.times()?;
        let spline = BSpline::least_squares(&times, &parameters, degree, basis_count)?;
        Ok(Self {
            spec,
            interpolation: Interpolation::from_b_spline(spline),
        })
    }

    /// Returns the curve specification.
    pub fn spec(&self) -> &CurveSpec {
        &self.spec
    }
}

impl<T: Real> Curve<T> for NodeCurve<T> {
    fn valuation_date(&self) -> Date {
        self.spec.valuation_date
    }

    fn value_kind(&self) -> CurveValueKind {
        self.spec.kind
    }

    fn node_dates(&self) -> Option<Vec<Date>> {
        Some(self.spec.nodes.clone())
    }

    fn day_count(&self) -> Option<DayCount> {
        Some(self.spec.day_count)
    }

    fn value(&self, date: Date) -> Result<T> {
        let time = self.spec.day_count.year_fraction(
            self.spec.valuation_date,
            date,
            DayCountContext::default(),
        )?;
        Ok(self.interpolation.value(time)?)
    }
}

/// A line curve using the same node representation.
pub type LineCurve<T> = NodeCurve<T>;

/// A product of two discount or survival curves.
pub struct ProductCurve<T: Real> {
    base: Arc<dyn Curve<T>>,
    other: Arc<dyn Curve<T>>,
}

impl<T: Real> ProductCurve<T> {
    /// Creates a product curve with matching valuation dates.
    ///
    /// # Errors
    ///
    /// Returns an error for mismatched valuation dates or non-DF inputs.
    pub fn new(base: Arc<dyn Curve<T>>, other: Arc<dyn Curve<T>>) -> Result<Self> {
        if base.valuation_date() != other.valuation_date()
            || base.value_kind() == CurveValueKind::Line
            || other.value_kind() == CurveValueKind::Line
        {
            return Err(Error::InvalidSpecification(
                "product curves need matching valuation dates and DF-like inputs".into(),
            ));
        }
        Ok(Self { base, other })
    }
}

impl<T: Real> Curve<T> for ProductCurve<T> {
    fn valuation_date(&self) -> Date {
        self.base.valuation_date()
    }

    fn value_kind(&self) -> CurveValueKind {
        self.base.value_kind()
    }

    fn value(&self, date: Date) -> Result<T> {
        Ok(self.base.value(date)? * self.other.value(date)?)
    }
}

/// Cross-currency collateral discount curve implied by inverse-pair covered-interest parity:
/// `P_{ccy, coll}(0, t) = P_{ccy, ccy}(0, t) * P_{coll, coll}(0, t) / P_{coll, ccy}(0, t)`.
pub struct ImpliedCollateralCurve<T: Real> {
    cashflow_domestic: Arc<dyn Curve<T>>,
    collateral_domestic: Arc<dyn Curve<T>>,
    collateral_in_cashflow: Arc<dyn Curve<T>>,
}

impl<T: Real> ImpliedCollateralCurve<T> {
    /// Creates an implied cross-currency collateral discount curve from matching-date DF curves.
    ///
    /// # Errors
    ///
    /// Returns an error if valuation dates differ or any input is a line curve.
    pub fn new(
        cashflow_domestic: Arc<dyn Curve<T>>,
        collateral_domestic: Arc<dyn Curve<T>>,
        collateral_in_cashflow: Arc<dyn Curve<T>>,
    ) -> Result<Self> {
        let val = cashflow_domestic.valuation_date();
        if collateral_domestic.valuation_date() != val
            || collateral_in_cashflow.valuation_date() != val
            || cashflow_domestic.value_kind() == CurveValueKind::Line
            || collateral_domestic.value_kind() == CurveValueKind::Line
            || collateral_in_cashflow.value_kind() == CurveValueKind::Line
        {
            return Err(Error::InvalidSpecification(
                "implied collateral curves require matching valuation dates and DF curves".into(),
            ));
        }
        Ok(Self {
            cashflow_domestic,
            collateral_domestic,
            collateral_in_cashflow,
        })
    }
}

impl<T: Real> Curve<T> for ImpliedCollateralCurve<T> {
    fn valuation_date(&self) -> Date {
        self.cashflow_domestic.valuation_date()
    }

    fn value_kind(&self) -> CurveValueKind {
        CurveValueKind::DiscountFactor
    }

    fn day_count(&self) -> Option<DayCount> {
        self.cashflow_domestic.day_count()
    }

    fn value(&self, date: Date) -> Result<T> {
        Ok(
            self.cashflow_domestic.value(date)? * self.collateral_domestic.value(date)?
                / self.collateral_in_cashflow.value(date)?,
        )
    }
}

/// A curve shifted in continuously compounded zero-rate space.
pub struct ShiftedCurve<T: Real> {
    base: Arc<dyn Curve<T>>,
    shift: T,
}

impl<T: Real> ShiftedCurve<T> {
    /// Creates a curve with a parallel zero-rate shift as a decimal.
    pub fn new(base: Arc<dyn Curve<T>>, shift: T) -> Self {
        Self { base, shift }
    }
}

impl<T: Real> Curve<T> for ShiftedCurve<T> {
    fn valuation_date(&self) -> Date {
        self.base.valuation_date()
    }

    fn value_kind(&self) -> CurveValueKind {
        self.base.value_kind()
    }

    fn node_dates(&self) -> Option<Vec<Date>> {
        self.base.node_dates()
    }

    fn day_count(&self) -> Option<DayCount> {
        self.base.day_count()
    }

    fn value(&self, date: Date) -> Result<T> {
        let fraction = DayCount::Act365F.year_fraction(
            self.base.valuation_date(),
            date,
            DayCountContext::default(),
        )?;
        Ok(self.base.value(date)? * (-self.shift.clone() * T::from_f64(fraction)).exp())
    }
}

/// A curve rolled to a later valuation date with its original shape.
pub struct RolledCurve<T: Real> {
    base: Arc<dyn Curve<T>>,
    valuation: Date,
}

impl<T: Real> RolledCurve<T> {
    /// Creates a rolled curve.
    ///
    /// # Errors
    ///
    /// Returns an error when `valuation` is earlier than the base valuation.
    pub fn new(base: Arc<dyn Curve<T>>, valuation: Date) -> Result<Self> {
        if valuation < base.valuation_date() {
            return Err(Error::InvalidSpecification(
                "rolled valuation cannot precede the base valuation".into(),
            ));
        }
        Ok(Self { base, valuation })
    }
}

impl<T: Real> Curve<T> for RolledCurve<T> {
    fn valuation_date(&self) -> Date {
        self.valuation
    }

    fn value_kind(&self) -> CurveValueKind {
        self.base.value_kind()
    }

    fn node_dates(&self) -> Option<Vec<Date>> {
        self.base.node_dates().map(|dates| {
            let mut rolled = vec![self.valuation];
            for date in dates {
                if date > self.valuation {
                    rolled.push(date);
                }
            }
            rolled
        })
    }

    fn day_count(&self) -> Option<DayCount> {
        self.base.day_count()
    }

    fn value(&self, date: Date) -> Result<T> {
        if self.value_kind() == CurveValueKind::Line {
            return self.base.value(date);
        }
        if date < self.valuation {
            return Err(Error::InvalidSpecification(format!(
                "query {date} precedes rolled valuation {}",
                self.valuation
            )));
        }
        Ok(self.base.value(date)? / self.base.value(self.valuation)?)
    }
}

/// A curve slid to a later valuation date `valuation` while holding the relative term structure
/// immobile (`D_slid(valuation + Δd) = D_base(base_valuation + Δd)`), used for constant-tenor
/// curve roll-down (`AN06`, `RT09`).
pub struct SlidCurve<T: Real> {
    base: Arc<dyn Curve<T>>,
    valuation: Date,
    offset_days: i32,
}

impl<T: Real> SlidCurve<T> {
    /// Creates a slid curve at `valuation >= base.valuation_date()`.
    ///
    /// # Errors
    ///
    /// Returns an error when `valuation` precedes `base.valuation_date()`.
    pub fn new(base: Arc<dyn Curve<T>>, valuation: Date) -> Result<Self> {
        let base_val = base.valuation_date();
        if valuation < base_val {
            return Err(Error::InvalidSpecification(
                "slid valuation cannot precede the base valuation".into(),
            ));
        }
        let offset_days = base_val.days_until(valuation);
        Ok(Self {
            base,
            valuation,
            offset_days,
        })
    }
}

impl<T: Real> Curve<T> for SlidCurve<T> {
    fn valuation_date(&self) -> Date {
        self.valuation
    }

    fn value_kind(&self) -> CurveValueKind {
        self.base.value_kind()
    }

    fn node_dates(&self) -> Option<Vec<Date>> {
        self.base.node_dates().and_then(|dates| {
            dates
                .into_iter()
                .map(|d| d.add_days(self.offset_days).ok())
                .collect()
        })
    }

    fn day_count(&self) -> Option<DayCount> {
        self.base.day_count()
    }

    fn value(&self, date: Date) -> Result<T> {
        if self.value_kind() == CurveValueKind::Line {
            return self.base.value(date);
        }
        if date < self.valuation {
            return Err(Error::InvalidSpecification(format!(
                "query {date} precedes slid valuation {}",
                self.valuation
            )));
        }
        let mapped = date.add_days(-self.offset_days)?;
        self.base.value(mapped)
    }
}

/// A sum of line curves.
pub struct CompositeLineCurve<T: Real> {
    curves: Vec<Arc<dyn Curve<T>>>,
}

impl<T: Real> CompositeLineCurve<T> {
    /// Creates a non-empty sum of line curves with matching valuation dates.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty input, mismatched dates, or a DF-like input.
    pub fn new(curves: Vec<Arc<dyn Curve<T>>>) -> Result<Self> {
        let Some(first) = curves.first() else {
            return Err(Error::InvalidSpecification(
                "a composite line curve needs at least one component".into(),
            ));
        };
        if curves.iter().any(|curve| {
            curve.valuation_date() != first.valuation_date()
                || curve.value_kind() != CurveValueKind::Line
        }) {
            return Err(Error::InvalidSpecification(
                "composite line curves need matching valuation dates and line inputs".into(),
            ));
        }
        Ok(Self { curves })
    }
}

impl<T: Real> Curve<T> for CompositeLineCurve<T> {
    fn valuation_date(&self) -> Date {
        self.curves
            .first()
            .map_or(Date::EPOCH, |curve| curve.valuation_date())
    }

    fn value_kind(&self) -> CurveValueKind {
        CurveValueKind::Line
    }

    fn value(&self, date: Date) -> Result<T> {
        let mut result = T::from_f64(0.0);
        for curve in &self.curves {
            result = result + curve.value(date)?;
        }
        Ok(result)
    }
}
