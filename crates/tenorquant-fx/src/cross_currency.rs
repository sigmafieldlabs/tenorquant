//! Cross-currency and non-deliverable interest-rate swaps.

use std::sync::Arc;

use tenorquant_core::{
    BusinessDayConvention, Date, DayCountContext, Frequency, GenerationDirection, Real,
    RollConvention, Schedule, SchedulePeriod, ScheduleSpec, StubConvention, Tenor,
};
use tenorquant_data::{
    CalendarEntry, CurrencyPair, IndexId, InstrumentKey, Measure, QuoteKey, ReferenceData, Side,
    Template, Term,
};
use tenorquant_market::{
    CalibrationInstrument, Curve, Error, Market, MarketContext, MissingFixingPolicy, Result,
    fx_fixing_date, fx_settlement_calendar, fx_spot,
};
use tenorquant_pricing::{Priceable, PricingResult};
use tenorquant_rates::{
    ClearingProfile, FixedLeg, InstrumentConvention, RateIndexCatalogue, RfrCoupon, RfrLeg,
    SpreadHandling, projected_rate,
};

fn validate_leg(leg: &RfrLeg) -> Result<()> {
    if !leg.notional.is_finite() || leg.notional <= 0.0 || !leg.spread.is_finite() {
        return Err(Error::InvalidSpecification(
            "cross-currency leg notional must be positive and spread finite".into(),
        ));
    }
    if leg.spread != 0.0 && leg.fixing.spread_handling == SpreadHandling::None {
        return Err(Error::InvalidSpecification(
            "a nonzero spread requires explicit RFR spread handling".into(),
        ));
    }
    Ok(())
}

fn fraction(leg: &RfrLeg, schedule: &Schedule, period: &SchedulePeriod) -> Result<f64> {
    let value = leg.day_count.year_fraction(
        period.accrual_start,
        period.accrual_end,
        DayCountContext {
            schedule: Some(schedule),
            calendar: None,
        },
    )?;
    if !value.is_finite() || value <= 0.0 {
        return Err(Error::InvalidSpecification(
            "cross-currency accrual fraction must be positive".into(),
        ));
    }
    Ok(value)
}

fn coupon_rate<T: Real>(
    leg: &RfrLeg,
    period: &SchedulePeriod,
    spread: f64,
    market: &Market<T>,
    context: &MarketContext,
) -> Result<T> {
    projected_rate(
        &RfrCoupon {
            index: leg.index.clone(),
            calendar: leg.calendar.clone(),
            accrual_start: period.accrual_start,
            accrual_end: period.accrual_end,
            day_count: leg.day_count,
            spread,
            fixing: leg.fixing.clone(),
        },
        market,
        context,
    )
}

fn rfr_pv<T: Real>(
    leg: &RfrLeg,
    market: &Market<T>,
    context: &MarketContext,
    discount: &Arc<dyn Curve<T>>,
    spread: f64,
    notional: impl Fn(Date) -> Result<T>,
) -> Result<T> {
    let schedule = context.reference_data.make_schedule(&leg.schedule)?;
    let mut result = T::from_f64(0.0);
    for period in schedule.periods() {
        result = result
            + coupon_rate(leg, period, spread, market, context)?
                * discount.value(period.payment)?
                * notional(period.accrual_start)?
                * T::from_f64(fraction(leg, &schedule, period)?);
    }
    Ok(result)
}

fn rfr_annuity<T: Real>(
    leg: &RfrLeg,
    context: &MarketContext,
    discount: &Arc<dyn Curve<T>>,
) -> Result<T> {
    let schedule = context.reference_data.make_schedule(&leg.schedule)?;
    let mut result = T::from_f64(0.0);
    for period in schedule.periods() {
        result = result
            + discount.value(period.payment)?
                * T::from_f64(
                    leg.notional_on(period.accrual_start) * fraction(leg, &schedule, period)?,
                );
    }
    Ok(result)
}

