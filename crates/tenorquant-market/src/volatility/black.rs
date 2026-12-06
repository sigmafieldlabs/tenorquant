//! Forward Black-76, shifted Black-76, Bachelier (normal), and implied-volatility inversion.

use serde::{Deserialize, Serialize};
use tenorquant_core::{Error, Real, Result, brent};

/// European option payoff type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OptionType {
    /// Call option (`max(F - K, 0)`).
    Call,
    /// Put option (`max(K - F, 0)`).
    Put,
}

/// Volatility quotation convention used by forward option models, surfaces, and cubes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VolatilityModel {
    /// Normal (Bachelier) annualised rate volatility, supporting signed forwards and strikes.
    Normal,
    /// Standard lognormal Black-76 annualised volatility (`F > 0, K > 0`).
    Black76,
    /// Displaced lognormal Black-76 annualised volatility (`F + shift > 0, K + shift > 0`).
    ShiftedBlack76 {
        /// Non-negative rate/price displacement added to both forward and strike.
        shift: f64,
    },
}

/// Dispatches forward European option pricing under `model` (`Normal`, `Black76`, or `ShiftedBlack76`).
///
/// # Errors
///
/// Propagates domain validation errors from the selected pricing formula.
pub fn forward_option_price<T: Real>(
    model: VolatilityModel,
    forward: T,
    strike: T,
    discount_factor: T,
    volatility: T,
    time: T,
    option_type: OptionType,
) -> Result<T> {
    match model {
        VolatilityModel::Normal => bachelier_price(
            forward,
            strike,
            discount_factor,
            volatility,
            time,
            option_type,
        ),
        VolatilityModel::Black76 => black_price(
            forward,
            strike,
            discount_factor,
            volatility,
            time,
            option_type,
        ),
        VolatilityModel::ShiftedBlack76 { shift } => shifted_black_price(
            forward,
            strike,
            shift,
            discount_factor,
            volatility,
            time,
            option_type,
        ),
    }
}

/// Prices a European option on a forward using the Bachelier (normal) formula.
///
/// `forward` and `strike` may take any finite real values (including zero or negative rates),
/// `discount_factor` must be positive, and `normal_volatility` and `time` must be non-negative.
///
/// # Errors
///
/// Returns an error for non-finite inputs, a non-positive discount factor, or negative time/volatility.
pub fn bachelier_price<T: Real>(
    forward: T,
    strike: T,
    discount_factor: T,
    normal_volatility: T,
    time: T,
    option_type: OptionType,
) -> Result<T> {
    if !forward.value().is_finite()
        || !strike.value().is_finite()
        || !discount_factor.value().is_finite()
        || discount_factor.value() <= 0.0
        || !normal_volatility.value().is_finite()
        || normal_volatility.value() < 0.0
        || !time.value().is_finite()
        || time.value() < 0.0
    {
        return Err(Error::InvalidInput(
            "Bachelier inputs require finite forward/strike, positive discount factor, and non-negative time/volatility"
                .into(),
        ));
    }
    if time.value() == 0.0 || normal_volatility.value() == 0.0 {
        return Ok(discount_factor * intrinsic_value(forward, strike, option_type));
    }
    let std_dev = normal_volatility * time.sqrt()?;
    let signed_diff = match option_type {
        OptionType::Call => forward - strike,
        OptionType::Put => strike - forward,
    };
    let d = signed_diff.clone() / std_dev.clone();
    let undiscounted = signed_diff * d.clone().normal_cdf() + std_dev * d.normal_pdf();
    Ok(discount_factor * undiscounted)
}

