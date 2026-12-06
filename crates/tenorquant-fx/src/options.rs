//! FX delta/strike/ATM calculators, volatility surfaces, smile builders, vanillas, strategies,
//! and domestic/foreign digital options (`FX03`).

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::sync::Arc;

use tenorquant_core::{
    Currency, Date, DayCount, DayCountContext, Diagnostics, Dual, LeastSquaresMethod, Real,
    VariableId, brent, least_squares,
};
use tenorquant_data::{
    ConventionId, CurrencyPair, InstrumentKey, Measure, QuoteKey, StrikeKind, Term,
};
use tenorquant_market::{
    CalibrationInstrument, Curve, Error, Market, MarketBuilder, MarketContext, MarketObjectBuilder,
    MarketObjectId, MarketObjectKind, OptionType, Result, SabrParameters, VolatilityId,
    black_price, forward_implied_volatility, fx_forward_curve, fx_spot, sabr_volatility,
};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::{FxAtmType, FxButterflyConvention, FxDeltaType, fx_option_convention};

/// Standard extension-object identifier for [`FxVolatilitySurfaceStore`].
pub const FX_VOL_SURFACES_ID: &str = "FX.VOL.SURFACES";

/// Garman–Kohlhagen market slice inputs at one expiry/delivery horizon.
#[derive(Debug, Clone, Copy)]
pub struct FxMarketInputs<T: Real> {
    /// Spot exchange rate (`quote` per `base`).
    pub spot: T,
    /// Domestic (`quote` currency) discount factor to delivery.
    pub dom_df: T,
    /// Foreign (`base` currency) discount factor to delivery.
    pub for_df: T,
    /// Annualised lognormal volatility.
    pub volatility: T,
    /// Volatility time to expiry in years.
    pub time: f64,
}

impl<T: Real> FxMarketInputs<T> {
    fn validate(&self) -> Result<()> {
        if !self.spot.value().is_finite()
            || self.spot.value() <= 0.0
            || !self.dom_df.value().is_finite()
            || self.dom_df.value() <= 0.0
            || !self.for_df.value().is_finite()
            || self.for_df.value() <= 0.0
            || !self.volatility.value().is_finite()
            || self.volatility.value() <= 0.0
            || !self.time.is_finite()
            || self.time <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "FX option formulas require positive finite spot, discount factors, volatility, and time"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Outright FX forward `S * D_f / D_d`.
    pub fn forward(&self) -> T {
        self.spot.clone() * self.for_df.clone() / self.dom_df.clone()
    }
}

/// Computes the FX ATM strike under `atm_type` and `delta_type` (Reiswich & Wystup 2010, Sec. 2.5).
///
/// # Errors
///
/// Returns an error for non-positive spot, discount factors, volatility, or expiry time.
pub fn fx_atm_strike<T: Real>(
    inputs: &FxMarketInputs<T>,
    atm_type: FxAtmType,
    delta_type: FxDeltaType,
) -> Result<T> {
    inputs.validate()?;
    let forward = inputs.forward();
    match atm_type {
        FxAtmType::Spot => Ok(inputs.spot.clone()),
        FxAtmType::Forward => Ok(forward),
        FxAtmType::DeltaNeutralStraddle => {
            let half_var = inputs.volatility.clone()
                * inputs.volatility.clone()
                * T::from_f64(0.5 * inputs.time);
            if delta_type.is_premium_adjusted() {
                Ok(forward * (-half_var).exp())
            } else {
                Ok(forward * half_var.exp())
            }
        }
    }
}

/// Computes signed Garman–Kohlhagen FX delta (`+` for calls, `-` for puts) from `strike` under
/// `delta_type` (Reiswich & Wystup 2010, Section 2).
///
/// # Errors
///
/// Returns an error for non-positive inputs.
pub fn fx_delta_from_strike<T: Real>(
    inputs: &FxMarketInputs<T>,
    strike: T,
    option_type: OptionType,
    delta_type: FxDeltaType,
) -> Result<T> {
    inputs.validate()?;
    if !strike.value().is_finite() || strike.value() <= 0.0 {
        return Err(Error::InvalidSpecification(
            "FX option strike must be positive and finite".into(),
        ));
    }
    let forward = inputs.forward();
    let std_dev = inputs.volatility.clone() * T::from_f64(inputs.time.sqrt());
    let d1 = ((forward.clone() / strike.clone()).ln()?
        + std_dev.clone() * std_dev.clone() * T::from_f64(0.5))
        / std_dev.clone();
    let d2 = d1.clone() - std_dev;
    let sign = match option_type {
        OptionType::Call => 1.0,
        OptionType::Put => -1.0,
    };
    let phi = T::from_f64(sign);
    let weight = if delta_type.is_spot_discounted() {
        inputs.for_df.clone()
    } else {
        T::from_f64(1.0)
    };
    if delta_type.is_premium_adjusted() {
        Ok(phi.clone() * weight * (strike / forward) * (phi * d2).normal_cdf())
    } else {
        Ok(phi.clone() * weight * (phi * d1).normal_cdf())
    }
}

fn fx_delta_d_strike<T: Real>(
    forward: &T,
    strike: &T,
    for_df: &T,
    std_dev: &T,
    option_type: OptionType,
    delta_type: FxDeltaType,
) -> Result<T> {
    let d1 = ((forward.clone() / strike.clone()).ln()?
        + std_dev.clone() * std_dev.clone() * T::from_f64(0.5))
        / std_dev.clone();
    let d2 = d1.clone() - std_dev.clone();
    let sign = match option_type {
        OptionType::Call => 1.0,
        OptionType::Put => -1.0,
    };
    let phi = T::from_f64(sign);
    let weight = if delta_type.is_spot_discounted() {
        for_df.clone()
    } else {
        T::from_f64(1.0)
    };
    if delta_type.is_premium_adjusted() {
        let term =
            phi.clone() * (phi * d2.clone()).normal_cdf() - d2.normal_pdf() / std_dev.clone();
        Ok((weight / forward.clone()) * term)
    } else {
        Ok(-weight * d1.normal_pdf() / (strike.clone() * std_dev.clone()))
    }
}

fn pa_call_peak_strike(forward: f64, std_dev: f64) -> Result<f64> {
    let ratio_fn = |d2: f64| -> tenorquant_core::Result<f64> {
        let cdf = 0.5 * libm::erfc(-d2 / std::f64::consts::SQRT_2);
        let pdf = (-0.5 * d2 * d2).exp() / (2.0 * PI).sqrt();
        Ok(std_dev * (cdf / pdf) - 1.0)
    };
    let left = -(2.0 * std_dev).max(1.0);
    let right = (2.0 * (2.0 / std_dev.max(1e-12)).max(2.0).ln()).sqrt() + 1.0;
    let d2_star = brent(left, right, 1e-14, 150, ratio_fn)?.root;
    Ok(forward * (-std_dev * d2_star - 0.5 * std_dev * std_dev).exp())
}

/// Inverts signed FX delta (`> 0` for Call, `< 0` for Put) to strike `K`, propagating exact
/// `Dual` gradients and `Dual2` Hessians via two analytical implicit-function Newton steps.
///
/// For premium-adjusted Call delta (`SpotPremiumAdjusted` / `ForwardPremiumAdjusted`), selects the
/// market-standard monotone right-hand branch `K > K_max` (Reiswich & Wystup 2010, Section 2.4).
///
/// # Errors
///
/// Returns an error when `target_delta` has the wrong sign, lies outside the attainable range, or
/// market inputs are non-positive.
pub fn fx_strike_from_delta<T: Real>(
    inputs: &FxMarketInputs<T>,
    target_delta: T,
    option_type: OptionType,
    delta_type: FxDeltaType,
) -> Result<T> {
    inputs.validate()?;
    let sign = match option_type {
        OptionType::Call => 1.0,
        OptionType::Put => -1.0,
    };
    if (sign > 0.0 && target_delta.value() <= 1e-15)
        || (sign < 0.0 && target_delta.value() >= -1e-15)
    {
        return Err(Error::InvalidSpecification(format!(
            "FX {option_type:?} target delta {} must have strict sign {sign}",
            target_delta.value()
        )));
    }

    let primal = FxMarketInputs {
        spot: inputs.spot.value(),
        dom_df: inputs.dom_df.value(),
        for_df: inputs.for_df.value(),
        volatility: inputs.volatility.value(),
        time: inputs.time,
    };
    let fwd_p = primal.forward();
    let std_p = primal.volatility * primal.time.sqrt();
    let weight_p = if delta_type.is_spot_discounted() {
        primal.for_df
    } else {
        1.0
    };
    let abs_target = target_delta.value().abs();
    if !delta_type.is_premium_adjusted() && abs_target >= weight_p {
        return Err(Error::InvalidSpecification(format!(
            "unadjusted FX |delta| {abs_target} must be strictly below {weight_p}"
        )));
    }

    let k_primal = if delta_type.is_premium_adjusted() && option_type == OptionType::Call {
        let k_max = pa_call_peak_strike(fwd_p, std_p)?;
        let max_delta = fx_delta_from_strike(&primal, k_max, OptionType::Call, delta_type)?;
        if target_delta.value() >= max_delta - 1e-14 {
            return Err(Error::InvalidSpecification(format!(
                "premium-adjusted Call delta {} exceeds maximum attainable {max_delta:.6}",
                target_delta.value()
            )));
        }
        let mut upper = fwd_p * (4.0 * std_p).exp();
        for _ in 0..16 {
            let d_up = fx_delta_from_strike(&primal, upper, OptionType::Call, delta_type)?;
            if d_up < target_delta.value() {
                break;
            }
            upper *= 2.0;
        }
        let obj = |k: f64| -> tenorquant_core::Result<f64> {
            let d = fx_delta_from_strike(&primal, k, OptionType::Call, delta_type)
                .map_err(|err| tenorquant_core::Error::InvalidInput(err.to_string()))?;
            Ok(d - target_delta.value())
        };
        brent(k_max * (1.0 + 1e-10), upper, 1e-14, 200, obj)?.root
    } else {
        let mut lower = fwd_p * (-8.0 * std_p).exp().max(1e-8);
        let mut upper = fwd_p * (8.0 * std_p).exp();
        let obj = |k: f64| -> tenorquant_core::Result<f64> {
            let d = fx_delta_from_strike(&primal, k, option_type, delta_type)
                .map_err(|err| tenorquant_core::Error::InvalidInput(err.to_string()))?;
            Ok(d - target_delta.value())
        };
        for _ in 0..10 {
            if let (Ok(fl), Ok(fu)) = (obj(lower), obj(upper))
                && fl.signum() != fu.signum()
            {
                break;
            }
            lower *= 0.25;
            upper *= 4.0;
        }
        brent(lower, upper, 1e-14, 200, obj)?.root
    };

    let forward = inputs.forward();
    let std_dev = inputs.volatility.clone() * T::from_f64(inputs.time.sqrt());
    let mut k = T::from_f64(k_primal);
    for _ in 0..2 {
        let delta_val = fx_delta_from_strike(inputs, k.clone(), option_type, delta_type)?;
        let deriv = fx_delta_d_strike(
            &forward,
            &k,
            &inputs.for_df,
            &std_dev,
            option_type,
            delta_type,
        )?;
        if deriv.value().abs() > 1e-16 {
            k = k - (delta_val - target_delta.clone()) / deriv;
        }
    }
    Ok(k)
}

/// Quoted FX smile pillar (`ATM`, `25D RR`, `25D BF`, and optional `10D RR`, `10D BF`).
#[derive(Debug, Clone, PartialEq)]
pub struct FxSmileQuoteSlice {
    /// Contractual option expiry date.
    pub expiry: Date,
    /// Contractual FX delivery date (`spot_lag` business days after `expiry`).
    pub delivery: Date,
    /// ATM volatility (decimal).
    pub atm_vol: f64,
    /// 25-delta risk reversal (`σ_25C - σ_25P`, decimal).
    pub rr_25d: f64,
    /// 25-delta butterfly (`σ_BF`, decimal).
    pub bf_25d: f64,
    /// Optional 10-delta risk reversal (`σ_10C - σ_10P`, decimal).
    pub rr_10d: Option<f64>,
    /// Optional 10-delta butterfly (`σ_BF,10`, decimal).
    pub bf_10d: Option<f64>,
}

/// Convention triplet `(atm_type, delta_type, butterfly_convention)` for smile calibration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FxSmileConventions {
    /// ATM strike convention.
    pub atm_type: FxAtmType,
    /// Delta convention.
    pub delta_type: FxDeltaType,
    /// Butterfly/strangle convention.
    pub butterfly_convention: FxButterflyConvention,
}

