//! Hagan lognormal, shifted-lognormal, and normal SABR volatility and least-squares calibration.

use serde::{Deserialize, Serialize};
use tenorquant_core::{Dual, Error, LeastSquaresMethod, Real, Result, VariableId, least_squares};

/// SABR model parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SabrParameters<T: Real = f64> {
    /// Initial instantaneous volatility.
    pub alpha: T,
    /// Backbone exponent in `[0, 1]`.
    pub beta: f64,
    /// Forward/volatility correlation in `[-1, 1]`.
    pub rho: T,
    /// Volatility of volatility.
    pub nu: T,
}

/// Numerical-domain options for SABR calibration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SabrCalibrationOptions {
    /// Strict absolute correlation bound. The default is `0.999`.
    ///
    /// This is a numerical safeguard against the Hagan denominator approaching zero, not a market
    /// convention or an assertion that the true correlation is bounded by this value.
    pub rho_limit: f64,
}

impl Default for SabrCalibrationOptions {
    fn default() -> Self {
        Self { rho_limit: 0.999 }
    }
}

/// Market inputs for calibrating one normal SABR smile slice.
#[derive(Debug, Clone, Copy)]
pub struct NormalSabrSlice<'a> {
    /// Fixed backbone exponent in `[0, 1]`.
    pub beta: f64,
    /// Non-negative rate shift applied when `beta > 0.0` (`F + shift > 0, K + shift > 0`).
    pub shift: f64,
    /// Forward rate in decimal units.
    pub forward: f64,
    /// Strike grid in decimal units.
    pub strikes: &'a [f64],
    /// Option expiry time in volatility years.
    pub time: f64,
    /// Observed normal (Bachelier) volatilities matching `strikes`.
    pub volatilities: &'a [f64],
}

/// A SABR calibration result.
#[derive(Debug, Clone, PartialEq)]
pub struct SabrCalibration {
    /// Fitted parameters.
    pub parameters: SabrParameters,
    /// Volatility residuals at the fit.
    pub residuals: Vec<f64>,
    /// Sum of squared volatility residuals.
    pub objective: f64,
    /// Iterations used.
    pub iterations: usize,
}

/// Returns Hagan's lognormal SABR volatility (`shift = 0`).
///
/// # Errors
///
/// Returns an error for invalid forward/strike/expiry, non-positive alpha, beta outside `[0, 1]`,
/// correlation outside `[-1, 1]`, negative nu, or a numerical domain failure.
pub fn sabr_volatility<T: Real>(
    parameters: SabrParameters<T>,
    forward: T,
    strike: T,
    time: T,
) -> Result<T> {
    shifted_sabr_volatility(parameters, forward, strike, 0.0, time)
}

/// Returns Hagan's shifted-lognormal SABR volatility on `(forward + shift, strike + shift)`.
///
/// # Errors
///
/// Returns an error for a negative/non-finite shift, non-positive shifted forward/strike, or
/// out-of-domain SABR parameters.
pub fn shifted_sabr_volatility<T: Real>(
    parameters: SabrParameters<T>,
    forward: T,
    strike: T,
    shift: f64,
    time: T,
) -> Result<T> {
    if !shift.is_finite() || shift < 0.0 {
        return Err(Error::InvalidInput(
            "SABR shift must be finite and non-negative".into(),
        ));
    }
    let offset = T::from_f64(shift);
    let f = forward + offset.clone();
    let k = strike + offset;
    validate(&parameters, &f, &k, &time)?;
    let beta = parameters.beta;
    let one_minus_beta = 1.0 - beta;
    let log_moneyness = (f.clone() / k.clone()).ln()?;
    let forward_strike = f * k;
    let correction = T::from_f64(one_minus_beta * one_minus_beta / 24.0)
        * parameters.alpha.clone()
        * parameters.alpha.clone()
        / forward_strike.clone().powf(one_minus_beta)?
        + T::from_f64(0.25 * beta)
            * parameters.rho.clone()
            * parameters.nu.clone()
            * parameters.alpha.clone()
            / forward_strike.clone().powf(one_minus_beta / 2.0)?
        + (T::from_f64(2.0) - T::from_f64(3.0) * parameters.rho.clone() * parameters.rho.clone())
            / T::from_f64(24.0)
            * parameters.nu.clone()
            * parameters.nu.clone();
    let z = parameters.nu.clone() / parameters.alpha.clone()
        * forward_strike.clone().powf(one_minus_beta / 2.0)?
        * log_moneyness.clone();
    let c = T::from_f64(one_minus_beta * one_minus_beta) * log_moneyness.clone() * log_moneyness;
    let multiplier = z_over_xz(&z, &parameters.rho)?;
    let d = forward_strike.powf(one_minus_beta / 2.0)?
        * (T::from_f64(1.0) + c.clone() / T::from_f64(24.0) + c.clone() * c / T::from_f64(1920.0));
    let correction = T::from_f64(1.0) + correction * time;
    Ok(parameters.alpha / d * multiplier * correction)
}

