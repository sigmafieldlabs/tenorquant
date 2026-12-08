//! CPI curves, inflation swaps, and inflation-linked bonds.

use std::sync::Arc;

use tenorquant_core::{
    Currency, Date, DayCount, DayCountContext, Extrapolation, Real, ScheduleSpec, VariableId,
};
use tenorquant_data::QuoteKey;
use tenorquant_market::{
    CalibrationInstrument, Curve, CurveId, CurveSpec, CurveValueKind, Error, InterpolationMethod,
    Market, MarketBuilder, MarketContext, MarketObjectBuilder, NodeCurve, Result,
};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::{FixedRateBond, InflationObservation, InflationRateBounds};

/// A year/month CPI reference period without an implied observation day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReferenceMonth {
    year: i32,
    month: u32,
}

impl ReferenceMonth {
    /// Creates a valid reference month.
    ///
    /// # Errors
    ///
    /// Returns an error for a year outside 1–9999 or a month outside 1–12.
    pub fn new(year: i32, month: u32) -> Result<Self> {
        let _ = Date::from_ymd(year, month, 1)?;
        Ok(Self { year, month })
    }

    /// Returns the reference month containing `date`.
    pub fn from_date(date: Date) -> Self {
        Self {
            year: date.year(),
            month: date.month(),
        }
    }

    /// Returns the first day of the reference month.
    ///
    /// # Errors
    ///
    /// Propagates invalid internal date data.
    pub fn first_day(self) -> Result<Date> {
        Ok(Date::from_ymd(self.year, self.month, 1)?)
    }

    /// Shifts by a signed number of months.
    ///
    /// # Errors
    ///
    /// Returns an error when the result is outside the supported date range.
    pub fn shift(self, months: i32) -> Result<Self> {
        let index = i64::from(self.year) * 12 + i64::from(self.month) - 1 + i64::from(months);
        let year = i32::try_from(index.div_euclid(12))
            .map_err(|_| tenorquant_core::Error::DateOutOfRange)?;
        let month = (index.rem_euclid(12) + 1) as u32;
        Self::new(year, month)
    }
}

/// A CPI curve with linear daily interpolation between reference-month nodes.
///
/// Optional seasonal factors are multiplicative by calendar month. Constructor observations are
/// raw CPI values; interpolation is performed after dividing each node by its seasonal factor, and
/// the queried month's factor is reapplied. Node values are therefore reproduced exactly.
pub struct CpiCurve<T: Real> {
    curve: NodeCurve<T>,
    seasonality: Option<[f64; 12]>,
}

impl<T: Real> CpiCurve<T> {
    /// Creates a CPI curve from at least two increasing raw-CPI reference-month observations.
    ///
    /// # Errors
    ///
    /// Returns an error for unsorted months, non-positive CPI, invalid seasonal factors, or an
    /// interpolation failure.
    pub fn new(
        valuation: Date,
        observations: Vec<(ReferenceMonth, T)>,
        seasonality: Option<[f64; 12]>,
    ) -> Result<Self> {
        Self::with_extrapolation(valuation, observations, seasonality, Extrapolation::Error)
    }

    /// Creates a CPI curve with explicit endpoint extrapolation behaviour.
    ///
    /// # Errors
    ///
    /// Returns an error for unsorted months, non-positive CPI, invalid seasonal factors, or an
    /// interpolation failure.
    pub fn with_extrapolation(
        valuation: Date,
        observations: Vec<(ReferenceMonth, T)>,
        seasonality: Option<[f64; 12]>,
        extrapolation: Extrapolation,
    ) -> Result<Self> {
        if observations.len() < 2
            || observations.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            || observations
                .iter()
                .any(|(_, value)| !value.value().is_finite() || value.value() <= 0.0)
            || seasonality.as_ref().is_some_and(|factors| {
                factors
                    .iter()
                    .any(|value| !value.is_finite() || *value <= 0.0)
            })
        {
            return Err(Error::InvalidSpecification(
                "CPI nodes must be increasing and positive with positive seasonality".into(),
            ));
        }
        let mut dates = Vec::with_capacity(observations.len());
        let mut values = Vec::with_capacity(observations.len());
        for (month, value) in observations {
            dates.push(month.first_day()?);
            let factor = seasonality.as_ref().map_or(1.0, |factors| {
                factors
                    .get(month.month as usize - 1)
                    .copied()
                    .unwrap_or(1.0)
            });
            values.push(value / T::from_f64(factor));
        }
        let curve = NodeCurve::new(
            CurveSpec {
                schema_version: 1,
                id: CurveId::new("CPI.INTERNAL")?,
                currency: None,
                valuation_date: valuation,
                nodes: dates,
                interpolation: InterpolationMethod::Linear,
                extrapolation,
                day_count: DayCount::Act365F,
                kind: CurveValueKind::Line,
            },
            values,
        )?;
        Ok(Self { curve, seasonality })
    }

