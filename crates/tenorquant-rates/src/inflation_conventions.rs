//! Named inflation observation conventions and product-level rate bounds.

use tenorquant_core::{Date, Real};
use tenorquant_market::{CurveId, Error, Market, Result};

use crate::ReferenceMonth;

/// Interpolation applied between monthly inflation observations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpiInterpolation {
    /// Use the first day of the lagged reference month without interpolation.
    ReferenceMonth,
    /// Interpolate linearly between adjacent lagged monthly values using elapsed calendar days.
    LinearDaily,
}

/// CPI curve identity, observation lag, and interpolation used by an inflation product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InflationObservation {
    /// Inflation curve used for projected monthly observations.
    pub cpi_curve: CurveId,
    /// Whole-month observation lag applied before interpolation.
    pub observation_lag_months: u32,
    /// Interpolation between monthly observations.
    pub interpolation: CpiInterpolation,
}

impl InflationObservation {
    /// Returns the US CPI swap convention: three-month lag and daily linear interpolation.
    ///
    /// The curve ID is `US.CPI` and can be replaced for a caller's market. Official CUSIP-specific
    /// rounding and publication calendars are not inferred from this market-wide convention.
    ///
    /// # Errors
    ///
    /// Returns an error if the built-in curve identifier cannot be constructed.
    pub fn us_cpi() -> Result<Self> {
        Ok(Self {
            cpi_curve: CurveId::new("US.CPI")?,
            observation_lag_months: 3,
            interpolation: CpiInterpolation::LinearDaily,
        })
    }

    /// Returns the UK RPI swap convention: two-month lag without interpolation.
    ///
    /// The curve ID is `UK.RPI` and can be replaced for a caller's market.
    ///
    /// # Errors
    ///
    /// Returns an error if the built-in curve identifier cannot be constructed.
    pub fn uk_rpi() -> Result<Self> {
        Ok(Self {
            cpi_curve: CurveId::new("UK.RPI")?,
            observation_lag_months: 2,
            interpolation: CpiInterpolation::ReferenceMonth,
        })
    }

    /// Returns the CPI reference value for a payment or settlement date.
    ///
    /// For `LinearDaily`, if the lagged month is $M$, the result interpolates between CPI at the
    /// first days of $M$ and $M+1$ using $(\operatorname{day}-1)/D$, where $D$ is the number of
    /// days in the month containing `date`. This is the Treasury reference-CPI interpolation shape
    /// without CUSIP rounding.
    ///
    /// # Errors
    ///
    /// Propagates curve, date, lag-conversion, and interpolation errors.
    pub fn value<T: Real>(&self, market: &Market<T>, date: Date) -> Result<T> {
        let lag = i32::try_from(self.observation_lag_months).map_err(|_| {
            Error::InvalidSpecification("CPI observation lag is out of range".into())
        })?;
        let month = ReferenceMonth::from_date(date).shift(-lag)?;
        let first = month.first_day()?;
        let curve = market.curve(&self.cpi_curve)?;
        match self.interpolation {
            CpiInterpolation::ReferenceMonth => curve.value(first),
            CpiInterpolation::LinearDaily => {
                let next = month.shift(1)?.first_day()?;
                let payment_month = ReferenceMonth::from_date(date);
                let days = payment_month
                    .first_day()?
                    .days_until(payment_month.shift(1)?.first_day()?);
                if days <= 0 {
                    return Err(Error::InvalidSpecification(
                        "CPI interpolation month must have positive length".into(),
                    ));
                }
                let start = curve.value(first)?;
                let end = curve.value(next)?;
                let elapsed = i64::from(date.day()) - 1;
                Ok(start.clone() + (end - start) * T::from_f64(elapsed as f64 / f64::from(days)))
            }
        }
    }
}

/// Optional floor and cap applied to a year-on-year inflation coupon rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InflationRateBounds {
    floor: Option<f64>,
    cap: Option<f64>,
}

impl InflationRateBounds {
    /// Creates bounds from optional decimal floor and cap rates.
    ///
    /// # Errors
    ///
    /// Returns an error for non-finite rates or a floor above the cap.
    pub fn new(floor: Option<f64>, cap: Option<f64>) -> Result<Self> {
        if floor.is_some_and(|rate| !rate.is_finite())
            || cap.is_some_and(|rate| !rate.is_finite())
            || floor.zip(cap).is_some_and(|(floor, cap)| floor > cap)
        {
            return Err(Error::InvalidSpecification(
                "inflation bounds must be finite and floor cannot exceed cap".into(),
            ));
        }
        Ok(Self { floor, cap })
    }

    /// Applies the bounds to a coupon rate, preserving AD only where the rate is not clipped.
    pub fn apply<T: Real>(&self, rate: T) -> T {
        if let Some(floor) = self.floor
            && rate.value() < floor
        {
            return T::from_f64(floor);
        }
        if let Some(cap) = self.cap
            && rate.value() > cap
        {
            return T::from_f64(cap);
        }
        rate
    }

    /// Returns the optional floor rate.
    pub fn floor(self) -> Option<f64> {
        self.floor
    }

    /// Returns the optional cap rate.
    pub fn cap(self) -> Option<f64> {
        self.cap
    }
}