/// One calibrated expiry slice inside [`FxVolatilitySurface`].
#[derive(Debug, Clone)]
pub struct FxVolatilitySlice<T: Real> {
    /// Contractual expiry date.
    pub expiry: Date,
    /// Contractual delivery date.
    pub delivery: Date,
    /// Positive volatility time in years.
    pub time: f64,
    /// Outright FX forward to `delivery`.
    pub forward: T,
    /// Lognormal SABR (`beta = 1`) smile parameters on this expiry.
    pub sabr: SabrParameters<T>,
}

/// Solves self-consistent smile wing volatility `σ_SABR(K(Δ))` where `Δ(K, σ_SABR(K)) = signed_delta`.
pub fn fx_sabr_wing_volatility<T: Real>(
    spot: &T,
    dom_df: &T,
    for_df: &T,
    time: f64,
    sabr: &SabrParameters<T>,
    signed_delta: f64,
    delta_type: FxDeltaType,
) -> Result<(T, T)> {
    let opt = if signed_delta > 0.0 {
        OptionType::Call
    } else {
        OptionType::Put
    };
    let s_p = spot.value();
    let dd_p = dom_df.value();
    let fd_p = for_df.value();
    let fwd_p = s_p * fd_p / dd_p;
    let sabr_p = SabrParameters {
        alpha: sabr.alpha.value(),
        beta: sabr.beta,
        rho: sabr.rho.value(),
        nu: sabr.nu.value(),
    };
    let mut vol_guess = sabr_p.alpha.max(1e-4);
    let mut k_star = fwd_p;
    for _ in 0..10 {
        let inp = FxMarketInputs {
            spot: s_p,
            dom_df: dd_p,
            for_df: fd_p,
            volatility: vol_guess,
            time,
        };
        k_star = fx_strike_from_delta(&inp, signed_delta, opt, delta_type)?;
        let next_vol = sabr_volatility(sabr_p.clone(), fwd_p, k_star, time)?;
        if (next_vol - vol_guess).abs() < 1e-14 {
            break;
        }
        vol_guess = next_vol;
    }
    // Two implicit fixed-point polish steps in `T` propagate exact Dual/Dual2 derivatives!
    let forward = spot.clone() * for_df.clone() / dom_df.clone();
    let mut k_ad = T::from_f64(k_star);
    let mut vol_ad = sabr_volatility(
        sabr.clone(),
        forward.clone(),
        k_ad.clone(),
        T::from_f64(time),
    )?;
    for _ in 0..2 {
        let inp = FxMarketInputs {
            spot: spot.clone(),
            dom_df: dom_df.clone(),
            for_df: for_df.clone(),
            volatility: vol_ad,
            time,
        };
        k_ad = fx_strike_from_delta(&inp, T::from_f64(signed_delta), opt, delta_type)?;
        vol_ad = sabr_volatility(
            sabr.clone(),
            forward.clone(),
            k_ad.clone(),
            T::from_f64(time),
        )?;
    }
    Ok((k_ad, vol_ad))
}

