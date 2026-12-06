//! Correlation matrix validation, factor routing, AD Cholesky, builder, and persistence tests.

use std::sync::Arc;

use tenorquant_core::{Date, Dual, VariableId};
use tenorquant_data::ReferenceData;
use tenorquant_market::{
    CORRELATION_STORE_ID, CorrelationId, CorrelationMatrix, CorrelationMatrixBuilder,
    CorrelationSpec, CorrelationStore, CorrelationStoreKind, FactorId, Market, MarketContext,
    MarketObjectBuilder, MarketObjectId, MarketRequirements, Result, correlation_matrix,
    factor_correlation,
};

fn factor(id: &str) -> Result<FactorId> {
    Ok(FactorId::new(id)?)
}

#[test]
fn correlation_matrix_validates_symmetry_bounds_and_psd() -> Result<()> {
    let f1 = factor("USD.SOFR.2Y")?;
    let f2 = factor("USD.SOFR.10Y")?;
    let f3 = factor("FX.EURUSD")?;
    let factors = vec![f1.clone(), f2.clone(), f3.clone()];

    let valid = CorrelationMatrix::from_upper_triangle(factors.clone(), &[0.75, -0.25, -0.10])?;
    assert_eq!(valid.dimension(), 3);
    assert!((valid.get(&f1, &f2)? - 0.75).abs() < 1e-15);
    assert!((valid.get(&f2, &f1)? - 0.75).abs() < 1e-15);
    assert!(valid.min_eigenvalue() > 0.0);

    // Non-PSD triple: (0.9, 0.9, -0.9) has determinant 1 + 2(0.9)(0.9)(-0.9) - 3(0.81) = -1.116 - 1.43 < 0!
    assert!(CorrelationMatrix::from_upper_triangle(factors.clone(), &[0.90, 0.90, -0.90]).is_err());

    // Out-of-bounds correlation > 1.0 rejected
    assert!(CorrelationMatrix::from_upper_triangle(factors.clone(), &[1.05, 0.0, 0.0]).is_err());

    // Asymmetric matrix rejected
    let asymmetric = vec![1.0, 0.4, 0.0, 0.5, 1.0, 0.0, 0.0, 0.0, 1.0];
    assert!(CorrelationMatrix::new(factors.clone(), asymmetric).is_err());

    // Duplicate factor rejected
    assert!(CorrelationMatrix::<f64>::identity(vec![f1.clone(), f1.clone()]).is_err());

    // Submatrix preserves ordering and PSD
    let sub = valid.submatrix(&[f3.clone(), f1.clone()])?;
    assert_eq!(sub.dimension(), 2);
    assert!((sub.get(&f3, &f1)? - (-0.25)).abs() < 1e-15);
    Ok(())
}

#[test]
fn ad_cholesky_and_quadratic_form_propagate_derivatives() -> Result<()> {
    let f1 = factor("RATES.2Y")?;
    let f2 = factor("RATES.10Y")?;
    let rho_var = VariableId::new("rho")?;
    let rho = Dual::variable(rho_var.clone(), 0.6);
    let matrix = CorrelationMatrix::from_upper_triangle(vec![f1, f2], &[rho])?;

    let lower = matrix.cholesky_lower()?;
    // L = [[1, 0], [rho, sqrt(1 - rho^2)]]; for rho = 0.6, sqrt(1 - 0.36) = 0.8, d/drho = -0.6/0.8 = -0.75
    let l10 = lower
        .get(2)
        .ok_or_else(|| tenorquant_market::Error::InvalidSpecification("missing L10".into()))?;
    let l11 = lower
        .get(3)
        .ok_or_else(|| tenorquant_market::Error::InvalidSpecification("missing L11".into()))?;
    assert!((l10.value() - 0.6).abs() < 1e-15);
    assert!((l10.derivative(&rho_var) - 1.0).abs() < 1e-15);
    assert!((l11.value() - 0.8).abs() < 1e-15);
    assert!((l11.derivative(&rho_var) - (-0.75)).abs() < 1e-14);

    let weights = [Dual::constant(2.0), Dual::constant(3.0)];
    let quad = matrix.quadratic_form(&weights)?;
    // 4 + 9 + 2 * 2 * 3 * 0.6 = 13 + 7.2 = 20.2, d/drho = 12.0
    assert!((quad.value() - 20.2).abs() < 1e-14);
    assert!((quad.derivative(&rho_var) - 12.0).abs() < 1e-14);
    Ok(())
}

#[test]
fn builder_routing_requirements_and_spec_persistence_round_trip() -> Result<()> {
    let ref_data = Arc::new(
        ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))
            .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?,
    );
    let context = MarketContext::new(Date::from_ymd(2026, 11, 20)?, ref_data);

    let f1 = factor("USD.SOFR.2Y")?;
    let f2 = factor("USD.SOFR.5Y")?;
    let f3 = factor("USD.SOFR.10Y")?;
    let corr_id = CorrelationId::new("USD.RATES.CORR")?;
    let builder = CorrelationMatrixBuilder::new(
        corr_id.clone(),
        vec![f1.clone(), f2.clone(), f3.clone()],
        true,
    )?;

    let mut market_builder = Market::<f64>::builder();
    builder.build(&[0.85, 0.70, 0.90], &mut market_builder, &context)?;
    let market = market_builder.build()?;

    let mut reqs = MarketRequirements::new();
    reqs.add_object(MarketObjectId::<CorrelationStoreKind>::new(
        CORRELATION_STORE_ID,
    )?);
    market.validate(&reqs)?;

    let loaded = correlation_matrix(&market, &corr_id)?;
    assert!((loaded.get(&f1, &f3)? - 0.70).abs() < 1e-15);
    assert!((factor_correlation(&market, &f2, &f3)? - 0.90).abs() < 1e-15);
    assert!((factor_correlation(&market, &f1, &f1)? - 1.0).abs() < 1e-15);

    // Conflicting route on an overlapping pair must error
    let mut store = CorrelationStore::<f64>::new();
    store.insert_routed(corr_id.clone(), Arc::clone(&loaded))?;
    let conflict = Arc::new(CorrelationMatrix::from_upper_triangle(
        vec![f1.clone(), f2.clone()],
        &[0.25],
    )?);
    assert!(
        store
            .insert_routed(CorrelationId::new("CONFLICT")?, conflict)
            .is_err()
    );

    // JSON persistence round-trip
    let spec = CorrelationSpec::from_matrix(corr_id.clone(), &loaded, true);
    let json = spec.to_json()?;
    let decoded = CorrelationSpec::from_json(&json)?;
    assert_eq!(decoded, spec);
    let mut restored_store = CorrelationStore::<f64>::new();
    decoded.register_in(&mut restored_store)?;
    assert!((restored_store.correlation(&f1, &f2)? - 0.85).abs() < 1e-15);
    Ok(())
}