    /// Returns CPI for a payment date shifted back by `observation_lag_months`.
    ///
    /// # Errors
    ///
    /// Propagates date and interpolation errors.
    pub fn reference_value(&self, date: Date, observation_lag_months: u32) -> Result<T> {
        let lag = i32::try_from(observation_lag_months).map_err(|_| {
            Error::InvalidSpecification("CPI observation lag is out of range".into())
        })?;
        let month = ReferenceMonth::from_date(date).shift(-lag)?;
        self.value(month.first_day()?)
    }
}

impl<T: Real> Curve<T> for CpiCurve<T> {
    fn valuation_date(&self) -> Date {
        self.curve.valuation_date()
    }

    fn value_kind(&self) -> CurveValueKind {
        CurveValueKind::Line
    }

    fn value(&self, date: Date) -> Result<T> {
        let factor = self.seasonality.as_ref().map_or(1.0, |factors| {
            factors
                .get(date.month() as usize - 1)
                .copied()
                .unwrap_or(1.0)
        });
        Ok(self.curve.value(date)? * T::from_f64(factor))
    }
}

/// Builds a CPI curve with one calibration variable per reference-month node.
pub struct CpiCurveBuilder {
    id: CurveId,
    valuation: Date,
    base_anchor: Option<(ReferenceMonth, f64)>,
    extrapolation: Extrapolation,
    months: Vec<ReferenceMonth>,
    initial_values: Vec<f64>,
    variables: Vec<VariableId>,
    seasonality: Option<[f64; 12]>,
}

impl CpiCurveBuilder {
    /// Creates a CPI builder with one positive initial value per month.
    ///
    /// # Errors
    ///
    /// Returns an error for inconsistent months/values or invalid curve IDs.
    pub fn new(
        id: CurveId,
        valuation: Date,
        months: Vec<ReferenceMonth>,
        initial_values: Vec<f64>,
        seasonality: Option<[f64; 12]>,
    ) -> Result<Self> {
        if months.len() != initial_values.len()
            || initial_values
                .iter()
                .any(|value| !value.is_finite() || *value <= 0.0)
        {
            return Err(Error::InvalidSpecification(
                "CPI builder months and positive initial values differ".into(),
            ));
        }
        let mut variables = Vec::with_capacity(months.len());
        for month in &months {
            variables.push(VariableId::new(format!(
                "{id}|{:04}-{:02}",
                month.year, month.month
            ))?);
        }
        Ok(Self {
            id,
            valuation,
            base_anchor: None,
            extrapolation: Extrapolation::Error,
            months,
            initial_values,
            variables,
            seasonality,
        })
    }

    /// Prepends a known base CPI reference-month anchor and sets curve extrapolation behaviour.
    ///
    /// # Errors
    ///
    /// Returns an error when the base CPI value is not finite and positive or when the anchor
    /// month does not precede the first calibrated reference month.
    pub fn with_base_anchor(
        mut self,
        month: ReferenceMonth,
        value: f64,
        extrapolation: Extrapolation,
    ) -> Result<Self> {
        if !value.is_finite() || value <= 0.0 {
            return Err(Error::InvalidSpecification(
                "CPI base anchor must be finite and positive".into(),
            ));
        }
        if self.months.first().is_some_and(|first| month >= *first) {
            return Err(Error::InvalidSpecification(
                "CPI base anchor month must precede calibrated tenor months".into(),
            ));
        }
        self.base_anchor = Some((month, value));
        self.extrapolation = extrapolation;
        Ok(self)
    }
}

impl<T: Real> MarketObjectBuilder<T> for CpiCurveBuilder {
    fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    fn initial_values(&self) -> &[f64] {
        &self.initial_values
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        if parameters.len() != self.months.len() {
            return Err(Error::InvalidSpecification(
                "CPI builder parameter count differs from months".into(),
            ));
        }
        let mut observations = Vec::with_capacity(self.months.len() + 1);
        if let Some((anchor_month, anchor_val)) = self.base_anchor {
            observations.push((anchor_month, T::from_f64(anchor_val)));
        }
        observations.extend(self.months.iter().copied().zip(parameters.iter().cloned()));
        let curve = CpiCurve::with_extrapolation(
            self.valuation,
            observations,
            self.seasonality,
            self.extrapolation,
        )?;
        let replacement = std::mem::take(market);
        *market = replacement.with_curve(self.id.clone(), Arc::new(curve))?;
        Ok(())
    }
}

