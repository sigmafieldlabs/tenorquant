//! ISDA termination and Eurobond day-count behavior in WebAssembly.
#![cfg(target_arch = "wasm32")]

use std::sync::Arc;

use tenorquant::core::{
    BusinessDayConvention, DayCountContext, GenerationDirection, RollConvention, ScheduleSpec,
    StubConvention,
};
use tenorquant::data::{Measure, Side, template_key};
use tenorquant::market::MarketContext;
use tenorquant::rates::FixedRateBond;
use tenorquant::{Currency, Date, DayCount, Frequency, ReferenceData};
use wasm_bindgen_test::wasm_bindgen_test;

fn evaluate() -> tenorquant_market::Result<(f64, f64, f64)> {
    let start = Date::from_ymd(2026, 2, 28)?;
    let end = Date::from_ymd(2027, 2, 28)?;
    let termination = DayCount::ThirtyE360Isda.year_fraction_with_termination(
        start,
        end,
        Some(end),
        DayCountContext::default(),
    )?;
    let eurobond = DayCount::Thirty360Eurobond.year_fraction_with_termination(
        start,
        end,
        Some(end),
        DayCountContext::default(),
    )?;
    let bond = FixedRateBond {
        schedule: ScheduleSpec {
            effective_date: start,
            termination_date: end,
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
        notional: 1_000_000.0,
        coupon_rate: 0.036,
        day_count: DayCount::ThirtyE360Isda,
        currency: Currency::new("USD")?,
        settlement: start,
        redemption: 1.0,
        quote_key: template_key("US.TERMINATION.WASM", "1Y", Measure::Price, Side::Mid)?,
    };
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let context = MarketContext::new(start, Arc::new(data));
    let flows = bond.cashflows(&context)?;
    let final_flow = flows.last().ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing termination cashflow".into())
    })?;
    Ok((termination, eurobond, final_flow.amount - 1_000_000.0))
}

#[wasm_bindgen_test]
fn february_termination_matches_quantlib() {
    let result = evaluate();
    assert!(result.is_ok());
    if let Ok((termination, eurobond, coupon)) = result {
        assert!((termination - 0.994_444_444_444_444_5).abs() < 1e-12);
        assert_eq!(eurobond, 1.0);
        assert!((coupon - 35_800.0).abs() < 1e-8);
    }
}