/// Calibrates a primal `SabrParameters<f64>` (`beta = 1`) slice to an [`FxSmileQuoteSlice`],
/// supporting both [`FxButterflyConvention::Smile`] and [`FxButterflyConvention::MarketStrangle`].
///
/// # Errors
///
/// Returns an error for invalid inputs or non-convergence.
pub fn calibrate_fx_smile_slice(
    spot: f64,
    dom_df: f64,
    for_df: f64,
    time: f64,
    conventions: FxSmileConventions,
    quotes: &FxSmileQuoteSlice,
) -> Result<SabrParameters<f64>> {
    let atm_inputs = FxMarketInputs {
        spot,
        dom_df,
        for_df,
        volatility: quotes.atm_vol,
        time,
    };
    atm_inputs.validate()?;
    let forward = atm_inputs.forward();
    let weight = if conventions.delta_type.is_spot_discounted() {
        for_df
    } else {
        1.0
    };
    let k_atm = fx_atm_strike(&atm_inputs, conventions.atm_type, conventions.delta_type)?;

    let strangle_ref = |delta: f64, bf: f64| -> Result<(f64, f64, f64)> {
        let vol_mkt = quotes.atm_vol + bf;
        let inp = FxMarketInputs {
            spot,
            dom_df,
            for_df,
            volatility: vol_mkt,
            time,
        };
        let kc = fx_strike_from_delta(&inp, delta, OptionType::Call, conventions.delta_type)?;
        let kp = fx_strike_from_delta(&inp, -delta, OptionType::Put, conventions.delta_type)?;
        let val = black_price(forward, kc, dom_df, vol_mkt, time, OptionType::Call)?
            + black_price(forward, kp, dom_df, vol_mkt, time, OptionType::Put)?;
        Ok((kc, kp, val))
    };

    let market_strangle_25 =
        if conventions.butterfly_convention == FxButterflyConvention::MarketStrangle {
            Some(strangle_ref(0.25, quotes.bf_25d)?)
        } else {
            None
        };
    let market_strangle_10 = match (conventions.butterfly_convention, quotes.bf_10d) {
        (FxButterflyConvention::MarketStrangle, Some(bf10)) if 0.10 < weight => {
            Some(strangle_ref(0.10, bf10)?)
        }
        _ => None,
    };

    let vars = vec![
        VariableId::new("FX.SABR.LOG_ALPHA")?,
        VariableId::new("FX.SABR.RHO_RAW")?,
        VariableId::new("FX.SABR.LOG_NU")?,
    ];
    let init_nu = (quotes.bf_25d.abs().max(0.002) * 32.0 / (quotes.atm_vol * time).max(0.02))
        .sqrt()
        .clamp(0.10, 1.50);
    let init_rho =
        (quotes.rr_25d / (quotes.atm_vol * init_nu * time.sqrt()).max(0.02)).clamp(-0.6, 0.6);
    let init = [
        quotes.atm_vol.ln(),
        0.5 * ((1.0 + init_rho) / (1.0 - init_rho)).ln(),
        init_nu.ln(),
    ];

    let decode = |x: &[Dual]| -> SabrParameters<Dual> {
        let alpha = x[0].clone().exp();
        let e2 = (x[1].clone() * Dual::from_f64(2.0)).exp();
        let rho =
            Dual::from_f64(0.999) * (e2.clone() - Dual::from_f64(1.0)) / (e2 + Dual::from_f64(1.0));
        let nu = x[2].clone().exp();
        SabrParameters {
            alpha,
            beta: 1.0,
            rho,
            nu,
        }
    };

    let opt_res = least_squares(
        LeastSquaresMethod::LevenbergMarquardt,
        &init,
        &vars,
        Default::default(),
        |x| {
            let dual_x = [
                Dual::variable(vars[0].clone(), x[0]),
                Dual::variable(vars[1].clone(), x[1]),
                Dual::variable(vars[2].clone(), x[2]),
            ];
            let params = decode(&dual_x);
            let s_d = Dual::from_f64(spot);
            let dd_d = Dual::from_f64(dom_df);
            let fd_d = Dual::from_f64(for_df);
            let atm_model = sabr_volatility(
                params.clone(),
                Dual::from_f64(forward),
                Dual::from_f64(k_atm),
                Dual::from_f64(time),
            )?;
            let (_, v25c) = fx_sabr_wing_volatility(
                &s_d,
                &dd_d,
                &fd_d,
                time,
                &params,
                0.25,
                conventions.delta_type,
            )
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let (_, v25p) = fx_sabr_wing_volatility(
                &s_d,
                &dd_d,
                &fd_d,
                time,
                &params,
                -0.25,
                conventions.delta_type,
            )
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let rr25_res = (v25c.clone() - v25p.clone()) - Dual::from_f64(quotes.rr_25d);
            let bf25_res = if let Some((kc_m, kp_m, broker_val)) = market_strangle_25 {
                let vc = sabr_volatility(
                    params.clone(),
                    Dual::from_f64(forward),
                    Dual::from_f64(kc_m),
                    Dual::from_f64(time),
                )?;
                let vp = sabr_volatility(
                    params.clone(),
                    Dual::from_f64(forward),
                    Dual::from_f64(kp_m),
                    Dual::from_f64(time),
                )?;
                let smile_val = black_price(
                    Dual::from_f64(forward),
                    Dual::from_f64(kc_m),
                    dd_d.clone(),
                    vc,
                    Dual::from_f64(time),
                    OptionType::Call,
                )? + black_price(
                    Dual::from_f64(forward),
                    Dual::from_f64(kp_m),
                    dd_d.clone(),
                    vp,
                    Dual::from_f64(time),
                    OptionType::Put,
                )?;
                (smile_val - Dual::from_f64(broker_val)) / Dual::from_f64(spot.max(1e-4))
            } else {
                (v25c + v25p) * Dual::from_f64(0.5)
                    - atm_model.clone()
                    - Dual::from_f64(quotes.bf_25d)
            };
            let mut residuals = vec![
                atm_model.clone() - Dual::from_f64(quotes.atm_vol),
                rr25_res,
                bf25_res,
            ];
            if let (Some(rr10), Some(bf10)) = (quotes.rr_10d, quotes.bf_10d)
                && 0.10 < weight
            {
                let (_, v10c) = fx_sabr_wing_volatility(
                    &s_d,
                    &dd_d,
                    &fd_d,
                    time,
                    &params,
                    0.10,
                    conventions.delta_type,
                )
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                let (_, v10p) = fx_sabr_wing_volatility(
                    &s_d,
                    &dd_d,
                    &fd_d,
                    time,
                    &params,
                    -0.10,
                    conventions.delta_type,
                )
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                residuals.push((v10c.clone() - v10p.clone()) - Dual::from_f64(rr10));
                if let Some((kc10, kp10, broker10)) = market_strangle_10 {
                    let vc10 = sabr_volatility(
                        params.clone(),
                        Dual::from_f64(forward),
                        Dual::from_f64(kc10),
                        Dual::from_f64(time),
                    )?;
                    let vp10 = sabr_volatility(
                        params.clone(),
                        Dual::from_f64(forward),
                        Dual::from_f64(kp10),
                        Dual::from_f64(time),
                    )?;
                    let val10 = black_price(
                        Dual::from_f64(forward),
                        Dual::from_f64(kc10),
                        dd_d.clone(),
                        vc10,
                        Dual::from_f64(time),
                        OptionType::Call,
                    )? + black_price(
                        Dual::from_f64(forward),
                        Dual::from_f64(kp10),
                        dd_d,
                        vp10,
                        Dual::from_f64(time),
                        OptionType::Put,
                    )?;
                    residuals
                        .push((val10 - Dual::from_f64(broker10)) / Dual::from_f64(spot.max(1e-4)));
                } else {
                    residuals.push(
                        (v10c + v10p) * Dual::from_f64(0.5) - atm_model - Dual::from_f64(bf10),
                    );
                }
            }
            Ok(residuals)
        },
    )?;

    let alpha = opt_res.parameters[0].exp();
    let e2 = (2.0 * opt_res.parameters[1]).exp();
    let rho = 0.999 * (e2 - 1.0) / (e2 + 1.0);
    let nu = opt_res.parameters[2].exp();
    Ok(SabrParameters {
        alpha,
        beta: 1.0,
        rho,
        nu,
    })
}

/// Immutable FX lognormal volatility surface interpolating total variance linearly in time at
/// constant log-moneyness `k = ln(K / F(T))`.
#[derive(Debug, Clone)]
pub struct FxVolatilitySurface<T: Real> {
    id: VolatilityId,
    pair: CurrencyPair,
    valuation_date: Date,
    day_count: DayCount,
    slices: Vec<FxVolatilitySlice<T>>,
}

