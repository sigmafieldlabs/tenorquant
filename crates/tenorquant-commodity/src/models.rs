//! Commodity stochastic forward-curve models (`CM05`): Schwartz–Smith (2000) short/long two-factor
//! model, Gabillon (1991) spot–convenience-yield model, and Clewlow–Strickland (1999) multi-factor
//! HJM forward-curve model implementing [`ForwardCurveModel`].

use serde::{Deserialize, Serialize};
use tenorquant_core::{LeastSquaresMethod, OptimiserOptions, Real, least_squares};
use tenorquant_market::{Error, OptionType, Result, black_price};
use tenorquant_pricing::{ForwardCurveModel, ModelId};

/// Parameters of the Schwartz–Smith (2000) short-term / equilibrium two-factor commodity model (`CM05`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SchwartzSmithParams<T: Real> {
    /// Initial short-term log-price deviation $\chi_0$.
    pub chi0: T,
    /// Initial equilibrium log-price level $\xi_0$.
    pub xi0: T,
    /// Mean-reversion speed $\kappa > 0$ of $\chi_t$.
    pub kappa: T,
    /// Short-term volatility $\sigma_\chi > 0$.
    pub sigma_chi: T,
    /// Equilibrium volatility $\sigma_\xi > 0$.
    pub sigma_xi: T,
    /// Instantaneous correlation $\rho \in (-1, 1)$ between $\chi_t$ and $\xi_t$.
    pub rho: T,
    /// Risk-premium / mean-reversion shift $\lambda_\chi$ under $\mathbb{Q}$.
    pub lambda_chi: T,
    /// Risk-neutral equilibrium drift $\mu_\xi^*$ under $\mathbb{Q}$.
    pub mu_xi_rn: T,
}

/// Schwartz–Smith (2000) two-factor commodity futures model (`CM05`).
#[derive(Debug, Clone)]
pub struct SchwartzSmithModel<T: Real> {
    id: ModelId,
    params: SchwartzSmithParams<T>,
}

impl<T: Real> SchwartzSmithModel<T> {
    /// Constructs a validated [`SchwartzSmithModel`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if $\kappa \le 0$, volatilities are non-positive, or
    /// $|\rho| \ge 1$.
    pub fn new(id: ModelId, params: SchwartzSmithParams<T>) -> Result<Self> {
        if params.kappa.value() <= 0.0
            || params.sigma_chi.value() <= 0.0
            || params.sigma_xi.value() <= 0.0
            || params.rho.value().abs() >= 1.0
            || !params.chi0.value().is_finite()
            || !params.xi0.value().is_finite()
        {
            return Err(Error::InvalidSpecification(
                "SchwartzSmithModel requires kappa > 0, positive volatilities, and |rho| < 1"
                    .into(),
            ));
        }
        Ok(Self { id, params })
    }

    /// Model parameters.
    pub fn params(&self) -> &SchwartzSmithParams<T> {
        &self.params
    }

    /// Prices a European option expiring at `option_expiry` on a futures contract maturing at
    /// `futures_maturity >= option_expiry` using exact integrated log-futures variance.
    ///
    /// # Errors
    ///
    /// Propagates horizon or Black-76 errors.
    pub fn price_futures_option(
        &self,
        option_type: OptionType,
        option_expiry: f64,
        futures_maturity: f64,
        strike: T,
        discount_factor: T,
    ) -> Result<T> {
        if option_expiry <= 0.0 || futures_maturity < option_expiry || strike.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "SchwartzSmithModel::price_futures_option invalid expiry, maturity, or strike"
                    .into(),
            ));
        }
        let init = self.initial_state();
        let f0 = self.forward_price(0.0, futures_maturity, &init)?;
        let int_var = self.integrated_log_variance(0.0, option_expiry, futures_maturity)?;
        let vol = (int_var / T::from_f64(option_expiry)).sqrt()?;
        Ok(black_price(
            f0,
            strike,
            discount_factor,
            vol,
            T::from_f64(option_expiry),
            option_type,
        )?)
    }
}

