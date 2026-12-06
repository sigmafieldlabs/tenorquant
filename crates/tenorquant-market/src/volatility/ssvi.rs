//! Natural SSVI total variance and least-squares calibration.

use tenorquant_core::{Dual, Error, LeastSquaresMethod, Real, Result, VariableId, least_squares};

/// Natural SSVI parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct SsviParameters<T: Real = f64> {
    /// ATM total variance level.
    pub theta: f64,
    /// Correlation in `[-1, 1]`.
    pub rho: T,
    /// Positive curvature parameter.
    pub phi: T,
}

/// An SSVI calibration result.
#[derive(Debug, Clone, PartialEq)]
pub struct SsviCalibration {
    /// Fitted parameters.
    pub parameters: SsviParameters,
    /// Total-variance residuals at the fit.
    pub residuals: Vec<f64>,
    /// Sum of squared total-variance residuals.
    pub objective: f64,
    /// Iterations used.
    pub iterations: usize,
}

/// Returns natural SSVI total variance at log-moneyness `k = ln(strike / forward)`.
///
/// # Errors
///
/// Returns an error for non-positive theta/phi, correlation outside `[-1, 1]`, non-finite
/// log-moneyness, or a numerical domain failure.
pub fn ssvi_total_variance<T: Real>(parameters: SsviParameters<T>, log_moneyness: T) -> Result<T> {
    if !parameters.theta.is_finite()
        || parameters.theta <= 0.0
        || !parameters.rho.value().is_finite()
        || parameters.rho.value().abs() >= 1.0
        || !parameters.phi.value().is_finite()
        || parameters.phi.value() <= 0.0
        || !log_moneyness.value().is_finite()
    {
        return Err(Error::InvalidInput(
            "invalid natural SSVI parameters".into(),
        ));
    }
    let scaled = log_moneyness * parameters.phi;
    let shifted = scaled.clone() + parameters.rho.clone();
    let discriminant = (shifted.clone() * shifted + T::from_f64(1.0)
        - parameters.rho.clone() * parameters.rho.clone())
    .sqrt()?;
    Ok(T::from_f64(parameters.theta / 2.0)
        * (T::from_f64(1.0) + scaled * parameters.rho + discriminant))
}

/// Calibrates rho and phi for a fixed theta using total-variance residuals.
///
/// # Errors
///
/// Returns an error for invalid inputs, out-of-domain trial parameters, or non-convergence.
pub fn calibrate_ssvi(
    forward: f64,
    strikes: &[f64],
    time: f64,
    volatilities: &[f64],
    initial: SsviParameters,
) -> Result<SsviCalibration> {
    if strikes.is_empty()
        || strikes.len() != volatilities.len()
        || strikes
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
        || volatilities
            .iter()
            .any(|value| !value.is_finite() || *value < 0.0)
        || !time.is_finite()
        || time <= 0.0
        || !forward.is_finite()
        || forward <= 0.0
    {
        return Err(Error::InvalidInput(
            "SSVI calibration requires matching positive strikes and volatilities, and positive time"
                .into(),
        ));
    }
    let variables = vec![VariableId::new("SSVI.RHO")?, VariableId::new("SSVI.PHI")?];
    let result = least_squares(
        LeastSquaresMethod::LevenbergMarquardt,
        &[initial.rho, initial.phi],
        &variables,
        Default::default(),
        |values| {
            let parameters = SsviParameters {
                theta: initial.theta,
                rho: Dual::variable(variables[0].clone(), values[0]),
                phi: Dual::variable(variables[1].clone(), values[1]),
            };
            strikes
                .iter()
                .zip(volatilities)
                .map(|(strike, volatility)| {
                    let log_moneyness = Dual::from_f64((strike / forward).ln());
                    ssvi_total_variance(parameters.clone(), log_moneyness)
                        .map(|model| model - Dual::from_f64(volatility * volatility * time))
                })
                .collect()
        },
    )?;
    let rho = *result
        .parameters
        .first()
        .ok_or_else(|| Error::Solver("SSVI calibration returned no rho".into()))?;
    let phi = *result
        .parameters
        .get(1)
        .ok_or_else(|| Error::Solver("SSVI calibration returned no phi".into()))?;
    Ok(SsviCalibration {
        parameters: SsviParameters {
            theta: initial.theta,
            rho,
            phi,
        },
        residuals: result.residuals,
        objective: result.objective,
        iterations: result.iterations,
    })
}