/// A zero-coupon inflation swap exchanging inflation growth for compounded fixed growth.
#[derive(Debug, Clone)]
pub struct ZeroCouponInflationSwap {
    /// Fixed-rate accrual start.
    pub start: Date,
    /// Final CPI observation date.
    pub end: Date,
    /// Settlement date.
    pub payment: Date,
    /// Positive notional in currency units.
    pub notional: f64,
    /// Fixed annual growth rate as a decimal.
    pub fixed_rate: f64,
    /// Fixed-growth year fraction convention.
    pub day_count: DayCount,
    /// Swap currency.
    pub currency: Currency,
    /// CPI curve, observation lag, and interpolation convention.
    pub observation: InflationObservation,
    /// Known base CPI fixing.
    pub base_cpi: f64,
    /// Par fixed-rate calibration quote key.
    pub quote_key: QuoteKey,
}

impl ZeroCouponInflationSwap {
    fn ratio<T: Real>(&self, market: &Market<T>) -> Result<T> {
        if !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.fixed_rate.is_finite()
            || !self.base_cpi.is_finite()
            || self.base_cpi <= 0.0
            || self.start >= self.end
        {
            return Err(Error::InvalidSpecification(
                "zero-coupon inflation inputs are invalid".into(),
            ));
        }
        Ok(self.observation.value(market, self.end)? / T::from_f64(self.base_cpi))
    }

    /// Prices receiver-inflation PV in currency units.
    ///
    /// # Errors
    ///
    /// Propagates CPI, compounding, and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        _context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let years =
            self.day_count
                .year_fraction(self.start, self.end, DayCountContext::default())?;
        let fixed = (T::from_f64(1.0 + self.fixed_rate)).powf(years)? - T::from_f64(1.0);
        let discount = market
            .discount(self.currency, self.currency)?
            .value(self.payment)?;
        Ok(PricingResult::new(
            T::from_f64(self.notional)
                * (self.ratio(market)? - T::from_f64(1.0) - fixed)
                * discount,
        ))
    }

    /// Returns the annual compounded fixed rate that makes the swap par.
    ///
    /// # Errors
    ///
    /// Propagates CPI errors and rejects a non-positive accrual period.
    pub fn par_rate<T: Real>(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        let years =
            self.day_count
                .year_fraction(self.start, self.end, DayCountContext::default())?;
        if years <= 0.0 {
            return Err(Error::InvalidSpecification(
                "inflation fixed-growth period must be positive".into(),
            ));
        }
        Ok(self.ratio(market)?.powf(1.0 / years)? - T::from_f64(1.0))
    }
}

impl Priceable for ZeroCouponInflationSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        ZeroCouponInflationSwap::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for ZeroCouponInflationSwap {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.par_rate(market, context)
    }
}

/// A year-on-year inflation swap exchanging CPI growth for a fixed coupon.
#[derive(Debug, Clone)]
pub struct YearOnYearInflationSwap {
    /// Coupon schedule.
    pub schedule: ScheduleSpec,
    /// Positive notional in currency units.
    pub notional: f64,
    /// Fixed annual coupon rate as a decimal.
    pub fixed_rate: f64,
    /// Coupon accrual day count.
    pub day_count: DayCount,
    /// Swap currency.
    pub currency: Currency,
    /// CPI curve, observation lag, and interpolation convention.
    pub observation: InflationObservation,
    /// Optional floor/cap applied to each year-on-year floating coupon rate.
    pub bounds: Option<InflationRateBounds>,
    /// Par fixed-rate calibration quote key.
    pub quote_key: QuoteKey,
}

