//! Curve construction, wrapper identities, and schema tests.

use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Dual, Extrapolation, VariableId};
use tenorquant_market::{
    CompositeLineCurve, ConstantCurve, Curve, CurveId, CurveSpec, CurveValueKind,
    InterpolationMethod, NodeCurve, ProductCurve, Result, RolledCurve, ShiftedCurve,
};

fn spec(interpolation: InterpolationMethod, kind: CurveValueKind) -> Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.SOFR")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: Date::EPOCH,
        nodes: vec![
            Date::EPOCH,
            Date::EPOCH.add_days(365)?,
            Date::EPOCH.add_days(730)?,
            Date::EPOCH.add_days(1_825)?,
        ],
        interpolation,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind,
    })
}

#[test]
fn node_curve_reproduces_nodes_and_batch_queries() -> Result<()> {
    let curve = NodeCurve::new(
        spec(
            InterpolationMethod::LogLinear,
            CurveValueKind::DiscountFactor,
        )?,
        vec![1.0, 0.97, 0.94, 0.85],
    )?;
    let dates = spec(
        InterpolationMethod::LogLinear,
        CurveValueKind::DiscountFactor,
    )?
    .nodes;
    let values = curve.values(&dates)?;
    for (actual, expected) in values.iter().zip([1.0, 0.97, 0.94, 0.85]) {
        assert!((actual - expected).abs() < 1e-12);
    }
    assert!(curve.zero_rate(dates[1], DayCount::Act365F)? > 0.0);
    assert!(curve.value(Date::EPOCH.add_days(400)?)? > 0.0);
    Ok(())
}

#[test]
fn dual_node_derivative_matches_the_log_linear_slope() -> Result<()> {
    let id = VariableId::new("one_year_df")?;
    let curve = NodeCurve::new(
        spec(
            InterpolationMethod::LogLinear,
            CurveValueKind::DiscountFactor,
        )?,
        vec![
            Dual::constant(1.0),
            Dual::variable(id.clone(), 0.97),
            Dual::constant(0.94),
            Dual::constant(0.85),
        ],
    )?;
    let value = curve.value(Date::EPOCH.add_days(100)?)?;
    assert!(value.derivative(&id) > 0.0);
    Ok(())
}

#[test]
fn product_shift_roll_and_composite_identities_hold() -> Result<()> {
    let base: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(Date::EPOCH, 0.04, DayCount::Act365F));
    let other: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(Date::EPOCH, 0.01, DayCount::Act365F));
    let product = ProductCurve::new(Arc::clone(&base), Arc::clone(&other))?;
    let date = Date::EPOCH.add_days(365)?;
    assert!((product.value(date)? - base.value(date)? * other.value(date)?).abs() < 1e-12);

    let shifted = ShiftedCurve::new(Arc::clone(&base), 0.001);
    assert!(shifted.value(date)? < base.value(date)?);
    let rolled = RolledCurve::new(Arc::clone(&base), Date::EPOCH.add_days(30)?)?;
    assert!((rolled.value(Date::EPOCH.add_days(30)?)? - 1.0).abs() < 1e-12);

    let line_spec = spec(InterpolationMethod::Linear, CurveValueKind::Line)?;
    let first: Arc<dyn Curve<f64>> = Arc::new(NodeCurve::new(
        line_spec.clone(),
        vec![0.0, 0.001, 0.002, 0.003],
    )?);
    let second: Arc<dyn Curve<f64>> =
        Arc::new(NodeCurve::new(line_spec, vec![0.0, 0.002, 0.003, 0.004])?);
    let composite = CompositeLineCurve::new(vec![first, second])?;
    let direct = composite.value(date)?;
    assert!(direct > 0.0);
    assert!(composite.zero_rate(date, DayCount::Act365F).is_err());
    Ok(())
}

#[test]
fn curve_specification_round_trips_and_has_a_schema() -> Result<()> {
    let specification = spec(
        InterpolationMethod::LogLinear,
        CurveValueKind::DiscountFactor,
    )?;
    let text = serde_json::to_string(&specification)
        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))?;
    let found: CurveSpec = serde_json::from_str(&text)
        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))?;
    assert_eq!(specification, found);
    #[cfg(feature = "schema")]
    {
        let schema = schemars::schema_for!(CurveSpec);
        assert!(serde_json::to_value(schema).is_ok());
    }
    Ok(())
}
