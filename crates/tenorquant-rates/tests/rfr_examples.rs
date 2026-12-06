//! D10 official ARRC/BoE/ISDA and QuantLib 1.44 RFR worked-example checks.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, Frequency, GenerationDirection,
    RollConvention, ScheduleSpec, StubConvention,
};
use tenorquant_data::{Fixing, FixingStore, ReferenceData, Timestamp};
use tenorquant_market::{ConstantCurve, Curve, CurveId, Market, MarketContext, MarketObjectId};
use tenorquant_rates::{
    CompoundingMethod, FORECAST_ROUTING_ID, ForecastRouting, ForecastRoutingKind, RatesDocument,
    RfrCoupon, RfrFixingMethod, RfrLeg, SpreadHandling, projected_rate,
};

#[derive(Deserialize)]
struct DatedFixing {
    date: Date,
    rate: f64,
}

#[derive(Deserialize)]
struct InArrearsCase {
    accrual_start: Date,
    accrual_end: Date,
    rate: f64,
    amount: f64,
}

#[derive(Deserialize)]
struct LookbackNoShiftCase {
    accrual_start: Date,
    accrual_end: Date,
    lookback_days: i32,
    rate: f64,
    rate_rounded_7dp: f64,
    daily_rounded_3dp_rate: f64,
    amount: f64,
}

#[derive(Deserialize)]
struct ObservationShiftCase {
    accrual_start: Date,
    accrual_end: Date,
    lookback_days: i32,
    rate: f64,
    sofr_index_rate: f64,
    amount: f64,
}

#[derive(Deserialize)]
struct LockoutCase {
    accrual_start: Date,
    accrual_end: Date,
    lockout_days: i32,
    rate: f64,
    amount: f64,
}

#[derive(Deserialize)]
struct SimpleAveragingCase {
    accrual_start: Date,
    accrual_end: Date,
    rate: f64,
}

#[derive(Deserialize)]
struct SoniaShiftCase {
    accrual_start: Date,
    accrual_end: Date,
    lookback_days: i32,
    rate: f64,
    rate_rounded_6dp: f64,
    amount: f64,
}

#[derive(Deserialize)]
struct RfrExamplesFixture {
    valuation_date: Date,
    nominal: f64,
    sofr_fixings: Vec<DatedFixing>,
    sonia_fixings: Vec<DatedFixing>,
    sofr_in_arrears: InArrearsCase,
    sofr_lookback_no_shift: LookbackNoShiftCase,
    sofr_observation_shift: ObservationShiftCase,
    sofr_lockout_2d: LockoutCase,
    sofr_simple_averaging: SimpleAveragingCase,
    sonia_observation_shift_5d: SoniaShiftCase,
}

fn setup()
-> std::result::Result<(RfrExamplesFixture, Market<f64>, MarketContext), Box<dyn std::error::Error>>
{
    let fixture: RfrExamplesFixture = serde_json::from_str(include_str!("data/rfr_examples.json"))?;
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut ref_builder = base.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))?
        .register(&mut ref_builder);
    let reference = Arc::new(ref_builder.build()?);

    let mut fixings = FixingStore::new();
    let published = Timestamp::new("2026-12-01T12:00:00Z")?;
    for entry in &fixture.sofr_fixings {
        fixings = fixings.with_fixing(
            "USD.SOFR".parse()?,
            entry.date,
            Fixing {
                value: entry.rate,
                published: published.clone(),
                revised: false,
                sequence: None,
            },
        )?;
    }
    for entry in &fixture.sonia_fixings {
        fixings = fixings.with_fixing(
            "GBP.SONIA".parse()?,
            entry.date,
            Fixing {
                value: entry.rate,
                published: published.clone(),
                revised: false,
                sequence: None,
            },
        )?;
    }

    let usd = Currency::new("USD")?;
    let gbp = Currency::new("GBP")?;
    // Unit discount curve (rate = 0) so `RfrLeg::pv` equals undiscounted coupon cashflow amount.
    let unit_curve: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
        fixture.valuation_date,
        0.0,
        DayCount::Act365F,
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
    let context = MarketContext::new(fixture.valuation_date, reference);
    Ok((fixture, market, context))
}

fn single_period_leg(coupon: &RfrCoupon, currency: Currency, notional: f64) -> RfrLeg {
    RfrLeg {
        schedule: ScheduleSpec {
            effective_date: coupon.accrual_start,
            termination_date: coupon.accrual_end,
            frequency: Frequency::Annual,
            roll: RollConvention::EffectiveDay,
            business_day_convention: BusinessDayConvention::Unadjusted,
            accrual_calendar: coupon.calendar.clone(),
            payment_calendar: coupon.calendar.clone(),
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Backward,
            stub: StubConvention::Short,
        },
        notional,
        notional_schedule: None,
        index: coupon.index.clone(),
        calendar: coupon.calendar.clone(),
        spread: coupon.spread,
        day_count: coupon.day_count,
        currency,
        fixing: coupon.fixing.clone(),
    }
}

