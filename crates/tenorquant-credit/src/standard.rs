//! ISDA-compatible standard-CDS dates, analytic legs, and clean/dirty upfront values.
//!
//! The implementation follows the ISDA Standard Model conventions exposed by QuantLib's
//! `IsdaCdsEngine`. It is deliberately separate from the midpoint engine in `cds.rs`.

use std::collections::BTreeSet;
use std::sync::Arc;

use tenorquant_core::{
    BusinessDayConvention, CalendarId, Currency, Date, DayCount, DayCountContext, Frequency,
    GenerationDirection, Real, RollConvention, ScheduleConventions, SchedulePeriod, SchedulePolicy,
    ScheduleSpec, StubConvention, brent,
};
use tenorquant_data::{Measure, QuoteKey};
use tenorquant_market::{
    CalibrationInstrument, Curve, Error, Market, MarketContext, MarketObjectId, Result,
};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::{
    CreditCurveKey, CreditProduct, ProtectionSide, SurvivalRoutingKind,
    accrued_premium_for_periods, survival_curve,
};

/// Contract and curve conventions required by the standard-CDS engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandardCdsConvention {
    /// Calendar used for payment and T+3 cash-settlement business-day adjustments.
    pub calendar: CalendarId,
    /// Contract currency, which must match the credit key.
    pub currency: Currency,
    /// Premium accrual day count. The reference engine requires Act/360.
    pub premium_day_count: DayCount,
    /// Discount and survival-curve day count. The reference engine requires Act/365F.
    pub discount_day_count: DayCount,
    /// Business days after trade date used for the upfront cash-settlement discount.
    pub cash_settlement_days: i32,
}

impl StandardCdsConvention {
    /// Returns the USD standard-model convention using the US settlement calendar.
    ///
    /// # Errors
    ///
    /// Returns an error if the built-in identifiers cannot be constructed.
    pub fn usd() -> Result<Self> {
        Ok(Self {
            calendar: "US.SETTLEMENT".parse()?,
            currency: Currency::new("USD")?,
            premium_day_count: DayCount::Act360,
            discount_day_count: DayCount::Act365F,
            cash_settlement_days: 3,
        })
    }

    /// Returns the EUR European Corporate standard-model convention using `EUR.TARGET`.
    ///
    /// # Errors
    ///
    /// Returns an error if the built-in identifiers cannot be constructed.
    pub fn eur() -> Result<Self> {
        Ok(Self {
            calendar: "EUR.TARGET".parse()?,
            currency: Currency::new("EUR")?,
            premium_day_count: DayCount::Act360,
            discount_day_count: DayCount::Act365F,
            cash_settlement_days: 3,
        })
    }

    /// Returns the JPY Japan Corporate standard-model convention using `JP.TOKYO`.
    ///
    /// # Errors
    ///
    /// Returns an error if the built-in identifiers cannot be constructed.
    pub fn jpy() -> Result<Self> {
        Ok(Self {
            calendar: "JP.TOKYO".parse()?,
            currency: Currency::new("JPY")?,
            premium_day_count: DayCount::Act360,
            discount_day_count: DayCount::Act365F,
            cash_settlement_days: 3,
        })
    }

    fn validate(&self) -> Result<()> {
        if self.premium_day_count != DayCount::Act360
            || self.discount_day_count != DayCount::Act365F
            || self.cash_settlement_days < 0
        {
            return Err(Error::InvalidSpecification(
                "standard CDS requires Act/360 premiums, Act/365F curves, and non-negative cash-settlement days"
                    .into(),
            ));
        }
        Ok(())
    }
}

/// Dates generated for a standard CDS contract.
#[derive(Debug, Clone, PartialEq)]
pub struct StandardCdsDates {
    /// First adjusted accrual date, normally the adjusted IMM date preceding the trade.
    pub accrual_begin: Date,
    /// Protection step-in date, trade date plus one calendar day.
    pub stepin: Date,
    /// Business-day-adjusted upfront cash-settlement date.
    pub cash_settlement: Date,
    /// Quarterly accrual/payment periods in chronological order.
    pub periods: Vec<SchedulePeriod>,
}

