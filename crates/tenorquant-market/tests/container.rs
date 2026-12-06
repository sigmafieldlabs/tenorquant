//! Typed storage, requirements, and copy-on-write identity tests.

use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Real};
use tenorquant_data::IndexId;
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, Market, MarketObjectId, MarketObjectKind, MarketRequirements,
    Result,
};

#[derive(Debug)]
struct TestKind;

#[derive(Debug)]
struct TestObject {
    value: f64,
}

impl MarketObjectKind for TestKind {
    type Object<T: Real> = TestObject;
}

fn usd() -> Result<Currency> {
    Ok(Currency::new("USD")?)
}

fn curve_id() -> Result<CurveId> {
    CurveId::new("USD.SOFR").map_err(Into::into)
}

fn market() -> Result<Market<f64>> {
    let usd = usd()?;
    let curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(Date::EPOCH, 0.04, DayCount::Act365F));
    tenorquant_market::Market::builder()
        .with_curve(curve_id()?, curve)?
        .with_object::<TestKind>(
            MarketObjectId::new("TEST.ROUTING")?,
            TestObject { value: 42.0 },
        )
        .with_discount_route(usd, usd, curve_id()?)
        .build()
}

#[test]
fn external_kinds_and_requirements_are_checked() -> Result<()> {
    let market = market()?;
    let object = market.get::<TestKind>(&MarketObjectId::new("TEST.ROUTING")?)?;
    assert_eq!(object.value, 42.0);
    let mut requirements = MarketRequirements::new();
    requirements.add_curve(curve_id()?);
    requirements.add_object::<TestKind>(MarketObjectId::new("TEST.ROUTING")?);
    requirements.add_discount_route(usd()?, usd()?);
    requirements.add_fixing(IndexId::new("USD.SOFR")?, Date::EPOCH);
    let error = market.validate(&requirements);
    assert!(error.is_err());
    let message = format!("{error:?}");
    assert!(message.contains("fixing") && message.contains("USD.SOFR"));
    Ok(())
}

#[test]
fn builders_share_unchanged_objects() -> Result<()> {
    let market = market()?;
    let original = market.curve(&curve_id()?)?;
    let changed = market.to_builder().build()?;
    let shared = changed.curve(&curve_id()?)?;
    assert!(Arc::ptr_eq(&original, &shared));
    assert!(Arc::ptr_eq(&original, &market.curve(&curve_id()?)?));
    Ok(())
}

#[test]
fn missing_routes_and_wrong_ids_return_errors() -> Result<()> {
    let market = market()?;
    assert!(market.curve(&CurveId::new("MISSING")?).is_err());
    assert!(
        market
            .get::<TestKind>(&MarketObjectId::new("MISSING")?)
            .is_err()
    );
    assert!(market.discount(Currency::new("EUR")?, usd()?).is_err());
    Ok(())
}
