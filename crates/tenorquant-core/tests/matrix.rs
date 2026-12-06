//! SVD, pseudo-inverse, and weighted quote-sensitivity checks.

use tenorquant_core::{Matrix, Result, parameter_sensitivity};

fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, found {actual}"
    );
}

#[test]
fn pseudo_inverse_recovers_full_column_rank_coordinates() -> Result<()> {
    let matrix = Matrix::from_rows(vec![vec![1.0, 0.0], vec![0.0, 2.0], vec![1.0, 1.0]])?;
    let inverse = matrix.pseudo_inverse()?;
    let identity = inverse.try_mul(&matrix)?;
    for row in 0..2 {
        for column in 0..2 {
            let expected = if row == column { 1.0 } else { 0.0 };
            assert_close(identity.get(row, column)?, expected, 1e-9);
        }
    }
    assert_eq!(matrix.svd()?.rank, 2);
    Ok(())
}

#[test]
fn rank_deficiency_is_reported() -> Result<()> {
    let matrix = Matrix::from_rows(vec![vec![1.0, 2.0], vec![2.0, 4.0]])?;
    let decomposition = matrix.svd()?;
    assert_eq!(decomposition.rank, 1);
    assert!(decomposition.condition_number.is_infinite());
    Ok(())
}

#[test]
fn weighted_parameter_sensitivity_has_the_residual_sign() -> Result<()> {
    let jacobian = Matrix::from_rows(vec![vec![1.0, 0.0], vec![0.0, 2.0], vec![1.0, 1.0]])?;
    let weights = [1.0, 2.0, 0.5];
    let (sensitivity, decomposition) = parameter_sensitivity(&jacobian, &weights)?;
    let identity = sensitivity.try_mul(&jacobian)?;
    for row in 0..2 {
        for column in 0..2 {
            let expected = if row == column { 1.0 } else { 0.0 };
            assert_close(identity.get(row, column)?, expected, 1e-8);
        }
    }
    assert_eq!(decomposition.rank, 2);
    Ok(())
}

#[test]
fn svd_least_squares_recovers_coefficients_and_ad() -> Result<()> {
    let design = Matrix::from_rows(vec![vec![1.0, 0.0], vec![0.0, 2.0], vec![1.0, 1.0]])?;
    let id = tenorquant_core::VariableId::new("first_observation")?;
    let observations = vec![
        tenorquant_core::Dual::variable(id.clone(), 1.0),
        tenorquant_core::Dual::constant(2.0),
        tenorquant_core::Dual::constant(2.0),
    ];
    let solution = tenorquant_core::least_squares_svd(&design, &observations)?;
    assert_eq!(solution.rank, 2);
    assert!(solution.residual_norm < 1e-12);
    let first = solution
        .coefficients
        .first()
        .ok_or_else(|| tenorquant_core::Error::InvalidInput("missing first coefficient".into()))?;
    let second = solution
        .coefficients
        .get(1)
        .ok_or_else(|| tenorquant_core::Error::InvalidInput("missing second coefficient".into()))?;
    assert_close(first.value(), 1.0, 1e-9);
    assert_close(second.value(), 1.0, 1e-9);
    assert_close(first.derivative(&id), 5.0 / 9.0, 1e-9);
    assert_close(second.derivative(&id), -1.0 / 9.0, 1e-9);
    Ok(())
}

#[test]
fn svd_least_squares_handles_near_collinear_columns() -> Result<()> {
    let epsilon = 1e-4;
    let design = Matrix::from_rows(vec![
        vec![1.0, 1.0],
        vec![1.0, 1.0 + epsilon],
        vec![1.0, 1.0 + 2.0 * epsilon],
        vec![1.0, 1.0 + 3.0 * epsilon],
    ])?;
    let observations = vec![1.0, 1.0 - epsilon, 1.0 - 2.0 * epsilon, 1.0 - 3.0 * epsilon];
    let solution = tenorquant_core::least_squares_svd(&design, &observations)?;
    assert_eq!(solution.rank, 2);
    assert!(solution.condition_number > 1e4);
    // Independent NumPy SVD returns coefficients [2, -1] and condition ≈1.79e4.
    // Allow for reduced precision in the small singular vector of the Jacobi implementation.
    assert!(
        solution.residual_norm < 1e-8,
        "residual norm {}",
        solution.residual_norm
    );
    assert_close(solution.coefficients[0], 2.0, 1e-6);
    assert_close(solution.coefficients[1], -1.0, 1e-6);
    Ok(())
}

#[test]
fn svd_least_squares_rejects_rank_deficiency() -> Result<()> {
    let design = Matrix::from_rows(vec![vec![1.0, 2.0], vec![2.0, 4.0], vec![3.0, 6.0]])?;
    let result = tenorquant_core::least_squares_svd(&design, &[1.0, 2.0, 3.0]);
    assert!(result.is_err());
    Ok(())
}