/// Returns Hagan's normal (Bachelier) SABR volatility.
///
/// For `beta == 0.0`, the exact normal-backbone formula holds for all finite signed `forward` and
/// `strike` values (`shift` cancels out of `F - K`). For `beta > 0.0`, `(forward + shift)` and
/// `(strike + shift)` must be strictly positive, matching QuantLib's `SabrSmileSection(..., Normal)`.
///
/// # Errors
///
/// Returns an error for invalid parameters, negative time/shift, or non-positive shifted rates when
/// `beta > 0.0`.
pub fn sabr_normal_volatility<T: Real>(
    parameters: SabrParameters<T>,
    forward: T,
    strike: T,
    shift: f64,
    time: T,
) -> Result<T> {
    if !shift.is_finite()
        || shift < 0.0
        || !forward.value().is_finite()
        || !strike.value().is_finite()
        || !time.value().is_finite()
        || time.value() < 0.0
        || !parameters.alpha.value().is_finite()
        || parameters.alpha.value() <= 0.0
        || !(0.0..=1.0).contains(&parameters.beta)
        || !parameters.rho.value().is_finite()
        || parameters.rho.value().abs() >= 1.0
        || !parameters.nu.value().is_finite()
        || parameters.nu.value() < 0.0
    {
        return Err(Error::InvalidInput(
            "invalid normal SABR model or market parameters".into(),
        ));
    }

    if parameters.beta == 0.0 {
        let z = (parameters.nu.clone() / parameters.alpha.clone()) * (forward - strike);
        let multiplier = z_over_xz(&z, &parameters.rho)?;
        let time_corr = T::from_f64(1.0)
            + (T::from_f64(2.0)
                - T::from_f64(3.0) * parameters.rho.clone() * parameters.rho.clone())
                / T::from_f64(24.0)
                * parameters.nu.clone()
                * parameters.nu.clone()
                * time;
        return Ok(parameters.alpha * multiplier * time_corr);
    }

    let offset = T::from_f64(shift);
    let f = forward + offset.clone();
    let k = strike + offset;
    if f.value() <= 0.0 || k.value() <= 0.0 {
        return Err(Error::InvalidInput(
            "normal SABR with beta > 0 requires positive shifted forward and strike".into(),
        ));
    }
    let beta = parameters.beta;
    let one_minus_beta = 1.0 - beta;
    let ln_fk = (f.clone() / k.clone()).ln()?;
    let ln2 = ln_fk.clone() * ln_fk.clone();
    let ln4 = ln2.clone() * ln2.clone();
    let fk = f * k;

    let z = (parameters.nu.clone() / parameters.alpha.clone())
        * fk.clone().powf(one_minus_beta / 2.0)?
        * ln_fk;
    let multiplier = z_over_xz(&z, &parameters.rho)?;
    let numer =
        T::from_f64(1.0) + ln2.clone() / T::from_f64(24.0) + ln4.clone() / T::from_f64(1920.0);
    let denom = T::from_f64(1.0)
        + T::from_f64(one_minus_beta * one_minus_beta / 24.0) * ln2
        + T::from_f64(one_minus_beta.powi(4) / 1920.0) * ln4;
    let c_n = T::from_f64(-beta * (2.0 - beta) / 24.0)
        * parameters.alpha.clone()
        * parameters.alpha.clone()
        / fk.clone().powf(one_minus_beta)?
        + T::from_f64(0.25 * beta)
            * parameters.rho.clone()
            * parameters.nu.clone()
            * parameters.alpha.clone()
            / fk.clone().powf(one_minus_beta / 2.0)?
        + (T::from_f64(2.0) - T::from_f64(3.0) * parameters.rho.clone() * parameters.rho.clone())
            / T::from_f64(24.0)
            * parameters.nu.clone()
            * parameters.nu.clone();
    Ok(parameters.alpha
        * fk.powf(beta / 2.0)?
        * (numer / denom)
        * multiplier
        * (T::from_f64(1.0) + c_n * time))
}

