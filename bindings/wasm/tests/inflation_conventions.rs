//! Inflation conventions and append-only fixing revisions in WebAssembly.
#![cfg(target_arch = "wasm32")]

use std::sync::Arc;

use tenorquant::Date;
use tenorquant::data::{Fixing, FixingStore, Timestamp};
use tenorquant::market::{CurveId, Market};
use tenorquant::rates::{
    CpiCurve, CpiInterpolation, InflationObservation, InflationRateBounds, ReferenceMonth,
};
use wasm_bindgen_test::wasm_bindgen_test;

fn evaluate() -> tenorquant_market::Result<(f64, f64, f64, f64, f64, usize)> {
    let us_curve = CpiCurve::new(
        Date::from_ymd(1996, 4, 15)?,
        vec![
            (ReferenceMonth::new(1996, 1)?, 154.4),
            (ReferenceMonth::new(1996, 2)?, 154.9),
        ],
        None,
    )?;
    let us_market = Market::builder()
        .with_curve(CurveId::new("US.CPI")?, Arc::new(us_curve))?
        .build()?;
    let us_observation = InflationObservation::us_cpi()?;
    let us_value = us_observation.value(&us_market, Date::from_ymd(1996, 4, 15)?)?;

    let uk_curve = CpiCurve::new(
        Date::from_ymd(2012, 5, 25)?,
        vec![
            (ReferenceMonth::new(2012, 3)?, 240.8),
            (ReferenceMonth::new(2012, 4)?, 241.0),
        ],
        None,
    )?;
    let uk_market = Market::builder()
        .with_curve(CurveId::new("UK.RPI")?, Arc::new(uk_curve))?
        .build()?;
    let uk_observation = InflationObservation::uk_rpi()?;
    let uk_value = uk_observation.value(&uk_market, Date::from_ymd(2012, 5, 25)?)?;
    assert_eq!(
        uk_observation.interpolation,
        CpiInterpolation::ReferenceMonth
    );

    let capped = InflationRateBounds::new(None, Some(0.04))?.apply(0.048_f64);
    let floored = InflationRateBounds::new(Some(0.05), None)?.apply(0.048_f64);

    let index: tenorquant_data::IndexId = "US.CPI".parse()?;
    let date = Date::from_ymd(2026, 1, 1)?;
    let original = Fixing {
        value: 100.0,
        published: Timestamp::new("2026-01-10T12:00:00Z")?,
        revised: false,
        sequence: None,
    };
    let revision = Fixing {
        value: 101.0,
        published: Timestamp::new("2026-01-20T12:00:00Z")?,
        revised: true,
        sequence: None,
    };
    let store = FixingStore::new()
        .with_fixing(index.clone(), date, original)?
        .with_fixing(index.clone(), date, revision)?;
    let cutoff = Timestamp::new("2026-01-15T12:00:00Z")?;
    let original_value = store
        .get_known_at(&index, date, &cutoff)
        .map(|fixing| fixing.value)
        .ok_or_else(|| tenorquant_market::Error::MissingData("original CPI fixing".into()))?;
    Ok((
        us_value,
        uk_value,
        capped,
        floored,
        original_value,
        store.publications().len(),
    ))
}

#[wasm_bindgen_test]
fn inflation_profiles_bounds_and_revisions_run() {
    let result = evaluate();
    assert!(result.is_ok());
    if let Ok((us, uk, capped, floored, original, publications)) = result {
        assert!((us - 154.633_333_333_333_33).abs() < 1e-12);
        assert!((uk - 240.8).abs() < 1e-12);
        assert_eq!(capped, 0.04);
        assert_eq!(floored, 0.05);
        assert_eq!(original, 100.0);
        assert_eq!(publications, 2);
    }
}
