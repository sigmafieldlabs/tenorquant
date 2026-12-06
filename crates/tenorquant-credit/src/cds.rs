//! Credit-default-swap legs, par spreads, upfront values, and intrinsic indices.

use tenorquant_core::{
    BusinessDayConvention, Currency, DayCount, DayCountContext, Real, ScheduleConventions,
    SchedulePolicy, ScheduleSpec,
};
use tenorquant_data::{Measure, QuoteKey};
use tenorquant_market::{CalibrationInstrument, Curve, Error, Market, MarketContext, Result};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::{CreditCurveKey, CreditProduct, accrued_premium_for_periods, survival_curve};

/// Direction of credit protection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectionSide {
    /// Receives loss given default and pays the running premium.
    Buyer,
    /// Pays loss given default and receives the running premium.
    Seller,
}

impl ProtectionSide {
    fn sign(self) -> f64 {
        match self {
            Self::Buyer => 1.0,
            Self::Seller => -1.0,
        }
    }
}

/// Present values of the two CDS legs and their common risky annuity.
#[derive(Debug, Clone, PartialEq)]
pub struct CdsValuation<T: Real> {
    /// Premium-leg present value before applying the protection direction.
    pub premium_leg: T,
    /// Protection-leg present value before applying the protection direction.
    pub protection_leg: T,
    /// Premium PV for a unit annual coupon, including accrual-on-default.
    pub risky_annuity: T,
    /// Present value in the contract's protection direction.
    pub npv: T,
}

/// A single-name CDS with explicit default-timing and premium-settlement switches.
///
/// The midpoint default date is the integer-day midpoint of each accrual interval. When protection
/// or accrued premium is paid at period end, the default probability for the whole interval is
/// discounted at that payment date, matching the stated reference convention.
#[derive(Debug, Clone)]
pub struct CreditDefaultSwap {
    /// Full reference-obligation curve identity.
    pub credit: CreditCurveKey,
    /// Premium accrual and payment schedule.
    pub schedule: ScheduleSpec,
    /// Positive protected notional in `credit.currency` units.
    pub notional: f64,
    /// Annual running coupon as a decimal.
    pub coupon: f64,
    /// Modelling recovery assumption in `[0, 1)`, not a market quote.
    pub recovery_rate: f64,
    /// Premium accrual day count.
    pub day_count: DayCount,
    /// Whether accrued premium is settled on default or at the period payment date.
    pub settles_accrual: bool,
    /// Whether default protection is paid at the midpoint default date or period end.
    pub pays_at_default_time: bool,
    /// Payment-date adjustment convention. Unadjusted payments require zero payment lag.
    pub payment_convention: BusinessDayConvention,
    /// Direction of the position.
    pub side: ProtectionSide,
    /// Running-spread calibration quote.
    pub quote_key: QuoteKey,
}

impl CreditDefaultSwap {
    fn validate(&self, context: &MarketContext) -> Result<()> {
        if !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.coupon.is_finite()
            || self.coupon < 0.0
            || !self.recovery_rate.is_finite()
            || !(0.0..1.0).contains(&self.recovery_rate)
            || self.schedule.effective_date < context.valuation
            || (self.payment_convention == BusinessDayConvention::Unadjusted
                && self.schedule.payment_lag != 0)
            || self.quote_key.measure != Measure::ParRate
        {
            return Err(Error::InvalidSpecification(
                "CDS requires a forward-starting schedule, positive notional, non-negative coupon, valid recovery, and a par-rate quote"
                    .into(),
            ));
        }
        Ok(())
    }