/// Standard-CDS valuation outputs. Amounts are in the contract currency.
#[derive(Debug, Clone, PartialEq)]
pub struct StandardCdsValuation<T: Real> {
    /// Positive premium-leg cost before protection-side signing, excluding accrued rebate.
    pub premium_leg: T,
    /// Positive protection-leg value before protection-side signing.
    pub protection_leg: T,
    /// Signed accrued-rebate PV; positive for a protection buyer in the reference convention.
    pub accrued_rebate_npv: T,
    /// Dirty cash-settlement amount, signed by protection side.
    pub dirty_cash_settlement: T,
    /// Clean upfront amount, signed by protection side; dirty amount plus accrued premium.
    pub clean_upfront: T,
    /// Dirty cash-settlement amount divided by notional.
    pub dirty_upfront: T,
    /// Clean upfront amount divided by notional.
    pub clean_upfront_fraction: T,
    /// Positive fair running spread.
    pub fair_spread: T,
    /// Signed PV including accrued rebate.
    pub npv: T,
    /// Non-discounted accrued premium amount, positive as an amount owed to the seller.
    pub accrued_premium: f64,
    /// Dates used by the calculation.
    pub dates: StandardCdsDates,
}

/// A standard quarterly IMM credit default swap.
#[derive(Debug, Clone)]
pub struct StandardCds {
    /// Full reference-obligation curve identity.
    pub credit: CreditCurveKey,
    /// Standard-model calendar, day-count, and cash-settlement conventions.
    pub convention: StandardCdsConvention,
    /// Trade date.
    pub trade_date: Date,
    /// Unadjusted maturity, which must be the 20th of a quarterly IMM month.
    pub maturity: Date,
    /// Positive protected notional.
    pub notional: f64,
    /// Running annual coupon as a decimal.
    pub coupon: f64,
    /// Recovery modelling assumption in `[0, 1)`.
    pub recovery_rate: f64,
    /// Protection direction.
    pub side: ProtectionSide,
    /// Running-spread calibration quote.
    pub quote_key: QuoteKey,
}

impl StandardCds {
    /// Generates adjusted IMM accrual/payment dates and the T+1/T+3 event dates.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid contract terms, an unknown calendar, or a schedule failure.
    pub fn dates(&self, context: &MarketContext) -> Result<StandardCdsDates> {
        self.validate(context)?;
        let accrual_begin = previous_cds_date(self.trade_date.add_days(1)?)?;
        let spec = ScheduleSpec {
            effective_date: accrual_begin,
            termination_date: self.maturity,
            frequency: Frequency::Quarterly,
            roll: RollConvention::Day(20),
            business_day_convention: BusinessDayConvention::Following,
            accrual_calendar: self.convention.calendar.clone(),
            payment_calendar: self.convention.calendar.clone(),
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Forward,
            stub: StubConvention::Short,
        };
        let schedule = context.reference_data.make_schedule_with_conventions(
            &spec,
            ScheduleConventions {
                accrual: BusinessDayConvention::Following,
                payment: BusinessDayConvention::Following,
                fixing: BusinessDayConvention::Following,
            },
            SchedulePolicy::default(),
        )?;
        let mut periods = schedule.periods().to_vec();
        let last = periods.last_mut().ok_or_else(|| {
            Error::InvalidSpecification("standard CDS has no accrual periods".into())
        })?;
        // The maturity itself is unadjusted even though its payment date follows the bad-day rule.
        last.accrual_end = self.maturity;
        let accrual_begin = periods
            .first()
            .map(|period| period.accrual_start)
            .ok_or_else(|| {
                Error::InvalidSpecification("standard CDS has no accrual begin".into())
            })?;
        let cash_settlement = context
            .reference_data
            .calendar(&self.convention.calendar)?
            .add_business_days(self.trade_date, self.convention.cash_settlement_days)?;
        Ok(StandardCdsDates {
            accrual_begin,
            stepin: self.trade_date.add_days(1)?,
            cash_settlement,
            periods,
        })
    }