impl SchwartzSmithModel<f64> {
    /// Calibrates $(\kappa, \sigma_\chi, \sigma_\xi, \rho)$ to a term structure of `(maturity, atm_vol)`
    /// observations and $(\chi_0, \xi_0)$ to front/back futures `(t_front, f_front)` and `(t_back, f_back)`.
    ///
    /// # Errors
    ///
    /// Propagates nonlinear least-squares errors or invalid market observations.
    pub fn calibrate_to_curve_and_vols(
        id: ModelId,
        vol_pillars: &[(f64, f64)],
        front_pillar: (f64, f64),
        back_pillar: (f64, f64),
    ) -> Result<Self> {
        if vol_pillars.len() < 4
            || front_pillar.0 <= 0.0
            || back_pillar.0 <= front_pillar.0
            || front_pillar.1 <= 0.0
            || back_pillar.1 <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "SchwartzSmithModel calibration requires >= 4 vol pillars and ordered positive front/back futures"
                    .into(),
            ));
        }
        let init_u = [0.4_f64, -1.1, -1.8, 0.2];
        let vars = [
            tenorquant_core::VariableId::new("SS.U0")?,
            tenorquant_core::VariableId::new("SS.U1")?,
            tenorquant_core::VariableId::new("SS.U2")?,
            tenorquant_core::VariableId::new("SS.U3")?,
        ];
        let opts = OptimiserOptions::default();
        let sol = least_squares(
            LeastSquaresMethod::LevenbergMarquardt,
            &init_u,
            &vars,
            opts,
            |u_raw: &[f64]| {
                let u0 = tenorquant_core::Dual::variable(vars[0].clone(), u_raw[0]);
                let u1 = tenorquant_core::Dual::variable(vars[1].clone(), u_raw[1]);
                let u2 = tenorquant_core::Dual::variable(vars[2].clone(), u_raw[2]);
                let u3 = tenorquant_core::Dual::variable(vars[3].clone(), u_raw[3]);
                let kp = u0.exp();
                let sc = u1.exp();
                let sx = u2.exp();
                let e2 = (u3 * tenorquant_core::Dual::from_f64(2.0)).exp();
                let rho = ((e2.clone() - tenorquant_core::Dual::from_f64(1.0))
                    / (e2 + tenorquant_core::Dual::from_f64(1.0)))
                    * tenorquant_core::Dual::from_f64(0.995);
                let mut res = Vec::with_capacity(vol_pillars.len());
                for &(tm, target_vol) in vol_pillars {
                    let ek = (-kp.clone() * tenorquant_core::Dual::from_f64(tm)).exp();
                    let e2k = (-kp.clone() * tenorquant_core::Dual::from_f64(2.0 * tm)).exp();
                    let var = ((tenorquant_core::Dual::from_f64(1.0) - e2k)
                        / (kp.clone() * tenorquant_core::Dual::from_f64(2.0)))
                        * sc.clone()
                        * sc.clone()
                        + sx.clone() * sx.clone() * tenorquant_core::Dual::from_f64(tm)
                        + ((tenorquant_core::Dual::from_f64(1.0) - ek) / kp.clone())
                            * tenorquant_core::Dual::from_f64(2.0)
                            * rho.clone()
                            * sc.clone()
                            * sx.clone();
                    let model_vol = (var.max(tenorquant_core::Dual::from_f64(1e-10))
                        / tenorquant_core::Dual::from_f64(tm))
                    .sqrt()?;
                    res.push(model_vol - tenorquant_core::Dual::from_f64(target_vol));
                }
                Ok(res)
            },
        )?;
        let kp = sol.parameters[0].exp();
        let sc = sol.parameters[1].exp();
        let sx = sol.parameters[2].exp();
        let e2 = (2.0 * sol.parameters[3]).exp();
        let rho = 0.995 * (e2 - 1.0) / (e2 + 1.0);

        let var_at = |tm: f64| -> f64 {
            ((1.0 - (-2.0 * kp * tm).exp()) / (2.0 * kp)) * sc * sc
                + sx * sx * tm
                + 2.0 * ((1.0 - (-kp * tm).exp()) / kp) * rho * sc * sx
        };
        let (t1, f1) = front_pillar;
        let (t2, f2) = back_pillar;
        let y1 = f1.ln() - 0.5 * var_at(t1);
        let y2 = f2.ln() - 0.5 * var_at(t2);
        let a1 = (-kp * t1).exp();
        let a2 = (-kp * t2).exp();
        let chi0 = (y1 - y2) / (a1 - a2);
        let xi0 = y1 - a1 * chi0;
        Self::new(
            id,
            SchwartzSmithParams {
                chi0,
                xi0,
                kappa: kp,
                sigma_chi: sc,
                sigma_xi: sx,
                rho,
                lambda_chi: 0.0,
                mu_xi_rn: 0.0,
            },
        )
    }
}