fn reset_forward_curve<T: Real>(
    market: &Market<T>,
    pair: &CurrencyPair,
) -> Result<tenorquant_market::FxForwardCurve<T>> {
    let spot = fx_spot(market, pair)?;
    let base_collateral = market.discount(pair.base, pair.quote)?;
    let quote_collateral = market.discount(pair.quote, pair.quote)?;
    Ok(tenorquant_market::FxForwardCurve::new(
        *pair,
        spot,
        base_collateral,
        quote_collateral,
    ))
}

fn observed_or_forward_with<T: Real>(
    market: &Market<T>,
    context: &MarketContext,
    pair: &CurrencyPair,
    index: &IndexId,
    date: Date,
    forward: impl FnOnce(Date) -> Result<T>,
) -> Result<T> {
    let convention = context.reference_data.fx_fixing(index)?;
    if convention.pair != *pair {
        return Err(Error::InvalidSpecification(format!(
            "FX fixing {index} does not match {}",
            pair.code()
        )));
    }
    let fixing_date = fx_fixing_date(&context.reference_data, index, date)?;
    if let Some(fixing) = market.fixings().get(index, fixing_date) {
        return Ok(T::from_f64(fixing.value));
    }
    if fixing_date < context.valuation
        && context.missing_fixing_policy == MissingFixingPolicy::Error
    {
        return Err(Error::MissingData(format!("fixing {index} on {date}")));
    }
    forward(fixing_date)
}

fn observed_or_forward<T: Real>(
    market: &Market<T>,
    context: &MarketContext,
    pair: &CurrencyPair,
    index: &IndexId,
    date: Date,
) -> Result<T> {
    observed_or_forward_with(market, context, pair, index, date, |fixing_date| {
        tenorquant_market::fx_forward_curve(market, pair)?.value(fixing_date)
    })
}

fn observed_or_reset_forward<T: Real>(
    market: &Market<T>,
    context: &MarketContext,
    pair: &CurrencyPair,
    index: &IndexId,
    date: Date,
) -> Result<T> {
    observed_or_forward_with(market, context, pair, index, date, |fixing_date| {
        reset_forward_curve(market, pair)?.value(fixing_date)
    })
}

/// A float/float cross-currency swap with optional principal exchanges and MTM resets.
///
/// The base leg is converted to quote currency at current spot. Base-currency cashflows are
/// discounted using the `(base, quote)` collateral route; quote cashflows use `(quote, quote)`.
/// MTM resets change the quote notional to `base_notional × forward_fx(fixing_date)` using the
/// same collateral routes and cash-settle the quote-notional difference on each reset payment date.
/// Initial quote notional must equal base notional times `initial_fx_rate`. `price` is positive for
/// receiving the base leg unless `pay_base`.
#[derive(Debug, Clone)]
pub struct CrossCurrencySwap {
    /// Base-currency floating leg.
    pub base_leg: RfrLeg,
    /// Quote-currency floating leg.
    pub quote_leg: RfrLeg,
    /// Pair matching base and quote leg currencies.
    pub pair: CurrencyPair,
    /// Initial quote/base FX rate associated with the initial principal exchange.
    pub initial_fx_rate: f64,
    /// Whether initial and final principal amounts are exchanged.
    pub exchange_notionals: bool,
    /// Strictly increasing MTM resets between effective and maturity dates.
    pub mtm_resets: Vec<crate::MtmReset>,
    /// Optional published fixing index used for historical resets.
    pub reset_fixing_index: Option<IndexId>,
    /// Whether the base leg is paid rather than received.
    pub pay_base: bool,
    /// Par-spread calibration quote key; spread is on the base leg.
    pub quote_key: QuoteKey,
}

/// Trade inputs for a convention-constructed RFR/RFR cross-currency basis swap.
#[derive(Debug, Clone)]
pub struct RfrXcsTrade {
    /// Trade date from which spot settlement is derived.
    pub date: Date,
    /// Contractual swap tenor from effective date.
    pub tenor: Tenor,
    /// Coupon frequency shared by both RFR legs.
    pub frequency: Frequency,
    /// Currency pair matching the base and quote legs.
    pub pair: CurrencyPair,
    /// Positive notional on the base-currency leg.
    pub base_notional: f64,
    /// Initial quote/base FX rate establishing the initial quote notional.
    pub initial_fx_rate: f64,
    /// Basis spread applied to the base leg as a decimal rate.
    pub base_spread: f64,
    /// Spread-application rule used on the base leg.
    pub spread_handling: SpreadHandling,
    /// Whether initial and final principal amounts are exchanged.
    pub exchange_notionals: bool,
    /// Whether the base leg is paid rather than received.
    pub pay_base: bool,
}