/// Prices a European option on a forward using the Black-76 lognormal formula.
///
/// `forward` and `strike` share units, `discount_factor` is the payment-currency discount factor,
/// `volatility` is lognormal annualised volatility, and `time` is in years.
///
/// # Errors
///
/// Returns an error for non-positive forward/strike/discount inputs, negative time or volatility,
/// or non-finite inputs.
pub fn black_price<T: Real>(
    forward: T,
    strike: T,
    discount_factor: T,
    volatility: T,
    time: T,
    option_type: OptionType,
) -> Result<T> {
    if !forward.value().is_finite()
        || forward.value() <= 0.0
        || !strike.value().is_finite()
        || strike.value() <= 0.0
        || !discount_factor.value().is_finite()
        || discount_factor.value() <= 0.0
        || !time.value().is_finite()
        || time.value() < 0.0
        || !volatility.value().is_finite()
        || volatility.value() < 0.0
    {
        return Err(Error::InvalidInput(
            "Black inputs require positive forward, strike and discount factor, and non-negative time/volatility"
                .into(),
        ));
    }
    if time.value() == 0.0 || volatility.value() == 0.0 {
        let intrinsic = intrinsic_value(forward, strike, option_type);
        return Ok(discount_factor * intrinsic);
    }
    let std_dev = (volatility.clone() * time.clone().sqrt()?).abs();
    let d1 = ((forward.clone() / strike.clone()).ln()?
        + volatility.clone() * volatility.clone() * time.clone() * T::from_f64(0.5))
        / std_dev.clone();
    let d2 = d1.clone() - std_dev;
    let price = match option_type {
        OptionType::Call => forward.clone() * d1.normal_cdf() - strike.clone() * d2.normal_cdf(),
        OptionType::Put => {
            strike.clone() * (-d2).normal_cdf() - forward.clone() * (-d1).normal_cdf()
        }
    };
    Ok(discount_factor * price)
}

/// Prices a European option on a displaced forward (`F + shift`, `K + shift`) using shifted Black-76.
///
/// # Errors
///
/// Returns an error for a negative/non-finite shift or when `F + shift <= 0` or `K + shift <= 0`.
pub fn shifted_black_price<T: Real>(
    forward: T,
    strike: T,
    shift: f64,
    discount_factor: T,
    volatility: T,
    time: T,
    option_type: OptionType,
) -> Result<T> {
    if !shift.is_finite() || shift < 0.0 {
        return Err(Error::InvalidInput(
            "shifted Black displacement must be finite and non-negative".into(),
        ));
    }
    let offset = T::from_f64(shift);
    black_price(
        forward + offset.clone(),
        strike + offset,
        discount_factor,
        volatility,
        time,
        option_type,
    )
}

/// Inverts a discounted European option price to annualised Bachelier (normal) volatility.
///
/// # Errors
///
/// Returns an error when `time <= 0`, `discount_factor <= 0`, `price` violates the discounted
/// intrinsic bound, or Brent root-finding fails to bracket the price.
pub fn bachelier_implied_volatility(
    price: f64,
    forward: f64,
    strike: f64,
    discount_factor: f64,
    time: f64,
    option_type: OptionType,
) -> Result<f64> {
    if !price.is_finite()
        || !forward.is_finite()
        || !strike.is_finite()
        || !discount_factor.is_finite()
        || discount_factor <= 0.0
        || !time.is_finite()
        || time <= 0.0
    {
        return Err(Error::InvalidInput(
            "Bachelier implied volatility requires finite inputs and positive discount/time".into(),
        ));
    }
    let min_price = discount_factor * intrinsic_value(forward, strike, option_type);
    if price + 1e-14 < min_price {
        return Err(Error::InvalidDomain(
            "option price is below discounted intrinsic value".into(),
        ));
    }
    if (price - min_price).abs() <= 1e-14 {
        return Ok(0.0);
    }
    let objective = |vol: f64| -> Result<f64> {
        Ok(bachelier_price(forward, strike, discount_factor, vol, time, option_type)? - price)
    };
    let mut upper = ((price / discount_factor).abs() / time.sqrt() * 4.0).max(0.05);
    for _ in 0..16 {
        if objective(upper)? >= 0.0 {
            let mut vol = brent(0.0, upper, 1e-14, 128, objective)?.root;
            for _ in 0..2 {
                let err =
                    bachelier_price(forward, strike, discount_factor, vol, time, option_type)?
                        - price;
                let vega = forward_option_vega(
                    VolatilityModel::Normal,
                    forward,
                    strike,
                    discount_factor,
                    vol,
                    time,
                )?;
                if vega.abs() > 1e-16 {
                    vol = (vol - err / vega).max(0.0);
                }
            }
            return Ok(vol);
        }
        upper *= 2.0;
    }
    Err(Error::Solver(
        "failed to bracket Bachelier implied volatility".into(),
    ))
}

