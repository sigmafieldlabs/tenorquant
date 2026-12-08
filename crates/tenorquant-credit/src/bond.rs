//! Defaultable fixed-rate bonds with survival-weighted coupons and midpoint recovery.

use std::sync::Arc;

use tenorquant_core::{Date, Real};
use tenorquant_data::{Measure, QuoteKey};
use tenorquant_market::{CalibrationInstrument, Curve, Error, Market, MarketContext, Result};
use tenorquant_pricing::{Priceable, PricingResult};
use tenorquant_rates::FixedRateBond;

use crate::{CreditCurveKey, CreditProduct, survival_curve};

type CreditCurve<T> = Arc<dyn Curve<T>>;

/// A fixed-rate bond whose issuer can default between coupon dates.
#[derive(Debug, Clone)]
pub struct RiskyBond {
    /// Contractual bond cashflows and clean-price convention.
    pub bond: FixedRateBond,
    /// Issuer and obligation survival-curve identity.
    pub credit: CreditCurveKey,
    /// Recovery modelling assumption in `[0, 1)`.
    pub recovery_rate: f64,
}

impl RiskyBond {
    fn curves<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<(CreditCurve<T>, CreditCurve<T>)> {
        if self.credit.currency != self.bond.currency
            || !self.recovery_rate.is_finite()
            || !(0.0..1.0).contains(&self.recovery_rate)
            || self.bond.quote_key.measure != Measure::Price
        {
            return Err(Error::InvalidSpecification(
                "risky-bond currency, recovery, or quote convention is invalid".into(),
            ));
        }
        let survival = survival_curve(market, &self.credit)?;
        let discount = market.discount(self.bond.currency, self.bond.currency)?;
        if survival.valuation_date() != context.valuation
            || discount.valuation_date() != context.valuation
        {
            return Err(Error::InvalidSpecification(
                "risky-bond curves must share the valuation date".into(),
            ));
        }
        Ok((survival, discount))
    }

    /// Returns the PV of coupons and redemption conditional on survival to each payment date.
    ///
    /// # Errors
    ///
    /// Propagates cashflow, curve, and day-count errors.
    pub fn survival_value<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let (survival, discount) = self.curves(market, context)?;
        let mut value = T::from_f64(0.0);
        for flow in self.bond.cashflows(context)? {
            if flow.payment >= context.valuation {
                value = value
                    + T::from_f64(flow.amount)
                        * discount.value(flow.payment)?
                        * survival.value(flow.payment)?;
            }
        }
        Ok(value)
    }

    /// Returns the expected PV of notional recovery at integer-day coupon-period midpoints.
    ///
    /// # Errors
    ///
    /// Propagates schedule, curve, and date errors.
    pub fn default_recovery_value<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let (survival, discount) = self.curves(market, context)?;
        let schedule = context.reference_data.make_schedule(&self.bond.schedule)?;
        let flows = self.bond.cashflows(context)?;
        if schedule.periods().len() != flows.len() {
            return Err(Error::InvalidSpecification(
                "risky-bond cashflow and accrual-period counts differ".into(),
            ));
        }
        let mut value = T::from_f64(0.0);
        for (period, flow) in schedule.periods().iter().zip(flows) {
            if flow.payment < context.valuation {
                continue;
            }
            let eff_start = period.accrual_start.max(context.valuation);
            if eff_start >= period.accrual_end {
                continue;
            }
            let midpoint = eff_start.add_days(eff_start.days_until(period.accrual_end) / 2)?;
            let default_probability =
                survival.value(eff_start)? - survival.value(period.accrual_end)?;
            let notional = self.bond.notional;
            value = value
                + T::from_f64(self.recovery_rate * notional)
                    * discount.value(midpoint)?
                    * default_probability;
        }
        Ok(value)
    }

    /// Prices survival-weighted coupons plus expected default recovery.
    ///
    /// # Errors
    ///
    /// Propagates cashflow, curve, and recovery errors.
    pub fn value<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        Ok(self.survival_value(market, context)? + self.default_recovery_value(market, context)?)
    }

    /// Returns risky dirty price per 100 face at the bond's settlement date.
    ///
    /// # Errors
    ///
    /// Propagates pricing and discounting errors.
    pub fn dirty_price<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let discount = market.discount(self.bond.currency, self.bond.currency)?;
        let eff_settlement = self.bond.settlement.max(context.valuation);
        Ok(
            self.value(market, context)? / discount.value(eff_settlement)?
                * T::from_f64(100.0 / self.bond.notional),
        )
    }

    /// Returns risky clean price per 100 face after subtracting accrued interest.
    ///
    /// # Errors
    ///
    /// Propagates pricing and accrued-interest errors.
    pub fn clean_price<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        Ok(self.dirty_price(market, context)?
            - T::from_f64(self.bond.accrued_interest(self.bond.settlement, context)?))
    }

    /// Returns accrued interest per 100 face using the underlying bond convention.
    ///
    /// # Errors
    ///
    /// Propagates schedule and day-count errors.
    pub fn accrued_interest(&self, date: Date, context: &MarketContext) -> Result<f64> {
        self.bond.accrued_interest(date, context)
    }
}

impl Priceable for RiskyBond {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(self.value(market, context)?))
    }
}

impl<T: Real> CalibrationInstrument<T> for RiskyBond {
    fn key(&self) -> &QuoteKey {
        &self.bond.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.clean_price(market, context)
    }
}

impl CreditProduct for RiskyBond {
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
        self.bond.notional * recovery_rate
    }

    fn default_side(&self) -> f64 {
        1.0
    }

    fn accrued_premium_on_default(
        &self,
        _default_date: Date,
        _context: &MarketContext,
    ) -> Result<f64> {
        // RiskyBondEngine's recovery model uses notional recovery and does not add a separate
        // default-accrual coupon payment.
        Ok(0.0)
    }
}