impl<T: Real> ForwardCurveModel<T> for SchwartzSmithModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        2
    }

    fn initial_state(&self) -> Vec<T> {
        vec![self.params.chi0.clone(), self.params.xi0.clone()]
    }

    fn forward_price(&self, t: f64, delivery_time: f64, state: &[T]) -> Result<T> {
        if delivery_time < t || state.len() != 2 {
            return Err(Error::InvalidSpecification(
                "SchwartzSmithModel::forward_price invalid time or state length".into(),
            ));
        }
        let tau = delivery_time - t;
        let kp = self.params.kappa.clone();
        let ek = (-kp.clone() * T::from_f64(tau)).exp();
        let b_tau = (T::from_f64(1.0) - ek.clone()) / kp;
        let var_tau = self.integrated_log_variance(t, delivery_time, delivery_time)?;
        let mean_log = ek * state[0].clone() + state[1].clone()
            - b_tau * self.params.lambda_chi.clone()
            + self.params.mu_xi_rn.clone() * T::from_f64(tau);
        Ok((mean_log + var_tau * T::from_f64(0.5)).exp())
    }

    fn integrated_log_variance(&self, t0: f64, t1: f64, delivery_time: f64) -> Result<T> {
        self.integrated_log_covariance(t0, t1, delivery_time, delivery_time)
    }

    fn integrated_log_covariance(
        &self,
        t0: f64,
        t1: f64,
        delivery_1: f64,
        delivery_2: f64,
    ) -> Result<T> {
        if t1 < t0 || delivery_1 < t1 || delivery_2 < t1 {
            return Err(Error::InvalidSpecification(
                "SchwartzSmithModel::integrated_log_covariance invalid horizon".into(),
            ));
        }
        let dt = t1 - t0;
        if dt == 0.0 {
            return Ok(T::from_f64(0.0));
        }
        let kp = self.params.kappa.clone();
        let sc = self.params.sigma_chi.clone();
        let sx = self.params.sigma_xi.clone();
        let rho = self.params.rho.clone();
        let rem1 = delivery_1 - t1;
        let rem2 = delivery_2 - t1;
        let damp_sum = (-kp.clone() * T::from_f64(rem1 + rem2)).exp();
        let int_2k = (T::from_f64(1.0) - (-kp.clone() * T::from_f64(2.0 * dt)).exp())
            / (kp.clone() * T::from_f64(2.0));
        let int_k = (T::from_f64(1.0) - (-kp.clone() * T::from_f64(dt)).exp()) / kp.clone();
        let damp_1_plus_2 =
            (-kp.clone() * T::from_f64(rem1)).exp() + (-kp * T::from_f64(rem2)).exp();
        Ok(damp_sum * int_2k * sc.clone() * sc.clone()
            + sx.clone() * sx.clone() * T::from_f64(dt)
            + damp_1_plus_2 * int_k * rho * sc * sx)
    }

    fn evolve_forward_state(
        &self,
        _t: f64,
        dt: f64,
        state: &[T],
        dw: &[f64],
        out: &mut [T],
    ) -> Result<()> {
        if dt < 0.0 || state.len() != 2 || dw.len() != 2 || out.len() != 2 {
            return Err(Error::InvalidSpecification(
                "SchwartzSmithModel::evolve_forward_state invalid dimensions".into(),
            ));
        }
        let kp = self.params.kappa.clone();
        let ek = (-kp.clone() * T::from_f64(dt)).exp();
        let b_dt = (T::from_f64(1.0) - ek.clone()) / kp.clone();
        let var_chi = ((T::from_f64(1.0) - (-kp.clone() * T::from_f64(2.0 * dt)).exp())
            / (kp.clone() * T::from_f64(2.0)))
            * self.params.sigma_chi.clone()
            * self.params.sigma_chi.clone();
        let var_xi = self.params.sigma_xi.clone() * self.params.sigma_xi.clone() * T::from_f64(dt);
        let cov = b_dt.clone()
            * self.params.rho.clone()
            * self.params.sigma_chi.clone()
            * self.params.sigma_xi.clone();

        let std_chi = var_chi.max(T::from_f64(1e-16)).sqrt()?;
        let c21 = cov / std_chi.clone();
        let c22 = (var_xi - c21.clone() * c21.clone())
            .max(T::from_f64(0.0))
            .sqrt()?;

        out[0] = ek * state[0].clone() - b_dt * self.params.lambda_chi.clone()
            + std_chi * T::from_f64(dw[0]);
        out[1] = state[1].clone()
            + self.params.mu_xi_rn.clone() * T::from_f64(dt)
            + c21 * T::from_f64(dw[0])
            + c22 * T::from_f64(dw[1]);
        Ok(())
    }
}