#[test]
fn official_sofr_and_sonia_rfr_examples_match_quantlib_arrc_and_boe()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let (fixture, market, context) = setup()?;
    let usd = Currency::new("USD")?;
    let gbp = Currency::new("GBP")?;

    // 1. In-arrears across US Thanksgiving (Thu Nov 26) and weekend (Sat/Sun Nov 28-29)
    let in_arrears_method = RfrFixingMethod {
        payment_delay_days: 2,
        lookback_days: 0,
        lockout_days: 0,
        observation_shift: false,
        method: CompoundingMethod::Compounding,
        spread_handling: SpreadHandling::None,
        daily_rounding: None,
        rate_rounding: None,
    };
    let in_arrears_coupon = RfrCoupon {
        index: "USD.SOFR".parse()?,
        calendar: "US.SETTLEMENT".parse()?,
        accrual_start: fixture.sofr_in_arrears.accrual_start,
        accrual_end: fixture.sofr_in_arrears.accrual_end,
        day_count: DayCount::Act360,
        spread: 0.0,
        fixing: in_arrears_method,
    };
    let in_arrears_rate = projected_rate(&in_arrears_coupon, &market, &context)?;
    assert!((in_arrears_rate - fixture.sofr_in_arrears.rate).abs() < 1e-14);
    let in_arrears_leg = single_period_leg(&in_arrears_coupon, usd, fixture.nominal);
    assert!((in_arrears_leg.pv(&market, &context)? - fixture.sofr_in_arrears.amount).abs() < 1e-8);

    // 2. ARRC Lookback without Observation Shift + 5-decimal-% (7dp decimal) & daily rounding
    let lookback_method = RfrFixingMethod {
        payment_delay_days: 0,
        lookback_days: fixture.sofr_lookback_no_shift.lookback_days,
        lockout_days: 0,
        observation_shift: false,
        method: CompoundingMethod::Compounding,
        spread_handling: SpreadHandling::None,
        daily_rounding: None,
        rate_rounding: None,
    };
    let mut lookback_coupon = RfrCoupon {
        accrual_start: fixture.sofr_lookback_no_shift.accrual_start,
        accrual_end: fixture.sofr_lookback_no_shift.accrual_end,
        fixing: lookback_method,
        ..in_arrears_coupon.clone()
    };
    assert!(
        (projected_rate(&lookback_coupon, &market, &context)?
            - fixture.sofr_lookback_no_shift.rate)
            .abs()
            < 1e-14
    );
    let lookback_leg = single_period_leg(&lookback_coupon, usd, fixture.nominal);
    assert!(
        (lookback_leg.pv(&market, &context)? - fixture.sofr_lookback_no_shift.amount).abs() < 1e-8
    );
    lookback_coupon.fixing.rate_rounding = Some(7);
    assert!(
        (projected_rate(&lookback_coupon, &market, &context)?
            - fixture.sofr_lookback_no_shift.rate_rounded_7dp)
            .abs()
            < 1e-15
    );
    lookback_coupon.fixing.rate_rounding = None;
    lookback_coupon.fixing.daily_rounding = Some(3);
    assert!(
        (projected_rate(&lookback_coupon, &market, &context)?
            - fixture.sofr_lookback_no_shift.daily_rounded_3dp_rate)
            .abs()
            < 1e-14
    );

    // 3. ISDA 2021 / FRBNY SOFR Index Observation Period Shift (7-day accrual vs 6-day obs window!)
    let obs_shift_method = RfrFixingMethod {
        payment_delay_days: 0,
        lookback_days: fixture.sofr_observation_shift.lookback_days,
        lockout_days: 0,
        observation_shift: true,
        method: CompoundingMethod::Compounding,
        spread_handling: SpreadHandling::None,
        daily_rounding: None,
        rate_rounding: None,
    };
    let obs_shift_coupon = RfrCoupon {
        accrual_start: fixture.sofr_observation_shift.accrual_start,
        accrual_end: fixture.sofr_observation_shift.accrual_end,
        fixing: obs_shift_method,
        ..in_arrears_coupon.clone()
    };
    let obs_shift_rate = projected_rate(&obs_shift_coupon, &market, &context)?;
    assert!((obs_shift_rate - fixture.sofr_observation_shift.rate).abs() < 1e-14);
    assert!((obs_shift_rate - fixture.sofr_observation_shift.sofr_index_rate).abs() < 1e-15);
    let obs_shift_leg = single_period_leg(&obs_shift_coupon, usd, fixture.nominal);
    assert!(
        (obs_shift_leg.pv(&market, &context)? - fixture.sofr_observation_shift.amount).abs() < 1e-8
    );

    // 4. Lockout (2 business days frozen onto Nov 25)
    let lockout_method = RfrFixingMethod {
        payment_delay_days: 0,
        lookback_days: 0,
        lockout_days: fixture.sofr_lockout_2d.lockout_days,
        observation_shift: false,
        method: CompoundingMethod::Compounding,
        spread_handling: SpreadHandling::None,
        daily_rounding: None,
        rate_rounding: None,
    };
    let lockout_coupon = RfrCoupon {
        accrual_start: fixture.sofr_lockout_2d.accrual_start,
        accrual_end: fixture.sofr_lockout_2d.accrual_end,
        fixing: lockout_method,
        ..in_arrears_coupon.clone()
    };
    assert!(
        (projected_rate(&lockout_coupon, &market, &context)? - fixture.sofr_lockout_2d.rate).abs()
            < 1e-14
    );
    let lockout_leg = single_period_leg(&lockout_coupon, usd, fixture.nominal);
    assert!((lockout_leg.pv(&market, &context)? - fixture.sofr_lockout_2d.amount).abs() < 1e-8);

    // 5. Simple arithmetic averaging with multi-day holiday/weekend weights
    let simple_coupon = RfrCoupon {
        accrual_start: fixture.sofr_simple_averaging.accrual_start,
        accrual_end: fixture.sofr_simple_averaging.accrual_end,
        fixing: RfrFixingMethod {
            method: CompoundingMethod::Averaging,
            ..in_arrears_coupon.fixing.clone()
        },
        ..in_arrears_coupon
    };
    assert!(
        (projected_rate(&simple_coupon, &market, &context)? - fixture.sofr_simple_averaging.rate)
            .abs()
            < 1e-14
    );

    // 6. Bank of England SONIA 5-business-day observation shift + 4-decimal-% (6dp decimal) rounding
    let sonia_method = RfrFixingMethod {
        payment_delay_days: 0,
        lookback_days: fixture.sonia_observation_shift_5d.lookback_days,
        lockout_days: 0,
        observation_shift: true,
        method: CompoundingMethod::Compounding,
        spread_handling: SpreadHandling::None,
        daily_rounding: None,
        rate_rounding: None,
    };
    let mut sonia_coupon = RfrCoupon {
        index: "GBP.SONIA".parse()?,
        calendar: "GB.LONDON".parse()?,
        accrual_start: fixture.sonia_observation_shift_5d.accrual_start,
        accrual_end: fixture.sonia_observation_shift_5d.accrual_end,
        day_count: DayCount::Act365F,
        spread: 0.0,
        fixing: sonia_method,
    };
    assert!(
        (projected_rate(&sonia_coupon, &market, &context)?
            - fixture.sonia_observation_shift_5d.rate)
            .abs()
            < 1e-14
    );
    let sonia_leg = single_period_leg(&sonia_coupon, gbp, fixture.nominal);
    assert!(
        (sonia_leg.pv(&market, &context)? - fixture.sonia_observation_shift_5d.amount).abs() < 1e-8
    );
    sonia_coupon.fixing.rate_rounding = Some(6);
    assert!(
        (projected_rate(&sonia_coupon, &market, &context)?
            - fixture.sonia_observation_shift_5d.rate_rounded_6dp)
            .abs()
            < 1e-15
    );

    // 7. Invalid negative lags, excessive lockout, and missing historical fixings are rejected.
    let mut bad_lockout = sonia_coupon.clone();
    bad_lockout.fixing.lookback_days = 0;
    bad_lockout.fixing.observation_shift = false;
    bad_lockout.fixing.lockout_days = 10;
    assert!(projected_rate(&bad_lockout, &market, &context).is_err());

    let mut bad_negative = sonia_coupon;
    bad_negative.fixing.lookback_days = -1;
    assert!(projected_rate(&bad_negative, &market, &context).is_err());

    // Historical period with empty FixingStore must NOT bypass strict missing-fixing checks via fast path.
    let empty_market = Market::builder()
        .with_curve(CurveId::new("UNIT.DISC")?, market.discount(usd, usd)?)?
        .with_discount_route(usd, usd, CurveId::new("UNIT.DISC")?)
        .with_object::<ForecastRoutingKind>(MarketObjectId::new(FORECAST_ROUTING_ID)?, {
            let mut r = ForecastRouting::new();
            r.insert("USD.SOFR".parse()?, CurveId::new("UNIT.DISC")?);
            r
        })
        .build()?;
    assert!(projected_rate(&lockout_coupon, &empty_market, &context).is_err());
    Ok(())
}