    /// Returns the non-discounted accrued premium from the adjusted accrual begin to trade date,
    /// inclusive of both dates, using Act/360.
    ///
    /// # Errors
    ///
    /// Propagates date and schedule validation errors.
    pub fn accrued_premium(&self, context: &MarketContext) -> Result<f64> {
        let dates = self.dates(context)?;
        self.accrued_premium_on_dates(&dates)
    }

    /// Prices the standard contract using the ISDA analytic integration kernels.
    ///
    /// The discount and survival curves must have Act/365F day counts and share the valuation date.
    /// Their explicit node dates, when present, are included in the integration grids.
    ///
    /// # Errors
    ///
    /// Propagates contract, curve, date, and numerical-domain errors.
    pub fn valuation<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<StandardCdsValuation<T>> {
        let dates = self.dates(context)?;
        let survival = survival_curve(market, &self.credit)?;
        let discount = market.discount(self.credit.currency, self.credit.currency)?;
        if survival.valuation_date() != context.valuation
            || discount.valuation_date() != context.valuation
            || survival.day_count() != Some(DayCount::Act365F)
            || discount.day_count() != Some(DayCount::Act365F)
            || survival.value_kind() != tenorquant_market::CurveValueKind::SurvivalProbability
        {
            return Err(Error::InvalidSpecification(
                "standard CDS requires Act/365F curves sharing the valuation date".into(),
            ));
        }
        let effective_start = dates.stepin.max(context.valuation.add_days(1)?);
        let nodes = integration_nodes(self.maturity, survival.as_ref(), discount.as_ref());
        let protection = protection_leg(
            survival.as_ref(),
            discount.as_ref(),
            effective_start,
            self.maturity,
            &nodes,
        )? * T::from_f64(self.notional * (1.0 - self.recovery_rate));
        let premium = premium_leg(
            self,
            survival.as_ref(),
            discount.as_ref(),
            context.valuation,
            effective_start,
            &dates,
            &nodes,
        )?;
        let accrued_premium = self.accrued_premium_on_dates(&dates)?;
        let cash_discount = discount.value(dates.cash_settlement)?;
        let accrued_rebate_npv = T::from_f64(accrued_premium) * cash_discount.clone();
        let sign = side_sign(self.side);
        let dirty_cash_settlement =
            (protection.clone() - premium.clone()) * T::from_f64(sign) / cash_discount;
        let clean_upfront = dirty_cash_settlement.clone() + T::from_f64(sign * accrued_premium);
        let npv =
            (protection.clone() - premium.clone() + accrued_rebate_npv.clone()) * T::from_f64(sign);
        let denominator = premium.clone() - accrued_rebate_npv.clone();
        if denominator.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "standard CDS fair-spread denominator is not positive".into(),
            ));
        }
        Ok(StandardCdsValuation {
            premium_leg: premium.clone(),
            protection_leg: protection.clone(),
            accrued_rebate_npv: accrued_rebate_npv.clone() * T::from_f64(sign),
            dirty_upfront: dirty_cash_settlement.clone() / T::from_f64(self.notional),
            clean_upfront_fraction: clean_upfront.clone() / T::from_f64(self.notional),
            dirty_cash_settlement,
            clean_upfront,
            fair_spread: protection * T::from_f64(self.coupon) / denominator,
            npv,
            accrued_premium,
            dates,
        })
    }

    /// Returns the fair running spread for the standard contract.
    ///
    /// # Errors
    ///
    /// Propagates valuation errors.
    pub fn fair_spread<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        Ok(self.valuation(market, context)?.fair_spread)
    }

    /// Returns the clean upfront amount paid by the protection buyer (or its signed equivalent
    /// for a seller), including the dirty cash-settlement amount and accrued premium.
    ///
    /// # Errors
    ///
    /// Propagates valuation errors.
    pub fn clean_upfront<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        Ok(self.valuation(market, context)?.clean_upfront)
    }

    /// Solves the flat hazard rate that reproduces a protection-buyer clean upfront fraction.
    ///
    /// The coupon, discount curve, schedule, recovery, and accrued-premium convention are held
    /// fixed while the survival curve is replaced by a flat-hazard curve for each trial.
    ///
    /// # Errors
    ///
    /// Returns an error for a seller-side request, a non-finite target, an invalid curve, or a target
    /// outside the bracket of economically supported clean upfront values.
    pub fn implied_hazard_rate(
        &self,
        target_clean_upfront_fraction: f64,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<f64> {
        if self.side != ProtectionSide::Buyer || !target_clean_upfront_fraction.is_finite() {
            return Err(Error::InvalidSpecification(
                "implied hazard conversion requires a protection buyer and a finite target".into(),
            ));
        }
        let objective = |hazard: f64| -> tenorquant_core::Result<f64> {
            if !hazard.is_finite() || hazard < 0.0 {
                return Err(tenorquant_core::Error::InvalidInput(
                    "hazard rate must be finite and non-negative".into(),
                ));
            }
            let routing_id = MarketObjectId::<SurvivalRoutingKind>::new("CREDIT.SURVIVAL.ROUTING")?;
            let curve_id = market
                .get(&routing_id)
                .map_err(core_error)?
                .curve_id(&self.credit)
                .map_err(core_error)?
                .clone();
            let builder = market.to_builder().replace_curve(
                curve_id,
                Arc::new(FlatHazardCurve {
                    valuation: context.valuation,
                    hazard,
                }),
            );
            let shocked = builder.build().map_err(core_error)?;
            Ok(self
                .valuation(&shocked, context)
                .map_err(core_error)?
                .clean_upfront_fraction
                - target_clean_upfront_fraction)
        };
        let initial = objective(0.0)?;
        if initial.abs() <= 1e-12 {
            return Ok(0.0);
        }
        let mut right = 1.0;
        for _ in 0..8 {
            let right_value = objective(right)?;
            if initial.signum() != right_value.signum() {
                return Ok(brent(0.0, right, 1e-12, 100, objective)?.root);
            }
            right *= 2.0;
        }
        Err(Error::NotConverged(
            "could not bracket a non-negative hazard rate for the requested upfront".into(),
        ))
    }

    fn validate(&self, context: &MarketContext) -> Result<()> {
        self.convention.validate()?;
        let (_, month, day) = self.maturity.ymd();
        if self.credit.currency != self.convention.currency
            || self.maturity <= self.trade_date
            || !matches!(month, 3 | 6 | 9 | 12)
            || day != 20
            || !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.coupon.is_finite()
            || self.coupon < 0.0
            || !self.recovery_rate.is_finite()
            || !(0.0..1.0).contains(&self.recovery_rate)
            || self.trade_date > context.valuation
            || !matches!(
                self.quote_key.measure,
                Measure::ParRate | Measure::Spread | Measure::Upfront
            )
        {
            return Err(Error::InvalidSpecification(
                "standard CDS contract, maturity, notional, recovery, or quote convention is invalid"
                    .into(),
            ));
        }
        Ok(())
    }

    fn accrued_premium_on_dates(&self, dates: &StandardCdsDates) -> Result<f64> {
        let days = dates.accrual_begin.days_until(self.trade_date);
        if days < 0 {
            return Err(Error::InvalidSpecification(
                "standard CDS trade date precedes its accrual begin".into(),
            ));
        }
        Ok(self.notional * self.coupon * (days + 1) as f64 / 360.0)
    }
}