/// Parameters of the Gabillon (1991) spot and stochastic convenience-yield model (`CM05`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GabillonParams<T: Real> {
    /// Initial physical spot price $S_0 > 0$.
    pub spot0: T,
    /// Initial instantaneous convenience yield $\delta_0$.
    pub delta0: T,
    /// Risk-free interest rate $r$.
    pub risk_free_rate: T,
    /// Long-run risk-neutral convenience yield $\bar{\delta}$.
    pub delta_bar: T,
    /// Mean-reversion speed $\kappa_\delta > 0$ of convenience yield.
    pub kappa_delta: T,
    /// Spot diffusive volatility $\sigma_S > 0$.
    pub sigma_spot: T,
    /// Convenience-yield volatility $\sigma_\delta > 0$.
    pub sigma_delta: T,
    /// Correlation $\rho_{S\delta} \in (-1, 1)$ between spot and convenience yield (`> 0` induces Samuelson damping).
    pub rho: T,
}

/// Gabillon (1991) spot and mean-reverting convenience-yield model (`CM05`).
///
/// State vector is $x_t = (\ln S_t, \delta_t)$.
#[derive(Debug, Clone)]
pub struct GabillonModel<T: Real> {
    id: ModelId,
    params: GabillonParams<T>,
}

impl<T: Real> GabillonModel<T> {
    /// Constructs a validated [`GabillonModel`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot0 <= 0`, `kappa_delta <= 0`, volatilities
    /// are non-positive, or `|rho| >= 1`.
    pub fn new(id: ModelId, params: GabillonParams<T>) -> Result<Self> {
        if params.spot0.value() <= 0.0
            || params.kappa_delta.value() <= 0.0
            || params.sigma_spot.value() <= 0.0
            || params.sigma_delta.value() <= 0.0
            || params.rho.value().abs() >= 1.0
        {
            return Err(Error::InvalidSpecification(
                "GabillonModel invalid parameters".into(),
            ));
        }
        Ok(Self { id, params })
    }

    /// Model parameters.
    pub fn params(&self) -> &GabillonParams<T> {
        &self.params
    }
}