struct XcsComponents<T: Real> {
    base_total: T,
    quote_total: T,
    base_annuity: T,
}

impl CrossCurrencySwap {
    /// Constructs a float/float RFR cross-currency swap with harmonised joint-calendar schedules.
    ///
    /// Both legs share one accrual and payment schedule rolled on the pair's joint settlement
    /// calendar (`FX.<PAIR>.SETTLEMENT`) with `profile.payment_lag`, preventing domestic OIS lag
    /// differences (such as GBP `0D`, EUR `1D`, or CAD `1D` versus USD `2D`) from desynchronising
    /// cross-currency cashflows. Daily overnight RFR observations retain each leg's domestic index
    /// fixing calendar. Returns the swap together with `ReferenceData` containing the joint
    /// settlement calendar entry.
    ///
    /// # Errors
    ///
    /// Returns an error for negative profile lags, currency/convention mismatches, missing RFR
    /// fixing methods, missing pair or index metadata, or invalid trade notionals/rates.
    pub fn from_rfr_conventions(
        base_convention: &InstrumentConvention,
        quote_convention: &InstrumentConvention,
        trade: RfrXcsTrade,
        profile: &ClearingProfile,
        reference: &ReferenceData,
    ) -> Result<(Self, ReferenceData)> {
        if profile.payment_lag < 0 || profile.spot_lag.is_some_and(|lag| lag < 0) {
            return Err(Error::InvalidSpecification(format!(
                "negative lag in clearing profile {}",
                profile.id
            )));
        }
        let base_index = reference.get::<RateIndexCatalogue>(&base_convention.index)?;
        let quote_index = reference.get::<RateIndexCatalogue>(&quote_convention.index)?;
        if base_index.currency != trade.pair.base || quote_index.currency != trade.pair.quote {
            return Err(Error::InvalidSpecification(format!(
                "RFR index currencies ({}, {}) do not match pair {}",
                base_index.currency,
                quote_index.currency,
                trade.pair.code()
            )));
        }
        let mut base_fixing = base_convention.rfr_fixing.clone().ok_or_else(|| {
            Error::MissingData(format!("RFR fixing method for {}", base_convention.id))
        })?;
        let mut quote_fixing = quote_convention.rfr_fixing.clone().ok_or_else(|| {
            Error::MissingData(format!("RFR fixing method for {}", quote_convention.id))
        })?;
        base_fixing.payment_delay_days = profile.payment_lag;
        quote_fixing.payment_delay_days = profile.payment_lag;
        base_fixing.spread_handling = trade.spread_handling;

        let pair_convention = reference.currency_pair(&trade.pair)?;
        let joint = fx_settlement_calendar(reference, &trade.pair)?;
        let joint_id = joint.id().clone();
        let spot_lag = profile.spot_lag.unwrap_or(pair_convention.spot_lag);
        let effective_date = joint.add_business_days(trade.date, spot_lag)?;
        let termination_date = trade.tenor.add_to(effective_date)?;

        let updated_reference = if reference.calendar(&joint_id).is_ok() {
            reference.clone()
        } else {
            reference
                .overlay()
                .with_calendar(CalendarEntry {
                    calendar: joint,
                    provenance: pair_convention.provenance.clone(),
                })?
                .build()?
        };

        let schedule = ScheduleSpec {
            effective_date,
            termination_date,
            frequency: trade.frequency,
            roll: RollConvention::EffectiveDay,
            business_day_convention: BusinessDayConvention::ModifiedFollowing,
            accrual_calendar: joint_id.clone(),
            payment_calendar: joint_id,
            payment_lag: profile.payment_lag,
            fixing_offset: 0,
            generation: GenerationDirection::Backward,
            stub: StubConvention::Short,
        };
        let swap = Self {
            base_leg: RfrLeg {
                schedule: schedule.clone(),
                notional: trade.base_notional,
                notional_schedule: None,
                index: base_convention.index.clone(),
                calendar: base_index.calendar.clone(),
                spread: trade.base_spread,
                day_count: base_convention.floating_day_count,
                currency: trade.pair.base,
                fixing: base_fixing,
            },
            quote_leg: RfrLeg {
                schedule,
                notional: trade.base_notional * trade.initial_fx_rate,
                notional_schedule: None,
                index: quote_convention.index.clone(),
                calendar: quote_index.calendar.clone(),
                spread: 0.0,
                day_count: quote_convention.floating_day_count,
                currency: trade.pair.quote,
                fixing: quote_fixing,
            },
            pair: trade.pair,
            initial_fx_rate: trade.initial_fx_rate,
            exchange_notionals: trade.exchange_notionals,
            mtm_resets: Vec::new(),
            reset_fixing_index: None,
            pay_base: trade.pay_base,
            quote_key: QuoteKey {
                instrument: InstrumentKey::Template(Template {
                    convention: format!("{}.XCS", trade.pair.code()).parse()?,
                    term: Term::Tenor(trade.tenor),
                    strike: None,
                }),
                measure: Measure::Spread,
                side: Side::Mid,
            },
        };
        swap.validate()?;
        Ok((swap, updated_reference))
    }
    fn validate(&self) -> Result<()> {
        validate_leg(&self.base_leg)?;
        validate_leg(&self.quote_leg)?;
        if self.base_leg.currency != self.pair.base
            || self.quote_leg.currency != self.pair.quote
            || !self.initial_fx_rate.is_finite()
            || self.initial_fx_rate <= 0.0
            || self
                .mtm_resets
                .iter()
                .any(|reset| reset.fixing_date > reset.payment_date)
            || self.mtm_resets.windows(2).any(|resets| {
                resets.first().is_none_or(|first| {
                    resets.last().is_none_or(|last| {
                        first.payment_date >= last.payment_date
                            || first.fixing_date >= last.fixing_date
                    })
                })
            })
        {
            return Err(Error::InvalidSpecification(
                "cross-currency currencies, FX rate, or reset fixing/payment dates are invalid"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Returns the quote notional in force on `date`, including projected MTM resets.
    ///
    /// # Errors
    ///
    /// Propagates historical-fixing, FX, and curve errors.
    pub fn quote_notional_on<T: Real>(
        &self,
        date: Date,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        self.validate()?;
        let reset = self
            .mtm_resets
            .iter()
            .rev()
            .find(|reset| reset.payment_date <= date);
        if let Some(reset) = reset {
            let rate = if let Some(index) = &self.reset_fixing_index {
                observed_or_reset_forward(market, context, &self.pair, index, reset.fixing_date)?
            } else {
                if reset.fixing_date < context.valuation {
                    let fixing = reset.fixing_date;
                    return Err(Error::MissingData(format!(
                        "MTM reset FX fixing on {fixing}"
                    )));
                }
                reset_forward_curve(market, &self.pair)?.value(reset.fixing_date)?
            };
            Ok(T::from_f64(self.base_leg.notional_on(reset.payment_date)) * rate)
        } else {
            Ok(T::from_f64(self.quote_leg.notional_on(date)))
        }
    }

    fn components<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<XcsComponents<T>> {
        self.validate()?;
        let base_discount = market.discount(self.pair.base, self.pair.quote)?;
        let quote_discount = market.discount(self.pair.quote, self.pair.quote)?;
        let spot = fx_spot(market, &self.pair)?;
        let base_schedule = context
            .reference_data
            .make_schedule(&self.base_leg.schedule)?;
        let quote_schedule = context
            .reference_data
            .make_schedule(&self.quote_leg.schedule)?;
        let base_start = base_schedule
            .periods()
            .first()
            .ok_or_else(|| Error::InvalidSpecification("base-leg schedule is empty".into()))?;
        let base_end = base_schedule
            .periods()
            .last()
            .ok_or_else(|| Error::InvalidSpecification("base-leg schedule is empty".into()))?;
        let quote_end = quote_schedule
            .periods()
            .last()
            .ok_or_else(|| Error::InvalidSpecification("quote-leg schedule is empty".into()))?;
        if self.mtm_resets.iter().any(|reset| {
            reset.payment_date <= base_start.accrual_start
                || reset.payment_date >= base_end.accrual_end
        }) {
            return Err(Error::InvalidSpecification(
                "MTM reset payment dates must lie strictly inside the base schedule".into(),
            ));
        }
        let initial_base = self.base_leg.notional_on(base_start.accrual_start);
        let initial_quote = self.quote_leg.notional_on(base_start.accrual_start);
        let expected_quote = initial_base * self.initial_fx_rate;
        if !initial_base.is_finite()
            || !initial_quote.is_finite()
            || (initial_quote - expected_quote).abs() > 1e-10 * expected_quote.abs().max(1.0)
        {
            return Err(Error::InvalidSpecification(
                "initial quote notional must equal base notional times initial_fx_rate".into(),
            ));
        }
        let mut base_total = rfr_pv(
            &self.base_leg,
            market,
            context,
            &base_discount,
            self.base_leg.spread,
            |date| Ok(T::from_f64(self.base_leg.notional_on(date))),
        )? * spot.clone();
        let mut quote_total = rfr_pv(
            &self.quote_leg,
            market,
            context,
            &quote_discount,
            self.quote_leg.spread,
            |date| self.quote_notional_on(date, market, context),
        )?;
        let base_annuity = rfr_annuity(&self.base_leg, context, &base_discount)? * spot.clone();
        if self.exchange_notionals {
            if base_start.accrual_start >= context.valuation {
                base_total = base_total
                    - T::from_f64(initial_base)
                        * base_discount.value(base_start.accrual_start)?
                        * spot.clone();
            }
            if base_end.payment >= context.valuation {
                base_total = base_total
                    + T::from_f64(self.base_leg.notional_on(base_end.accrual_start))
                        * base_discount.value(base_end.payment)?
                        * spot;
            }
            let initial_quote = T::from_f64(initial_quote);
            if base_start.accrual_start >= context.valuation {
                quote_total = quote_total
                    - initial_quote.clone() * quote_discount.value(base_start.accrual_start)?;
            }
            let final_quote = self.quote_notional_on(base_end.accrual_start, market, context)?;
            if quote_end.payment >= context.valuation {
                quote_total =
                    quote_total + final_quote * quote_discount.value(quote_end.payment)?;
            }
            let mut previous = initial_quote;
            for reset in &self.mtm_resets {
                let current = self.quote_notional_on(reset.payment_date, market, context)?;
                if reset.payment_date >= context.valuation {
                    quote_total = quote_total
                        - (current.clone() - previous)
                            * quote_discount.value(reset.payment_date)?;
                }
                previous = current;
            }
        }
        Ok(XcsComponents {
            base_total,
            quote_total,
            base_annuity,
        })
    }

    /// Prices the swap in quote-currency present-value units.
    ///
    /// # Errors
    ///
    /// Propagates schedule, FX, fixing, and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let components = self.components(market, context)?;
        Ok(PricingResult::new(if self.pay_base {
            components.quote_total - components.base_total
        } else {
            components.base_total - components.quote_total
        }))
    }

    /// Returns the base-leg spread that makes the swap par.
    ///
    /// # Errors
    ///
    /// Propagates pricing errors and rejects a zero spread annuity.
    pub fn par_spread<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let components = self.components(market, context)?;
        if components.base_annuity.value().abs() <= 1e-14 {
            return Err(Error::InvalidSpecification(
                "cross-currency spread annuity is zero".into(),
            ));
        }
        Ok(
            (components.quote_total - components.base_total) / components.base_annuity
                + T::from_f64(self.base_leg.spread),
        )
    }
}

impl Priceable for CrossCurrencySwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        CrossCurrencySwap::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for CrossCurrencySwap {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.par_spread(market, context)
    }
}

/// A fixed/floating non-deliverable swap settled entirely in the pair's quote currency.
#[derive(Debug, Clone)]
pub struct NonDeliverableSwap {
    /// Fixed leg in non-deliverable base currency.
    pub fixed: FixedLeg,
    /// Floating leg in the same non-deliverable base currency.
    pub floating: RfrLeg,
    /// Non-deliverable base/settlement quote pair.
    pub pair: CurrencyPair,
    /// FX fixing index applied to every coupon.
    pub fixing_index: IndexId,
    /// Whether fixed is paid and floating received.
    pub pay_fixed: bool,
    /// Par fixed-rate calibration quote key.
    pub quote_key: QuoteKey,
}

struct NdsComponents<T: Real> {
    fixed: T,
    floating: T,
    fixed_annuity: T,
}

impl NonDeliverableSwap {
    fn components<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<NdsComponents<T>> {
        if self.fixed.currency != self.pair.base || self.floating.currency != self.pair.base {
            return Err(Error::InvalidSpecification(
                "non-deliverable legs must use the pair's base currency".into(),
            ));
        }
        validate_leg(&self.floating)?;
        if !self.fixed.notional.is_finite()
            || self.fixed.notional <= 0.0
            || !self.fixed.fixed_rate.is_finite()
        {
            return Err(Error::InvalidSpecification(
                "non-deliverable fixed-leg inputs are invalid".into(),
            ));
        }
        let discount = market.discount(self.pair.quote, self.pair.quote)?;
        let schedule = context.reference_data.make_schedule(&self.fixed.schedule)?;
        let mut fixed_annuity = T::from_f64(0.0);
        for period in schedule.periods() {
            let years = self.fixed.day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            let fx = observed_or_forward(
                market,
                context,
                &self.pair,
                &self.fixing_index,
                period.fixing,
            )?;
            fixed_annuity = fixed_annuity
                + T::from_f64(self.fixed.notional_on(period.accrual_start) * years)
                    * fx
                    * discount.value(period.payment)?;
        }
        let fixed = fixed_annuity.clone() * T::from_f64(self.fixed.fixed_rate);
        let floating_schedule = context
            .reference_data
            .make_schedule(&self.floating.schedule)?;
        let mut floating = T::from_f64(0.0);
        for period in floating_schedule.periods() {
            let projected = coupon_rate(
                &self.floating,
                period,
                self.floating.spread,
                market,
                context,
            )?;
            let fx = observed_or_forward(
                market,
                context,
                &self.pair,
                &self.fixing_index,
                period.fixing,
            )?;
            floating = floating
                + projected
                    * T::from_f64(self.floating.notional_on(period.accrual_start))
                    * T::from_f64(fraction(&self.floating, &floating_schedule, period)?)
                    * fx
                    * discount.value(period.payment)?;
        }
        Ok(NdsComponents {
            fixed,
            floating,
            fixed_annuity,
        })
    }

    /// Prices the swap in settlement quote-currency units.
    ///
    /// # Errors
    ///
    /// Propagates schedule, fixing, forecast, and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let components = self.components(market, context)?;
        Ok(PricingResult::new(if self.pay_fixed {
            components.floating - components.fixed
        } else {
            components.fixed - components.floating
        }))
    }

    /// Returns the fixed rate that makes the non-deliverable swap par.
    ///
    /// # Errors
    ///
    /// Propagates pricing errors and rejects a zero fixed annuity.
    pub fn par_rate<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let components = self.components(market, context)?;
        if components.fixed_annuity.value().abs() <= 1e-14 {
            return Err(Error::InvalidSpecification(
                "non-deliverable fixed annuity is zero".into(),
            ));
        }
        Ok(components.floating / components.fixed_annuity)
    }
}

impl Priceable for NonDeliverableSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        NonDeliverableSwap::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for NonDeliverableSwap {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.par_rate(market, context)
    }
}