impl<T: Real> FxVolatilitySurface<T> {
    /// Creates an [`FxVolatilitySurface`] from strictly chronologically ordered expiry slices.
    ///
    /// # Errors
    ///
    /// Returns an error for empty or out-of-order slices or non-positive slice times/forwards.
    pub fn new(
        id: VolatilityId,
        pair: CurrencyPair,
        valuation_date: Date,
        day_count: DayCount,
        slices: Vec<FxVolatilitySlice<T>>,
    ) -> Result<Self> {
        if slices.is_empty() {
            return Err(Error::InvalidSpecification(
                "FX volatility surface requires at least one expiry slice".into(),
            ));
        }
        for (idx, slice) in slices.iter().enumerate() {
            if slice.expiry <= valuation_date
                || slice.delivery < slice.expiry
                || !slice.time.is_finite()
                || slice.time <= 0.0
                || !slice.forward.value().is_finite()
                || slice.forward.value() <= 0.0
            {
                return Err(Error::InvalidSpecification(format!(
                    "invalid FX volatility slice at index {idx} ({})",
                    slice.expiry
                )));
            }
            if let Some(prev) = idx.checked_sub(1).and_then(|p| slices.get(p))
                && (slice.expiry <= prev.expiry || slice.time <= prev.time)
            {
                return Err(Error::InvalidSpecification(
                    "FX volatility slices must have strictly increasing expiry dates and times"
                        .into(),
                ));
            }
        }
        Ok(Self {
            id,
            pair,
            valuation_date,
            day_count,
            slices,
        })
    }

    /// Surface identifier.
    pub fn id(&self) -> &VolatilityId {
        &self.id
    }

    /// Underlying currency pair.
    pub fn pair(&self) -> CurrencyPair {
        self.pair
    }

    /// Surface valuation date.
    pub fn valuation_date(&self) -> Date {
        self.valuation_date
    }

    /// Volatility time day count.
    pub fn day_count(&self) -> DayCount {
        self.day_count
    }

    /// Expiry slices.
    pub fn slices(&self) -> &[FxVolatilitySlice<T>] {
        &self.slices
    }

    /// Evaluates Black/Garman–Kohlhagen lognormal volatility at `(expiry, forward, strike)` using
    /// total-variance interpolation in expiry time at constant log-moneyness `ln(strike / forward)`.
    ///
    /// # Errors
    ///
    /// Returns an error for `expiry <= valuation_date` or non-positive `forward`/`strike`.
    pub fn volatility(&self, expiry: Date, forward: T, strike: T) -> Result<T> {
        if expiry <= self.valuation_date {
            return Err(Error::InvalidSpecification(
                "FX option expiry must strictly follow valuation date".into(),
            ));
        }
        if !forward.value().is_finite()
            || forward.value() <= 0.0
            || !strike.value().is_finite()
            || strike.value() <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "FX volatility query requires positive forward and strike".into(),
            ));
        }
        let query_time = self.day_count.year_fraction(
            self.valuation_date,
            expiry,
            DayCountContext::default(),
        )?;
        let moneyness_ratio = strike / forward;

        let slice_vol = |slice: &FxVolatilitySlice<T>| -> Result<T> {
            let mapped_strike = slice.forward.clone() * moneyness_ratio.clone();
            Ok(sabr_volatility(
                slice.sabr.clone(),
                slice.forward.clone(),
                mapped_strike,
                T::from_f64(slice.time),
            )?)
        };

        let first = self
            .slices
            .first()
            .ok_or_else(|| Error::InvalidSpecification("empty FX surface".into()))?;
        if query_time <= first.time {
            return slice_vol(first);
        }
        let last = self
            .slices
            .last()
            .ok_or_else(|| Error::InvalidSpecification("empty FX surface".into()))?;
        if query_time >= last.time {
            return slice_vol(last);
        }
        let upper = self.slices.partition_point(|s| s.time <= query_time);
        let lower = upper.saturating_sub(1);
        let s0 = self
            .slices
            .get(lower)
            .ok_or_else(|| Error::InvalidSpecification("missing lower FX slice".into()))?;
        let s1 = self
            .slices
            .get(upper)
            .ok_or_else(|| Error::InvalidSpecification("missing upper FX slice".into()))?;
        let v0 = slice_vol(s0)?;
        let v1 = slice_vol(s1)?;
        let w0 = v0.clone() * v0 * T::from_f64(s0.time);
        let w1 = v1.clone() * v1 * T::from_f64(s1.time);
        let alpha = (query_time - s0.time) / (s1.time - s0.time);
        let w = w0.clone() + (w1 - w0) * T::from_f64(alpha);
        Ok((w / T::from_f64(query_time)).sqrt()?)
    }

    /// Validates calendar total-variance monotonicity across slices and discrete Breeden–Litzenberger
    /// call-convexity (`butterfly >= 0`) on `log_moneyness_grid`, returning structured diagnostics.
    ///
    /// # Errors
    ///
    /// Propagates volatility evaluation errors.
    pub fn validate_arbitrage(&self, log_moneyness_grid: &[f64]) -> Result<Diagnostics> {
        let mut diagnostics = Diagnostics::new();
        let cal_code = tenorquant_core::diagnostic_code("fx.surface.calendar-arbitrage")?;
        let bfly_code = tenorquant_core::diagnostic_code("fx.surface.butterfly-arbitrage")?;

        for &k in log_moneyness_grid {
            let ratio = k.exp();
            let mut prev_w: Option<(Date, f64)> = None;
            for slice in &self.slices {
                let f = slice.forward.value();
                let vol = sabr_volatility(
                    SabrParameters {
                        alpha: slice.sabr.alpha.value(),
                        beta: slice.sabr.beta,
                        rho: slice.sabr.rho.value(),
                        nu: slice.sabr.nu.value(),
                    },
                    f,
                    f * ratio,
                    slice.time,
                )?;
                let w = vol * vol * slice.time;
                if let Some((prev_exp, pw)) = prev_w
                    && w + 1e-10 < pw
                {
                    diagnostics.add(tenorquant_core::Diagnostic::new(
                        tenorquant_core::Severity::Warning,
                        cal_code.clone(),
                        format!(
                            "FX surface {} calendar total variance decreased from {pw:.6e} ({prev_exp}) to {w:.6e} ({}) at k={k:.3}",
                            self.id, slice.expiry
                        ),
                        None,
                    ));
                }
                prev_w = Some((slice.expiry, w));
            }
        }

        if log_moneyness_grid.len() >= 3 {
            for slice in &self.slices {
                let f = slice.forward.value();
                let mut strikes = Vec::with_capacity(log_moneyness_grid.len());
                let mut calls = Vec::with_capacity(log_moneyness_grid.len());
                for &k in log_moneyness_grid {
                    let strike = f * k.exp();
                    let vol = sabr_volatility(
                        SabrParameters {
                            alpha: slice.sabr.alpha.value(),
                            beta: slice.sabr.beta,
                            rho: slice.sabr.rho.value(),
                            nu: slice.sabr.nu.value(),
                        },
                        f,
                        strike,
                        slice.time,
                    )?;
                    let c = black_price(f, strike, 1.0, vol, slice.time, OptionType::Call)?;
                    strikes.push(strike);
                    calls.push(c);
                }
                for i in 1..(strikes.len() - 1) {
                    let h1 = strikes[i] - strikes[i - 1];
                    let h2 = strikes[i + 1] - strikes[i];
                    if h1 > 0.0 && h2 > 0.0 {
                        let slope1 = (calls[i] - calls[i - 1]) / h1;
                        let slope2 = (calls[i + 1] - calls[i]) / h2;
                        if slope2 - slope1 < -1e-9 {
                            diagnostics.add(tenorquant_core::Diagnostic::new(
                                tenorquant_core::Severity::Warning,
                                bfly_code.clone(),
                                format!(
                                    "FX surface {} slice {} failed call-convexity at K={:.6}",
                                    self.id, slice.expiry, strikes[i]
                                ),
                                None,
                            ));
                        }
                    }
                }
            }
        }
        Ok(diagnostics)
    }
}

/// Typed store of [`FxVolatilitySurface`] objects keyed by [`CurrencyPair`] and [`VolatilityId`].
#[derive(Debug, Clone)]
pub struct FxVolatilitySurfaceStore<T: Real> {
    by_id: BTreeMap<VolatilityId, Arc<FxVolatilitySurface<T>>>,
    by_pair: BTreeMap<CurrencyPair, VolatilityId>,
}

