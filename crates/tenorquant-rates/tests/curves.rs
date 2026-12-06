//! Rates routing, forward, turn, and meeting-curve tests.

use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Dual, Real};
use tenorquant_data::ReferenceData;
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, MarketBuilder,
    MarketContext, MarketObjectBuilder, Result,
};
use tenorquant_rates::{
    MeetingCurve, RateCurveBuilder, RateCurveSpec, Turn, TurnCurve, forecast_curve, forward_rate,
};

fn spec(id: &str) -> Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new(id)?,
        currency: Some(Currency::new("USD")?),
        valuation_date: Date::EPOCH,
        nodes: vec![
            Date::EPOCH,
            Date::EPOCH.add_days(365)?,
            Date::EPOCH.add_days(730)?,
        ],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: tenorquant_core::Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    })
}

fn context() -> Result<MarketContext> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    Ok(MarketContext::new(Date::EPOCH, Arc::new(data)))
}

#[test]
fn multiple_forecast_routes_coexist_and_forward_uses_df_ratio() -> Result<()> {
    let context = context()?;
    let mut builder = MarketBuilder::<f64>::new();
    let sofr = RateCurveBuilder::new(
        RateCurveSpec::new(spec("USD.SOFR")?, "USD.SOFR".parse()?),
        vec![1.0, 0.97, 0.94],
    )?;
    sofr.build(&[0.97, 0.94], &mut builder, &context)?;
    let ibor = RateCurveBuilder::new(
        RateCurveSpec::new(spec("USD.EURIBOR.3M")?, "USD.EURIBOR.3M".parse()?),
        vec![1.0, 0.98, 0.95],
    )?;
    ibor.build(&[0.98, 0.95], &mut builder, &context)?;
    let market = builder.build()?;
    let sofr_curve = forecast_curve(&market, &"USD.SOFR".parse()?)?;
    let ibor_curve = forecast_curve(&market, &"USD.EURIBOR.3M".parse()?)?;
    assert!((sofr_curve.value(Date::EPOCH.add_days(365)?)? - 0.97).abs() < 1e-12);
    assert!((ibor_curve.value(Date::EPOCH.add_days(365)?)? - 0.98).abs() < 1e-12);
    let forward = forward_rate(
        &market,
        &"USD.SOFR".parse()?,
        Date::EPOCH.add_days(365)?,
        Date::EPOCH.add_days(730)?,
        DayCount::Act365F,
    )?;
    assert!((forward - (0.97 / 0.94 - 1.0)).abs() < 1e-12);
    Ok(())
}

#[test]
fn turns_use_index_day_count_and_next_business_day_accrual() -> Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let calendar = data.calendar(&"US.SETTLEMENT".parse()?)?.clone();
    let turn_date = Date::from_ymd(2026, 11, 20)?;
    assert_eq!(turn_date.weekday()?, tenorquant_core::Weekday::Friday);
    let base: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
        Date::from_ymd(2026, 1, 1)?,
        0.04,
        DayCount::Act365F,
    ));
    let curve = TurnCurve::new(
        Arc::clone(&base),
        vec![Turn {
            date: turn_date,
            forward_bump: 0.01,
        }],
        DayCount::Act360,
        calendar.clone(),
    );
    assert!((curve.value(turn_date)? - base.value(turn_date)?).abs() < 1e-12);
    let accrual_end = calendar.add_business_days(turn_date, 1)?;
    assert_eq!(accrual_end, Date::from_ymd(2026, 11, 23)?);
    let ratio = curve.value(accrual_end)? / base.value(accrual_end)?;
    assert!((ratio - (-0.01_f64 * 3.0 / 360.0).exp()).abs() < 1e-12);
    Ok(())
}

#[test]
fn meeting_curve_integrates_piecewise_flat_forwards() -> Result<()> {
    let curve = MeetingCurve::new(
        Date::EPOCH,
        vec![Date::EPOCH.add_days(30)?, Date::EPOCH.add_days(60)?],
        vec![Dual::constant(0.04), Dual::constant(0.05)],
        DayCount::Act365F,
    )?;
    let early = curve.value(Date::EPOCH.add_days(15)?)?.value();
    let middle = curve.value(Date::EPOCH.add_days(45)?)?.value();
    let late = curve.value(Date::EPOCH.add_days(90)?)?.value();
    assert!((early - (-0.04 * 15.0 / 365.0_f64).exp()).abs() < 1e-12);
    assert!((middle - (-0.04 * 30.0 / 365.0 - 0.05 * 15.0 / 365.0).exp()).abs() < 1e-12);
    assert!((late - (-0.04 * 30.0 / 365.0 - 0.05 * 60.0 / 365.0).exp()).abs() < 1e-12);
    Ok(())
}

#[test]
fn rate_curve_specification_round_trips() -> Result<()> {
    let specification = RateCurveSpec::new(spec("USD.SOFR")?, "USD.SOFR".parse()?);
    let text = serde_json::to_string(&specification)
        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))?;
    let found: RateCurveSpec = serde_json::from_str(&text)
        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))?;
    assert_eq!(specification, found);
    Ok(())
}

#[test]
fn builder_resolves_turn_convention_from_the_rates_index() -> Result<()> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut overlay = base.overlay();
    tenorquant_rates::RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?
        .register(&mut overlay);
    let context = MarketContext::new(Date::EPOCH, Arc::new(overlay.build()?));
    let turn_date = Date::from_ymd(2026, 11, 20)?;
    let accrual_end = Date::from_ymd(2026, 11, 23)?;
    let mut specification = RateCurveSpec::new(spec("USD.SOFR")?, "USD.SOFR".parse()?);
    specification.turns = vec![Turn {
        date: turn_date,
        forward_bump: 0.01,
    }];
    let mut builder = MarketBuilder::<f64>::new();
    RateCurveBuilder::new(specification.clone(), vec![1.0, 0.97, 0.94])?.build(
        &[0.97, 0.94],
        &mut builder,
        &context,
    )?;
    let market = builder.build()?;
    let turned = forecast_curve(&market, &"USD.SOFR".parse()?)?;
    let base_curve = tenorquant_market::NodeCurve::new(specification.curve, vec![1.0, 0.97, 0.94])?;
    let ratio = turned.value(accrual_end)? / base_curve.value(accrual_end)?;
    assert!((ratio - (-0.01_f64 * 3.0 / 360.0).exp()).abs() < 1e-12);
    Ok(())
}
