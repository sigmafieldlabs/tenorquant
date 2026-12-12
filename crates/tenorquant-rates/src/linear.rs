//! RFR coupons, fixed and floating legs, and overnight-index swaps.

use std::sync::Arc;

use tenorquant_core::{
    BusinessDayConvention, Calendar, CalendarId, Currency, Date, DayCount, DayCountContext, Real,
    ScheduleSpec, StubConvention, Tenor,
};
use tenorquant_data::{
    IndexId, InstrumentKey, Measure, QuoteKey, ReferenceData, Side, Template, Term,
};
use tenorquant_market::{
    CalibrationInstrument, Curve, Market, MarketContext, MissingFixingPolicy, Result,
};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::{
    ClearingProfile, CompoundingMethod, InstrumentConvention, RfrFixingMethod, SpreadHandling,
    forecast_curve,
};

fn validate_notional_schedule(schedule: &[(Date, f64)]) -> Result<()> {
    if schedule.is_empty()
        || schedule
            .iter()
            .any(|(_, amount)| !amount.is_finite() || *amount <= 0.0)
        || schedule.windows(2).any(|pair| pair[0].0 >= pair[1].0)
    {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "notional schedule must be increasing with positive amounts".into(),
        ));
    }
    Ok(())
}

/// A fixed-coupon leg built from a schedule.
#[derive(Debug, Clone)]
pub struct FixedLeg {
    /// Schedule specification.
    pub schedule: ScheduleSpec,
    /// Positive notional in currency units.
    pub notional: f64,
    /// Optional dated notional schedule for amortising or rollercoaster legs.
    pub notional_schedule: Option<Vec<(Date, f64)>>,
    /// Fixed rate as a decimal.
    pub fixed_rate: f64,
    /// Accrual day count.
    pub day_count: DayCount,
    /// Leg currency.
    pub currency: Currency,
}

impl FixedLeg {
    /// Returns the notional in force on `date`, falling back to the base notional.
    pub fn notional_on(&self, date: Date) -> f64 {
        self.notional_schedule
            .as_ref()
            .and_then(|schedule| {
                schedule
                    .iter()
                    .rev()
                    .find(|(scheduled, _)| *scheduled <= date)
                    .map(|(_, amount)| *amount)
            })
            .unwrap_or(self.notional)
    }

    /// Returns fixed-leg present value before applying the fixed rate.
    ///
    /// # Errors
    ///
    /// Propagates schedule, day-count, and discounting errors.
    pub fn annuity<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let curve = market.discount(self.currency, self.currency)?;
        let mut result = T::from_f64(0.0);
        let skip_settled = self.schedule.termination_date > context.valuation;
        for period in schedule.periods() {
            if skip_settled && period.payment < context.valuation {
                continue;
            }
            let fraction = self.day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            result = result
                + curve.value(period.payment)?
                    * T::from_f64(self.notional_on(period.accrual_start) * fraction);
        }
        Ok(result)
    }

    /// Returns the fixed-leg present value.
    ///
    /// # Errors
    ///
    /// Propagates schedule, day-count, and discounting errors.
    pub fn pv<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        Ok(self.annuity(market, context)? * T::from_f64(self.fixed_rate))
    }
}

/// An RFR coupon's fixing and accrual details.
#[derive(Debug, Clone)]
pub struct RfrCoupon {
    /// Published index.
    pub index: IndexId,
    /// Fixing calendar.
    pub calendar: CalendarId,
    /// Accrual start date.
    pub accrual_start: Date,
    /// Accrual end date.
    pub accrual_end: Date,
    /// Accrual day count.
    pub day_count: DayCount,
    /// Spread as a decimal.
    pub spread: f64,
    /// RFR fixing method.
    pub fixing: RfrFixingMethod,
}

