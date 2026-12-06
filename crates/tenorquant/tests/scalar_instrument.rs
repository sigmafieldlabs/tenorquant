//! The public facade prices identically through direct generic and type-erased calls.

use std::sync::Arc;

use tenorquant::core::{Dual, Dual2, Real, VariableId};
use tenorquant::market::{ConstantCurve, CurveId, Market, Result};
use tenorquant::pricing::{Instrument, Priceable, PricingContext, PricingResult};
use tenorquant::{Currency, Date, DayCount, ReferenceData};

#[derive(Debug, Clone, Copy)]
struct FixedCashflow {
    amount: f64,
    year_fraction: f64,
}

impl Priceable for FixedCashflow {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        _context: &PricingContext,
    ) -> Result<PricingResult<T>> {
        let usd = Currency::new("USD")?;
        let rate = market
            .discount(usd, usd)?
            .zero_rate(Date::EPOCH.add_days(1)?, DayCount::Act365F)?;
        let time = T::from_f64(self.year_fraction);
        let discount = (-rate * time).exp();
        let pv = T::from_f64(self.amount) * discount;
        Ok(PricingResult::new(pv))
    }
}

fn product() -> FixedCashflow {
    FixedCashflow {
        amount: 100.0,
        year_fraction: 2.0,
    }
}

fn market<T: Real>(rate: T) -> Result<Market<T>> {
    let usd = Currency::new("USD")?;
    let id = CurveId::new("USD.SOFR")?;
    Market::builder()
        .with_curve(
            id.clone(),
            Arc::new(ConstantCurve::new(Date::EPOCH, rate, DayCount::Act365F)),
        )?
        .with_discount_route(usd, usd, id)
        .build()
}

fn context() -> Result<PricingContext> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    Ok(PricingContext::new(Date::EPOCH, Arc::new(data)))
}

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-12 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected:.16e}, found {actual:.16e}"
    );
}

#[test]
fn f64_direct_and_erased_pricing_are_identical() -> Result<()> {
    let market = market(0.04)?;
    let context = context()?;
    let direct = product().price(&market, &context)?;
    let instrument = Instrument::new(product());
    let erased = instrument.clone().price(&market, &context)?;
    let cloned = instrument.price(&market, &context)?;

    assert_eq!(direct, erased);
    assert_eq!(direct, cloned);
    assert_close(direct.pv().value(), 100.0 * (-0.04_f64 * 2.0).exp());
    Ok(())
}

#[test]
fn dual_direct_and_erased_pricing_are_identical_with_gradient() -> Result<()> {
    let rate_id = VariableId::new("USD.SOFR")?;
    let market = market(Dual::variable(rate_id.clone(), 0.04))?;
    let context = context()?;
    let direct = product().price(&market, &context)?;
    let erased = Instrument::new(product()).price(&market, &context)?;

    assert_eq!(direct, erased);
    let expected_pv = 100.0 * (-0.04_f64 * 2.0).exp();
    assert_close(direct.pv().value(), expected_pv);
    assert_close(direct.pv().derivative(&rate_id), -2.0 * expected_pv);
    Ok(())
}

#[test]
fn dual2_direct_and_erased_pricing_are_identical_with_hessian() -> Result<()> {
    let rate_id = VariableId::new("USD.SOFR")?;
    let market = market(Dual2::variable(rate_id.clone(), 0.04))?;
    let context = context()?;
    let direct = product().price(&market, &context)?;
    let erased = Instrument::new(product()).price(&market, &context)?;

    assert_eq!(direct, erased);
    let expected_pv = 100.0 * (-0.04_f64 * 2.0).exp();
    assert_close(direct.pv().value(), expected_pv);
    assert_close(direct.pv().derivative(&rate_id), -2.0 * expected_pv);
    assert_close(
        direct.pv().second_derivative(&rate_id, &rate_id),
        4.0 * expected_pv,
    );
    Ok(())
}