fn z_over_xz<T: Real>(z: &T, rho: &T) -> Result<T> {
    if z.value().abs() <= 1e-8 {
        Ok(T::from_f64(1.0)
            - T::from_f64(0.5) * rho.clone() * z.clone()
            - (T::from_f64(3.0) * rho.clone() * rho.clone() - T::from_f64(2.0)) / T::from_f64(12.0)
                * z.clone()
                * z.clone())
    } else {
        let discriminant = (T::from_f64(1.0) - T::from_f64(2.0) * rho.clone() * z.clone()
            + z.clone() * z.clone())
        .sqrt()?;
        let x =
            ((discriminant + z.clone() - rho.clone()) / (T::from_f64(1.0) - rho.clone())).ln()?;
        Ok(z.clone() / x)
    }
}

/// Calibrates alpha, rho, and nu for a fixed beta using the default numerical domain.
///
/// # Errors
///
/// Returns an error for invalid market inputs, out-of-domain initial parameters, or non-convergence.
pub fn calibrate_sabr(
    beta: f64,
    forward: f64,
    strikes: &[f64],
    time: f64,
    volatilities: &[f64],
    initial: SabrParameters,
) -> Result<SabrCalibration> {
    calibrate_sabr_with_options(
        beta,
        forward,
        strikes,
        time,
        volatilities,
        initial,
        SabrCalibrationOptions::default(),
    )
}

/// Calibrates alpha, rho, and nu with an explicit strict correlation bound.
///
/// Rho is optimised through a bounded hyperbolic-tangent transform. Every trial therefore remains
/// inside `(-options.rho_limit, options.rho_limit)` without clipping a trial or dropping its AD
/// derivative. The initial correlation must already lie strictly inside that interval.
///
/// # Errors
///
/// Returns an error for invalid market inputs, an invalid correlation bound, out-of-domain initial
/// parameters, or non-convergence.
pub fn calibrate_sabr_with_options(
    beta: f64,
    forward: f64,
    strikes: &[f64],
    time: f64,
    volatilities: &[f64],
    initial: SabrParameters,
    options: SabrCalibrationOptions,
) -> Result<SabrCalibration> {
    if strikes.is_empty()
        || strikes.len() != volatilities.len()
        || strikes
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
        || volatilities
            .iter()
            .any(|value| !value.is_finite() || *value < 0.0)
        || !time.is_finite()
        || time < 0.0
        || !forward.is_finite()
        || forward <= 0.0
    {
        return Err(Error::InvalidInput(
            "SABR calibration requires matching positive strikes and non-negative volatilities"
                .into(),
        ));
    }
    if !options.rho_limit.is_finite() || options.rho_limit <= 0.0 || options.rho_limit >= 1.0 {
        return Err(Error::InvalidInput(
            "SABR rho_limit must lie strictly between zero and one".into(),
        ));
    }
    validate(&initial, &forward, &forward, &time)?;
    if initial.rho.abs() >= options.rho_limit {
        return Err(Error::InvalidInput(format!(
            "initial SABR rho must lie strictly within +/-{}",
            options.rho_limit
        )));
    }
    solve_sabr_least_squares(beta, initial, options, |params| {
        strikes
            .iter()
            .zip(volatilities)
            .map(|(strike, volatility)| {
                sabr_volatility(
                    params.clone(),
                    Dual::from_f64(forward),
                    Dual::from_f64(*strike),
                    Dual::from_f64(time),
                )
                .map(|model| model - Dual::from_f64(*volatility))
            })
            .collect()
    })
}

/// Calibrates alpha, rho, and nu to normal (Bachelier) SABR volatilities with default options.
///
/// # Errors
///
/// Returns an error for invalid market inputs, out-of-domain initial parameters, or non-convergence.
pub fn calibrate_normal_sabr(
    slice: NormalSabrSlice<'_>,
    initial: SabrParameters,
) -> Result<SabrCalibration> {
    calibrate_normal_sabr_with_options(slice, initial, SabrCalibrationOptions::default())
}