impl<T: Real> ForwardCurveModel<T> for GabillonModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        2
    }

    fn initial_state(&self) -> Vec<T> {
        let log_s0 = self
            .params
            .spot0
            .clone()
            .ln()
            .unwrap_or_else(|_| T::from_f64(0.0));
        vec![log_s0, self.params.delta0.clone()]
    }

    fn forward_price(&self, t: f64, delivery_time: f64, state: &[T]) -> Result<T> {
        if delivery_time < t || state.len() != 2 {
            return Err(Error::InvalidSpecification(
                "GabillonModel::forward_price invalid time or state".into(),
            ));
        }
        let tau = delivery_time - t;
        let kd = self.params.kappa_delta.clone();
        let ek = (-kd.clone() * T::from_f64(tau)).exp();
        let b_tau = (T::from_f64(1.0) - ek) / kd.clone();
        let sd = self.params.sigma_delta.clone();
        let ss = self.params.sigma_spot.clone();
        let rho = self.params.rho.clone();

        // Expected integrated convenience yield `E_t[int_t^T delta_u du] = delta_bar * tau + (delta_t - delta_bar) * B(tau)`:
        // And convexity adjustment of `exp(-int_t^T delta_u du)` coupled with `S_T`:
        // Var(ln S_T - ln S_t) = sigma_S^2 tau + Var(int delta) + 2 Cov(...)
        // Exact affine formula (Gibson-Schwartz 1990 / Gabillon 1991):
        // ln F(t, T) = ln S_t + (r - delta_bar) * tau - (delta_t - delta_bar) * B(tau) + A_conv(tau)
        // where A_conv(tau) = (sigma_delta^2 / (2 kappa^2)) * (tau - 2 B(tau) + (1 - e^{-2 kappa tau})/(2 kappa))
        //                   - (rho sigma_S sigma_delta / kappa) * (tau - B(tau))
        let int_2k = (T::from_f64(1.0) - (-kd.clone() * T::from_f64(2.0 * tau)).exp())
            / (kd.clone() * T::from_f64(2.0));
        let a_conv = (sd.clone() * sd.clone() / (kd.clone() * kd.clone() * T::from_f64(2.0)))
            * (T::from_f64(tau) - b_tau.clone() * T::from_f64(2.0) + int_2k)
            - (rho * ss * sd / kd) * (T::from_f64(tau) - b_tau.clone());

        let log_f = state[0].clone()
            + (self.params.risk_free_rate.clone() - self.params.delta_bar.clone())
                * T::from_f64(tau)
            - (state[1].clone() - self.params.delta_bar.clone()) * b_tau
            + a_conv;
        Ok(log_f.exp())
    }

    fn integrated_log_variance(&self, t0: f64, t1: f64, delivery_time: f64) -> Result<T> {
        self.integrated_log_covariance(t0, t1, delivery_time, delivery_time)
    }

    fn integrated_log_covariance(
        &self,
        t0: f64,
        t1: f64,
        delivery_1: f64,
        delivery_2: f64,
    ) -> Result<T> {
        if t1 < t0 || delivery_1 < t1 || delivery_2 < t1 {
            return Err(Error::InvalidSpecification(
                "GabillonModel::integrated_log_covariance invalid horizon".into(),
            ));
        }
        let dt = t1 - t0;
        if dt == 0.0 {
            return Ok(T::from_f64(0.0));
        }
        // Instantaneous log-futures volatility vector is `(sigma_S, -B(T - u) sigma_delta)`:
        // sigma_F(u, T_1) . sigma_F(u, T_2) = sigma_S^2 - rho sigma_S sigma_delta (B(T_1 - u) + B(T_2 - u))
        //                                   + sigma_delta^2 B(T_1 - u) B(T_2 - u)
        let kd = self.params.kappa_delta.clone();
        let ss = self.params.sigma_spot.clone();
        let sd = self.params.sigma_delta.clone();
        let rho = self.params.rho.clone();
        let r1 = delivery_1 - t1;
        let r2 = delivery_2 - t1;

        let e_dt = (-kd.clone() * T::from_f64(dt)).exp();
        let int_k = (T::from_f64(1.0) - e_dt) / kd.clone();
        let int_2k = (T::from_f64(1.0) - (-kd.clone() * T::from_f64(2.0 * dt)).exp())
            / (kd.clone() * T::from_f64(2.0));
        let e_r1 = (-kd.clone() * T::from_f64(r1)).exp();
        let e_r2 = (-kd.clone() * T::from_f64(r2)).exp();

        // int_{t0}^{t1} B(T_i - u) du = (dt - e^{-k r_i} * int_k) / k
        let int_b1 = (T::from_f64(dt) - e_r1.clone() * int_k.clone()) / kd.clone();
        let int_b2 = (T::from_f64(dt) - e_r2.clone() * int_k.clone()) / kd.clone();

        // int_{t0}^{t1} B(T_1 - u) B(T_2 - u) du
        //   = (dt - (e^{-k r1} + e^{-k r2}) * int_k + e^{-k(r1 + r2)} * int_2k) / k^2
        let int_b1_b2 = (T::from_f64(dt) - (e_r1.clone() + e_r2.clone()) * int_k
            + e_r1 * e_r2 * int_2k)
            / (kd.clone() * kd);

        Ok(
            ss.clone() * ss.clone() * T::from_f64(dt) - rho * ss * sd.clone() * (int_b1 + int_b2)
                + sd.clone() * sd * int_b1_b2,
        )
    }

    fn evolve_forward_state(
        &self,
        _t: f64,
        dt: f64,
        state: &[T],
        dw: &[f64],
        out: &mut [T],
    ) -> Result<()> {
        if dt < 0.0 || state.len() != 2 || dw.len() != 2 || out.len() != 2 {
            return Err(Error::InvalidSpecification(
                "GabillonModel::evolve_forward_state invalid dimensions".into(),
            ));
        }
        let kd = self.params.kappa_delta.clone();
        let ek = (-kd.clone() * T::from_f64(dt)).exp();
        let b_dt = (T::from_f64(1.0) - ek.clone()) / kd.clone();
        let ss = self.params.sigma_spot.clone();
        let sd = self.params.sigma_delta.clone();
        let rho = self.params.rho.clone();

        let next_delta = state[1].clone() * ek
            + self.params.delta_bar.clone()
                * (T::from_f64(1.0) - (-kd.clone() * T::from_f64(dt)).exp())
            + sd.clone()
                * ((T::from_f64(1.0) - (-kd * T::from_f64(2.0 * dt)).exp())
                    / (self.params.kappa_delta.clone() * T::from_f64(2.0)))
                .sqrt()?
                * T::from_f64(dw[0]);

        let orth = (T::from_f64(1.0) - rho.clone() * rho.clone())
            .max(T::from_f64(0.0))
            .sqrt()?;
        let mean_int_delta = self.params.delta_bar.clone() * T::from_f64(dt)
            + (state[1].clone() - self.params.delta_bar.clone()) * b_dt;
        let next_log_s = state[0].clone()
            + (self.params.risk_free_rate.clone() - ss.clone() * ss.clone() * T::from_f64(0.5))
                * T::from_f64(dt)
            - mean_int_delta
            + ss * T::from_f64(dt.sqrt()) * (rho * T::from_f64(dw[0]) + orth * T::from_f64(dw[1]));
        out[0] = next_log_s;
        out[1] = next_delta;
        Ok(())
    }
}