/// Inverts a discounted European option price to annualised Black-76 lognormal volatility.
///
/// # Errors
///
/// Returns an error when inputs are non-positive, `price` violates Black no-arbitrage bounds, or
/// root-finding does not converge.
pub fn black_implied_volatility(
    price: f64,
    forward: f64,
    strike: f64,
    discount_factor: f64,
    time: f64,
    option_type: OptionType,
) -> Result<f64> {
    shifted_black_implied_volatility(
        price,
        forward,
        strike,
        0.0,
        discount_factor,
        time,
        option_type,
    )
}

/// Inverts a discounted European option price to annualised shifted Black-76 volatility.
///
/// # Errors
///
/// Returns an error when shifted forward/strike are non-positive, `price` violates Black
/// no-arbitrage bounds (`[discounted_intrinsic, D * max_payoff)`), or root-finding fails.
pub fn shifted_black_implied_volatility(
    price: f64,
    forward: f64,
    strike: f64,
    shift: f64,
    discount_factor: f64,
    time: f64,
    option_type: OptionType,
) -> Result<f64> {
    if !shift.is_finite() || shift < 0.0 {
        return Err(Error::InvalidInput(
            "shifted Black displacement must be finite and non-negative".into(),
        ));
    }
    let f_s = forward + shift;
    let k_s = strike + shift;
    if !price.is_finite()
        || !f_s.is_finite()
        || f_s <= 0.0
        || !k_s.is_finite()
        || k_s <= 0.0
        || !discount_factor.is_finite()
        || discount_factor <= 0.0
        || !time.is_finite()
        || time <= 0.0
    {
        return Err(Error::InvalidInput(
            "Black implied volatility requires positive shifted forward/strike/discount/time"
                .into(),
        ));
    }
    let min_price = discount_factor * intrinsic_value(f_s, k_s, option_type);
    let max_price = discount_factor
        * match option_type {
            OptionType::Call => f_s,
            OptionType::Put => k_s,
        };
    if price + 1e-14 < min_price || price >= max_price {
        return Err(Error::InvalidDomain(
            "option price lies outside Black-76 no-arbitrage bounds".into(),
        ));
    }
    if (price - min_price).abs() <= 1e-14 {
        return Ok(0.0);
    }
    let objective = |vol: f64| -> Result<f64> {
        Ok(black_price(f_s, k_s, discount_factor, vol, time, option_type)? - price)
    };
    let mut upper = 1.0_f64;
    for _ in 0..16 {
        if objective(upper)? >= 0.0 {
            let mut vol = brent(0.0, upper, 1e-14, 128, objective)?.root;
            for _ in 0..2 {
                let err = black_price(f_s, k_s, discount_factor, vol, time, option_type)? - price;
                let vega = forward_option_vega(
                    VolatilityModel::Black76,
                    f_s,
                    k_s,
                    discount_factor,
                    vol,
                    time,
                )?;
                if vega.abs() > 1e-16 {
                    vol = (vol - err / vega).max(0.0);
                }
            }
            return Ok(vol);
        }
        upper *= 2.0;
    }
    Err(Error::Solver(
        "failed to bracket shifted Black implied volatility".into(),
    ))
}

