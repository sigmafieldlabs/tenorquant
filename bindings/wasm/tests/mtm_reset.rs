//! Explicit T-2 MTM cross-currency reset behavior in a WebAssembly runtime.
#![cfg(target_arch = "wasm32")]

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant::core::{
    BusinessDayConvention, GenerationDirection, RollConvention, ScheduleSpec, StubConvention,
};
use tenorquant::data::{CurrencyPair, Measure, Side, template_key};
use tenorquant::fx::{CrossCurrencySwap, MtmReset};
use tenorquant::market::{
    ConstantCurve, CurveId, FxRates, FxRatesKind, Market, MarketContext, MarketObjectId,
};
use tenorquant::rates::{
    CompoundingMethod, ForecastRouting, ForecastRoutingKind, RfrFixingMethod, RfrLeg,
    SpreadHandling,
};
use tenorquant::{Currency, Date, DayCount, Frequency, ReferenceData};
use wasm_bindgen_test::wasm_bindgen_test;

fn schedule(calendar: &str) -> tenorquant_market::Result<ScheduleSpec> {
    Ok(ScheduleSpec {
        effective_date: Date::from_ymd(2026, 1, 1)?,
        termination_date: Date::from_ymd(2028, 1, 1)?,
        frequency: Frequency::SemiAnnual,
        roll: RollConvention::Day(1),
        business_day_convention: BusinessDayConvention::ModifiedFollowing,
        accrual_calendar: calendar.parse()?,
        payment_calendar: calendar.parse()?,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    })
}

fn leg(
    currency: Currency,
    index: &str,
    notional: f64,
    schedule: ScheduleSpec,
    spread: f64,
) -> tenorquant_market::Result<RfrLeg> {
    Ok(RfrLeg {
        schedule: schedule.clone(),
        notional,
        notional_schedule: None,
        index: index.parse()?,
        calendar: schedule.accrual_calendar,
        spread,
        day_count: DayCount::Act360,
        currency,
        fixing: RfrFixingMethod {
            payment_delay_days: 0,
            lookback_days: 0,
            lockout_days: 0,
            observation_shift: false,
            method: CompoundingMethod::Compounding,
            spread_handling: SpreadHandling::FlatCompounding,
            daily_rounding: None,
            rate_rounding: None,
        },
    })
}

fn evaluate() -> tenorquant_market::Result<(f64, f64)> {
    let valuation = Date::from_ymd(2026, 1, 1)?;
    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    let pair = CurrencyPair::new(eur, usd)?;
    let mut routing = ForecastRouting::new();
    routing.insert("EUR.ESTR".parse()?, CurveId::new("EUR.PROJECTION")?);
    routing.insert("USD.SOFR".parse()?, CurveId::new("USD.DISC")?);
    let market = Market::builder()
        .with_curve(
            CurveId::new("EUR.PROJECTION")?,
            Arc::new(ConstantCurve::new(valuation, 0.02, DayCount::Act365F)),
        )?
        .with_curve(
            CurveId::new("EUR.USD")?,
            Arc::new(ConstantCurve::new(valuation, 0.025, DayCount::Act365F)),
        )?
        .with_curve(
            CurveId::new("USD.DISC")?,
            Arc::new(ConstantCurve::new(valuation, 0.05, DayCount::Act365F)),
        )?
        .with_discount_route(eur, eur, CurveId::new("EUR.PROJECTION")?)
        .with_discount_route(eur, usd, CurveId::new("EUR.USD")?)
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .with_object::<ForecastRoutingKind>(MarketObjectId::new("RATES.FORECAST_ROUTING")?, routing)
        .with_object::<FxRatesKind>(
            MarketObjectId::new("FX.RATES")?,
            FxRates::new(BTreeMap::from([(pair, 1.2)]), BTreeMap::new()),
        )
        .build()?;
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let context = MarketContext::new(valuation, Arc::new(data));
    let reset = MtmReset {
        payment_date: Date::from_ymd(2026, 7, 1)?,
        fixing_date: Date::from_ymd(2026, 6, 29)?,
    };
    let swap = CrossCurrencySwap {
        base_leg: leg(eur, "EUR.ESTR", 1_000_000.0, schedule("EUR.TARGET")?, 0.0)?,
        quote_leg: leg(
            usd,
            "USD.SOFR",
            1_200_000.0,
            schedule("US.SETTLEMENT")?,
            0.001,
        )?,
        pair,
        initial_fx_rate: 1.2,
        exchange_notionals: true,
        mtm_resets: vec![
            reset,
            MtmReset {
                payment_date: Date::from_ymd(2027, 1, 4)?,
                fixing_date: Date::from_ymd(2026, 12, 30)?,
            },
            MtmReset {
                payment_date: Date::from_ymd(2027, 7, 1)?,
                fixing_date: Date::from_ymd(2027, 6, 29)?,
            },
        ],
        reset_fixing_index: Some("WMR.EURUSD.1600.LDN".parse()?),
        pay_base: false,
        quote_key: template_key("EURUSD.XCS.MTM.WASM", "2Y", Measure::Spread, Side::Mid)?,
    };
    let notional = swap.quote_notional_on(reset.payment_date, &market, &context)?;
    let pv = *swap.price(&market, &context)?.pv();
    Ok((notional, pv))
}

#[wasm_bindgen_test]
fn t2_mtm_reset_matches_independent_reference() {
    let result = evaluate();
    assert!(result.is_ok());
    if let Ok((notional, pv)) = result {
        assert!((notional - 1_214_802.887_069_292_4).abs() < 1e-8);
        assert!((pv - -14_110.423_891_127_317).abs() < 1e-6);
    }
}
