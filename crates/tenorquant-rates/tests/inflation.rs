//! CPI interpolation, calibration AD, inflation swaps, and indexed-bond checks.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, Dual, Frequency, GenerationDirection, Real,
    RollConvention, ScheduleSpec, StubConvention, VariableId,
};
use tenorquant_data::{Measure, ReferenceData, Side, template_key};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, Market, MarketBuilder, MarketContext, MarketObjectBuilder,
    Result,
};
use tenorquant_rates::{
    CpiCurve, CpiCurveBuilder, CpiInterpolation, FixedRateBond, InflationLinkedBond,
    InflationObservation, InflationRateBounds, ReferenceMonth, YearOnYearInflationSwap,
    ZeroCouponInflationSwap,
};

#[derive(Debug, Deserialize)]
struct ConventionFixture {
    source: String,
    us_cpi: UsCpiFixture,
    uk_rpi: UkRpiFixture,
    yoy: YoyFixture,
}

#[derive(Debug, Deserialize)]
struct UsCpiFixture {
    observation_lag_months: u32,
    january_1996_cpi: f64,
    february_1996_cpi: f64,
    date: String,
    reference_cpi_unrounded: f64,
    reference_cpi_official_five_decimals: f64,
}

#[derive(Debug, Deserialize)]
struct UkRpiFixture {
    observation_lag_months: u32,
    payment_date: String,
    reference_rpi: f64,
}

#[derive(Debug, Deserialize)]
struct YoyFixture {
    uncapped_rate: f64,
    cap: f64,
    capped_rate: f64,
    floor: f64,
    floored_rate: f64,
}

fn fixture() -> Result<ConventionFixture> {
    serde_json::from_str(include_str!("data/inflation_conventions.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))
}

fn valuation() -> Result<Date> {
    Ok(Date::from_ymd(2026, 1, 1)?)
}

fn context() -> Result<MarketContext> {
    Ok(MarketContext::new(
        valuation()?,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    ))
}

fn cpi<T: Real>(values: Vec<T>, seasonality: Option<[f64; 12]>) -> Result<CpiCurve<T>> {
    let first = ReferenceMonth::new(2026, 1)?;
    let observations = values
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            let offset = i32::try_from(index).map_err(|_| {
                tenorquant_market::Error::InvalidSpecification("CPI test index is invalid".into())
            })?;
            Ok((first.shift(offset)?, value))
        })
        .collect::<Result<Vec<_>>>()?;
    CpiCurve::new(valuation()?, observations, seasonality)
}

fn values<T: Real>() -> Vec<T> {
    (0..13)
        .map(|index| T::from_f64(100.0 + 0.4 * index as f64))
        .collect()
}

fn observation() -> Result<InflationObservation> {
    Ok(InflationObservation {
        cpi_curve: tenorquant_market::CurveId::new("US.CPI")?,
        observation_lag_months: 0,
        interpolation: CpiInterpolation::ReferenceMonth,
    })
}

fn market<T: Real>(curve: CpiCurve<T>) -> Result<Market<T>> {
    let usd = Currency::new("USD")?;
    let discount: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        valuation()?,
        T::from_f64(0.03),
        DayCount::Act365F,
    ));
    Market::builder()
        .with_curve(CurveId::new("US.CPI")?, Arc::new(curve))?
        .with_curve(CurveId::new("USD.DISC")?, discount)?
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .build()
}

#[test]
fn cpi_interpolates_within_month_and_reproduces_seasonal_nodes() -> Result<()> {
    let curve = cpi(values::<f64>(), None)?;
    let january_15 = Date::from_ymd(2026, 1, 15)?;
    let expected = 100.0 + 0.4 * 14.0 / 31.0;
    assert!((curve.value(january_15)? - expected).abs() < 1e-12);
    assert_eq!(
        curve.reference_value(Date::from_ymd(2026, 3, 1)?, 1)?,
        100.4
    );
    let mut factors = [1.0; 12];
    factors[1] = 1.01;
    let seasonal = cpi(values::<f64>(), Some(factors))?;
    assert!((seasonal.value(Date::from_ymd(2026, 2, 1)?)? - 100.4).abs() < 1e-12);
    assert!((seasonal.value(Date::from_ymd(2026, 3, 1)?)? - 100.8).abs() < 1e-12);
    Ok(())
}

#[test]
fn cpi_builder_retains_month_derivatives() -> Result<()> {
    let months = vec![ReferenceMonth::new(2026, 1)?, ReferenceMonth::new(2026, 2)?];
    let builder = CpiCurveBuilder::new(
        CurveId::new("US.CPI")?,
        valuation()?,
        months,
        vec![100.0, 100.4],
        None,
    )?;
    let id = VariableId::new("US.CPI|2026-01")?;
    let parameters = vec![Dual::variable(id.clone(), 100.0), Dual::from_f64(100.4)];
    let mut market = MarketBuilder::new();
    builder.build(&parameters, &mut market, &context()?)?;
    let market = market.build()?;
    let value = market
        .curve(&CurveId::new("US.CPI")?)?
        .value(valuation()?)?;
    assert_eq!(value.derivative(&id), 1.0);
    Ok(())
}