/// Calibrates alpha, rho, and nu to normal (Bachelier) SABR volatilities with explicit options.
///
/// # Errors
///
/// Returns an error for invalid market inputs, an invalid correlation bound, out-of-domain initial
/// parameters, or non-convergence.
pub fn calibrate_normal_sabr_with_options(
    slice: NormalSabrSlice<'_>,
    initial: SabrParameters,
    options: SabrCalibrationOptions,
) -> Result<SabrCalibration> {
    if slice.strikes.is_empty()
        || slice.strikes.len() != slice.volatilities.len()
        || slice.strikes.iter().any(|v| !v.is_finite())
        || slice
            .volatilities
            .iter()
            .any(|v| !v.is_finite() || *v < 0.0)
        || !slice.time.is_finite()
        || slice.time < 0.0
        || !slice.forward.is_finite()
        || !slice.shift.is_finite()
        || slice.shift < 0.0
    {
        return Err(Error::InvalidInput(
            "normal SABR calibration requires matching finite strikes and non-negative volatilities"
                .into(),
        ));
    }
    if !options.rho_limit.is_finite() || options.rho_limit <= 0.0 || options.rho_limit >= 1.0 {
        return Err(Error::InvalidInput(
            "SABR rho_limit must lie strictly between zero and one".into(),
        ));
    }
    for strike in slice.strikes {
        sabr_normal_volatility(
            initial.clone(),
            slice.forward,
            *strike,
            slice.shift,
            slice.time,
        )?;
    }
    if initial.rho.abs() >= options.rho_limit {
        return Err(Error::InvalidInput(format!(
            "initial SABR rho must lie strictly within +/-{}",
            options.rho_limit
        )));
    }
    solve_sabr_least_squares(slice.beta, initial, options, |params| {
        slice
            .strikes
            .iter()
            .zip(slice.volatilities)
            .map(|(strike, volatility)| {
                sabr_normal_volatility(
                    params.clone(),
                    Dual::from_f64(slice.forward),
                    Dual::from_f64(*strike),
                    slice.shift,
                    Dual::from_f64(slice.time),
                )
                .map(|model| model - Dual::from_f64(*volatility))
            })
            .collect()
    })
}

fn solve_sabr_least_squares(
    beta: f64,
    initial: SabrParameters,
    options: SabrCalibrationOptions,
    residuals_fn: impl Fn(&SabrParameters<Dual>) -> Result<Vec<Dual>>,
) -> Result<SabrCalibration> {
    let variables = vec![
        VariableId::new("SABR.ALPHA")?,
        VariableId::new("SABR.RHO.UNCONSTRAINED")?,
        VariableId::new("SABR.NU")?,
    ];
    let initial_values = vec![
        initial.alpha,
        atanh(initial.rho / options.rho_limit),
        initial.nu,
    ];
    let result = least_squares(
        LeastSquaresMethod::LevenbergMarquardt,
        &initial_values,
        &variables,
        Default::default(),
        |values| {
            let raw_rho = *values.get(1).ok_or_else(|| {
                Error::Solver("SABR calibration is missing its unconstrained rho".into())
            })?;
            let parameters = SabrParameters {
                alpha: Dual::variable(variables[0].clone(), values[0]),
                beta,
                rho: bounded_rho(
                    Dual::variable(variables[1].clone(), raw_rho),
                    options.rho_limit,
                ),
                nu: Dual::variable(variables[2].clone(), values[2]),
            };
            residuals_fn(&parameters)
        },
    )?;
    let alpha = *result
        .parameters
        .first()
        .ok_or_else(|| Error::Solver("SABR calibration returned no alpha".into()))?;
    let raw_rho = *result
        .parameters
        .get(1)
        .ok_or_else(|| Error::Solver("SABR calibration returned no rho".into()))?;
    let nu = *result
        .parameters
        .get(2)
        .ok_or_else(|| Error::Solver("SABR calibration returned no nu".into()))?;
    Ok(SabrCalibration {
        parameters: SabrParameters {
            alpha,
            beta,
            rho: bounded_rho(raw_rho, options.rho_limit),
            nu,
        },
        residuals: result.residuals,
        objective: result.objective,
        iterations: result.iterations,
    })
}

fn atanh(value: f64) -> f64 {
    0.5 * ((1.0 + value) / (1.0 - value)).ln()
}

fn bounded_rho<T: Real>(raw: T, limit: f64) -> T {
    let twice = raw.clone() + raw;
    if twice.value() >= 0.0 {
        let exponential = (-twice).exp();
        (T::from_f64(1.0) - exponential.clone()) / (T::from_f64(1.0) + exponential)
            * T::from_f64(limit)
    } else {
        let exponential = twice.exp();
        (exponential.clone() - T::from_f64(1.0)) / (exponential + T::from_f64(1.0))
            * T::from_f64(limit)
    }
}

fn validate<T: Real>(
    parameters: &SabrParameters<T>,
    forward: &T,
    strike: &T,
    time: &T,
) -> Result<()> {
    if !forward.value().is_finite()
        || forward.value() <= 0.0
        || !strike.value().is_finite()
        || strike.value() <= 0.0
        || !time.value().is_finite()
        || time.value() < 0.0
        || !parameters.alpha.value().is_finite()
        || parameters.alpha.value() <= 0.0
        || !(0.0..=1.0).contains(&parameters.beta)
        || !parameters.rho.value().is_finite()
        || parameters.rho.value().abs() >= 1.0
        || !parameters.nu.value().is_finite()
        || parameters.nu.value() < 0.0
    {
        return Err(Error::InvalidInput(
            "invalid SABR model or market parameters".into(),
        ));
    }
    Ok(())
}
