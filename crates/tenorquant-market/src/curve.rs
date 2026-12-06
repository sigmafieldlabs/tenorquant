//! Curve interface shared by every asset-neutral term structure.

use tenorquant_core::{Date, DayCount, DayCountContext, Real};

use crate::{CurveValueKind, Result};

/// An immutable curve returning discount factors, survival probabilities, or line values.
pub trait Curve<T: Real>: Send + Sync + 'static {
    /// The curve's valuation date.
    fn valuation_date(&self) -> Date;

    /// The meaning of the values returned by this curve.
    fn value_kind(&self) -> CurveValueKind {
        CurveValueKind::DiscountFactor
    }

    /// Returns interpolation node dates when the curve has a discrete representation.
    ///
    /// Analytic curves such as constant curves return `None`. This metadata is used by models that
    /// must integrate at curve breakpoints rather than assume a flat curve.
    fn node_dates(&self) -> Option<Vec<Date>> {
        None
    }

    /// Returns the curve's day count when it is explicitly represented.
    fn day_count(&self) -> Option<DayCount> {
        None
    }

    /// Returns the curve value at `date`.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid date, domain, or extrapolation request.
    fn value(&self, date: Date) -> Result<T>;

    /// Returns values in input-date order.
    ///
    /// # Errors
    ///
    /// Propagates any single-value error.
    fn values(&self, dates: &[Date]) -> Result<Vec<T>> {
        dates.iter().map(|date| self.value(*date)).collect()
    }

    /// Returns the continuously compounded zero rate to `date` using `day_count`.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-positive curve value, an invalid day count, or a zero-length
    /// period.
    fn zero_rate(&self, date: Date, day_count: DayCount) -> Result<T> {
        if self.value_kind() == CurveValueKind::Line {
            return Err(tenorquant_core::Error::InvalidDomain(
                "a line curve has no discount-factor zero rate".into(),
            )
            .into());
        }
        let fraction =
            day_count.year_fraction(self.valuation_date(), date, DayCountContext::default())?;
        if fraction == 0.0 {
            return Err(tenorquant_core::Error::InvalidDomain(
                "zero rate requires a non-zero period".into(),
            )
            .into());
        }
        Ok(-self.value(date)?.ln()? / T::from_f64(fraction))
    }
}