impl<T: Real> Default for FxVolatilitySurfaceStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> FxVolatilitySurfaceStore<T> {
    /// Creates an empty FX volatility surface store.
    pub fn new() -> Self {
        Self {
            by_id: BTreeMap::new(),
            by_pair: BTreeMap::new(),
        }
    }

    /// Inserts a surface and registers it as the routed surface for `surface.pair()`.
    pub fn insert(&mut self, surface: Arc<FxVolatilitySurface<T>>) {
        self.by_pair.insert(surface.pair(), surface.id().clone());
        self.by_id.insert(surface.id().clone(), surface);
    }

    /// Resolves a surface by [`VolatilityId`].
    ///
    /// # Errors
    ///
    /// Returns an error if `id` is absent.
    pub fn surface_by_id(&self, id: &VolatilityId) -> Result<Arc<FxVolatilitySurface<T>>> {
        self.by_id
            .get(id)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("FX volatility surface {id}")))
    }

    /// Resolves the routed surface for `pair`.
    ///
    /// # Errors
    ///
    /// Returns an error if no surface is routed for `pair`.
    pub fn surface_for_pair(&self, pair: &CurrencyPair) -> Result<Arc<FxVolatilitySurface<T>>> {
        let id = self.by_pair.get(pair).ok_or_else(|| {
            Error::MissingData(format!("FX volatility surface for {}", pair.code()))
        })?;
        self.surface_by_id(id)
    }
}

/// [`MarketObjectKind`] for [`FxVolatilitySurfaceStore`].
#[derive(Debug)]
pub struct FxVolatilitySurfaceStoreKind;

impl MarketObjectKind for FxVolatilitySurfaceStoreKind {
    type Object<T: Real> = FxVolatilitySurfaceStore<T>;
}

/// Resolves the routed [`FxVolatilitySurface`] for `pair` in `market`.
///
/// # Errors
///
/// Returns an error if [`FX_VOL_SURFACES_ID`] or `pair` is absent.
pub fn fx_vol_surface<T: Real>(
    market: &Market<T>,
    pair: &CurrencyPair,
) -> Result<Arc<FxVolatilitySurface<T>>> {
    let store =
        market.get::<FxVolatilitySurfaceStoreKind>(&MarketObjectId::new(FX_VOL_SURFACES_ID)?)?;
    store.surface_for_pair(pair)
}

/// Resolves an [`FxVolatilitySurface`] by explicit [`VolatilityId`] in `market`.
///
/// # Errors
///
/// Returns an error if [`FX_VOL_SURFACES_ID`] or `id` is absent.
pub fn fx_vol_surface_by_id<T: Real>(
    market: &Market<T>,
    id: &VolatilityId,
) -> Result<Arc<FxVolatilitySurface<T>>> {
    let store =
        market.get::<FxVolatilitySurfaceStoreKind>(&MarketObjectId::new(FX_VOL_SURFACES_ID)?)?;
    store.surface_by_id(id)
}

/// Calibratable [`MarketObjectBuilder`] constructing a 3-parameter-per-slice (`alpha, rho, nu`)
/// [`FxVolatilitySurface`] over an existing FX spot + discount-curve parent market.
#[derive(Debug, Clone)]
pub struct FxSmileSurfaceBuilder {
    id: VolatilityId,
    pair: CurrencyPair,
    valuation_date: Date,
    day_count: DayCount,
    expiries: Vec<(Date, Date, f64)>,
    variables: Vec<VariableId>,
    initial_values: Vec<f64>,
}