/// Projects an RFR coupon rate from fixings and its forecast curve.
///
/// Purely future vanilla compounding coupons (`lookback_days == 0`, `lockout_days == 0`,
/// `!observation_shift`, and unrounded) use the exact discount-factor-ratio fast path when both
/// accrual boundaries are business days and no fixing is already stored on `accrual_start`.
/// Otherwise, projection steps across business days on `coupon.calendar`:
///
/// - **In arrears / lookback without observation shift:** day-count weights follow the interest
///   period `[accrual_start, accrual_end)`, while each business day samples the rate `lookback_days`
///   business days prior; annualisation divides by `year_fraction(accrual_start, accrual_end)`.
/// - **Observation period shift (`observation_shift == true`):** both boundaries shift backward by
///   `lookback_days` business days (`[O_s, O_e)`), day-count weights follow the shifted observation
///   period, and annualisation divides by `year_fraction(O_s, O_e)`, matching the ISDA 2021, ARRC,
///   and cumulative RFR index conventions.
/// - **Lockout (`lockout_days > 0`):** the final `lockout_days` business-day steps freeze onto the
///   observation date immediately preceding the lockout window.
///
/// # Errors
///
/// Returns an error for negative lookback/lockout lags, lockout counts reaching or exceeding the
/// number of business-day steps, missing historical fixings under the strict policy, invalid
/// accrual periods, or missing market data.
pub fn projected_rate<T: Real>(
    coupon: &RfrCoupon,
    market: &Market<T>,
    context: &MarketContext,
) -> Result<T> {
    if coupon.accrual_start >= coupon.accrual_end {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "RFR accrual period must be positive".into(),
        ));
    }
    if coupon.fixing.lookback_days < 0 || coupon.fixing.lockout_days < 0 {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "RFR lookback and lockout days must be non-negative".into(),
        ));
    }
    let curve = forecast_curve(market, &coupon.index)?;
    let total_fraction = coupon.day_count.year_fraction(
        coupon.accrual_start,
        coupon.accrual_end,
        DayCountContext::default(),
    )?;
    if total_fraction <= 0.0 {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "RFR accrual year fraction must be positive".into(),
        ));
    }
    let calendar = context.reference_data.calendar(&coupon.calendar)?;
    let can_fast_path = coupon.accrual_start >= context.valuation
        && coupon.fixing.method == CompoundingMethod::Compounding
        && coupon.fixing.lookback_days == 0
        && coupon.fixing.lockout_days == 0
        && !coupon.fixing.observation_shift
        && coupon.fixing.daily_rounding.is_none()
        && coupon.fixing.rate_rounding.is_none()
        && calendar.is_business_day(coupon.accrual_start)?
        && calendar.is_business_day(coupon.accrual_end)?
        && market
            .fixings()
            .get(&coupon.index, coupon.accrual_start)
            .is_none();
    if can_fast_path {
        let projected = df_ratio(
            &curve,
            coupon.accrual_start,
            coupon.accrual_end,
            total_fraction,
        )?;
        let spread = T::from_f64(coupon.spread);
        return match coupon.fixing.spread_handling {
            SpreadHandling::None => Ok(projected),
            SpreadHandling::FlatCompounding => Ok(projected + spread),
            SpreadHandling::IsdaCompounding => Ok(projected.clone()
                + spread.clone()
                + projected * spread * T::from_f64(total_fraction)),
        };
    }

    let (window_start, window_end) = if coupon.fixing.observation_shift {
        (
            shift_observation_boundary(
                calendar,
                coupon.accrual_start,
                coupon.fixing.lookback_days,
            )?,
            shift_observation_boundary(calendar, coupon.accrual_end, coupon.fixing.lookback_days)?,
        )
    } else {
        (coupon.accrual_start, coupon.accrual_end)
    };
    if window_start >= window_end {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "shifted RFR observation window must be positive".into(),
        ));
    }
    let period_fraction = if coupon.fixing.observation_shift {
        coupon
            .day_count
            .year_fraction(window_start, window_end, DayCountContext::default())?
    } else {
        total_fraction
    };
    if period_fraction <= 0.0 {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "RFR observation year fraction must be positive".into(),
        ));
    }

    let mut steps = build_rfr_steps(
        calendar,
        window_start,
        window_end,
        if coupon.fixing.observation_shift {
            0
        } else {
            coupon.fixing.lookback_days
        },
    )?;
    let lockout = usize::try_from(coupon.fixing.lockout_days).map_err(|_| {
        tenorquant_market::Error::InvalidSpecification("RFR lockout days are invalid".into())
    })?;
    if lockout > 0 {
        if lockout >= steps.len() {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "RFR lockout days must be strictly less than the number of business-day steps"
                    .into(),
            ));
        }
        let freeze_index = steps.len() - 1 - lockout;
        let Some(freeze_obs) = steps.get(freeze_index).map(|step| step.observation) else {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "missing RFR lockout anchor".into(),
            ));
        };
        for step in steps.iter_mut().skip(freeze_index + 1) {
            step.observation = freeze_obs;
        }
    }

    let mut factor = T::from_f64(1.0);
    let mut weighted = T::from_f64(0.0);
    for step in &steps {
        let fraction = coupon.day_count.year_fraction(
            step.weight_start,
            step.weight_end,
            DayCountContext::default(),
        )?;
        let next_observation = calendar.next_business_day(step.observation)?;
        let obs_fraction = coupon.day_count.year_fraction(
            step.observation,
            next_observation,
            DayCountContext::default(),
        )?;
        let rate = daily_rate(
            coupon,
            market,
            context,
            &curve,
            step.observation,
            next_observation,
            obs_fraction,
        )?;
        let rate = round_optional(rate, coupon.fixing.daily_rounding)?;
        match coupon.fixing.method {
            CompoundingMethod::Compounding => {
                let daily = match coupon.fixing.spread_handling {
                    SpreadHandling::None => T::from_f64(1.0) + rate * T::from_f64(fraction),
                    SpreadHandling::IsdaCompounding => {
                        (T::from_f64(1.0) + rate * T::from_f64(fraction))
                            * (T::from_f64(1.0) + T::from_f64(coupon.spread * fraction))
                    }
                    SpreadHandling::FlatCompounding => {
                        T::from_f64(1.0)
                            + (rate + T::from_f64(coupon.spread)) * T::from_f64(fraction)
                    }
                };
                factor = factor * daily;
            }
            CompoundingMethod::Averaging => {
                if coupon.fixing.spread_handling == SpreadHandling::IsdaCompounding {
                    return Err(tenorquant_market::Error::InvalidSpecification(
                        "ISDA compounding spread is not defined for averaging".into(),
                    ));
                }
                weighted = weighted + (rate + T::from_f64(coupon.spread)) * T::from_f64(fraction);
            }
        }
    }
    let unrounded = match coupon.fixing.method {
        CompoundingMethod::Compounding => {
            (factor - T::from_f64(1.0)) / T::from_f64(period_fraction)
        }
        CompoundingMethod::Averaging => weighted / T::from_f64(period_fraction),
    };
    round_optional(unrounded, coupon.fixing.rate_rounding)
}

