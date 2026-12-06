//! Fang & Oosterlee (2008) `CosEngine` and Carr & Madan (1999) `CarrMadanEngine` Fourier-inversion
//! option pricers in generic `T: Real` (`PR03`).

use std::f64::consts::PI;

use tenorquant_core::Real;
use tenorquant_market::{Error, OptionType, Result};

use crate::{EngineKind, Model};

/// Fang & Oosterlee (2008) Fourier-cosine (`COS`) European option pricing engine (`PR03`).
///
/// Achieves exponential convergence in `expansion_terms` for smooth densities (Black–Scholes,
/// Heston, Merton jump-diffusion) while propagating exact `Dual`, `Dual2`, and `Adjoint` sensitivities!
#[derive(Debug, Clone, Copy)]
pub struct CosEngine {
    /// Number of cosine series terms `N >= 8` (default `128`).
    pub expansion_terms: usize,
    /// Cumulant truncation range multiple `L` (default `10.0`).
    pub truncation_std_devs: f64,
}

impl Default for CosEngine {
    fn default() -> Self {
        Self {
            expansion_terms: 128,
            truncation_std_devs: 10.0,
        }
    }
}

impl CosEngine {
    /// Prices a unit-notional European call or put at `(maturity, strike)` on `model`.
    ///
    /// Uses `x = ln(S_0 / K)` shift: let $Y_T = \ln(S_T / S_0) \in [a, b]$ and $k^* = \ln(K / S_0)$:
    /// Call payoff is $K (e^{Y_T - k^*} - 1)^+$ on $[k^*, b]$ and Put payoff is $K (1 - e^{Y_T - k^*})^+$ on $[a, k^*]$.
    /// Wait: keeping `k_star = ln(K / S_0)` in `T: Real` ensures exact strike AND spot AD sensitivities!
    ///
    /// # Errors
    ///
    /// Returns an error if `model` does not support `EngineKind::FourierCos` or `strike <= 0`.
    pub fn price_european<T: Real>(
        &self,
        model: &dyn Model<T>,
        maturity: f64,
        strike: T,
        option_type: OptionType,
    ) -> Result<T> {
        if !model.supports(EngineKind::FourierCos) {
            return Err(Error::InvalidSpecification(format!(
                "model {} does not support CosEngine",
                model.id()
            )));
        }
        if strike.value() <= 0.0 || !strike.value().is_finite() || maturity <= 0.0 {
            return Err(Error::InvalidSpecification(
                "CosEngine requires positive finite strike and maturity".into(),
            ));
        }

        let s0 = model.spot_0()?;
        let df = model.discount_factor_0(maturity)?;
        let (a_raw, b_raw) = model.cumulant_bounds(maturity, self.truncation_std_devs)?;
        // Shift `[a, b]` around `ln(K / S_0)` primal so deep OTM strikes remain inside `[a, b]`
        let k_star = (strike.clone() / s0).ln()?;
        let center_shift = k_star.value().clamp(-2.0, 2.0);
        let a = (a_raw + center_shift.min(0.0)).min(k_star.value() - 1e-4);
        let b = (b_raw + center_shift.max(0.0)).max(k_star.value() + 1e-4);
        let width = b - a;
        let a_t = T::from_f64(a);
        let b_t = T::from_f64(b);
        let width_t = T::from_f64(width);

        let mut series_sum = T::from_f64(0.0);
        for k in 0..self.expansion_terms {
            let u = (k as f64) * PI / width;
            let (phi_re, phi_im) = model.characteristic_function(maturity, u, 0.0)?;
            // `Re(phi(u) * exp(-i * u * a)) = phi_re * cos(u*a) + phi_im * sin(u*a)`
            let (sin_ua, cos_ua) = (u * a).sin_cos();
            let fk = phi_re * T::from_f64(cos_ua) + phi_im * T::from_f64(sin_ua);

            // Payoff cosine coefficient `V_k` on `[a, b]` with `y_strike = k_star` (`T: Real`!):
            // For Call on `[c, d] = [k_star, b]`:
            //   `V_k = (2 / (b - a)) * K * (exp(-k_star) * chi_k(k_star, b) - psi_k(k_star, b))`
            // For Put on `[c, d] = [a, k_star]`:
            //   `V_k = (2 / (b - a)) * K * (-exp(-k_star) * chi_k(a, k_star) + psi_k(a, k_star))`
            let vk = match option_type {
                OptionType::Call => {
                    let chi = cos_chi(k, &a_t, &width_t, &k_star, &b_t);
                    let psi = cos_psi(k, &a_t, &width_t, &k_star, &b_t);
                    (T::from_f64(2.0 / width)) * ((-k_star.clone()).exp() * chi - psi)
                }
                OptionType::Put => {
                    let chi = cos_chi(k, &a_t, &width_t, &a_t, &k_star);
                    let psi = cos_psi(k, &a_t, &width_t, &a_t, &k_star);
                    (T::from_f64(2.0 / width)) * (psi - (-k_star.clone()).exp() * chi)
                }
            };
            let weight = if k == 0 { 0.5 } else { 1.0 };
            series_sum = series_sum + fk * vk * T::from_f64(weight);
        }

        let price = df * strike * series_sum;
        Ok(price.max(T::from_f64(0.0)))
    }
}

fn cos_chi<T: Real>(k: usize, a: &T, width: &T, c: &T, d: &T) -> T {
    if k == 0 {
        return d.clone().exp() - c.clone().exp();
    }
    let omega = T::from_f64((k as f64) * PI) / width.clone();
    let arg_d = omega.clone() * (d.clone() - a.clone());
    let arg_c = omega.clone() * (c.clone() - a.clone());
    let num = d.clone().exp() * (arg_d.clone().cos() + omega.clone() * arg_d.sin())
        - c.clone().exp() * (arg_c.clone().cos() + omega.clone() * arg_c.sin());
    num / (T::from_f64(1.0) + omega.clone() * omega)
}