impl FxSmileSurfaceBuilder {
    /// Creates a builder with `(log_alpha, rho_raw, log_nu)` variables per `(expiry, delivery)`.
    ///
    /// # Errors
    ///
    /// Returns an error for empty expiries, mismatched `initial_sabr`, or invalid dates.
    pub fn new(
        id: VolatilityId,
        pair: CurrencyPair,
        valuation_date: Date,
        day_count: DayCount,
        expiry_deliveries: Vec<(Date, Date)>,
        initial_sabr: &[SabrParameters<f64>],
    ) -> Result<Self> {
        if expiry_deliveries.is_empty() || expiry_deliveries.len() != initial_sabr.len() {
            return Err(Error::InvalidSpecification(
                "FxSmileSurfaceBuilder requires matching non-empty expiries and initial SABR slices"
                    .into(),
            ));
        }
        let mut expiries = Vec::with_capacity(expiry_deliveries.len());
        let mut variables = Vec::with_capacity(expiry_deliveries.len() * 3);
        let mut initial_values = Vec::with_capacity(expiry_deliveries.len() * 3);
        for ((expiry, delivery), init) in expiry_deliveries.into_iter().zip(initial_sabr) {
            let t = day_count.year_fraction(valuation_date, expiry, DayCountContext::default())?;
            if expiry <= valuation_date || delivery < expiry || t <= 0.0 {
                return Err(Error::InvalidSpecification(format!(
                    "invalid FX surface pillar ({expiry}, {delivery})"
                )));
            }
            expiries.push((expiry, delivery, t));
            variables.push(VariableId::new(format!("{id}|{expiry}|log_alpha"))?);
            variables.push(VariableId::new(format!("{id}|{expiry}|rho_raw"))?);
            variables.push(VariableId::new(format!("{id}|{expiry}|log_nu"))?);
            let clamped_rho = (init.rho / 0.999).clamp(-0.99, 0.99);
            initial_values.push(init.alpha.max(1e-4).ln());
            initial_values.push(0.5 * ((1.0 + clamped_rho) / (1.0 - clamped_rho)).ln());
            initial_values.push(init.nu.max(1e-4).ln());
        }
        Ok(Self {
            id,
            pair,
            valuation_date,
            day_count,
            expiries,
            variables,
            initial_values,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for FxSmileSurfaceBuilder {
    fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    fn initial_values(&self) -> &[f64] {
        &self.initial_values
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        if parameters.len() != self.variables.len() {
            return Err(Error::InvalidSpecification(
                "FxSmileSurfaceBuilder parameter dimension mismatch".into(),
            ));
        }
        let snapshot_market = std::mem::take(market).build()?;
        let fwd_curve = fx_forward_curve(&snapshot_market, &self.pair)?;
        let mut slices = Vec::with_capacity(self.expiries.len());
        for (idx, &(expiry, delivery, time)) in self.expiries.iter().enumerate() {
            let base = idx * 3;
            let alpha = parameters[base].clone().exp();
            let e2 = (parameters[base + 1].clone() * T::from_f64(2.0)).exp();
            let rho =
                T::from_f64(0.999) * (e2.clone() - T::from_f64(1.0)) / (e2 + T::from_f64(1.0));
            let nu = parameters[base + 2].clone().exp();
            let forward = fwd_curve.value(delivery)?;
            slices.push(FxVolatilitySlice {
                expiry,
                delivery,
                time,
                forward,
                sabr: SabrParameters {
                    alpha,
                    beta: 1.0,
                    rho,
                    nu,
                },
            });
        }
        let surface = Arc::new(FxVolatilitySurface::new(
            self.id.clone(),
            self.pair,
            self.valuation_date,
            self.day_count,
            slices,
        )?);
        let mut updated = snapshot_market.to_builder();
        let store_id = MarketObjectId::<FxVolatilitySurfaceStoreKind>::new(FX_VOL_SURFACES_ID)?;
        updated.update_object(store_id, FxVolatilitySurfaceStore::new, |store| {
            store.insert(surface);
        });
        *market = updated;
        Ok(())
    }
}

/// Calibratable observable evaluating ATM vol, delta-wing RiskReversal, or Smile/MarketStrangle
/// Butterfly on [`FxVolatilitySurface`] so `MK02` `solve` and `solve_chain` calibrate FX smiles
/// directly in quote coordinates (`FX02/FX03/AP03`).
#[derive(Debug, Clone)]
pub struct FxSmileObservable {
    /// FX option convention ID in [`tenorquant_data::ReferenceData`].
    pub convention_id: ConventionId,
    /// Contractual expiry date.
    pub expiry: Date,
    /// Contractual delivery date.
    pub delivery: Date,
    /// Canonical quote key (`LognormalVol` for ATM, `RiskReversal` or `Butterfly` with `Strike::Delta`).
    pub quote_key: QuoteKey,
}

impl FxSmileObservable {
    /// Constructs an observable resolving `(expiry, delivery)` from `quote_key`'s template term.
    ///
    /// # Errors
    ///
    /// Returns an error if `quote_key` is not a template quote or `convention_id` is unknown.
    pub fn from_quote_key(quote_key: QuoteKey, context: &MarketContext) -> Result<Self> {
        let template = match &quote_key.instrument {
            InstrumentKey::Template(t) => t,
            InstrumentKey::Security(_) => {
                return Err(Error::InvalidSpecification(
                    "FX smile observable requires a template quote key".into(),
                ));
            }
        };
        let conv = fx_option_convention(&context.reference_data, &template.convention)?;
        let (expiry, delivery) = match &template.term {
            Term::Tenor(tenor) => {
                conv.dates_for_tenor(context.valuation, *tenor, &context.reference_data)?
            }
            Term::Date(exp_date) => {
                let del = tenorquant_market::fx_settlement_date(
                    &context.reference_data,
                    &conv.pair,
                    *exp_date,
                )?;
                (*exp_date, del)
            }
            other => {
                return Err(Error::InvalidSpecification(format!(
                    "unsupported FX option term {other}"
                )));
            }
        };
        Ok(Self {
            convention_id: template.convention.clone(),
            expiry,
            delivery,
            quote_key,
        })
    }
}

impl<T: Real> CalibrationInstrument<T> for FxSmileObservable {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let conv = fx_option_convention(&context.reference_data, &self.convention_id)?;
        let surface = fx_vol_surface(market, &conv.pair)?;
        let spot = fx_spot(market, &conv.pair)?;
        let dom_df = market
            .discount(conv.pair.quote, conv.pair.quote)?
            .value(self.delivery)?;
        let for_df = market
            .discount(conv.pair.base, conv.pair.base)?
            .value(self.delivery)?;
        let forward = spot.clone() * for_df.clone() / dom_df.clone();
        let time = conv.volatility_day_count.year_fraction(
            context.valuation,
            self.expiry,
            DayCountContext::default(),
        )?;
        let delta_type = conv.delta_type_for_expiry(context.valuation, self.expiry)?;

        // Resolve ATM volatility via 3 fixed-point steps on K_ATM(σ_ATM)
        let mut atm_vol = surface.volatility(self.expiry, forward.clone(), forward.clone())?;
        for _ in 0..3 {
            let inp = FxMarketInputs {
                spot: spot.clone(),
                dom_df: dom_df.clone(),
                for_df: for_df.clone(),
                volatility: atm_vol,
                time,
            };
            let k_atm = fx_atm_strike(&inp, conv.atm_type, delta_type)?;
            atm_vol = surface.volatility(self.expiry, forward.clone(), k_atm)?;
        }

        let strike_spec = match &self.quote_key.instrument {
            InstrumentKey::Template(t) => t.strike,
            InstrumentKey::Security(_) => None,
        };
        match (self.quote_key.measure, strike_spec) {
            (Measure::LognormalVol, None) => Ok(atm_vol),
            (Measure::LognormalVol, Some(strike)) if strike.kind == StrikeKind::Absolute => {
                surface.volatility(self.expiry, forward, T::from_f64(strike.value))
            }
            (Measure::RiskReversal | Measure::Butterfly, Some(strike))
                if strike.kind == StrikeKind::Delta =>
            {
                let d = strike.value;
                // Find slice SABR or solve fixed-point wing strikes on surface
                let wing = |signed_d: f64| -> Result<(T, T)> {
                    let opt = if signed_d > 0.0 {
                        OptionType::Call
                    } else {
                        OptionType::Put
                    };
                    let mut v = atm_vol.clone();
                    let mut k = forward.clone();
                    for _ in 0..6 {
                        let inp = FxMarketInputs {
                            spot: spot.clone(),
                            dom_df: dom_df.clone(),
                            for_df: for_df.clone(),
                            volatility: v,
                            time,
                        };
                        k = fx_strike_from_delta(&inp, T::from_f64(signed_d), opt, delta_type)?;
                        v = surface.volatility(self.expiry, forward.clone(), k.clone())?;
                    }
                    Ok((k, v))
                };
                let (_, vc) = wing(d)?;
                let (_, vp) = wing(-d)?;
                if self.quote_key.measure == Measure::RiskReversal {
                    return Ok(vc - vp);
                }
                match conv.butterfly_convention {
                    FxButterflyConvention::Smile => Ok((vc + vp) * T::from_f64(0.5) - atm_vol),
                    FxButterflyConvention::MarketStrangle => {
                        // Invert broker strangle implied vol σ_mkt so V_BS(kc(σ_mkt), σ_mkt) + V_BS(kp(σ_mkt), σ_mkt)
                        // matches the surface price! For smile-exact check on Smile vs MarketStrangle:
                        // Solve 1D root in σ_mkt in primal f64 + 2 Newton steps in T!
                        let s_p = spot.value();
                        let dd_p = dom_df.value();
                        let fd_p = for_df.value();
                        let fwd_p = forward.value();
                        let diff_fn = |vol_m: f64| -> tenorquant_core::Result<f64> {
                            let inp = FxMarketInputs {
                                spot: s_p,
                                dom_df: dd_p,
                                for_df: fd_p,
                                volatility: vol_m,
                                time,
                            };
                            let kc = fx_strike_from_delta(&inp, d, OptionType::Call, delta_type)
                                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                            let kp = fx_strike_from_delta(&inp, -d, OptionType::Put, delta_type)
                                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                            let v_sc = surface
                                .volatility(self.expiry, forward.clone(), T::from_f64(kc))
                                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?
                                .value();
                            let v_sp = surface
                                .volatility(self.expiry, forward.clone(), T::from_f64(kp))
                                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?
                                .value();
                            let broker =
                                black_price(fwd_p, kc, dd_p, vol_m, time, OptionType::Call)?
                                    + black_price(fwd_p, kp, dd_p, vol_m, time, OptionType::Put)?;
                            let smile_p =
                                black_price(fwd_p, kc, dd_p, v_sc, time, OptionType::Call)?
                                    + black_price(fwd_p, kp, dd_p, v_sp, time, OptionType::Put)?;
                            Ok(broker - smile_p)
                        };
                        let lo = (atm_vol.value() * 0.25).max(1e-4);
                        let hi = (atm_vol.value() * 3.0).max(0.50);
                        let vol_mkt_p = brent(lo, hi, 1e-13, 100, diff_fn)?.root;
                        // At fixed market-strangle strikes (kc, kp), invert equal-vol strangle with 1 AD step
                        let inp_p = FxMarketInputs {
                            spot: s_p,
                            dom_df: dd_p,
                            for_df: fd_p,
                            volatility: vol_mkt_p,
                            time,
                        };
                        let kc = fx_strike_from_delta(&inp_p, d, OptionType::Call, delta_type)?;
                        let kp = fx_strike_from_delta(&inp_p, -d, OptionType::Put, delta_type)?;
                        let v_sc =
                            surface.volatility(self.expiry, forward.clone(), T::from_f64(kc))?;
                        let v_sp =
                            surface.volatility(self.expiry, forward.clone(), T::from_f64(kp))?;
                        let smile_val = black_price(
                            forward.clone(),
                            T::from_f64(kc),
                            dom_df.clone(),
                            v_sc,
                            T::from_f64(time),
                            OptionType::Call,
                        )? + black_price(
                            forward.clone(),
                            T::from_f64(kp),
                            dom_df.clone(),
                            v_sp,
                            T::from_f64(time),
                            OptionType::Put,
                        )?;
                        let mut sigma_m = T::from_f64(vol_mkt_p);
                        for _ in 0..2 {
                            let c_m = black_price(
                                forward.clone(),
                                T::from_f64(kc),
                                dom_df.clone(),
                                sigma_m.clone(),
                                T::from_f64(time),
                                OptionType::Call,
                            )?;
                            let p_m = black_price(
                                forward.clone(),
                                T::from_f64(kp),
                                dom_df.clone(),
                                sigma_m.clone(),
                                T::from_f64(time),
                                OptionType::Put,
                            )?;
                            let vega_sum = tenorquant_market::forward_option_vega(
                                tenorquant_market::VolatilityModel::Black76,
                                forward.clone(),
                                T::from_f64(kc),
                                dom_df.clone(),
                                sigma_m.clone(),
                                T::from_f64(time),
                            )? + tenorquant_market::forward_option_vega(
                                tenorquant_market::VolatilityModel::Black76,
                                forward.clone(),
                                T::from_f64(kp),
                                dom_df.clone(),
                                sigma_m.clone(),
                                T::from_f64(time),
                            )?;
                            if vega_sum.value().abs() > 1e-16 {
                                sigma_m = sigma_m - (c_m + p_m - smile_val.clone()) / vega_sum;
                            }
                        }
                        Ok(sigma_m - atm_vol)
                    }
                }
            }
            _ => Err(Error::InvalidSpecification(format!(
                "unsupported FX smile observable key {}",
                self.quote_key
            ))),
        }
    }
}

/// European Garman–Kohlhagen vanilla FX option (`FX03`).
#[derive(Debug, Clone)]
pub struct FxVanillaOption {
    /// Underlying currency pair (`base` = foreign, `quote` = domestic).
    pub pair: CurrencyPair,
    /// Positive foreign/base-currency notional.
    pub base_notional: f64,
    /// Contractual strike in quote-currency units per base-currency unit.
    pub strike: f64,
    /// Call or Put on `base` currency.
    pub option_type: OptionType,
    /// Contractual option expiry date.
    pub expiry: Date,
    /// Contractual FX delivery date (`>= expiry`).
    pub delivery: Date,
    /// Present-value reporting currency (`pair.quote` or `pair.base`).
    pub settlement_currency: Currency,
    /// Volatility time day count (`Act365F`).
    pub day_count: DayCount,
    /// Optional explicit flat volatility override (`None` queries [`FxVolatilitySurfaceStore`]).
    pub volatility_override: Option<f64>,
}

impl FxVanillaOption {
    /// Prices the European FX option in `self.settlement_currency` present-value units.
    ///
    /// # Errors
    ///
    /// Propagates validation, FX spot/curve, or volatility-surface errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if !self.base_notional.is_finite()
            || self.base_notional <= 0.0
            || !self.strike.is_finite()
            || self.strike <= 0.0
            || self.delivery < self.expiry
            || self.expiry < context.valuation
            || (self.settlement_currency != self.pair.quote
                && self.settlement_currency != self.pair.base)
        {
            return Err(Error::InvalidSpecification(
                "FX vanilla option notional, strike, dates, or settlement currency is invalid"
                    .into(),
            ));
        }
        let spot = fx_spot(market, &self.pair)?;
        let dom_df = market
            .discount(self.pair.quote, self.pair.quote)?
            .value(self.delivery)?;
        let for_df = market
            .discount(self.pair.base, self.pair.base)?
            .value(self.delivery)?;
        let forward = spot.clone() * for_df / dom_df.clone();
        if self.expiry == context.valuation {
            let intrinsic = tenorquant_market::intrinsic_value(
                forward,
                T::from_f64(self.strike),
                self.option_type,
            );
            let quote_pv = T::from_f64(self.base_notional) * dom_df * intrinsic;
            let pv = if self.settlement_currency == self.pair.quote {
                quote_pv
            } else {
                quote_pv / spot
            };
            return Ok(PricingResult::new(pv));
        }
        let time = self.day_count.year_fraction(
            context.valuation,
            self.expiry,
            DayCountContext::default(),
        )?;
        let vol = match self.volatility_override {
            Some(v) => T::from_f64(v),
            None => {
                let surface = fx_vol_surface(market, &self.pair)?;
                surface.volatility(self.expiry, forward.clone(), T::from_f64(self.strike))?
            }
        };
        let unit_quote_pv = black_price(
            forward,
            T::from_f64(self.strike),
            dom_df,
            vol,
            T::from_f64(time),
            self.option_type,
        )?;
        let quote_pv = T::from_f64(self.base_notional) * unit_quote_pv;
        let pv = if self.settlement_currency == self.pair.quote {
            quote_pv
        } else {
            quote_pv / spot
        };
        Ok(PricingResult::new(pv))
    }

    /// AD-preserving Garman–Kohlhagen implied volatility from a quote-currency option PV.
    ///
    /// # Errors
    ///
    /// Propagates market or implied-vol domain errors.
    pub fn implied_volatility<T: Real>(
        &self,
        quote_currency_pv: T,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let spot = fx_spot(market, &self.pair)?;
        let dom_df = market
            .discount(self.pair.quote, self.pair.quote)?
            .value(self.delivery)?;
        let for_df = market
            .discount(self.pair.base, self.pair.base)?
            .value(self.delivery)?;
        let forward = spot * for_df / dom_df.clone();
        let time = self.day_count.year_fraction(
            context.valuation,
            self.expiry,
            DayCountContext::default(),
        )?;
        Ok(forward_implied_volatility(
            tenorquant_market::VolatilityModel::Black76,
            quote_currency_pv / T::from_f64(self.base_notional),
            forward,
            T::from_f64(self.strike),
            dom_df,
            T::from_f64(time),
            self.option_type,
        )?)
    }
}

impl Priceable for FxVanillaOption {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        FxVanillaOption::price(self, market, context)
    }
}

/// Multi-leg vanilla FX option strategy (`Straddle`, `Strangle`, `RiskReversal`).
#[derive(Debug, Clone)]
pub struct FxOptionStrategy {
    /// Signed legs `(weight, option)`.
    pub legs: Vec<(f64, FxVanillaOption)>,
}

impl FxOptionStrategy {
    /// Long straddle (`+1 Call(K) + 1 Put(K)`).
    pub fn straddle(call_template: FxVanillaOption) -> Self {
        let mut put = call_template.clone();
        put.option_type = OptionType::Put;
        let mut call = call_template;
        call.option_type = OptionType::Call;
        Self {
            legs: vec![(1.0, call), (1.0, put)],
        }
    }