impl Priceable for StandardCds {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(self.valuation(market, context)?.npv))
    }
}

impl<T: Real> CalibrationInstrument<T> for StandardCds {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let val = self.valuation(market, context)?;
        match self.quote_key.measure {
            Measure::ParRate | Measure::Spread => Ok(val.fair_spread),
            Measure::Upfront => Ok(val.clean_upfront_fraction),
            other => Err(Error::InvalidSpecification(format!(
                "unsupported standard CDS calibration measure {other}"
            ))),
        }
    }
}

fn core_error(error: Error) -> tenorquant_core::Error {
    tenorquant_core::Error::InvalidInput(error.to_string())
}

fn side_sign(side: ProtectionSide) -> f64 {
    match side {
        ProtectionSide::Buyer => 1.0,
        ProtectionSide::Seller => -1.0,
    }
}

fn previous_cds_date(date: Date) -> Result<Date> {
    let (year, month, _) = date.ymd();
    let quarter = month - month % 3;
    let (quarter_year, quarter_month) = if quarter == 0 {
        (year - 1, 12)
    } else {
        (year, quarter)
    };
    let candidate = Date::from_ymd(quarter_year, quarter_month, 20)?;
    if candidate > date {
        Ok(candidate.add_months(-3)?)
    } else {
        Ok(candidate)
    }
}

