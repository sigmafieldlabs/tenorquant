//! Official ARRC/BoE/ISDA RFR worked examples in WebAssembly.
#![cfg(target_arch = "wasm32")]

use std::sync::Arc;

use tenorquant_data::{Fixing, FixingStore, ReferenceData, Timestamp};
use tenorquant_market::{ConstantCurve, Curve, CurveId, Market, MarketContext, MarketObjectId};
use tenorquant_rates::{
    CompoundingMethod, FORECAST_ROUTING_ID, ForecastRouting, ForecastRoutingKind, RatesDocument,
    RfrCoupon, RfrFixingMethod, SpreadHandling, projected_rate,
};
use wasm_bindgen_test::wasm_bindgen_test;

fn run_rfr_example_checks() -> tenorquant_market::Result<()> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut ref_builder = base.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?
        .register(&mut ref_builder);
    let reference = Arc::new(ref_builder.build()?);

    let valuation = tenorquant::Date::from_ymd(2026, 12, 1)?;
    let published = Timestamp::new("2026-12-01T12:00:00Z")?;
    let mut fixings = FixingStore::new();
    for (day, rate) in [
        (18, 0.045),
        (19, 0.0452),
        (20, 0.0455),
        (23, 0.0458),
        (24, 0.046),
        (25, 0.0463),
        (27, 0.0467),
        (30, 0.047),
    ] {
        fixings = fixings.with_fixing(
            "USD.SOFR".parse()?,
            tenorquant::Date::from_ymd(2026, 11, day)?,
            Fixing {
                value: rate,
                published: published.clone(),
                revised: false,
                sequence: None,
            },
        )?;
    }
    for (month, day, rate) in [
        (8, 19, 0.047012),
        (8, 20, 0.047025),
        (8, 21, 0.04705),
        (8, 24, 0.0471),
        (8, 25, 0.047125),
        (8, 26, 0.04715),
        (8, 27, 0.047175),
        (8, 28, 0.0472),
        (9, 1, 0.047225),
    ] {
        fixings = fixings.with_fixing(
            "GBP.SONIA".parse()?,
            tenorquant::Date::from_ymd(2026, month, day)?,
            Fixing {
                value: rate,
                published: published.clone(),
                revised: false,
                sequence: None,
            },
        )?;
    }

    let usd = tenorquant::Currency::new("USD")?;
    let gbp = tenorquant::Currency::new("GBP")?;
    let unit_curve: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
        valuation,
        0.0,
        tenorquant::DayCount::Act365F,
    ));
    let mut routing = ForecastRouting::new();
    routing.insert("USD.SOFR".parse()?, CurveId::new("UNIT.DISC")?);
    routing.insert("GBP.SONIA".parse()?, CurveId::new("UNIT.DISC")?);
    let market = Market::builder()
        .with_fixings(fixings)
        .with_curve(CurveId::new("UNIT.DISC")?, unit_curve)?
        .with_discount_route(usd, usd, CurveId::new("UNIT.DISC")?)
        .with_discount_route(gbp, gbp, CurveId::new("UNIT.DISC")?)
        .with_object::<ForecastRoutingKind>(MarketObjectId::new(FORECAST_ROUTING_ID)?, routing)
        .build()?;
    let context = MarketContext::new(valuation, reference);

    let base_method = RfrFixingMethod {
        payment_delay_days: 0,
        lookback_days: 0,
        lockout_days: 0,
        observation_shift: false,
        method: CompoundingMethod::Compounding,
        spread_handling: SpreadHandling::None,
        daily_rounding: None,
        rate_rounding: None,
    };
    let in_arrears = RfrCoupon {
        index: "USD.SOFR".parse()?,
        calendar: "US.SETTLEMENT".parse()?,
        accrual_start: tenorquant::Date::from_ymd(2026, 11, 23)?,
        accrual_end: tenorquant::Date::from_ymd(2026, 12, 1)?,
        day_count: tenorquant::DayCount::Act360,
        spread: 0.0,
        fixing: base_method.clone(),
    };
    assert!((projected_rate(&in_arrears, &market, &context)? - 0.046455452377943685).abs() < 1e-14);

    let lookback_rounded = RfrCoupon {
        fixing: RfrFixingMethod {
            lookback_days: 2,
            rate_rounding: Some(7),
            ..base_method.clone()
        },
        ..in_arrears.clone()
    };
    assert!((projected_rate(&lookback_rounded, &market, &context)? - 0.0458425).abs() < 1e-15);

    let obs_shift = RfrCoupon {
        accrual_end: tenorquant::Date::from_ymd(2026, 11, 30)?,
        fixing: RfrFixingMethod {
            lookback_days: 2,
            observation_shift: true,
            ..base_method.clone()
        },
        ..in_arrears.clone()
    };
    assert!((projected_rate(&obs_shift, &market, &context)? - 0.04559488856329175).abs() < 1e-14);

    let lockout = RfrCoupon {
        fixing: RfrFixingMethod {
            lockout_days: 2,
            ..base_method.clone()
        },
        ..in_arrears
    };
    assert!((projected_rate(&lockout, &market, &context)? - 0.04621777733465726).abs() < 1e-14);

    let sonia_shift = RfrCoupon {
        index: "GBP.SONIA".parse()?,
        calendar: "GB.LONDON".parse()?,
        accrual_start: tenorquant::Date::from_ymd(2026, 8, 26)?,
        accrual_end: tenorquant::Date::from_ymd(2026, 9, 3)?,
        day_count: tenorquant::DayCount::Act365F,
        spread: 0.0,
        fixing: RfrFixingMethod {
            lookback_days: 5,
            observation_shift: true,
            rate_rounding: Some(6),
            ..base_method
        },
    };
    assert!((projected_rate(&sonia_shift, &market, &context)? - 0.047074).abs() < 1e-15);
    Ok(())
}

#[wasm_bindgen_test]
fn official_rfr_examples_match_in_wasm() {
    let result = run_rfr_example_checks();
    assert!(result.is_ok(), "rfr_examples failed: {:?}", result.err());
}