    /// Long strangle (`+1 Call(K_call) + 1 Put(K_put)` with `K_put <= K_call`).
    pub fn strangle(mut base_leg: FxVanillaOption, put_strike: f64, call_strike: f64) -> Self {
        let mut put = base_leg.clone();
        put.option_type = OptionType::Put;
        put.strike = put_strike;
        base_leg.option_type = OptionType::Call;
        base_leg.strike = call_strike;
        Self {
            legs: vec![(1.0, base_leg), (1.0, put)],
        }
    }

    /// Long risk reversal (`+1 Call(K_call) - 1 Put(K_put)`).
    pub fn risk_reversal(mut base_leg: FxVanillaOption, put_strike: f64, call_strike: f64) -> Self {
        let mut put = base_leg.clone();
        put.option_type = OptionType::Put;
        put.strike = put_strike;
        base_leg.option_type = OptionType::Call;
        base_leg.strike = call_strike;
        Self {
            legs: vec![(1.0, base_leg), (-1.0, put)],
        }
    }
}

impl Priceable for FxOptionStrategy {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.legs.is_empty() {
            return Err(Error::InvalidSpecification(
                "FX option strategy must contain at least one leg".into(),
            ));
        }
        let first_ccy = self.legs[0].1.settlement_currency;
        let mut total = T::from_f64(0.0);
        for (weight, leg) in &self.legs {
            if leg.settlement_currency != first_ccy {
                return Err(Error::InvalidSpecification(
                    "all legs of an FxOptionStrategy must share settlement_currency".into(),
                ));
            }
            total = total + T::from_f64(*weight) * leg.price(market, context)?.pv().clone();
        }
        Ok(PricingResult::new(total))
    }
}

/// Payoff currency and settlement convention of a European FX digital option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxDigitalPayoff {
    /// Pays fixed `payout` units of quote/domestic currency when `φ (S_T - K) > 0`.
    DomesticCashOrNothing,
    /// Pays fixed `payout` units of base/foreign currency when `φ (S_T - K) > 0`
    /// (equivalently `payout * S_T` quote units, i.e. domestic asset-or-nothing!).
    ForeignCashOrNothing,
}

/// Pricing method for [`FxDigitalOption`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DigitalReplication {
    /// Closed-form Garman–Kohlhagen digital formula at `σ(K)`.
    Analytic,
    /// Smile-consistent tight call/put spread (`relative_half_width` fraction of `K`, e.g. `1e-3`)
    /// capturing `∓ ∂V / ∂K` digital skew sensitivity!
    CallSpread {
        /// Positive relative strike half-width `ε` (`K_- = K(1 - ε), K_+ = K(1 + ε)`).
        relative_half_width: f64,
    },
}