/// Single exponentially damped Brownian factor $\sigma_k e^{-\alpha_k (T - t)}$ in
/// [`MultiFactorForwardCurveModel`] (`CM05`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ForwardCurveFactorSpec<T: Real> {
    /// Volatility loading $\sigma_k > 0$.
    pub sigma: T,
    /// Damping speed $\alpha_k \ge 0$ (`0.0` for parallel long-end factor).
    pub alpha: T,
}

/// Clewlow–Strickland (1999) multi-factor HJM commodity forward-curve model (`CM05`).
///
/// Fits any initial futures term structure $F(0, T)$ identically while generating multi-factor
/// Samuelson volatility damping and imperfect inter-maturity correlations (`CSO` / `APO` / swing).
#[derive(Debug, Clone)]
pub struct MultiFactorForwardCurveModel<T: Real> {
    id: ModelId,
    initial_pillars: Vec<(f64, T)>,
    factors: Vec<ForwardCurveFactorSpec<T>>,
}

impl<T: Real> MultiFactorForwardCurveModel<T> {
    /// Constructs a validated multi-factor forward-curve model from `(maturity_years, initial_forward)`
    /// pillars and `1..=6` exponential volatility factors.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if pillars or factors are empty or invalid.
    pub fn new(
        id: ModelId,
        mut initial_pillars: Vec<(f64, T)>,
        factors: Vec<ForwardCurveFactorSpec<T>>,
    ) -> Result<Self> {
        if initial_pillars.is_empty() || factors.is_empty() || factors.len() > 6 {
            return Err(Error::InvalidSpecification(
                "MultiFactorForwardCurveModel requires >= 1 pillar and 1..=6 factors".into(),
            ));
        }
        initial_pillars.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (i, (tm, p)) in initial_pillars.iter().enumerate() {
            if !tm.is_finite()
                || *tm < 0.0
                || p.value() <= 0.0
                || (i > 0 && *tm <= initial_pillars[i - 1].0)
            {
                return Err(Error::InvalidSpecification(
                    "MultiFactorForwardCurveModel initial_pillars must be strictly increasing and positive"
                        .into(),
                ));
            }
        }
        for f in &factors {
            if f.sigma.value() <= 0.0 || f.alpha.value() < 0.0 {
                return Err(Error::InvalidSpecification(
                    "MultiFactorForwardCurveModel requires sigma > 0 and alpha >= 0".into(),
                ));
            }
        }
        Ok(Self {
            id,
            initial_pillars,
            factors,
        })
    }