#[test]
fn zero_coupon_inflation_par_rate_makes_swap_zero() -> Result<()> {
    let market = market(cpi(values::<f64>(), None)?)?;
    let context = context()?;
    let mut swap = ZeroCouponInflationSwap {
        start: valuation()?,
        end: Date::from_ymd(2027, 1, 1)?,
        payment: Date::from_ymd(2027, 1, 1)?,
        notional: 1_000_000.0,
        fixed_rate: 0.0,
        day_count: DayCount::Act365F,
        currency: Currency::new("USD")?,
        observation: observation()?,
        base_cpi: 100.0,
        quote_key: template_key("US.CPI.ZC", "1Y", Measure::ParRate, Side::Mid)?,
    };
    let rate = swap.par_rate(&market, &context)?;
    assert!((rate - 0.048).abs() < 1e-12);
    swap.fixed_rate = rate;
    assert!(swap.price(&market, &context)?.pv().abs() < 1e-8);
    Ok(())
}

fn annual_schedule() -> Result<ScheduleSpec> {
    Ok(ScheduleSpec {
        effective_date: valuation()?,
        termination_date: Date::from_ymd(2027, 1, 1)?,
        frequency: Frequency::Annual,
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

#[test]
fn year_on_year_inflation_uses_twelve_month_cpi_ratio() -> Result<()> {
    let market = market(cpi(values::<f64>(), None)?)?;
    let context = context()?;
    let mut swap = YearOnYearInflationSwap {
        schedule: annual_schedule()?,
        notional: 1_000_000.0,
        fixed_rate: 0.0,
        day_count: DayCount::Act365F,
        currency: Currency::new("USD")?,
        observation: observation()?,
        bounds: None,
        quote_key: template_key("US.CPI.YOY", "1Y", Measure::ParRate, Side::Mid)?,
    };
    let rate = swap.par_rate(&market, &context)?;
    assert!((rate - 0.048).abs() < 1e-12);
    swap.fixed_rate = rate;
    assert!(swap.price(&market, &context)?.pv().abs() < 1e-8);
    Ok(())
}

#[test]
fn inflation_linked_bond_indexes_principal_and_coupons() -> Result<()> {
    let market = market(cpi(values::<f64>(), None)?)?;
    let context = context()?;
    let bond = InflationLinkedBond {
        bond: FixedRateBond {
            schedule: annual_schedule()?,
            notional: 1_000_000.0,
            coupon_rate: 0.02,
            day_count: DayCount::Act365F,
            currency: Currency::new("USD")?,
            settlement: valuation()?,
            redemption: 1.0,
            quote_key: template_key("US.TIPS.TEST", "1Y", Measure::Price, Side::Mid)?,
        },
        observation: observation()?,
        base_cpi: 100.0,
        minimum_redemption: None,
    };
    let flows = bond.bond.cashflows(&context)?;
    let valuation = valuation()?;
    let expected = flows
        .iter()
        .map(|flow| {
            let years = f64::from(valuation.days_until(flow.payment)) / 365.0;
            flow.amount * 1.048 * (-0.03_f64 * years).exp()
        })
        .sum::<f64>();
    assert!((bond.price(&market, &context)?.pv() - expected).abs() < 1e-8);
    Ok(())
}

#[test]
fn us_cpi_profile_matches_treasury_interpolation_example() -> Result<()> {
    let fixture = fixture()?;
    assert!(fixture.source.contains("TreasuryDirect"));
    let curve = CpiCurve::new(
        Date::from_ymd(1996, 4, 15)?,
        vec![
            (
                ReferenceMonth::new(1996, 1)?,
                fixture.us_cpi.january_1996_cpi,
            ),
            (
                ReferenceMonth::new(1996, 2)?,
                fixture.us_cpi.february_1996_cpi,
            ),
        ],
        None,
    )?;
    let market = Market::builder()
        .with_curve(CurveId::new("US.CPI")?, Arc::new(curve))?
        .build()?;
    let observation = InflationObservation::us_cpi()?;
    assert_eq!(observation.observation_lag_months, 3);
    assert_eq!(observation.interpolation, CpiInterpolation::LinearDaily);
    let actual = observation.value(&market, Date::from_ymd(1996, 4, 15)?)?;
    assert!(
        (actual - fixture.us_cpi.reference_cpi_unrounded).abs() < 1e-12,
        "actual {actual}, expected {}",
        fixture.us_cpi.reference_cpi_unrounded
    );
    assert!(
        ((actual * 100_000.0).round() / 100_000.0
            - fixture.us_cpi.reference_cpi_official_five_decimals)
            .abs()
            < 1e-12
    );
    assert_eq!(fixture.us_cpi.observation_lag_months, 3);
    assert_eq!(fixture.us_cpi.date, "1996-04-15");
    Ok(())
}

#[test]
fn uk_rpi_profile_uses_two_month_lag_without_interpolation() -> Result<()> {
    let fixture = fixture()?;
    let curve = CpiCurve::new(
        Date::from_ymd(2012, 5, 25)?,
        vec![
            (ReferenceMonth::new(2012, 3)?, 240.8),
            (ReferenceMonth::new(2012, 4)?, 241.0),
        ],
        None,
    )?;
    let market = Market::builder()
        .with_curve(CurveId::new("UK.RPI")?, Arc::new(curve))?
        .build()?;
    let observation = InflationObservation::uk_rpi()?;
    assert_eq!(observation.observation_lag_months, 2);
    assert_eq!(observation.interpolation, CpiInterpolation::ReferenceMonth);
    let actual = observation.value(&market, fixture.uk_rpi.payment_date.parse()?)?;
    assert!((actual - fixture.uk_rpi.reference_rpi).abs() < 1e-12);
    assert_eq!(
        observation.value(&market, Date::from_ymd(2012, 6, 15)?)?,
        241.0
    );
    assert_eq!(fixture.uk_rpi.observation_lag_months, 2);
    Ok(())
}

#[test]
fn bounded_yoy_coupons_match_quantlib_and_preserve_unclipped_ad() -> Result<()> {
    let fixture = fixture()?;
    let market = market(cpi(values::<f64>(), None)?)?;
    let context = context()?;
    let mut swap = YearOnYearInflationSwap {
        schedule: annual_schedule()?,
        notional: 1_000_000.0,
        fixed_rate: 0.0,
        day_count: DayCount::Act365F,
        currency: Currency::new("USD")?,
        observation: observation()?,
        bounds: None,
        quote_key: template_key("US.CPI.YOY", "1Y", Measure::ParRate, Side::Mid)?,
    };
    assert!((swap.par_rate(&market, &context)? - fixture.yoy.uncapped_rate).abs() < 1e-12);
    swap.bounds = Some(InflationRateBounds::new(None, Some(fixture.yoy.cap))?);
    swap.fixed_rate = swap.par_rate(&market, &context)?;
    assert!((swap.fixed_rate - fixture.yoy.capped_rate).abs() < 1e-12);
    assert!(swap.price(&market, &context)?.pv().abs() < 1e-8);
    swap.bounds = Some(InflationRateBounds::new(Some(fixture.yoy.floor), None)?);
    swap.fixed_rate = swap.par_rate(&market, &context)?;
    assert!((swap.fixed_rate - fixture.yoy.floored_rate).abs() < 1e-12);
    assert!(swap.price(&market, &context)?.pv().abs() < 1e-8);

    let id = VariableId::new("CPI.YOY.RATE")?;
    let rate = Dual::variable(id.clone(), 0.048);
    let capped = InflationRateBounds::new(None, Some(0.04))?.apply(rate.clone());
    assert_eq!(capped.value(), 0.04);
    assert_eq!(capped.derivative(&id), 0.0);
    let floored = InflationRateBounds::new(Some(0.05), None)?.apply(rate.clone());
    assert_eq!(floored.value(), 0.05);
    assert_eq!(floored.derivative(&id), 0.0);
    let unbounded = InflationRateBounds::new(None, None)?.apply(rate);
    assert_eq!(unbounded.derivative(&id), 1.0);
    assert!(InflationRateBounds::new(Some(0.05), Some(0.04)).is_err());
    Ok(())
}

#[test]
fn tips_redemption_floor_does_not_floor_indexed_coupon() -> Result<()> {
    let deflating = (0..13)
        .map(|index| 100.0 - 0.4 * index as f64)
        .collect::<Vec<_>>();
    let market = market(cpi(deflating, None)?)?;
    let context = context()?;
    let real_bond = FixedRateBond {
        schedule: annual_schedule()?,
        notional: 1_000_000.0,
        coupon_rate: 0.02,
        day_count: DayCount::Act365F,
        currency: Currency::new("USD")?,
        settlement: valuation()?,
        redemption: 1.0,
        quote_key: template_key("US.TIPS.TEST", "1Y", Measure::Price, Side::Mid)?,
    };
    let tips = InflationLinkedBond::us_tips(real_bond.clone(), 100.0)?;
    assert_eq!(tips.observation.observation_lag_months, 3);
    assert_eq!(tips.minimum_redemption, Some(1.0));
    let bond = InflationLinkedBond {
        bond: real_bond,
        observation: observation()?,
        base_cpi: 100.0,
        minimum_redemption: Some(1.0),
    };
    let flows = bond.bond.cashflows(&context)?;
    let final_flow = flows.last().ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing TIPS test cashflow".into())
    })?;
    let principal = bond.bond.notional * bond.bond.redemption;
    let coupon = final_flow.amount - principal;
    let years = f64::from(valuation()?.days_until(final_flow.payment)) / 365.0;
    let expected = (coupon * 0.952 + principal) * (-0.03_f64 * years).exp();
    let actual = bond.price(&market, &context)?.pv().value();
    assert!(
        (actual - expected).abs() < 1e-8,
        "actual {actual}, expected {expected}"
    );
    let invalid = InflationLinkedBond {
        minimum_redemption: Some(-0.01),
        ..bond
    };
    assert!(invalid.price(&market, &context).is_err());
    Ok(())
}