fn cos_psi<T: Real>(k: usize, a: &T, width: &T, c: &T, d: &T) -> T {
    if k == 0 {
        return d.clone() - c.clone();
    }
    let omega = T::from_f64((k as f64) * PI) / width.clone();
    let arg_d = omega.clone() * (d.clone() - a.clone());
    let arg_c = omega.clone() * (c.clone() - a.clone());
    (arg_d.sin() - arg_c.sin()) / omega
}

/// Carr & Madan (1999) damped Fourier-transform European option pricing engine (`PR03`).
///
/// Integrates the damped call transform
/// $$C(K) = \frac{e^{-\alpha k}}{\pi}\int_0^\infty \operatorname{Re}\!\left[e^{-i v k}\frac{P(0, T)\,\phi_T(v - i(\alpha + 1))}{\alpha^2 + \alpha - v^2 + i(2\alpha + 1)v}\right]\mathrm{d}v$$
/// where $k = \ln(K / S_0)$ and $S_0$-normalized call price is scaled by $S_0$, using composite
/// Simpson's rule in generic `T: Real`!
#[derive(Debug, Clone, Copy)]
pub struct CarrMadanEngine {
    /// Even number of Simpson quadrature points `N >= 32` (default `256`).
    pub grid_points: usize,
    /// Damping exponent $\alpha > 0$ (default `1.25`).
    pub damping_alpha: f64,
    /// Quadrature step $\eta > 0$ (default `0.15`).
    pub frequency_step: f64,
}

impl Default for CarrMadanEngine {
    fn default() -> Self {
        Self {
            grid_points: 256,
            damping_alpha: 1.25,
            frequency_step: 0.15,
        }
    }
}

impl CarrMadanEngine {
    /// Prices a unit-notional European call or put at `(maturity, strike)` on `model`.
    ///
    /// # Errors
    ///
    /// Returns an error if `model` does not support `EngineKind::FourierCarrMadan` or `strike <= 0`.
    pub fn price_european<T: Real>(
        &self,
        model: &dyn Model<T>,
        maturity: f64,
        strike: T,
        option_type: OptionType,
    ) -> Result<T> {
        if !model.supports(EngineKind::FourierCarrMadan) {
            return Err(Error::InvalidSpecification(format!(
                "model {} does not support CarrMadanEngine",
                model.id()
            )));
        }
        if strike.value() <= 0.0 || !strike.value().is_finite() || maturity <= 0.0 {
            return Err(Error::InvalidSpecification(
                "CarrMadanEngine requires positive finite strike and maturity".into(),
            ));
        }

        let s0 = model.spot_0()?;
        let df = model.discount_factor_0(maturity)?;
        let k_log = (strike.clone() / s0.clone()).ln()?;
        let alpha = self.damping_alpha;
        let eta = self.frequency_step;
        let n_even = if self.grid_points.is_multiple_of(2) {
            self.grid_points
        } else {
            self.grid_points + 1
        };

        let mut integral = T::from_f64(0.0);
        for j in 0..=n_even {
            let v = (j as f64) * eta;
            let simpson_w = if j == 0 || j == n_even {
                eta / 3.0
            } else if j % 2 == 1 {
                4.0 * eta / 3.0
            } else {
                2.0 * eta / 3.0
            };

            // Evaluate `phi_T(v - i*(alpha + 1))` => `u_re = v`, `u_im = -(alpha + 1)`
            let (phi_re, phi_im) = model.characteristic_function(maturity, v, -(alpha + 1.0))?;
            // Denominator `D = (alpha^2 + alpha - v^2) + i * (2*alpha + 1)*v = d_re + i * d_im`
            let d_re = alpha * alpha + alpha - v * v;
            let d_im = (2.0 * alpha + 1.0) * v;
            let d_norm2 = d_re * d_re + d_im * d_im;
            // `psi = phi / D`:
            //   `psi_re = (phi_re * d_re + phi_im * d_im) / d_norm2`
            //   `psi_im = (phi_im * d_re - phi_re * d_im) / d_norm2`
            let psi_re = (phi_re.clone() * T::from_f64(d_re) + phi_im.clone() * T::from_f64(d_im))
                / T::from_f64(d_norm2);
            let psi_im =
                (phi_im * T::from_f64(d_re) - phi_re * T::from_f64(d_im)) / T::from_f64(d_norm2);

            // `Re(exp(-i * v * k_log) * psi) = cos(v * k_log) * psi_re + sin(v * k_log) * psi_im`
            let vk = k_log.clone() * T::from_f64(v);
            let integrand = vk.clone().cos() * psi_re + vk.sin() * psi_im;
            integral = integral + integrand * T::from_f64(simpson_w);
        }

        let damp = (-k_log * T::from_f64(alpha)).exp() / T::from_f64(PI);
        let call_price = (df.clone() * s0 * damp * integral).max(T::from_f64(0.0));

        match option_type {
            OptionType::Call => Ok(call_price),
            OptionType::Put => {
                // Exact put-call parity using `E^Q[S_T] = S_0 * phi_T(-i)`:
                let (fwd_ratio_re, _) = model.characteristic_function(maturity, 0.0, -1.0)?;
                let pv_fwd = df.clone() * model.spot_0()? * fwd_ratio_re;
                Ok((call_price - (pv_fwd - df * strike)).max(T::from_f64(0.0)))
            }
        }
    }
}