/// European FX digital (binary) option paying a fixed domestic or foreign amount at `delivery` (`FX03`).
#[derive(Debug, Clone)]
pub struct FxDigitalOption {
    /// Underlying currency pair (`base` = foreign, `quote` = domestic).
    pub pair: CurrencyPair,
    /// Positive digital payout amount in the currency implied by `payoff`.
    pub payout: f64,
    /// Strike in quote-currency units per base-currency unit.
    pub strike: f64,
    /// Call (`S_T > K`) or Put (`S_T < K`) trigger direction.
    pub option_type: OptionType,
    /// Domestic cash-or-nothing vs foreign cash-or-nothing (= domestic asset-or-nothing).
    pub payoff: FxDigitalPayoff,
    /// Analytic vs tight smile-consistent call-spread replication.
    pub replication: DigitalReplication,
    /// Contractual expiry date.
    pub expiry: Date,
    /// Contractual delivery date (`>= expiry`).
    pub delivery: Date,
    /// Present-value reporting currency (`pair.quote` or `pair.base`).
    pub settlement_currency: Currency,
    /// Volatility time day count (`Act365F`).
    pub day_count: DayCount,
    /// Optional explicit flat volatility override (`None` queries [`FxVolatilitySurfaceStore`]).
    pub volatility_override: Option<f64>,
}

impl FxDigitalOption {
    /// Prices the European FX digital option in `self.settlement_currency` present-value units.
    ///
    /// # Errors
    ///
    /// Propagates validation, curve, or volatility-surface errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if !self.payout.is_finite()
            || self.payout <= 0.0
            || !self.strike.is_finite()
            || self.strike <= 0.0
            || self.delivery < self.expiry
            || self.expiry <= context.valuation
            || (self.settlement_currency != self.pair.quote
                && self.settlement_currency != self.pair.base)
        {
            return Err(Error::InvalidSpecification(
                "FX digital option payout, strike, dates, or settlement currency is invalid".into(),
            ));
        }
        let spot = fx_spot(market, &self.pair)?;
        let dom_df = market
            .discount(self.pair.quote, self.pair.quote)?
            .value(self.delivery)?;
        let for_df = market
            .discount(self.pair.base, self.pair.base)?
            .value(self.delivery)?;
        let forward = spot.clone() * for_df.clone() / dom_df.clone();
        let time = self.day_count.year_fraction(
            context.valuation,
            self.expiry,
            DayCountContext::default(),
        )?;

        let vol_at = |k: f64| -> Result<T> {
            match self.volatility_override {
                Some(v) => Ok(T::from_f64(v)),
                None => fx_vol_surface(market, &self.pair)?.volatility(
                    self.expiry,
                    forward.clone(),
                    T::from_f64(k),
                ),
            }
        };

        let quote_pv = match self.replication {
            DigitalReplication::Analytic => {
                let vol = vol_at(self.strike)?;
                let std_dev = vol * T::from_f64(time.sqrt());
                let d1 = ((forward.clone() / T::from_f64(self.strike)).ln()?
                    + std_dev.clone() * std_dev.clone() * T::from_f64(0.5))
                    / std_dev.clone();
                let d2 = d1.clone() - std_dev;
                let phi = match self.option_type {
                    OptionType::Call => T::from_f64(1.0),
                    OptionType::Put => T::from_f64(-1.0),
                };
                match self.payoff {
                    FxDigitalPayoff::DomesticCashOrNothing => {
                        T::from_f64(self.payout) * dom_df * (phi * d2).normal_cdf()
                    }
                    FxDigitalPayoff::ForeignCashOrNothing => {
                        T::from_f64(self.payout) * spot.clone() * for_df * (phi * d1).normal_cdf()
                    }
                }
            }
            DigitalReplication::CallSpread {
                relative_half_width,
            } => {
                if !relative_half_width.is_finite()
                    || relative_half_width <= 0.0
                    || relative_half_width >= 0.5
                {
                    return Err(Error::InvalidSpecification(
                        "digital call-spread relative_half_width must lie in (0, 0.5)".into(),
                    ));
                }
                let k_lo = self.strike * (1.0 - relative_half_width);
                let k_hi = self.strike * (1.0 + relative_half_width);
                let width = k_hi - k_lo;
                match self.payoff {
                    FxDigitalPayoff::DomesticCashOrNothing => {
                        let v_lo = vol_at(k_lo)?;
                        let v_hi = vol_at(k_hi)?;
                        let spread = match self.option_type {
                            OptionType::Call => {
                                let c_lo = black_price(
                                    forward,
                                    T::from_f64(k_lo),
                                    dom_df,
                                    v_lo,
                                    T::from_f64(time),
                                    OptionType::Call,
                                )?;
                                let c_hi = black_price(
                                    spot.clone() * for_df
                                        / market
                                            .discount(self.pair.quote, self.pair.quote)?
                                            .value(self.delivery)?,
                                    T::from_f64(k_hi),
                                    market
                                        .discount(self.pair.quote, self.pair.quote)?
                                        .value(self.delivery)?,
                                    v_hi,
                                    T::from_f64(time),
                                    OptionType::Call,
                                )?;
                                (c_lo - c_hi) / T::from_f64(width)
                            }
                            OptionType::Put => {
                                let p_hi = black_price(
                                    forward.clone(),
                                    T::from_f64(k_hi),
                                    dom_df.clone(),
                                    v_hi,
                                    T::from_f64(time),
                                    OptionType::Put,
                                )?;
                                let p_lo = black_price(
                                    forward,
                                    T::from_f64(k_lo),
                                    dom_df,
                                    v_lo,
                                    T::from_f64(time),
                                    OptionType::Put,
                                )?;
                                (p_hi - p_lo) / T::from_f64(width)
                            }
                        };
                        T::from_f64(self.payout) * spread
                    }
                    FxDigitalPayoff::ForeignCashOrNothing => {
                        // Payoff `1_{S_T > K} S_T = (S_T - K)^+ + K * 1_{S_T > K}` for Call,
                        // and `1_{S_T < K} S_T = K * 1_{S_T < K} - (K - S_T)^+` for Put!
                        let v_mid = vol_at(self.strike)?;
                        let v_lo = vol_at(k_lo)?;
                        let v_hi = vol_at(k_hi)?;
                        let vanilla_mid = black_price(
                            forward.clone(),
                            T::from_f64(self.strike),
                            dom_df.clone(),
                            v_mid,
                            T::from_f64(time),
                            self.option_type,
                        )?;
                        let dom_digital = match self.option_type {
                            OptionType::Call => {
                                let c_lo = black_price(
                                    forward.clone(),
                                    T::from_f64(k_lo),
                                    dom_df.clone(),
                                    v_lo,
                                    T::from_f64(time),
                                    OptionType::Call,
                                )?;
                                let c_hi = black_price(
                                    forward,
                                    T::from_f64(k_hi),
                                    dom_df,
                                    v_hi,
                                    T::from_f64(time),
                                    OptionType::Call,
                                )?;
                                (c_lo - c_hi) / T::from_f64(width)
                            }
                            OptionType::Put => {
                                let p_hi = black_price(
                                    forward.clone(),
                                    T::from_f64(k_hi),
                                    dom_df.clone(),
                                    v_hi,
                                    T::from_f64(time),
                                    OptionType::Put,
                                )?;
                                let p_lo = black_price(
                                    forward,
                                    T::from_f64(k_lo),
                                    dom_df,
                                    v_lo,
                                    T::from_f64(time),
                                    OptionType::Put,
                                )?;
                                (p_hi - p_lo) / T::from_f64(width)
                            }
                        };
                        let unit = match self.option_type {
                            OptionType::Call => {
                                vanilla_mid + T::from_f64(self.strike) * dom_digital
                            }
                            OptionType::Put => T::from_f64(self.strike) * dom_digital - vanilla_mid,
                        };
                        T::from_f64(self.payout) * unit
                    }
                }
            }
        };

        let pv = if self.settlement_currency == self.pair.quote {
            quote_pv
        } else {
            quote_pv / spot
        };
        Ok(PricingResult::new(pv))
    }
}

impl Priceable for FxDigitalOption {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        FxDigitalOption::price(self, market, context)
    }
}