/// An RFR floating leg built from a schedule.
#[derive(Debug, Clone)]
pub struct RfrLeg {
    /// Schedule specification.
    pub schedule: ScheduleSpec,
    /// Positive notional in currency units.
    pub notional: f64,
    /// Optional dated notional schedule for amortising or rollercoaster legs.
    pub notional_schedule: Option<Vec<(Date, f64)>>,
    /// Floating index.
    pub index: IndexId,
    /// Fixing calendar.
    pub calendar: CalendarId,
    /// Spread as a decimal.
    pub spread: f64,
    /// Accrual day count.
    pub day_count: DayCount,
    /// Leg currency.
    pub currency: Currency,
    /// RFR fixing method.
    pub fixing: RfrFixingMethod,
}

impl RfrLeg {
    /// Returns the floating-leg annuity before applying the projected rate.
    ///
    /// # Errors
    ///
    /// Propagates schedule, day-count, and discounting errors.
    pub fn annuity<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let curve = market.discount(self.currency, self.currency)?;
        let mut result = T::from_f64(0.0);
        let skip_settled = self.schedule.termination_date > context.valuation;
        for period in schedule.periods() {
            if skip_settled && period.payment < context.valuation {
                continue;
            }
            let fraction = self.day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            result = result
                + curve.value(period.payment)?
                    * T::from_f64(self.notional_on(period.accrual_start) * fraction);
        }
        Ok(result)
    }

    /// Returns the notional in force on `date`, falling back to the base notional.
    pub fn notional_on(&self, date: Date) -> f64 {
        self.notional_schedule
            .as_ref()
            .and_then(|schedule| {
                schedule
                    .iter()
                    .rev()
                    .find(|(scheduled, _)| *scheduled <= date)
                    .map(|(_, amount)| *amount)
            })
            .unwrap_or(self.notional)
    }

    /// Returns the floating-leg present value.
    ///
    /// # Errors
    ///
    /// Propagates schedule, projection, and discounting errors.
    pub fn pv<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let curve = market.discount(self.currency, self.currency)?;
        let mut result = T::from_f64(0.0);
        let skip_settled = self.schedule.termination_date > context.valuation;
        for period in schedule.periods() {
            if skip_settled && period.payment < context.valuation {
                continue;
            }
            let coupon = RfrCoupon {
                index: self.index.clone(),
                calendar: self.calendar.clone(),
                accrual_start: period.accrual_start,
                accrual_end: period.accrual_end,
                day_count: self.day_count,
                spread: self.spread,
                fixing: self.fixing.clone(),
            };
            let rate = projected_rate(&coupon, market, context)?;
            let fraction = self.day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            result = result
                + rate
                    * curve.value(period.payment)?
                    * T::from_f64(self.notional_on(period.accrual_start) * fraction);
        }
        Ok(result)
    }
}