fn integration_nodes<T: Real>(
    maturity: Date,
    survival: &dyn Curve<T>,
    discount: &dyn Curve<T>,
) -> BTreeSet<Date> {
    let mut nodes = BTreeSet::new();
    if let Some(dates) = survival.node_dates() {
        nodes.extend(dates);
    }
    if let Some(dates) = discount.node_dates() {
        nodes.extend(dates);
    }
    nodes.insert(maturity);
    nodes
}

fn time_from_reference(valuation: Date, date: Date) -> Result<f64> {
    DayCount::Act365F
        .year_fraction(valuation, date, DayCountContext::default())
        .map_err(Error::from)
}

fn protection_leg<T: Real>(
    survival: &dyn Curve<T>,
    discount: &dyn Curve<T>,
    effective_start: Date,
    maturity: Date,
    nodes: &BTreeSet<Date>,
) -> Result<T> {
    let mut d0 = effective_start.add_days(-1)?;
    let mut p0 = discount.value(d0)?;
    let mut q0 = survival.value(d0)?;
    let mut result = T::from_f64(0.0);
    for node in nodes.iter().filter(|date| **date > effective_start) {
        let d1 = (*node).min(maturity);
        let p1 = discount.value(d1)?;
        let q1 = survival.value(d1)?;
        let f_hat = p0.clone().ln()? - p1.clone().ln()?;
        let h_hat = q0.clone().ln()? - q1.clone().ln()?;
        let fh = f_hat + h_hat.clone();
        let p0q0 = p0.clone() * q0.clone();
        let p1q1 = p1.clone() * q1.clone();
        if fh.value() < 1e-4 {
            let square = fh.clone() * fh.clone();
            result = result
                + p0q0
                    * h_hat
                    * (T::from_f64(1.0) - fh.clone() * T::from_f64(0.5)
                        + square.clone() / T::from_f64(6.0)
                        - square.clone() * fh.clone() / T::from_f64(24.0)
                        + square.clone() * square / T::from_f64(120.0));
        } else {
            result = result + h_hat / fh * (p0q0 - p1q1);
        }
        d0 = d1;
        p0 = p1;
        q0 = q1;
        if d0 == maturity {
            break;
        }
    }
    Ok(result)
}

