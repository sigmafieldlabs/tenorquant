//! Covered-interest parity, dated points, and FX automatic-differentiation checks.

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Dual, Real, VariableId};
use tenorquant_data::{CurrencyPair, ReferenceData};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, FxForwardPointBuilder, FxRates, FxRatesKind, FxSpotBuilder,
    Market, MarketBuilder, MarketContext, MarketObjectBuilder, MarketObjectId, Result,
    fx_forward_curve, fx_forward_points, fx_spot,
};

fn pair() -> Result<CurrencyPair> {
    Ok(CurrencyPair::new(
        Currency::new("EUR")?,
        Currency::new("USD")?,
    )?)
}

fn market<T: Real>(spot: T) -> Result<Market<T>> {
    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    let eur_curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        Date::EPOCH,
        T::from_f64(0.02),
        DayCount::Act365F,
    ));
    let usd_curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        Date::EPOCH,
        T::from_f64(0.05),
        DayCount::Act365F,
    ));
    Market::builder()
        .with_curve(CurveId::new("EUR.DISC")?, eur_curve)?
        .with_curve(CurveId::new("USD.DISC")?, usd_curve)?
        .with_discount_route(eur, eur, CurveId::new("EUR.DISC")?)
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .with_object::<FxRatesKind>(
            MarketObjectId::new("FX.RATES")?,
            FxRates::new(
                BTreeMap::from([(pair()?, spot)]),
                BTreeMap::from([((pair()?, Date::EPOCH.add_days(365)?), T::from_f64(0.0365))]),
            ),
        )
        .build()
}

#[test]
fn covered_interest_forward_and_dated_points_match_direct_values() -> Result<()> {
    let market = market(1.2_f64)?;
    let settlement = Date::EPOCH.add_days(365)?;
    let forward = fx_forward_curve(&market, &pair()?)?.value(settlement)?;
    let expected = 1.2 * (-0.02_f64).exp() / (-0.05_f64).exp();
    assert!((forward - expected).abs() < 1e-14);
    assert!((fx_forward_points(&market, &pair()?, settlement)? - 0.0365).abs() < 1e-14);
    assert!(fx_forward_points(&market, &pair()?, Date::EPOCH).is_err());
    Ok(())
}

#[test]
fn fx_builders_preserve_spot_and_point_derivatives() -> Result<()> {
    let data = Arc::new(ReferenceData::from_json(include_str!(
        "../../../data/reference/initial.json"
    ))?);
    let context = MarketContext::new(Date::EPOCH, data);
    let mut builder = MarketBuilder::<Dual>::new();
    FxSpotBuilder::new(pair()?, 1.2)?.build(
        &[Dual::variable(VariableId::new("FX.SPOT|EURUSD")?, 1.2)],
        &mut builder,
        &context,
    )?;
    FxForwardPointBuilder::new(pair()?, Date::EPOCH.add_days(365)?, 0.02)?.build(
        &[Dual::variable(
            VariableId::new("FX.POINTS|EURUSD|1971-01-01")?,
            0.02,
        )],
        &mut builder,
        &context,
    )?;
    let market = builder.build()?;
    let spot = fx_spot(&market, &pair()?)?;
    assert_eq!(spot.value(), 1.2);
    assert_eq!(spot.derivative(&VariableId::new("FX.SPOT|EURUSD")?), 1.0);
    let points = fx_forward_points(&market, &pair()?, Date::EPOCH.add_days(365)?)?;
    assert_eq!(
        points.derivative(&VariableId::new("FX.POINTS|EURUSD|1971-01-01")?),
        1.0
    );
    Ok(())
}

#[test]
fn fx_settlement_uses_joint_us_and_brazil_calendars() -> Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let pair = currency_pair_for_test("USD", "BRL")?;
    let settlement =
        tenorquant_market::fx_settlement_date(&data, &pair, Date::from_ymd(2026, 9, 4)?)?;
    assert_eq!(settlement, Date::from_ymd(2026, 9, 9)?);
    let fixing = tenorquant_market::fx_fixing_date(
        &data,
        &"PTAX.USDBRL.1600.SAO".parse()?,
        Date::from_ymd(2026, 9, 7)?,
    )?;
    assert_eq!(fixing, Date::from_ymd(2026, 9, 4)?);
    Ok(())
}

#[test]
fn cad_uses_one_day_and_cnh_uses_hong_kong_not_mainland_china() -> Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let trade_date = Date::from_ymd(2026, 9, 3)?;
    assert_eq!(
        tenorquant_market::fx_settlement_date(
            &data,
            &currency_pair_for_test("USD", "CAD")?,
            trade_date,
        )?,
        Date::from_ymd(2026, 9, 4)?
    );
    assert_eq!(
        tenorquant_market::fx_settlement_date(
            &data,
            &currency_pair_for_test("USD", "JPY")?,
            trade_date,
        )?,
        Date::from_ymd(2026, 9, 8)?
    );
    // Mainland China's National Day is not a Hong Kong fixing-calendar holiday.
    assert_eq!(
        tenorquant_market::fx_fixing_date(
            &data,
            &"TMA.USDCNH.1100.HKG".parse()?,
            Date::from_ymd(2026, 10, 1)?,
        )?,
        Date::from_ymd(2026, 10, 1)?
    );
    Ok(())
}

fn currency_pair_for_test(base: &str, quote: &str) -> Result<CurrencyPair> {
    Ok(CurrencyPair::new(
        Currency::new(base)?,
        Currency::new(quote)?,
    )?)
}