    fn legs<T: Real>(
        &self,
        survival: &dyn Curve<T>,
        discount: &dyn Curve<T>,
        context: &MarketContext,
    ) -> Result<(T, T)> {
        self.validate(context)?;
        if survival.valuation_date() != context.valuation
            || discount.valuation_date() != context.valuation
            || survival.value_kind() != tenorquant_market::CurveValueKind::SurvivalProbability
        {
            return Err(Error::InvalidSpecification(
                "CDS curves must share the valuation date and use survival-probability values"
                    .into(),
            ));
        }
        let schedule = context.reference_data.make_schedule_with_conventions(
            &self.schedule,
            ScheduleConventions {
                accrual: self.schedule.business_day_convention,
                payment: self.payment_convention,
                fixing: BusinessDayConvention::Following,
            },
            SchedulePolicy::default(),
        )?;
        let mut annuity = T::from_f64(0.0);
        let mut protection = T::from_f64(0.0);
        for period in schedule.periods() {
            let fraction = self.day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            if !fraction.is_finite() || fraction <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "CDS accrual periods must have positive year fractions".into(),
                ));
            }
            let payment = period.payment;
            let effective_start = if period.accrual_start <= context.valuation
                && context.valuation <= period.accrual_end
            {
                context.valuation
            } else {
                period.accrual_start
            };
            let default_date =
                effective_start.add_days(effective_start.days_until(period.accrual_end) / 2)?;
            let start_survival = survival.value(effective_start)?;
            let end_survival = survival.value(period.accrual_end)?;
            let payment_survival = survival.value(payment)?;
            if end_survival.value() > start_survival.value() {
                return Err(Error::InvalidSpecification(
                    "CDS survival probability increases over an accrual period".into(),
                ));
            }
            let payment_discount = discount.value(payment)?;
            let default_discount = if self.pays_at_default_time {
                discount.value(default_date)?
            } else {
                payment_discount.clone()
            };
            let default_probability = start_survival - end_survival;
            annuity = annuity
                + payment_discount.clone()
                    * payment_survival
                    * T::from_f64(self.notional * fraction);
            if self.settles_accrual {
                let accrual_fraction = if self.pays_at_default_time {
                    self.day_count.year_fraction(
                        period.accrual_start,
                        default_date,
                        DayCountContext {
                            schedule: Some(&schedule),
                            calendar: None,
                        },
                    )?
                } else {
                    fraction
                };
                let accrual_discount = if self.pays_at_default_time {
                    default_discount.clone()
                } else {
                    payment_discount.clone()
                };
                annuity = annuity
                    + accrual_discount
                        * default_probability.clone()
                        * T::from_f64(self.notional * accrual_fraction);
            }
            protection = protection + default_discount * default_probability;
        }
        let annuity_positive = annuity.clone();
        if annuity_positive.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "CDS risky annuity must be positive".into(),
            ));
        }
        Ok((
            annuity,
            protection * T::from_f64(self.notional * (1.0 - self.recovery_rate)),
        ))
    }

    /// Returns both legs, risky annuity, and direction-adjusted present value.
    ///
    /// # Errors
    ///
    /// Propagates contract-validation, schedule, curve, and discounting errors.
    pub fn valuation<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<CdsValuation<T>> {
        let survival = survival_curve(market, &self.credit)?;
        let discount = market.discount(self.credit.currency, self.credit.currency)?;
        let (annuity, protection) = self.legs(survival.as_ref(), discount.as_ref(), context)?;
        let premium = annuity.clone() * T::from_f64(self.coupon);
        let npv = (protection.clone() - premium.clone()) * T::from_f64(self.side.sign());
        Ok(CdsValuation {
            premium_leg: premium,
            protection_leg: protection,
            risky_annuity: annuity,
            npv,
        })
    }

    /// Returns the running spread that makes the midpoint CDS present value zero.
    ///
    /// # Errors
    ///
    /// Propagates pricing errors and rejects a zero annuity.
    pub fn fair_spread<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let survival = survival_curve(market, &self.credit)?;
        let discount = market.discount(self.credit.currency, self.credit.currency)?;
        let (annuity, protection) = self.legs(survival.as_ref(), discount.as_ref(), context)?;
        Ok(protection / annuity)
    }

    /// Returns the fraction of notional paid by the protection buyer at inception.
    ///
    /// This is `(fair_spread - coupon) × risky_annuity / notional`. A negative result is received
    /// by the protection buyer (paid by the seller). Accrued rebates and standard-contract quote
    /// transformations are not included in this initial convention.
    ///
    /// # Errors
    ///
    /// Propagates valuation and curve errors.
    pub fn upfront_fraction<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let valuation = self.valuation(market, context)?;
        Ok((valuation.protection_leg - valuation.premium_leg) / T::from_f64(self.notional))
    }
}

impl Priceable for CreditDefaultSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(self.valuation(market, context)?.npv))
    }
}

impl<T: Real> CalibrationInstrument<T> for CreditDefaultSwap {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.fair_spread(market, context)
    }
}

/// One reference obligation and its intrinsic-index weight.
#[derive(Debug, Clone)]
pub struct CdsIndexConstituent {
    /// Constituent's full survival-curve identity.
    pub credit: CreditCurveKey,
    /// Recovery modelling assumption for this constituent.
    pub recovery_rate: f64,
    /// Intrinsic weight. All constituent weights must sum to one.
    pub weight: f64,
}

/// An equally dated intrinsic CDS index, without a correlation or tranche model.
#[derive(Debug, Clone)]
pub struct CdsIndex {
    /// Common constituent premium schedule.
    pub schedule: ScheduleSpec,
    /// Common index currency.
    pub currency: Currency,
    /// Positive index notional in currency units.
    pub notional: f64,
    /// Common index running coupon as a decimal.
    pub coupon: f64,
    /// Common premium accrual day count.
    pub day_count: DayCount,
    /// Whether accrued premium is settled on default or at period end.
    pub settles_accrual: bool,
    /// Whether default protection is paid at midpoint default time or period end.
    pub pays_at_default_time: bool,
    /// Common payment-date adjustment convention.
    pub payment_convention: BusinessDayConvention,
    /// Direction of the index position.
    pub side: ProtectionSide,
    /// Constituents and weights in deterministic order.
    pub constituents: Vec<CdsIndexConstituent>,
    /// Intrinsic-spread calibration quote.
    pub quote_key: QuoteKey,
}