/// Trade inputs used to construct an OIS from a convention.
#[derive(Debug, Clone)]
pub struct OisTrade {
    /// Trade date.
    pub date: Date,
    /// Swap tenor.
    pub tenor: Tenor,
    /// Fixed rate as a decimal.
    pub fixed_rate: f64,
    /// Positive notional in currency units.
    pub notional: f64,
    /// Trade currency.
    pub currency: Currency,
    /// Whether fixed is paid and floating received.
    pub pay_fixed: bool,
}

/// A fixed-versus-RFR overnight-index swap.
#[derive(Debug, Clone)]
pub struct Ois {
    /// Fixed leg.
    pub fixed: FixedLeg,
    /// Floating RFR leg.
    pub floating: RfrLeg,
    /// Whether fixed is paid and floating received.
    pub pay_fixed: bool,
    /// Calibration quote key.
    pub quote_key: QuoteKey,
}

impl Ois {
    /// Creates an OIS from a rates convention and trade details.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid notional, missing RFR convention, or schedule failure.
    pub fn from_convention(
        convention: &InstrumentConvention,
        trade: OisTrade,
        reference: &ReferenceData,
    ) -> Result<Self> {
        if !trade.fixed_rate.is_finite() || !trade.notional.is_finite() || trade.notional <= 0.0 {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "OIS notional must be positive and fixed rate finite".into(),
            ));
        }
        let fixing = convention.rfr_fixing.clone().ok_or_else(|| {
            tenorquant_market::Error::MissingData(format!(
                "RFR fixing method for {}",
                convention.id
            ))
        })?;
        let calendar = reference.calendar(&convention.accrual_calendar)?;
        let spot = calendar.add_business_days(trade.date, convention.spot_lag)?;
        let termination = trade.tenor.add_to(spot)?;
        let schedule = |frequency| ScheduleSpec {
            effective_date: spot,
            termination_date: termination,
            frequency,
            roll: convention.roll,
            business_day_convention: convention.business_day_convention,
            accrual_calendar: convention.accrual_calendar.clone(),
            payment_calendar: convention.payment_calendar.clone(),
            payment_lag: convention.payment_lag,
            fixing_offset: 0,
            generation: tenorquant_core::GenerationDirection::Backward,
            stub: StubConvention::Short,
        };
        Ok(Self {
            fixed: FixedLeg {
                schedule: schedule(convention.fixed_frequency),
                notional: trade.notional,
                notional_schedule: None,
                fixed_rate: trade.fixed_rate,
                day_count: convention.fixed_day_count,
                currency: trade.currency,
            },
            floating: RfrLeg {
                schedule: schedule(convention.floating_frequency),
                notional: trade.notional,
                notional_schedule: None,
                index: convention.index.clone(),
                calendar: convention.accrual_calendar.clone(),
                spread: 0.0,
                day_count: convention.floating_day_count,
                currency: trade.currency,
                fixing,
            },
            pay_fixed: trade.pay_fixed,
            quote_key: QuoteKey {
                instrument: InstrumentKey::Template(Template {
                    convention: convention.id.clone(),
                    term: Term::Tenor(trade.tenor),
                    strike: None,
                }),
                measure: Measure::ParRate,
                side: Side::Mid,
            },
        })
    }

    /// Creates an OIS from a base convention and an explicit clearing settlement profile.
    ///
    /// The base convention remains unchanged; when `profile.spot_lag` is `Some`, effective and
    /// termination dates roll from that spot lag, and both generated schedules plus the floating
    /// leg's RFR payment-delay metadata use `profile.payment_lag`.
    ///
    /// # Errors
    ///
    /// Returns an error for a negative profile lag or any failure from [`Self::from_convention`].
    pub fn from_convention_with_profile(
        convention: &InstrumentConvention,
        trade: OisTrade,
        reference: &ReferenceData,
        profile: &ClearingProfile,
    ) -> Result<Self> {
        if profile.payment_lag < 0 || profile.spot_lag.is_some_and(|lag| lag < 0) {
            return Err(tenorquant_market::Error::InvalidSpecification(format!(
                "negative lag in clearing profile {}",
                profile.id
            )));
        }
        let mut effective_convention = convention.clone();
        if let Some(spot_lag) = profile.spot_lag {
            effective_convention.spot_lag = spot_lag;
        }
        let mut ois = Self::from_convention(&effective_convention, trade, reference)?;
        ois.fixed.schedule.payment_lag = profile.payment_lag;
        ois.floating.schedule.payment_lag = profile.payment_lag;
        ois.floating.fixing.payment_delay_days = profile.payment_lag;
        Ok(ois)
    }

    /// Applies a dated notional schedule to both legs for amortising or rollercoaster swaps.
    ///
    /// # Errors
    ///
    /// Returns an error for unsorted dates or non-positive amounts.
    pub fn with_notional_schedule(mut self, schedule: Vec<(Date, f64)>) -> Result<Self> {
        validate_notional_schedule(&schedule)?;
        self.fixed.notional_schedule = Some(schedule.clone());
        self.floating.notional_schedule = Some(schedule);
        Ok(self)
    }

    /// Sets the calibration quote key.
    pub fn with_quote_key(mut self, key: QuoteKey) -> Self {
        self.quote_key = key;
        self
    }

    /// Returns the par fixed rate as a decimal.
    ///
    /// # Errors
    ///
    /// Propagates pricing errors and rejects a zero annuity.
    pub fn par_rate<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let annuity = self.fixed.annuity(market, context)?;
        if annuity.value().abs() <= 1e-14 {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "OIS annuity is zero".into(),
            ));
        }
        Ok(self.floating.pv(market, context)? / annuity)
    }

    /// Prices the swap in its currency.
    ///
    /// # Errors
    ///
    /// Propagates schedule, fixing, and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let fixed = self.fixed.pv(market, context)?;
        let floating = self.floating.pv(market, context)?;
        Ok(PricingResult::new(if self.pay_fixed {
            floating - fixed
        } else {
            fixed - floating
        }))
    }
}

