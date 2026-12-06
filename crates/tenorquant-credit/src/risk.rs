//! Shared credit-risk measures and hazard-shifted market construction.

use std::sync::Arc;

use tenorquant_core::{Date, DayCount, DayCountContext, Real, SchedulePeriod};
use tenorquant_market::{Error, Market, MarketContext, MarketObjectId, Result};
use tenorquant_pricing::Priceable;

use crate::{CreditCurveKey, HazardShiftedCurve, SurvivalRoutingKind};

/// Credit products supported by the shared risk helpers.
pub trait CreditProduct: Priceable + Clone {
    /// Full reference-obligation curve identity.
    fn credit_key(&self) -> &CreditCurveKey;
    /// Recovery modelling assumption in `[0, 1)`.
    fn recovery_rate(&self) -> f64;
    /// Returns an identical product with a different recovery assumption.
    fn with_recovery_rate(&self, recovery_rate: f64) -> Self;
    /// Amount paid on an immediate default, before discounting and side signing.
    fn default_amount(&self, recovery_rate: f64) -> f64;
    /// Sign of the default payment for the position.
    fn default_side(&self) -> f64;
    /// Premium accrued to a default date, positive as an amount owed to the seller.
    ///
    /// Products whose reference engine does not include default coupon accrual return zero.
    fn accrued_premium_on_default(
        &self,
        default_date: Date,
        context: &MarketContext,
    ) -> Result<f64>;
}

/// Returns the PV change per one-basis-point parallel hazard-rate increase.
///
/// Central differences use survival probabilities $Q_\pm(t)=Q(t)\exp(\mp 10^{-4}y(t))$;
/// this is a hazard shock, not an arbitrary spread multiplier.
///
/// # Errors
///
/// Propagates curve-routing, pricing, and validation errors.
pub fn cs01<P: CreditProduct, T: Real>(
    product: &P,
    market: &Market<T>,
    context: &MarketContext,
) -> Result<T> {
    let up = hazard_shocked_market(market, product.credit_key(), 1e-4)?;
    let down = hazard_shocked_market(market, product.credit_key(), -1e-4)?;
    let up_pv = product.price(&up, context)?.pv().clone();
    let down_pv = product.price(&down, context)?.pv().clone();
    Ok((up_pv - down_pv) / T::from_f64(2.0))
}

/// Returns the PV change per unit recovery-rate increase, using central differences.
///
/// # Errors
///
/// Returns an error for a non-positive/non-finite bump, invalid resulting recovery, or pricing
/// failures.
pub fn recovery_risk<P: CreditProduct, T: Real>(
    product: &P,
    market: &Market<T>,
    context: &MarketContext,
    bump: f64,
) -> Result<T> {
    if !bump.is_finite() || bump <= 0.0 {
        return Err(Error::InvalidSpecification(
            "recovery-risk bump must be positive and finite".into(),
        ));
    }
    let up_recovery = product.recovery_rate() + bump;
    let down_recovery = product.recovery_rate() - bump;
    if !(0.0..1.0).contains(&up_recovery) || !(0.0..1.0).contains(&down_recovery) {
        return Err(Error::InvalidSpecification(
            "recovery-risk bump moves recovery outside [0, 1)".into(),
        ));
    }
    let up = product.with_recovery_rate(up_recovery);
    let down = product.with_recovery_rate(down_recovery);
    let up_pv = up.price(market, context)?.pv().clone();
    let down_pv = down.price(market, context)?.pv().clone();
    Ok((up_pv - down_pv) / T::from_f64(2.0 * bump))
}

/// Returns immediate-default P&L: recovery value at valuation minus current product PV.
///
/// For a CDS this is $(1-R)N$ signed by protection side; for a risky bond it is $RN$. The
/// calculation is deliberately not a default-time integration over future cashflows.
///
/// # Errors
///
/// Propagates pricing and discount-curve errors.
pub fn jump_to_default_pnl<P: CreditProduct, T: Real>(
    product: &P,
    market: &Market<T>,
    context: &MarketContext,
) -> Result<T> {
    let discount = market.discount(product.credit_key().currency, product.credit_key().currency)?;
    let recovery_value = T::from_f64(product.default_amount(product.recovery_rate()))
        * discount.value(context.valuation)?
        * T::from_f64(product.default_side());
    Ok(recovery_value - product.price(market, context)?.pv().clone())
}

fn hazard_shocked_market<T: Real>(
    market: &Market<T>,
    key: &CreditCurveKey,
    shift: f64,
) -> Result<Market<T>> {
    if !shift.is_finite() {
        return Err(Error::InvalidSpecification(
            "hazard shock must be finite".into(),
        ));
    }
    let routing_id = MarketObjectId::<SurvivalRoutingKind>::new("CREDIT.SURVIVAL.ROUTING")?;
    let curve_id = market.get(&routing_id)?.curve_id(key)?.clone();
    let base = market.curve(&curve_id)?;
    let builder = market
        .to_builder()
        .replace_curve(curve_id, Arc::new(HazardShiftedCurve::new(base, shift)?));
    builder.build()
}

pub(crate) fn accrued_premium_for_periods(
    periods: &[SchedulePeriod],
    notional: f64,
    coupon: f64,
    day_count: DayCount,
    default_date: Date,
) -> Result<f64> {
    for (index, period) in periods.iter().enumerate() {
        let is_final = index + 1 == periods.len();
        if (default_date >= period.accrual_start && default_date < period.accrual_end)
            || (is_final && default_date == period.accrual_end)
        {
            let fraction = day_count.year_fraction(
                period.accrual_start,
                default_date.add_days(1)?,
                DayCountContext::default(),
            )?;
            return Ok(notional * coupon * fraction);
        }
    }
    Err(Error::InvalidSpecification(
        "default date is outside the product's accrual schedule".into(),
    ))
}