    fn initial_forward(&self, delivery_time: f64) -> Result<T> {
        if delivery_time <= self.initial_pillars[0].0 || self.initial_pillars.len() == 1 {
            return Ok(self.initial_pillars[0].1.clone());
        }
        let last = &self.initial_pillars[self.initial_pillars.len() - 1];
        if delivery_time >= last.0 {
            return Ok(last.1.clone());
        }
        let mut hi = 1usize;
        while hi + 1 < self.initial_pillars.len() && self.initial_pillars[hi].0 < delivery_time {
            hi += 1;
        }
        let (t0, ref f0) = self.initial_pillars[hi - 1];
        let (t1, ref f1) = self.initial_pillars[hi];
        let w = (delivery_time - t0) / (t1 - t0);
        Ok((f0.clone().ln()? * T::from_f64(1.0 - w) + f1.clone().ln()? * T::from_f64(w)).exp())
    }
}

impl<T: Real> ForwardCurveModel<T> for MultiFactorForwardCurveModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        self.factors.len()
    }

    fn initial_state(&self) -> Vec<T> {
        vec![T::from_f64(0.0); self.factors.len()]
    }

    fn forward_price(&self, t: f64, delivery_time: f64, state: &[T]) -> Result<T> {
        if t < 0.0 || delivery_time < t || state.len() != self.factors.len() {
            return Err(Error::InvalidSpecification(
                "MultiFactorForwardCurveModel::forward_price invalid time or state".into(),
            ));
        }
        let f0 = self.initial_forward(delivery_time)?;
        let int_var = self.integrated_log_variance(0.0, t, delivery_time)?;
        let mut shock = T::from_f64(0.0);
        for (fac, yk) in self.factors.iter().zip(state.iter()) {
            let damp = (-fac.alpha.clone() * T::from_f64(delivery_time)).exp();
            shock = shock + fac.sigma.clone() * damp * yk.clone();
        }
        Ok(f0 * (shock - int_var * T::from_f64(0.5)).exp())
    }

    fn integrated_log_variance(&self, t0: f64, t1: f64, delivery_time: f64) -> Result<T> {
        self.integrated_log_covariance(t0, t1, delivery_time, delivery_time)
    }

    fn integrated_log_covariance(
        &self,
        t0: f64,
        t1: f64,
        delivery_1: f64,
        delivery_2: f64,
    ) -> Result<T> {
        if t1 < t0 || delivery_1 < t1 || delivery_2 < t1 {
            return Err(Error::InvalidSpecification(
                "MultiFactorForwardCurveModel::integrated_log_covariance invalid horizon".into(),
            ));
        }
        let dt = t1 - t0;
        if dt == 0.0 {
            return Ok(T::from_f64(0.0));
        }
        let mut total = T::from_f64(0.0);
        for fac in &self.factors {
            let a = fac.alpha.clone();
            let s2 = fac.sigma.clone() * fac.sigma.clone();
            if a.value() <= 1e-10 {
                total = total + s2 * T::from_f64(dt);
            } else {
                let rem = delivery_1 + delivery_2 - 2.0 * t1;
                let damp = (-a.clone() * T::from_f64(rem)).exp();
                let int_2a = (T::from_f64(1.0) - (-a.clone() * T::from_f64(2.0 * dt)).exp())
                    / (a * T::from_f64(2.0));
                total = total + s2 * damp * int_2a;
            }
        }
        Ok(total)
    }

    fn evolve_forward_state(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        dw: &[f64],
        out: &mut [T],
    ) -> Result<()> {
        let d = self.factors.len();
        if dt < 0.0 || state.len() != d || dw.len() != d || out.len() != d {
            return Err(Error::InvalidSpecification(
                "MultiFactorForwardCurveModel::evolve_forward_state invalid dimensions".into(),
            ));
        }
        for k in 0..d {
            let a = self.factors[k].alpha.clone();
            let step_var = if a.value() <= 1e-10 {
                T::from_f64(dt)
            } else {
                ((a.clone() * T::from_f64(2.0 * (t + dt))).exp()
                    - (a.clone() * T::from_f64(2.0 * t)).exp())
                    / (a * T::from_f64(2.0))
            };
            out[k] = state[k].clone() + step_var.max(T::from_f64(0.0)).sqrt()? * T::from_f64(dw[k]);
        }
        Ok(())
    }
}