impl Priceable for Ois {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ois::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for Ois {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.par_rate(market, context)
    }
}

/// A term-rate or IBOR floating leg projecting off `ForecastRouting` and discounting on `market.discount`.
#[derive(Debug, Clone)]
pub struct IborLeg {
    /// Schedule specification.
    pub schedule: ScheduleSpec,
    /// Positive notional in currency units.
    pub notional: f64,
    /// Optional dated notional schedule for amortising or rollercoaster legs.
    pub notional_schedule: Option<Vec<(Date, f64)>>,
    /// Floating IBOR or term-rate index.
    pub index: IndexId,
    /// Index tenor (e.g. `3M`, `6M`).
    pub index_tenor: Tenor,
    /// Fixing calendar.
    pub calendar: CalendarId,
    /// Spread as a decimal.
    pub spread: f64,
    /// Accrual day count.
    pub day_count: DayCount,
    /// Leg currency.
    pub currency: Currency,
}

impl IborLeg {
    /// Returns the notional in force on `date`, falling back to the base notional.
    pub fn notional_on(&self, date: Date) -> f64 {
        self.notional_schedule
            .as_ref()
            .and_then(|schedule| {
                schedule
                    .iter()
                    .rev()
                    .find(|(scheduled, _)| *scheduled <= date)
                    .map(|(_, amount)| *amount)
            })
            .unwrap_or(self.notional)
    }

