//! FX forward, FX swap, NDF, and derivative checks.

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Dual, Real, VariableId};
use tenorquant_data::{
    CurrencyPair, Fixing, FixingStore, Measure, ReferenceData, Side, Timestamp, template_key,
};
use tenorquant_fx::{FxForward, FxSwap, NonDeliverableForward};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, FxRates, FxRatesKind, Market, MarketContext, MarketObjectId,
    Result, fx_forward_curve,
};

fn pair() -> Result<CurrencyPair> {
    Ok(CurrencyPair::new(
        Currency::new("USD")?,
        Currency::new("BRL")?,
    )?)
}

fn context() -> Result<MarketContext> {
    Ok(MarketContext::new(
        Date::EPOCH,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    ))
}

fn market<T: Real>(spot: T) -> Result<Market<T>> {
    let usd = Currency::new("USD")?;
    let brl = Currency::new("BRL")?;
    let usd_curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        Date::EPOCH,
        T::from_f64(0.05),
        DayCount::Act365F,
    ));
    let brl_curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        Date::EPOCH,
        T::from_f64(0.10),
        DayCount::Act365F,
    ));
    Market::builder()
        .with_curve(CurveId::new("USD.DISC")?, usd_curve)?
        .with_curve(CurveId::new("BRL.DISC")?, brl_curve)?
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .with_discount_route(brl, brl, CurveId::new("BRL.DISC")?)
        .with_object::<FxRatesKind>(
            MarketObjectId::new("FX.RATES")?,
            FxRates::new(BTreeMap::from([(pair()?, spot)]), BTreeMap::new()),
        )
        .build()
}

fn forward() -> Result<FxForward> {
    Ok(FxForward {
        pair: pair()?,
        base_notional: 1_000_000.0,
        fixed_forward: 5.0,
        settlement: Date::EPOCH.add_days(365)?,
        quote_key: template_key("USD.BRL.FWD", "1Y", Measure::FxRate, Side::Mid)?,
    })
}

#[test]
fn forward_pv_and_points_follow_covered_interest_parity() -> Result<()> {
    let context = context()?;
    let market = market(5.0_f64)?;
    let product = forward()?;
    let expected_forward = 5.0 * (-0.05_f64).exp() / (-0.10_f64).exp();
    let forward_value = product.fair_forward(&market, &context)?;
    assert!((forward_value - expected_forward).abs() < 1e-14);
    assert!((product.fair_points(&market, &context)? - (expected_forward - 5.0)).abs() < 1e-14);
    let expected_pv = 1_000_000.0 * (expected_forward - 5.0) * (-0.10_f64).exp();
    assert!((product.price(&market, &context)?.pv() - expected_pv).abs() < 1e-8);
    Ok(())
}

#[test]
fn fx_swap_is_a_near_forward_minus_a_far_forward() -> Result<()> {
    let context = context()?;
    let market = market(5.0_f64)?;
    let swap = FxSwap {
        pair: pair()?,
        base_notional: 1_000_000.0,
        near_rate: 5.0,
        far_rate: 5.2,
        near_date: Date::EPOCH.add_days(30)?,
        far_date: Date::EPOCH.add_days(365)?,
    };
    let near = fx_forward_curve(&market, &pair()?)?.value(swap.near_date)?;
    let far = fx_forward_curve(&market, &pair()?)?.value(swap.far_date)?;
    let expected = 1_000_000.0
        * ((near - 5.0) * (-0.10_f64 * 30.0 / 365.0).exp() - (far - 5.2) * (-0.10_f64).exp());
    assert!((swap.price(&market, &context)?.pv() - expected).abs() < 1e-8);
    Ok(())
}

#[test]
fn ndf_uses_published_fixing_without_delivering_base_currency() -> Result<()> {
    let context = context()?;
    let fixings = FixingStore::new().with_fixing(
        "PTAX.USDBRL.1600.SAO".parse()?,
        Date::EPOCH,
        Fixing {
            value: 5.25,
            published: Timestamp::new("1970-01-01T20:00:00Z")?,
            revised: false,
            sequence: None,
        },
    )?;
    let market = market(5.0_f64)?
        .to_builder()
        .with_fixings(fixings)
        .build()?;
    let product = NonDeliverableForward {
        pair: pair()?,
        base_notional: 2_000_000.0,
        fixed_forward: 5.0,
        fixing_index: "PTAX.USDBRL.1600.SAO".parse()?,
        fixing_date: Date::EPOCH,
        settlement: Date::EPOCH.add_days(2)?,
        quote_key: template_key("USD.BRL.NDF", "1Y", Measure::FxRate, Side::Mid)?,
    };
    let expected = 2_000_000.0 * 0.25 * (-0.10_f64 * 2.0 / 365.0).exp();
    assert!((product.price(&market, &context)?.pv() - expected).abs() < 1e-8);
    Ok(())
}

#[test]
fn fx_forward_retains_spot_derivative() -> Result<()> {
    let id = VariableId::new("USD.BRL.SPOT")?;
    let context = context()?;
    let market = market(Dual::variable(id.clone(), 5.0))?;
    let pv = forward()?.price(&market, &context)?.pv().clone();
    let fair = fx_forward_curve(&market, &pair()?)?.value(Date::EPOCH.add_days(365)?)?;
    let expected = 1_000_000.0 * (-0.10_f64).exp() * fair.derivative(&id);
    assert!((pv.derivative(&id) - expected).abs() < 1e-8);
    Ok(())
}

#[test]
fn missing_historical_ndf_fixing_is_an_error() -> Result<()> {
    let product = NonDeliverableForward {
        pair: pair()?,
        base_notional: 1_000_000.0,
        fixed_forward: 5.0,
        fixing_index: "PTAX.USDBRL.1600.SAO".parse()?,
        fixing_date: Date::EPOCH.add_days(-1)?,
        settlement: Date::EPOCH.add_days(2)?,
        quote_key: template_key("USD.BRL.NDF", "1Y", Measure::FxRate, Side::Mid)?,
    };
    assert!(product.price(&market(5.0_f64)?, &context()?).is_err());
    Ok(())
}

#[test]
fn ptax_holiday_uses_the_preceding_brazil_business_day() -> Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let context = MarketContext::new(Date::from_ymd(2026, 9, 8)?, Arc::new(data));
    let fixings = FixingStore::new().with_fixing(
        "PTAX.USDBRL.1600.SAO".parse()?,
        Date::from_ymd(2026, 9, 4)?,
        Fixing {
            value: 5.25,
            published: Timestamp::new("2026-09-04T20:00:00Z")?,
            revised: false,
            sequence: None,
        },
    )?;
    let market = market(5.0_f64)?
        .to_builder()
        .with_fixings(fixings)
        .build()?;
    let product = NonDeliverableForward {
        pair: pair()?,
        base_notional: 1_000_000.0,
        fixed_forward: 5.0,
        fixing_index: "PTAX.USDBRL.1600.SAO".parse()?,
        fixing_date: Date::from_ymd(2026, 9, 7)?,
        settlement: Date::from_ymd(2026, 9, 9)?,
        quote_key: template_key("USD.BRL.NDF", "1D", Measure::FxRate, Side::Mid)?,
    };
    assert_eq!(product.fixing_or_forward(&market, &context)?, 5.25);
    Ok(())
}
