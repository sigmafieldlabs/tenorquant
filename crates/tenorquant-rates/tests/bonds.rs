//! Fixed-rate bond price/yield and futures basis/repo checks.

use std::sync::Arc;

use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, Frequency, GenerationDirection, Real,
    RollConvention, ScheduleSpec, StubConvention,
};
use tenorquant_data::{Measure, ReferenceData, Side, template_key};
use tenorquant_market::{ConstantCurve, Curve, CurveId, Market, MarketContext, Result};
use tenorquant_rates::{BondFuture, FixedRateBond};

fn context() -> Result<MarketContext> {
    Ok(MarketContext::new(
        Date::EPOCH,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    ))
}

fn schedule(years: i32, frequency: Frequency) -> Result<ScheduleSpec> {
    Ok(ScheduleSpec {
        effective_date: Date::EPOCH,
        termination_date: Date::EPOCH.add_days(365 * years)?,
        frequency,
        roll: RollConvention::Day(1),
        business_day_convention: BusinessDayConvention::Following,
        accrual_calendar: "US.SETTLEMENT".parse()?,
        payment_calendar: "US.SETTLEMENT".parse()?,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    })
}

fn market<T: Real>(rate: T) -> Result<Market<T>> {
    let usd = Currency::new("USD")?;
    let curve: Arc<dyn Curve<T>> =
        Arc::new(ConstantCurve::new(Date::EPOCH, rate, DayCount::Act365F));
    Market::builder()
        .with_curve(CurveId::new("USD.DISC")?, curve)?
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .build()
}

fn bond(coupon_rate: f64, settlement: Date, frequency: Frequency) -> Result<FixedRateBond> {
    Ok(FixedRateBond {
        schedule: schedule(5, frequency)?,
        notional: 1_000_000.0,
        coupon_rate,
        day_count: DayCount::Act365F,
        currency: Currency::new("USD")?,
        settlement,
        redemption: 1.0,
        quote_key: template_key("USD.BOND.TEST", "5Y", Measure::Price, Side::Mid)?,
    })
}

#[test]
fn zero_coupon_dirty_price_pv_and_yield_are_consistent() -> Result<()> {
    let context = context()?;
    let market = market(0.05_f64)?;
    let bond = bond(0.0, Date::EPOCH, Frequency::Annual)?;
    let expected = 100.0 * (-0.05_f64 * 5.0).exp();
    assert!((bond.dirty_price(&market, &context)? - expected).abs() < 1e-12);
    assert!((bond.clean_price(&market, &context)? - expected).abs() < 1e-12);
    assert!((bond.price(&market, &context)?.pv() - 10_000.0 * expected).abs() < 1e-8);
    let yield_decimal = bond.yield_to_maturity(expected, &context)?;
    assert!((yield_decimal - (0.05_f64.exp() - 1.0)).abs() < 1e-10);
    Ok(())
}

#[test]
fn coupon_bond_separates_accrued_interest_from_clean_price() -> Result<()> {
    let context = context()?;
    let market = market(0.05_f64)?;
    let settlement = Date::EPOCH.add_days(182)?;
    let bond = bond(0.04, settlement, Frequency::Annual)?;
    let expected_accrued = 100.0 * 0.04 * 182.0 / 365.0;
    assert!((bond.accrued_interest(settlement, &context)? - expected_accrued).abs() < 1e-12);
    let dirty = bond.dirty_price(&market, &context)?;
    let clean = bond.clean_price(&market, &context)?;
    assert!((dirty - clean - expected_accrued).abs() < 1e-12);
    let round_trip = bond.yield_to_maturity(clean, &context)?;
    let regenerated = bond.yield_to_maturity(bond.clean_price(&market, &context)?, &context)?;
    assert!((round_trip - regenerated).abs() < 1e-12);
    Ok(())
}

#[test]
fn bond_future_basis_and_implied_repo_use_the_same_invoice() -> Result<()> {
    let context = context()?;
    let market = market(0.05_f64)?;
    let bond = bond(0.0, Date::EPOCH, Frequency::Annual)?;
    let dirty = bond.dirty_price(&market, &context)?;
    let delivery = Date::EPOCH.add_days(182)?;
    let time = 182.0 / 365.0;
    let conversion_factor = 0.9;
    let futures_price = dirty * (1.0 + 0.03 * time) / conversion_factor;
    let future = BondFuture {
        bond,
        conversion_factor,
        futures_price,
        delivery_date: delivery,
        notional: 100_000.0,
    };
    let basis = future.basis(&market, &context)?;
    assert!((basis + dirty * 0.03 * time).abs() < 1e-10);
    let repo = future.implied_repo(&market, &context)?;
    assert!((repo - 0.03).abs() < 1e-12);
    Ok(())
}