/// Returns analytical discounted option vega $\partial V / \partial \sigma$ under `model`.
///
/// # Errors
///
/// Propagates domain validation errors from square-root or logarithm evaluation.
pub fn forward_option_vega<T: Real>(
    model: VolatilityModel,
    forward: T,
    strike: T,
    discount_factor: T,
    volatility: T,
    time: T,
) -> Result<T> {
    if time.value() <= 0.0 || volatility.value() <= 0.0 {
        return Ok(T::from_f64(0.0));
    }
    let sqrt_t = time.clone().sqrt()?;
    let std_dev = volatility.clone() * sqrt_t.clone();
    match model {
        VolatilityModel::Normal => {
            let d = (forward - strike) / std_dev;
            Ok(discount_factor * sqrt_t * d.normal_pdf())
        }
        VolatilityModel::Black76 => {
            let d1 = ((forward.clone() / strike).ln()?
                + volatility.clone() * volatility * time * T::from_f64(0.5))
                / std_dev;
            Ok(discount_factor * forward * sqrt_t * d1.normal_pdf())
        }
        VolatilityModel::ShiftedBlack76 { shift } => {
            if !shift.is_finite() || shift < 0.0 {
                return Err(Error::InvalidInput(
                    "shifted Black displacement must be finite and non-negative".into(),
                ));
            }
            let offset = T::from_f64(shift);
            let f_s = forward + offset.clone();
            let k_s = strike + offset;
            let d1 = ((f_s.clone() / k_s).ln()?
                + volatility.clone() * volatility * time * T::from_f64(0.5))
                / std_dev;
            Ok(discount_factor * f_s * sqrt_t * d1.normal_pdf())
        }
    }
}

/// Inverts a discounted forward European option `price` to annualised volatility under `model`,
/// preserving exact first- and second-order automatic-differentiation sensitivities (`Dual` / `Dual2`).
///
/// # Errors
///
/// Propagates no-arbitrage bound or root-bracketing errors.
pub fn forward_implied_volatility<T: Real>(
    model: VolatilityModel,
    price: T,
    forward: T,
    strike: T,
    discount_factor: T,
    time: T,
    option_type: OptionType,
) -> Result<T> {
    let sigma_0 = match model {
        VolatilityModel::Normal => bachelier_implied_volatility(
            price.value(),
            forward.value(),
            strike.value(),
            discount_factor.value(),
            time.value(),
            option_type,
        )?,
        VolatilityModel::Black76 => black_implied_volatility(
            price.value(),
            forward.value(),
            strike.value(),
            discount_factor.value(),
            time.value(),
            option_type,
        )?,
        VolatilityModel::ShiftedBlack76 { shift } => shifted_black_implied_volatility(
            price.value(),
            forward.value(),
            strike.value(),
            shift,
            discount_factor.value(),
            time.value(),
            option_type,
        )?,
    };
    if sigma_0 == 0.0 {
        return Ok(T::from_f64(0.0));
    }
    let mut vol = T::from_f64(sigma_0);
    for _ in 0..2 {
        let model_price = forward_option_price(
            model,
            forward.clone(),
            strike.clone(),
            discount_factor.clone(),
            vol.clone(),
            time.clone(),
            option_type,
        )?;
        let vega = forward_option_vega(
            model,
            forward.clone(),
            strike.clone(),
            discount_factor.clone(),
            vol.clone(),
            time.clone(),
        )?;
        if vega.value().abs() <= 1e-16 {
            break;
        }
        vol = vol - (model_price - price.clone()) / vega;
    }
    Ok(vol)
}

/// Returns put or call intrinsic value without probability weighting.
pub fn intrinsic_value<T: Real>(forward: T, strike: T, option_type: OptionType) -> T {
    let difference = match option_type {
        OptionType::Call => forward - strike,
        OptionType::Put => strike - forward,
    };
    if difference.value() > 0.0 {
        difference
    } else {
        T::from_f64(0.0)
    }
}
