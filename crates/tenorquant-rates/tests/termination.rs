//! Independent final-coupon termination treatment for fixed-rate bonds.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{
    BusinessDayConvention, Currency, DayCount, Frequency, GenerationDirection, RollConvention,
    ScheduleSpec, StubConvention,
};
use tenorquant_data::{Measure, ReferenceData, Side, template_key};
use tenorquant_market::{MarketContext, Result};
use tenorquant_rates::FixedRateBond;

#[derive(Debug, Deserialize)]
struct Fixture {
    source: String,
    bond: BondFixture,
}

#[derive(Debug, Deserialize)]
struct BondFixture {
    start: String,
    end: String,
    notional: f64,
    coupon_rate: f64,
    isda_default: f64,
    isda_termination: f64,
    eurobond: f64,
}

fn bond(fixture: &BondFixture, day_count: DayCount) -> Result<FixedRateBond> {
    Ok(FixedRateBond {
        schedule: ScheduleSpec {
            effective_date: fixture.start.parse()?,
            termination_date: fixture.end.parse()?,
            frequency: Frequency::Annual,
            roll: RollConvention::Day(28),
            business_day_convention: BusinessDayConvention::Unadjusted,
            accrual_calendar: "US.SETTLEMENT".parse()?,
            payment_calendar: "US.SETTLEMENT".parse()?,
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Forward,
            stub: StubConvention::Short,
        },
        notional: fixture.notional,
        coupon_rate: fixture.coupon_rate,
        day_count,
        currency: Currency::new("USD")?,
        settlement: fixture.start.parse()?,
        redemption: 1.0,
        quote_key: template_key("US.TERMINATION.TEST", "1Y", Measure::Price, Side::Mid)?,
    })
}

#[test]
fn final_bond_coupon_matches_quantlib_termination_rules() -> Result<()> {
    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../tenorquant-core/tests/data/day_count_termination.json"
    ))
    .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?;
    assert!(fixture.source.contains("FixedRateCoupon"));
    let context = MarketContext::new(
        fixture.bond.start.parse()?,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    );
    let isda = bond(&fixture.bond, DayCount::ThirtyE360Isda)?;
    let isda_flows = isda.cashflows(&context)?;
    let final_flow = isda_flows.last().ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing termination cashflow".into())
    })?;
    let coupon = final_flow.amount - fixture.bond.notional;
    assert!(
        (coupon - fixture.bond.isda_termination).abs() < 1e-8,
        "actual {coupon}, expected {}",
        fixture.bond.isda_termination
    );
    assert!(fixture.bond.isda_default > fixture.bond.isda_termination);

    let eurobond = bond(&fixture.bond, DayCount::Thirty360Eurobond)?;
    let eurobond_flows = eurobond.cashflows(&context)?;
    let final_flow = eurobond_flows.last().ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing Eurobond cashflow".into())
    })?;
    let coupon = final_flow.amount - fixture.bond.notional;
    assert!(
        (coupon - fixture.bond.eurobond).abs() < 1e-8,
        "actual {coupon}, expected {}",
        fixture.bond.eurobond
    );
    Ok(())
}