    /// Returns the floating-leg annuity before applying projected rates.
    ///
    /// # Errors
    ///
    /// Propagates schedule, day-count, and discounting errors.
    pub fn annuity<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let curve = market.discount(self.currency, self.currency)?;
        let mut result = T::from_f64(0.0);
        let skip_settled = self.schedule.termination_date > context.valuation;
        for period in schedule.periods() {
            if skip_settled && period.payment < context.valuation {
                continue;
            }
            let fraction = self.day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            result = result
                + curve.value(period.payment)?
                    * T::from_f64(self.notional_on(period.accrual_start) * fraction);
        }
        Ok(result)
    }

    /// Returns the floating-leg present value projecting off `forecast_curve(market, &self.index)`
    /// and discounting on `market.discount(self.currency, self.currency)`.
    ///
    /// # Errors
    ///
    /// Propagates schedule, projection, fixing, and discounting errors.
    pub fn pv<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let disc_curve = market.discount(self.currency, self.currency)?;
        let proj_curve = forecast_curve(market, &self.index)?;
        let mut result = T::from_f64(0.0);
        let skip_settled = self.schedule.termination_date > context.valuation;
        for period in schedule.periods() {
            if skip_settled && period.payment < context.valuation {
                continue;
            }
            let rate = if let Some(fix) = market
                .fixings()
                .get(&self.index, period.fixing)
                .or_else(|| market.fixings().get(&self.index, period.accrual_start))
            {
                T::from_f64(fix.value + self.spread)
            } else if period.accrual_start < context.valuation {
                if context.missing_fixing_policy == MissingFixingPolicy::Error {
                    return Err(tenorquant_market::Error::MissingData(format!(
                        "fixing {} on {} (accrual start {})",
                        self.index, period.fixing, period.accrual_start
                    )));
                }
                let anchor = proj_curve.valuation_date();
                let anchor_end = if period.accrual_end > anchor {
                    period.accrual_end
                } else {
                    self.index_tenor.add_to(anchor)?
                };
                let fwd_frac = self.day_count.year_fraction(
                    anchor,
                    anchor_end,
                    DayCountContext::default(),
                )?;
                df_ratio(&proj_curve, anchor, anchor_end, fwd_frac)? + T::from_f64(self.spread)
            } else {
                let fwd_frac = self.day_count.year_fraction(
                    period.accrual_start,
                    period.accrual_end,
                    DayCountContext::default(),
                )?;
                df_ratio(
                    &proj_curve,
                    period.accrual_start,
                    period.accrual_end,
                    fwd_frac,
                )? + T::from_f64(self.spread)
            };
            let fraction = self.day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            result = result
                + rate
                    * disc_curve.value(period.payment)?
                    * T::from_f64(self.notional_on(period.accrual_start) * fraction);
        }
        Ok(result)
    }
}

/// A fixed-versus-IBOR / term-rate interest-rate swap supporting distinct forecast and discount curves.
#[derive(Debug, Clone)]
pub struct FixedVsIborSwap {
    /// Fixed leg.
    pub fixed: FixedLeg,
    /// Floating IBOR / term-rate leg.
    pub floating: IborLeg,
    /// Whether fixed is paid (`true`) and floating received.
    pub pay_fixed: bool,
    /// Calibration quote key.
    pub quote_key: QuoteKey,
}