impl CdsIndex {
    pub(crate) fn constituent_cds(
        &self,
        constituent: &CdsIndexConstituent,
    ) -> Result<CreditDefaultSwap> {
        if constituent.credit.currency != self.currency
            || !constituent.weight.is_finite()
            || constituent.weight < 0.0
        {
            return Err(Error::InvalidSpecification(
                "CDS index constituent currencies and weights are inconsistent".into(),
            ));
        }
        Ok(CreditDefaultSwap {
            credit: constituent.credit.clone(),
            schedule: self.schedule.clone(),
            notional: self.notional,
            coupon: self.coupon,
            recovery_rate: constituent.recovery_rate,
            day_count: self.day_count,
            settles_accrual: self.settles_accrual,
            pays_at_default_time: self.pays_at_default_time,
            payment_convention: self.payment_convention,
            side: self.side,
            quote_key: self.quote_key.clone(),
        })
    }

    /// Returns the weighted intrinsic legs and direction-adjusted present value.
    ///
    /// Weights must be non-negative and sum to one within `1e-12`. No default settlement, index
    /// roll, weight redistribution, or tranche correlation is inferred.
    ///
    /// # Errors
    ///
    /// Propagates constituent pricing and validation errors.
    pub fn valuation<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<CdsValuation<T>> {
        if self.constituents.is_empty()
            || (self
                .constituents
                .iter()
                .map(|constituent| constituent.weight)
                .sum::<f64>()
                - 1.0)
                .abs()
                > 1e-12
        {
            return Err(Error::InvalidSpecification(
                "CDS index requires non-empty weights summing to one".into(),
            ));
        }
        let mut annuity = T::from_f64(0.0);
        let mut protection = T::from_f64(0.0);
        for constituent in &self.constituents {
            let cds = self.constituent_cds(constituent)?;
            let survival = survival_curve(market, &constituent.credit)?;
            let discount = market.discount(self.currency, self.currency)?;
            let (constituent_annuity, constituent_protection) =
                cds.legs(survival.as_ref(), discount.as_ref(), context)?;
            annuity = annuity + constituent_annuity * T::from_f64(constituent.weight);
            protection = protection + constituent_protection * T::from_f64(constituent.weight);
        }
        let premium = annuity.clone() * T::from_f64(self.coupon);
        let npv = (protection.clone() - premium.clone()) * T::from_f64(self.side.sign());
        Ok(CdsValuation {
            premium_leg: premium,
            protection_leg: protection,
            risky_annuity: annuity,
            npv,
        })
    }

    /// Returns total constituent protection PV divided by total constituent risky annuity.
    ///
    /// # Errors
    ///
    /// Propagates valuation errors and rejects a zero aggregate annuity.
    pub fn intrinsic_spread<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let valuation = self.valuation(market, context)?;
        if valuation.risky_annuity.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "CDS index aggregate risky annuity must be positive".into(),
            ));
        }
        Ok(valuation.protection_leg / valuation.risky_annuity)
    }

    /// Returns `quoted_index_spread - intrinsic_spread` in decimal spread units.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-finite quote or a constituent valuation failure.
    pub fn index_basis<T: Real>(
        &self,
        quoted_index_spread: f64,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        if !quoted_index_spread.is_finite() {
            return Err(Error::InvalidSpecification(
                "CDS index quote must be finite".into(),
            ));
        }
        Ok(T::from_f64(quoted_index_spread) - self.intrinsic_spread(market, context)?)
    }
}

impl Priceable for CdsIndex {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(self.valuation(market, context)?.npv))
    }
}

impl<T: Real> CalibrationInstrument<T> for CdsIndex {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.intrinsic_spread(market, context)
    }
}

impl CreditProduct for CreditDefaultSwap {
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
        self.side.sign()
    }

    fn accrued_premium_on_default(
        &self,
        default_date: tenorquant_core::Date,
        context: &MarketContext,
    ) -> Result<f64> {
        let schedule = context.reference_data.make_schedule_with_conventions(
            &self.schedule,
            ScheduleConventions {
                accrual: self.schedule.business_day_convention,
                payment: self.payment_convention,
                fixing: BusinessDayConvention::Following,
            },
            SchedulePolicy::default(),
        )?;
        accrued_premium_for_periods(
            schedule.periods(),
            self.notional,
            self.coupon,
            self.day_count,
            default_date,
        )
    }
}