impl YearOnYearInflationSwap {
    fn components<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<(T, T)> {
        if !self.notional.is_finite() || self.notional <= 0.0 || !self.fixed_rate.is_finite() {
            return Err(Error::InvalidSpecification(
                "year-on-year inflation inputs are invalid".into(),
            ));
        }
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let discount = market.discount(self.currency, self.currency)?;
        let mut floating = T::from_f64(0.0);
        let mut annuity = T::from_f64(0.0);
        for period in schedule.periods() {
            let years = self.day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            let end = self.observation.value(market, period.accrual_end)?;
            let previous_date = period.accrual_end.add_months(-12)?;
            let previous = self.observation.value(market, previous_date)?;
            let year_on_year = end / previous - T::from_f64(1.0);
            let bounded = if let Some(bounds) = self.bounds {
                bounds.apply(year_on_year)
            } else {
                year_on_year
            };
            let weight = T::from_f64(self.notional * years) * discount.value(period.payment)?;
            floating = floating + bounded * weight.clone();
            annuity = annuity + weight;
        }
        Ok((floating, annuity))
    }

    /// Prices receiver-inflation PV in currency units.
    ///
    /// # Errors
    ///
    /// Propagates schedule, CPI, and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let (floating, annuity) = self.components(market, context)?;
        Ok(PricingResult::new(
            floating - annuity * T::from_f64(self.fixed_rate),
        ))
    }

    /// Returns the fixed coupon that makes the swap par.
    ///
    /// # Errors
    ///
    /// Propagates pricing errors and rejects a zero annuity.
    pub fn par_rate<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let (floating, annuity) = self.components(market, context)?;
        if annuity.value().abs() <= 1e-14 {
            return Err(Error::InvalidSpecification(
                "year-on-year inflation annuity is zero".into(),
            ));
        }
        Ok(floating / annuity)
    }
}

impl Priceable for YearOnYearInflationSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        YearOnYearInflationSwap::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for YearOnYearInflationSwap {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.par_rate(market, context)
    }
}

/// A bond whose coupons and principal are indexed by CPI growth from a known base fixing.
#[derive(Debug, Clone)]
pub struct InflationLinkedBond {
    /// Real coupon and schedule definition.
    pub bond: FixedRateBond,
    /// CPI curve, observation lag, and interpolation applied to every payment.
    pub observation: InflationObservation,
    /// Known base CPI fixing.
    pub base_cpi: f64,
    /// Optional minimum indexation multiplier for the final real redemption, such as `Some(1.0)`
    /// for the TIPS original-principal floor. Coupons are not floored.
    pub minimum_redemption: Option<f64>,
}

impl InflationLinkedBond {
    /// Creates a TIPS-style bond with three-month daily-interpolated CPI and an original-principal
    /// redemption floor. The default curve ID is `US.CPI`; CUSIP-specific rounding is not inferred.
    ///
    /// # Errors
    ///
    /// Returns an error if the default observation convention cannot be constructed.
    pub fn us_tips(bond: FixedRateBond, base_cpi: f64) -> Result<Self> {
        Ok(Self {
            bond,
            observation: InflationObservation::us_cpi()?,
            base_cpi,
            minimum_redemption: Some(1.0),
        })
    }

    /// Prices indexed coupons and principal in currency units.
    ///
    /// # Errors
    ///
    /// Propagates bond, CPI, and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if !self.base_cpi.is_finite()
            || self.base_cpi <= 0.0
            || self
                .minimum_redemption
                .is_some_and(|floor| !floor.is_finite() || floor < 0.0)
        {
            return Err(Error::InvalidSpecification(
                "inflation-linked base CPI and redemption floor are invalid".into(),
            ));
        }
        let discount = market.discount(self.bond.currency, self.bond.currency)?;
        let flows = self.bond.cashflows(context)?;
        let flow_count = flows.len();
        let mut value = T::from_f64(0.0);
        for (position, flow) in flows.iter().enumerate() {
            if flow.payment < context.valuation {
                continue;
            }
            let indexation =
                self.observation.value(market, flow.payment)? / T::from_f64(self.base_cpi);
            let is_last = position + 1 == flow_count;
            let real_redemption = if is_last {
                self.bond.notional * self.bond.redemption
            } else {
                0.0
            };
            let coupon = flow.amount - real_redemption;
            let discount_factor = discount.value(flow.payment)?;
            value = value + T::from_f64(coupon) * indexation.clone() * discount_factor.clone();
            if is_last {
                let redemption_indexation = self.minimum_redemption.map_or_else(
                    || indexation.clone(),
                    |floor| {
                        if indexation.value() < floor {
                            T::from_f64(floor)
                        } else {
                            indexation.clone()
                        }
                    },
                );
                value =
                    value + T::from_f64(real_redemption) * redemption_indexation * discount_factor;
            }
        }
        Ok(PricingResult::new(value))
    }
}

impl Priceable for InflationLinkedBond {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        InflationLinkedBond::price(self, market, context)
    }
}