fn premium_leg<T: Real>(
    cds: &StandardCds,
    survival: &dyn Curve<T>,
    discount: &dyn Curve<T>,
    valuation: Date,
    effective_start: Date,
    dates: &StandardCdsDates,
    nodes: &BTreeSet<Date>,
) -> Result<T> {
    let mut premium = T::from_f64(0.0);
    let mut default_accrual = T::from_f64(0.0);
    for period in &dates.periods {
        if period.payment < effective_start {
            continue;
        }
        let fraction = cds.convention.premium_day_count.year_fraction(
            period.accrual_start,
            period.accrual_end,
            DayCountContext::default(),
        )?;
        let coupon_amount = cds.notional * cds.coupon * fraction;
        premium = premium
            + T::from_f64(coupon_amount)
                * discount.value(period.payment)?
                * survival.value(period.payment.add_days(-1)?)?;
        if period.accrual_end < effective_start {
            continue;
        }
        let start = period.accrual_start.max(effective_start).add_days(-1)?;
        let end = period.payment.add_days(-1)?;
        if end < start {
            return Err(Error::InvalidSpecification(
                "standard CDS default-accrual interval is reversed".into(),
            ));
        }
        let tstart =
            time_from_reference(valuation, period.accrual_start.add_days(-1)?)? - 1.0 / 730.0;
        let mut local_nodes = BTreeSet::new();
        local_nodes.insert(start);
        local_nodes.extend(nodes.iter().filter(|date| **date > start && **date < end));
        local_nodes.insert(end);
        let local_nodes: Vec<Date> = local_nodes.into_iter().collect();
        for pair in local_nodes.windows(2) {
            let [t0_date, t1_date] = pair else {
                return Err(Error::InvalidSpecification(
                    "standard CDS integration boundary is missing".into(),
                ));
            };
            let t0 = time_from_reference(valuation, *t0_date)?;
            let t1 = time_from_reference(valuation, *t1_date)?;
            let p0 = discount.value(*t0_date)?;
            let q0 = survival.value(*t0_date)?;
            let p1 = discount.value(*t1_date)?;
            let q1 = survival.value(*t1_date)?;
            let f_hat = p0.clone().ln()? - p1.clone().ln()?;
            let h_hat = q0.clone().ln()? - q1.clone().ln()?;
            let fh = f_hat + h_hat.clone();
            let p0q0 = p0.clone() * q0.clone();
            let p1q1 = p1.clone() * q1.clone();
            if fh.value() < 1e-4 {
                let square = fh.clone() * fh.clone();
                default_accrual = default_accrual
                    + h_hat
                        * p0q0
                        * ((T::from_f64(t0 - tstart)
                            * (T::from_f64(1.0) - fh.clone() * T::from_f64(0.5)
                                + square.clone() / T::from_f64(6.0)
                                - square.clone() * fh.clone() / T::from_f64(24.0)))
                            + T::from_f64(t1 - t0)
                                * (T::from_f64(0.5) - fh.clone() / T::from_f64(3.0)
                                    + square.clone() / T::from_f64(8.0)
                                    - square.clone() * fh.clone() / T::from_f64(30.0)));
            } else {
                default_accrual = default_accrual
                    + (h_hat / fh.clone())
                        * (T::from_f64(t1 - t0)
                            * ((p0q0.clone() - p1q1.clone()) / fh - p1q1.clone())
                            + T::from_f64(t0 - tstart) * (p0q0 - p1q1));
            }
        }
    }
    Ok(premium + default_accrual * T::from_f64(cds.notional * cds.coupon * 365.0 / 360.0))
}

struct FlatHazardCurve<T: Real> {
    valuation: Date,
    hazard: T,
}

impl<T: Real> Curve<T> for FlatHazardCurve<T> {
    fn valuation_date(&self) -> Date {
        self.valuation
    }

    fn value_kind(&self) -> tenorquant_market::CurveValueKind {
        tenorquant_market::CurveValueKind::SurvivalProbability
    }

    fn day_count(&self) -> Option<DayCount> {
        Some(DayCount::Act365F)
    }

    fn value(&self, date: Date) -> Result<T> {
        let fraction =
            DayCount::Act365F.year_fraction(self.valuation, date, DayCountContext::default())?;
        Ok((-self.hazard.clone() * T::from_f64(fraction)).exp())
    }
}

impl CreditProduct for StandardCds {
    fn credit_key(&self) -> &CreditCurveKey {
        &self.credit
    }

    fn recovery_rate(&self) -> f64 {
        self.recovery_rate
    }

    fn with_recovery_rate(&self, recovery_rate: f64) -> Self {
        let mut product = self.clone();
        product.recovery_rate = recovery_rate;
        product
    }

    fn default_amount(&self, recovery_rate: f64) -> f64 {
        self.notional * (1.0 - recovery_rate)
    }

    fn default_side(&self) -> f64 {
        side_sign(self.side)
    }

    fn accrued_premium_on_default(
        &self,
        default_date: Date,
        context: &MarketContext,
    ) -> Result<f64> {
        let dates = self.dates(context)?;
        accrued_premium_for_periods(
            &dates.periods,
            self.notional,
            self.coupon,
            self.convention.premium_day_count,
            default_date,
        )
    }
}