impl FixedVsIborSwap {
    /// Creates a fixed-versus-IBOR swap from a rates convention and trade inputs.
    ///
    /// # Errors
    ///
    /// Returns an error for non-positive notional, non-finite fixed rate, or schedule failure.
    pub fn from_convention(
        convention: &InstrumentConvention,
        trade: OisTrade,
        reference: &ReferenceData,
    ) -> Result<Self> {
        if !trade.fixed_rate.is_finite() || !trade.notional.is_finite() || trade.notional <= 0.0 {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "IRS notional must be positive and fixed rate finite".into(),
            ));
        }
        let calendar = reference.calendar(&convention.accrual_calendar)?;
        let spot = calendar.add_business_days(trade.date, convention.spot_lag)?;
        let termination = trade.tenor.add_to(spot)?;
        let index_tenor = reference
            .get::<crate::RateIndexCatalogue>(&convention.index)
            .ok()
            .and_then(|idx| idx.tenor)
            .unwrap_or(match convention.floating_frequency {
                tenorquant_core::Frequency::Monthly => Tenor::Months(1),
                tenorquant_core::Frequency::Quarterly => Tenor::Months(3),
                tenorquant_core::Frequency::Annual => Tenor::Years(1),
                _ => Tenor::Months(6),
            });
        let fixed_schedule = ScheduleSpec {
            effective_date: spot,
            termination_date: termination,
            frequency: convention.fixed_frequency,
            roll: convention.roll,
            business_day_convention: convention.business_day_convention,
            accrual_calendar: convention.accrual_calendar.clone(),
            payment_calendar: convention.payment_calendar.clone(),
            payment_lag: convention.payment_lag,
            fixing_offset: 0,
            generation: tenorquant_core::GenerationDirection::Backward,
            stub: StubConvention::Short,
        };
        let floating_schedule = ScheduleSpec {
            effective_date: spot,
            termination_date: termination,
            frequency: convention.floating_frequency,
            roll: convention.roll,
            business_day_convention: convention.business_day_convention,
            accrual_calendar: convention.accrual_calendar.clone(),
            payment_calendar: convention.payment_calendar.clone(),
            payment_lag: convention.payment_lag,
            fixing_offset: -convention.spot_lag,
            generation: tenorquant_core::GenerationDirection::Backward,
            stub: StubConvention::Short,
        };
        Ok(Self {
            fixed: FixedLeg {
                schedule: fixed_schedule,
                notional: trade.notional,
                notional_schedule: None,
                fixed_rate: trade.fixed_rate,
                day_count: convention.fixed_day_count,
                currency: trade.currency,
            },
            floating: IborLeg {
                schedule: floating_schedule,
                notional: trade.notional,
                notional_schedule: None,
                index: convention.index.clone(),
                index_tenor,
                calendar: convention.accrual_calendar.clone(),
                spread: 0.0,
                day_count: convention.floating_day_count,
                currency: trade.currency,
            },
            pay_fixed: trade.pay_fixed,
            quote_key: QuoteKey {
                instrument: InstrumentKey::Template(Template {
                    convention: convention.id.clone(),
                    term: Term::Tenor(trade.tenor),
                    strike: None,
                }),
                measure: Measure::ParRate,
                side: Side::Mid,
            },
        })
    }

    /// Applies a dated notional schedule to both legs for amortising or rollercoaster swaps.
    ///
    /// # Errors
    ///
    /// Returns an error for unsorted dates or non-positive amounts.
    pub fn with_notional_schedule(mut self, schedule: Vec<(Date, f64)>) -> Result<Self> {
        validate_notional_schedule(&schedule)?;
        self.fixed.notional_schedule = Some(schedule.clone());
        self.floating.notional_schedule = Some(schedule);
        Ok(self)
    }

    /// Sets the calibration quote key.
    pub fn with_quote_key(mut self, key: QuoteKey) -> Self {
        self.quote_key = key;
        self
    }

    /// Returns the par fixed rate as a decimal.
    ///
    /// # Errors
    ///
    /// Propagates pricing errors and rejects a zero annuity.
    pub fn par_rate<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let annuity = self.fixed.annuity(market, context)?;
        if annuity.value().abs() <= 1e-14 {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "IRS annuity is zero".into(),
            ));
        }
        Ok(self.floating.pv(market, context)? / annuity)
    }

    /// Prices the swap in its currency.
    ///
    /// # Errors
    ///
    /// Propagates schedule, projection, fixing, and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let fixed = self.fixed.pv(market, context)?;
        let floating = self.floating.pv(market, context)?;
        Ok(PricingResult::new(if self.pay_fixed {
            floating - fixed
        } else {
            fixed - floating
        }))
    }
}

impl Priceable for FixedVsIborSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        FixedVsIborSwap::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for FixedVsIborSwap {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.par_rate(market, context)
    }
}

#[derive(Clone, Copy)]
struct RfrStep {
    weight_start: Date,
    weight_end: Date,
    observation: Date,
}

fn shift_observation_boundary(calendar: &Calendar, date: Date, lookback_days: i32) -> Result<Date> {
    if lookback_days == 0 {
        Ok(calendar.adjust(date, BusinessDayConvention::Preceding)?)
    } else {
        Ok(calendar.add_business_days(date, -lookback_days)?)
    }
}

fn build_rfr_steps(
    calendar: &Calendar,
    window_start: Date,
    window_end: Date,
    lookback_days: i32,
) -> Result<Vec<RfrStep>> {
    let mut steps = Vec::new();
    let mut cursor = window_start;
    while cursor < window_end {
        let base_bd = if calendar.is_business_day(cursor)? {
            cursor
        } else {
            calendar.previous_business_day(cursor)?
        };
        let next_bd = calendar.next_business_day(cursor)?;
        let weight_end = next_bd.min(window_end);
        let observation = if lookback_days != 0 {
            calendar.add_business_days(base_bd, -lookback_days)?
        } else {
            base_bd
        };
        steps.push(RfrStep {
            weight_start: cursor,
            weight_end,
            observation,
        });
        cursor = weight_end;
    }
    Ok(steps)
}

fn round_optional<T: Real>(value: T, decimals: Option<u32>) -> Result<T> {
    let Some(decimals) = decimals else {
        return Ok(value);
    };
    let exponent = i32::try_from(decimals).map_err(|_| {
        tenorquant_market::Error::InvalidSpecification("rounding is out of range".into())
    })?;
    let scale = 10_f64.powi(exponent);
    if !scale.is_finite() || scale <= 0.0 {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "rounding is out of range".into(),
        ));
    }
    Ok(T::from_f64((value.value() * scale).round() / scale))
}

fn df_ratio<T: Real>(
    curve: &Arc<dyn Curve<T>>,
    start: Date,
    end: Date,
    fraction: f64,
) -> Result<T> {
    Ok((curve.value(start)? / curve.value(end)? - T::from_f64(1.0)) / T::from_f64(fraction))
}

fn daily_rate<T: Real>(
    coupon: &RfrCoupon,
    market: &Market<T>,
    context: &MarketContext,
    curve: &Arc<dyn Curve<T>>,
    observation: Date,
    next_observation: Date,
    fraction: f64,
) -> Result<T> {
    if let Some(fixing) = market.fixings().get(&coupon.index, observation) {
        return Ok(T::from_f64(fixing.value));
    }
    if observation < context.valuation
        && context.missing_fixing_policy == MissingFixingPolicy::Error
    {
        return Err(tenorquant_market::Error::MissingData(format!(
            "fixing {} on {observation}",
            coupon.index
        )));
    }
    if observation < curve.valuation_date() {
        let anchor = curve.valuation_date();
        let cal = context.reference_data.calendar(&coupon.calendar)?;
        let anchor_next = cal.next_business_day(anchor)?;
        let anchor_frac = coupon.day_count.year_fraction(
            anchor,
            anchor_next,
            DayCountContext::default(),
        )?;
        return df_ratio(curve, anchor, anchor_next, anchor_frac);
    }
    df_ratio(curve, observation, next_observation, fraction)
}
