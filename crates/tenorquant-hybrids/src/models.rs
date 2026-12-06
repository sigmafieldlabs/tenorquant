//! Cross-asset joint models with correlation calibration and component vanilla recovery (`HY01`):
//! - [`TwoCurrencyRatesFxModel`] (domestic `HullWhite1F` + foreign `HullWhite1F` + spot FX with
//!   validated PSD $3 \times 3$ correlation matrix),
//! - [`AssetStochasticRatesModel`] (equity or commodity underlying coupled with correlated
//!   `HullWhite1F` domestic short rate),
//! - [`CreditEquityJumpToDefaultModel`] (`JDCEV` / state-dependent jump-to-default equity-credit
//!   hybrid recovering marginal survival probabilities and defaultable equity options).

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{
    LeastSquaresMethod, OptimiserOptions, Pcg64, Real, VariableId, inverse_normal_cdf,
    least_squares,
};
use tenorquant_market::{Curve, Error, OptionType, Result, black_price};
use tenorquant_pricing::{EngineKind, Model, ModelId};

/// Validated symmetric positive-definite $3 \times 3$ correlation matrix among three Brownian
/// factors `(1, 2, 3)` (`HY01`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ThreeFactorCorrelation {
    /// Correlation $\rho_{12} \in (-1, 1)$ (e.g. domestic–foreign short rates $\rho_{df}$).
    pub rho_12: f64,
    /// Correlation $\rho_{13} \in (-1, 1)$ (e.g. domestic rate–spot FX $\rho_{dx}$).
    pub rho_13: f64,
    /// Correlation $\rho_{23} \in (-1, 1)$ (e.g. foreign rate–spot FX $\rho_{fx}$).
    pub rho_23: f64,
}

impl ThreeFactorCorrelation {
    /// Constructs a validated strictly positive-definite $3 \times 3$ correlation matrix.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if any pairwise correlation exits `(-1, 1)` or the
    /// $3 \times 3$ determinant $1 + 2\rho_{12}\rho_{13}\rho_{23} - \rho_{12}^2 - \rho_{13}^2 - \rho_{23}^2 \le 10^{-10}$.
    pub fn new(rho_12: f64, rho_13: f64, rho_23: f64) -> Result<Self> {
        if !rho_12.is_finite()
            || !rho_13.is_finite()
            || !rho_23.is_finite()
            || rho_12.abs() >= 1.0
            || rho_13.abs() >= 1.0
            || rho_23.abs() >= 1.0
        {
            return Err(Error::InvalidSpecification(
                "ThreeFactorCorrelation pairwise correlations must lie strictly inside (-1, 1)"
                    .into(),
            ));
        }
        let det = 1.0 + 2.0 * rho_12 * rho_13 * rho_23
            - rho_12 * rho_12
            - rho_13 * rho_13
            - rho_23 * rho_23;
        if det <= 1e-10 {
            return Err(Error::InvalidSpecification(format!(
                "3x3 correlation matrix is not strictly positive definite (det = {det})"
            )));
        }
        Ok(Self {
            rho_12,
            rho_13,
            rho_23,
        })
    }

    /// Projects raw perturbed correlations `(r12, r13, r23)` back into the strictly positive-definite
    /// correlation elliptope by uniform off-diagonal shrinkage when needed (`AN01` PSD bump safety).
    pub fn psd_projected(r12: f64, r13: f64, r23: f64) -> Self {
        let c12 = r12.clamp(-0.995, 0.995);
        let c13 = r13.clamp(-0.995, 0.995);
        let c23 = r23.clamp(-0.995, 0.995);
        let mut scale = 1.0_f64;
        for _ in 0..40 {
            let a = c12 * scale;
            let b = c13 * scale;
            let c = c23 * scale;
            let det = 1.0 + 2.0 * a * b * c - a * a - b * b - c * c;
            if det > 1e-6 {
                return Self {
                    rho_12: a,
                    rho_13: b,
                    rho_23: c,
                };
            }
            scale *= 0.92;
        }
        Self {
            rho_12: 0.0,
            rho_13: 0.0,
            rho_23: 0.0,
        }
    }

    /// Lower-triangular $3 \times 3$ Cholesky factor $L$ satisfying $L L^\top = \Sigma$.
    pub fn cholesky(&self) -> [[f64; 3]; 3] {
        let l11 = 1.0;
        let l21 = self.rho_12;
        let l22 = (1.0 - l21 * l21).max(1e-14).sqrt();
        let l31 = self.rho_13;
        let l32 = (self.rho_23 - l31 * l21) / l22;
        let l33 = (1.0 - l31 * l31 - l32 * l32).max(1e-14).sqrt();
        [[l11, 0.0, 0.0], [l21, l22, 0.0], [l31, l32, l33]]
    }
}

fn hw_int_b<T: Real>(a: T, t: f64) -> T {
    let ea = (-a.clone() * T::from_f64(t)).exp();
    let b = (T::from_f64(1.0) - ea) / a.clone();
    (T::from_f64(t) - b) / a
}

fn hw_int_b_prod<T: Real>(a1: T, a2: T, t: f64) -> T {
    let b1 = (T::from_f64(1.0) - (-a1.clone() * T::from_f64(t)).exp()) / a1.clone();
    let b2 = (T::from_f64(1.0) - (-a2.clone() * T::from_f64(t)).exp()) / a2.clone();
    let a_sum = a1.clone() + a2.clone();
    let b12 = (T::from_f64(1.0) - (-a_sum.clone() * T::from_f64(t)).exp()) / a_sum;
    (T::from_f64(t) - b1 - b2 + b12) / (a1 * a2)
}

/// Parameters for [`TwoCurrencyRatesFxModel`] (`HY01`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TwoCurrencyRatesFxParams<T: Real> {
    /// Domestic Hull–White mean reversion $a_d > 0$.
    pub a_dom: T,
    /// Domestic short-rate normal volatility $\sigma_d \ge 0$.
    pub sigma_dom: T,
    /// Foreign Hull–White mean reversion $a_f > 0$.
    pub a_for: T,
    /// Foreign short-rate normal volatility $\sigma_f \ge 0$.
    pub sigma_for: T,
    /// Instantaneous spot FX lognormal volatility $\sigma_X > 0$ (`DOM` per `1 FOR`).
    pub sigma_fx: T,
    /// $3 \times 3$ correlation matrix $(\rho_{df}, \rho_{dx}, \rho_{fx})$.
    pub correlation: ThreeFactorCorrelation,
}

/// Joint three-factor Two-Currency Hull–White 1F + Spot FX model (`HY01` / `HY03`).
///
/// Spot FX $X_t$ is expressed as units of domestic currency per 1 unit of foreign currency
/// (`DOM / FOR`, matching `CurrencyPair { base: FOR, quote: DOM }`).
#[derive(Clone)]
pub struct TwoCurrencyRatesFxModel<T: Real> {
    id: ModelId,
    spot_fx: T,
    domestic_curve: Arc<dyn Curve<T>>,
    foreign_curve: Arc<dyn Curve<T>>,
    params: TwoCurrencyRatesFxParams<T>,
}

impl<T: Real> TwoCurrencyRatesFxModel<T> {
    /// Constructs a validated [`TwoCurrencyRatesFxModel`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot_fx <= 0`, mean reversions `<= 0`,
    /// volatilities `< 0` (`sigma_fx <= 0`), or curve valuation dates mismatch.
    pub fn new(
        id: ModelId,
        spot_fx: T,
        domestic_curve: Arc<dyn Curve<T>>,
        foreign_curve: Arc<dyn Curve<T>>,
        params: TwoCurrencyRatesFxParams<T>,
    ) -> Result<Self> {
        if spot_fx.value() <= 0.0
            || params.a_dom.value() <= 0.0
            || params.a_for.value() <= 0.0
            || params.sigma_dom.value() < 0.0
            || params.sigma_for.value() < 0.0
            || params.sigma_fx.value() <= 0.0
            || domestic_curve.valuation_date() != foreign_curve.valuation_date()
        {
            return Err(Error::InvalidSpecification(
                "TwoCurrencyRatesFxModel invalid parameters or mismatched curve valuation dates"
                    .into(),
            ));
        }
        let _ = ThreeFactorCorrelation::new(
            params.correlation.rho_12,
            params.correlation.rho_13,
            params.correlation.rho_23,
        )?;
        Ok(Self {
            id,
            spot_fx,
            domestic_curve,
            foreign_curve,
            params,
        })
    }

    /// Model identifier.
    pub fn id(&self) -> &ModelId {
        &self.id
    }

    /// Spot FX rate $X_0$ (`DOM` per `1 FOR`).
    pub fn spot_fx(&self) -> T {
        self.spot_fx.clone()
    }

    /// Model parameters.
    pub fn params(&self) -> &TwoCurrencyRatesFxParams<T> {
        &self.params
    }

    /// Domestic discount curve $P_d(0, T)$.
    pub fn domestic_curve(&self) -> &Arc<dyn Curve<T>> {
        &self.domestic_curve
    }

    /// Foreign discount curve $P_f(0, T)$.
    pub fn foreign_curve(&self) -> &Arc<dyn Curve<T>> {
        &self.foreign_curve
    }

    /// Evaluates domestic discount factor $P_d(0, t)$ at year fraction `t >= 0`.
    pub fn df_dom(&self, t: f64) -> Result<T> {
        let d = self
            .domestic_curve
            .valuation_date()
            .add_days((t * 365.0).round() as i32)?;
        self.domestic_curve.value(d)
    }

    /// Evaluates foreign discount factor $P_f(0, t)$ at year fraction `t >= 0`.
    pub fn df_for(&self, t: f64) -> Result<T> {
        let d = self
            .foreign_curve
            .valuation_date()
            .add_days((t * 365.0).round() as i32)?;
        self.foreign_curve.value(d)
    }

    /// Exact integrated variance $\int_0^T \|v_F(u, T)\|_{\Sigma}^2\,\mathrm{d}u$ of the $T$-forward
    /// FX rate $F_X(t, T) = X_t P_f(t, T) / P_d(t, T)$ (`HY01` / `HY03`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `maturity < 0`.
    pub fn integrated_fx_variance(&self, maturity: f64) -> Result<T> {
        if !maturity.is_finite() || maturity < 0.0 {
            return Err(Error::InvalidSpecification(
                "integrated_fx_variance requires maturity >= 0".into(),
            ));
        }
        if maturity == 0.0 {
            return Ok(T::from_f64(0.0));
        }
        let ad = self.params.a_dom.clone();
        let af = self.params.a_for.clone();
        let sd = self.params.sigma_dom.clone();
        let sf = self.params.sigma_for.clone();
        let sx = self.params.sigma_fx.clone();
        let c = self.params.correlation;

        let var_d = sd.clone() * sd.clone() * hw_int_b_prod(ad.clone(), ad.clone(), maturity);
        let var_f = sf.clone() * sf.clone() * hw_int_b_prod(af.clone(), af.clone(), maturity);
        let var_x = sx.clone() * sx.clone() * T::from_f64(maturity);
        let cov_df = T::from_f64(-2.0 * c.rho_12)
            * sd.clone()
            * sf.clone()
            * hw_int_b_prod(ad.clone(), af.clone(), maturity);
        let cov_dx = T::from_f64(2.0 * c.rho_13) * sd * sx.clone() * hw_int_b(ad, maturity);
        let cov_fx = T::from_f64(-2.0 * c.rho_23) * sf * sx * hw_int_b(af, maturity);
        Ok((var_d + var_f + var_x + cov_df + cov_dx + cov_fx).max(T::from_f64(1e-14)))
    }

    /// Prices a European FX option (`Call` or `Put` on `DOM / FOR` in `DOM` currency per 1 unit of
    /// `FOR` notional) under stochastic domestic and foreign Hull–White short rates (`HY01` / `HY03`).
    ///
    /// When `sigma_dom == 0` and `sigma_for == 0`, recovers `GarmanKohlhagen` to machine precision.
    ///
    /// # Errors
    ///
    /// Propagates curve, variance, or Black-76 errors.
    pub fn price_fx_vanilla_option(
        &self,
        option_type: OptionType,
        maturity: f64,
        strike: T,
    ) -> Result<T> {
        if maturity <= 0.0 || strike.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "price_fx_vanilla_option requires maturity > 0 and strike > 0".into(),
            ));
        }
        let df_d = self.df_dom(maturity)?;
        let df_f = self.df_for(maturity)?;
        let fwd = self.spot_fx.clone() * df_f / df_d.clone();
        let int_var = self.integrated_fx_variance(maturity)?;
        let eff_vol = (int_var / T::from_f64(maturity)).sqrt()?;
        Ok(black_price(
            fwd,
            strike,
            df_d,
            eff_vol,
            T::from_f64(maturity),
            option_type,
        )?)
    }

    /// Prices a European option expiring at `option_expiry` on a domestic zero-coupon bond maturing
    /// at `bond_maturity > option_expiry`, proving exact recovery of the domestic `HullWhite1F`
    /// component (`HY01` / `P7 exit gate`).
    ///
    /// # Errors
    ///
    /// Propagates horizon, curve, or Black-76 errors.
    pub fn price_domestic_zero_bond_option(
        &self,
        option_type: OptionType,
        option_expiry: f64,
        bond_maturity: f64,
        strike: T,
    ) -> Result<T> {
        if option_expiry <= 0.0 || bond_maturity <= option_expiry || strike.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "price_domestic_zero_bond_option requires 0 < option_expiry < bond_maturity and strike > 0"
                    .into(),
            ));
        }
        let p_t = self.df_dom(option_expiry)?;
        let p_s = self.df_dom(bond_maturity)?;
        let fwd_bond = p_s / p_t.clone();
        let ad = self.params.a_dom.clone();
        let sd = self.params.sigma_dom.clone();
        let b_ts = (T::from_f64(1.0)
            - (-ad.clone() * T::from_f64(bond_maturity - option_expiry)).exp())
            / ad.clone();
        let var_p = b_ts.clone()
            * b_ts
            * sd.clone()
            * sd
            * ((T::from_f64(1.0) - (-ad.clone() * T::from_f64(2.0 * option_expiry)).exp())
                / (ad * T::from_f64(2.0)));
        let vol_p = (var_p / T::from_f64(option_expiry)).sqrt()?;
        Ok(black_price(
            fwd_bond,
            strike,
            p_t,
            vol_p,
            T::from_f64(option_expiry),
            option_type,
        )?)
    }

    /// Prices a European option expiring at `option_expiry` on a foreign zero-coupon bond maturing
    /// at `bond_maturity > option_expiry` (in foreign currency units), proving exact recovery of
    /// the foreign `HullWhite1F` component (`HY01` / `P7 exit gate`).
    ///
    /// # Errors
    ///
    /// Propagates horizon, curve, or Black-76 errors.
    pub fn price_foreign_zero_bond_option(
        &self,
        option_type: OptionType,
        option_expiry: f64,
        bond_maturity: f64,
        strike: T,
    ) -> Result<T> {
        if option_expiry <= 0.0 || bond_maturity <= option_expiry || strike.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "price_foreign_zero_bond_option requires 0 < option_expiry < bond_maturity and strike > 0"
                    .into(),
            ));
        }
        let p_t = self.df_for(option_expiry)?;
        let p_s = self.df_for(bond_maturity)?;
        let fwd_bond = p_s / p_t.clone();
        let af = self.params.a_for.clone();
        let sf = self.params.sigma_for.clone();
        let b_ts = (T::from_f64(1.0)
            - (-af.clone() * T::from_f64(bond_maturity - option_expiry)).exp())
            / af.clone();
        let var_p = b_ts.clone()
            * b_ts
            * sf.clone()
            * sf
            * ((T::from_f64(1.0) - (-af.clone() * T::from_f64(2.0 * option_expiry)).exp())
                / (af * T::from_f64(2.0)));
        let vol_p = (var_p / T::from_f64(option_expiry)).sqrt()?;
        Ok(black_price(
            fwd_bond,
            strike,
            p_t,
            vol_p,
            T::from_f64(option_expiry),
            option_type,
        )?)
    }

    /// Evaluates affine zero-coupon bond price $P_d(t, T; x_{d, t})$ in the domestic Hull–White
    /// Ornstein–Uhlenbeck state $x_{d, t}$ (`r_{d, t} = f_d(0, t) + \phi_d(t) + x_{d, t}`).
    pub fn domestic_bond_at_state(&self, t: f64, mat: f64, x_dom: T) -> Result<T> {
        if mat <= t {
            return Ok(T::from_f64(1.0));
        }
        let p0_t = self.df_dom(t)?;
        let p0_m = self.df_dom(mat)?;
        let ad = self.params.a_dom.clone();
        let sd = self.params.sigma_dom.clone();
        let b = (T::from_f64(1.0) - (-ad.clone() * T::from_f64(mat - t)).exp()) / ad.clone();
        let conv = (sd.clone() * sd / (ad.clone() * T::from_f64(4.0)))
            * (T::from_f64(1.0) - (-ad * T::from_f64(2.0 * t)).exp())
            * b.clone()
            * b.clone();
        Ok((p0_m / p0_t) * (-b * x_dom - conv).exp())
    }

    /// Evaluates affine zero-coupon bond price $P_f(t, T; x_{f, t})$ in the foreign Hull–White state.
    pub fn foreign_bond_at_state(&self, t: f64, mat: f64, x_for: T) -> Result<T> {
        if mat <= t {
            return Ok(T::from_f64(1.0));
        }
        let p0_t = self.df_for(t)?;
        let p0_m = self.df_for(mat)?;
        let af = self.params.a_for.clone();
        let sf = self.params.sigma_for.clone();
        let b = (T::from_f64(1.0) - (-af.clone() * T::from_f64(mat - t)).exp()) / af.clone();
        let conv = (sf.clone() * sf / (af.clone() * T::from_f64(4.0)))
            * (T::from_f64(1.0) - (-af * T::from_f64(2.0 * t)).exp())
            * b.clone()
            * b.clone();
        Ok((p0_m / p0_t) * (-b * x_for - conv).exp())
    }

    /// Evolves `(x_dom, x_for, ln_fx, int_r_dom)` from `t` to `t + dt` under the domestic
    /// risk-neutral money-market measure $\mathbb{Q}_d$ given 3 independent $\mathcal{N}(0, 1)$
    /// draws `z_indep` (`HY01` / `HY03`).
    ///
    /// Includes the exact $-\rho_{fx}\sigma_f\sigma_X$ quanto drift adjustment on $x_{f, t}$ under
    /// $\mathbb{Q}_d$ so $\mathbb{E}^{\mathbb{Q}_d}[e^{-\int_0^T r_{d,u}\,\mathrm{d}u} X_T] = X_0 P_f(0, T)$!
    pub fn evolve_domestic_measure_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T; 4],
        z_indep: &[f64; 3],
    ) -> Result<[T; 4]> {
        let l = self.params.correlation.cholesky();
        let dw_d = l[0][0] * z_indep[0];
        let dw_f = l[1][0] * z_indep[0] + l[1][1] * z_indep[1];
        let dw_x = l[2][0] * z_indep[0] + l[2][1] * z_indep[1] + l[2][2] * z_indep[2];

        let ad = self.params.a_dom.clone();
        let af = self.params.a_for.clone();
        let sd = self.params.sigma_dom.clone();
        let sf = self.params.sigma_for.clone();
        let sx = self.params.sigma_fx.clone();
        let sqrt_dt = dt.sqrt();

        // Instantaneous curve forwards `f_d(0, t..t+dt)` and `f_f(0, t..t+dt)`:
        let p_d0 = self.df_dom(t)?;
        let p_d1 = self.df_dom(t + dt)?;
        let p_f0 = self.df_for(t)?;
        let p_f1 = self.df_for(t + dt)?;
        let f_dom_int = (p_d0 / p_d1).ln()?;
        let f_for_int = (p_f0 / p_f1).ln()?;

        // Hull-White convexity drift `phi_k(t) = (sigma_k^2 / (2 a_k^2)) (1 - e^{-a_k t})^2`:
        let t_mid = t + 0.5 * dt;
        let one_m_ed = T::from_f64(1.0) - (-ad.clone() * T::from_f64(t_mid)).exp();
        let phi_d = (sd.clone() * sd.clone() / (ad.clone() * ad.clone() * T::from_f64(2.0)))
            * one_m_ed.clone()
            * one_m_ed;
        let one_m_ef = T::from_f64(1.0) - (-af.clone() * T::from_f64(t_mid)).exp();
        let phi_f = (sf.clone() * sf.clone() / (af.clone() * af.clone() * T::from_f64(2.0)))
            * one_m_ef.clone()
            * one_m_ef;

        let ed = (-ad.clone() * T::from_f64(dt)).exp();
        let ef = (-af.clone() * T::from_f64(dt)).exp();
        let std_d = sd.clone()
            * ((T::from_f64(1.0) - (-ad.clone() * T::from_f64(2.0 * dt)).exp())
                / (ad.clone() * T::from_f64(2.0)))
            .sqrt()?;
        let std_f = sf.clone()
            * ((T::from_f64(1.0) - (-af.clone() * T::from_f64(2.0 * dt)).exp())
                / (af.clone() * T::from_f64(2.0)))
            .sqrt()?;

        let x_dom_next = state[0].clone() * ed + std_d * T::from_f64(dw_d);
        // Under Q_d, foreign short-rate state carries quanto drift `-rho_fx * sigma_for * sigma_fx`:
        let b_f_dt = (T::from_f64(1.0) - ef.clone()) / af;
        let quanto_for_shift =
            T::from_f64(-self.params.correlation.rho_23) * sf * sx.clone() * b_f_dt;
        let x_for_next = state[1].clone() * ef + quanto_for_shift + std_f * T::from_f64(dw_f);

        let x_dom_avg = T::from_f64(0.5) * (state[0].clone() + x_dom_next.clone());
        let x_for_avg = T::from_f64(0.5) * (state[1].clone() + x_for_next.clone());
        let int_r_dom_step = f_dom_int + (phi_d + x_dom_avg) * T::from_f64(dt);
        let int_r_for_step = f_for_int + (phi_f + x_for_avg) * T::from_f64(dt);

        let ln_fx_next = state[2].clone() + int_r_dom_step.clone()
            - int_r_for_step
            - sx.clone() * sx.clone() * T::from_f64(0.5 * dt)
            + sx * T::from_f64(sqrt_dt * dw_x);
        let int_r_dom_next = state[3].clone() + int_r_dom_step;

        Ok([x_dom_next, x_for_next, ln_fx_next, int_r_dom_next])
    }
}

impl<T: Real> Model<T> for TwoCurrencyRatesFxModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        4
    }

    fn factor_dim(&self) -> usize {
        3
    }

    fn supports(&self, engine: EngineKind) -> bool {
        matches!(engine, EngineKind::ClosedForm | EngineKind::MonteCarlo)
    }

    fn initial_state(&self) -> Vec<T> {
        let ln_x0 = self
            .spot_fx
            .clone()
            .ln()
            .unwrap_or_else(|_| T::from_f64(0.0));
        vec![T::from_f64(0.0), T::from_f64(0.0), ln_x0, T::from_f64(0.0)]
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        if state.len() < 4 || shocks.len() < 3 || out_next.len() < 4 {
            return Err(Error::InvalidSpecification(
                "TwoCurrencyRatesFxModel::evolve_step expects state_dim=4, factor_dim=3".into(),
            ));
        }
        let st = [
            state[0].clone(),
            state[1].clone(),
            state[2].clone(),
            state[3].clone(),
        ];
        let z = [shocks[0], shocks[1], shocks[2]];
        let nxt = self.evolve_domestic_measure_step(t, dt, &st, &z)?;
        out_next.clone_from_slice(&nxt);
        Ok(())
    }

    fn numeraire(&self, _t: f64, state: &[T]) -> Result<T> {
        if state.len() < 4 {
            return Err(Error::InvalidSpecification(
                "TwoCurrencyRatesFxModel::numeraire invalid state".into(),
            ));
        }
        Ok(state[3].clone().exp())
    }

    fn zero_bond(&self, t: f64, maturity: f64, state: &[T]) -> Result<T> {
        if state.is_empty() {
            return Err(Error::InvalidSpecification(
                "TwoCurrencyRatesFxModel::zero_bond invalid state".into(),
            ));
        }
        self.domestic_bond_at_state(t, maturity, state[0].clone())
    }

    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        if state.len() < 3 {
            return Err(Error::InvalidSpecification(
                "TwoCurrencyRatesFxModel::spot_at_state invalid state".into(),
            ));
        }
        Ok(state[2].clone().exp())
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        self.df_dom(maturity)
    }

    fn closed_form_vanilla(&self, maturity: f64, strike: T, option_type: OptionType) -> Result<T> {
        self.price_fx_vanilla_option(option_type, maturity, strike)
    }
}

/// Fixed rates/correlation inputs for [`TwoCurrencyRatesFxModel::calibrate_to_fx_vol_term_structure`] (`HY01`).
#[derive(Debug, Clone, Copy)]
pub struct TwoCurrencyCalibrationBase {
    /// Domestic Hull–White mean reversion $a_d > 0$.
    pub a_dom: f64,
    /// Domestic Hull–White volatility $\sigma_d \ge 0$.
    pub sigma_dom: f64,
    /// Foreign Hull–White mean reversion $a_f > 0$.
    pub a_for: f64,
    /// Foreign Hull–White volatility $\sigma_f \ge 0$.
    pub sigma_for: f64,
    /// Domestic–foreign rate correlation $\rho_{df} \in (-1, 1)$.
    pub rho_df: f64,
    /// Foreign rate–spot FX correlation $\rho_{fx} \in (-1, 1)$.
    pub rho_fx: f64,
}

impl TwoCurrencyRatesFxModel<f64> {
    /// Calibrates `(sigma_fx, rho_dx)` (keeping `rho_df` and `rho_fx` fixed inside the PSD elliptope)
    /// to observed `(maturity_years, atm_fx_vol)` quotes (`HY01`).
    ///
    /// # Errors
    ///
    /// Propagates nonlinear least-squares or validation errors.
    pub fn calibrate_to_fx_vol_term_structure(
        id: ModelId,
        spot_fx: f64,
        domestic_curve: Arc<dyn Curve<f64>>,
        foreign_curve: Arc<dyn Curve<f64>>,
        base: TwoCurrencyCalibrationBase,
        vol_pillars: &[(f64, f64)],
    ) -> Result<Self> {
        if vol_pillars.len() < 2 {
            return Err(Error::InvalidSpecification(
                "calibrate_to_fx_vol_term_structure requires >= 2 (maturity, vol) pillars".into(),
            ));
        }
        let init = [vol_pillars[0].1.max(0.05).ln(), 0.0_f64];
        let vars = [
            VariableId::new("HYB.SIG_X")?,
            VariableId::new("HYB.RHO_DX")?,
        ];
        let sol = least_squares(
            LeastSquaresMethod::LevenbergMarquardt,
            &init,
            &vars,
            OptimiserOptions::default(),
            |u_raw: &[f64]| {
                let u0 = tenorquant_core::Dual::variable(vars[0].clone(), u_raw[0]);
                let u1 = tenorquant_core::Dual::variable(vars[1].clone(), u_raw[1]);
                let sx = u0.exp();
                let e2 = (u1 * tenorquant_core::Dual::from_f64(2.0)).exp();
                let center = base.rho_df * base.rho_fx;
                let half_span = 0.95
                    * ((1.0 - base.rho_df * base.rho_df) * (1.0 - base.rho_fx * base.rho_fx))
                        .max(1e-8)
                        .sqrt();
                let tanh = (e2.clone() - tenorquant_core::Dual::from_f64(1.0))
                    / (e2 + tenorquant_core::Dual::from_f64(1.0));
                let rho_dx = tenorquant_core::Dual::from_f64(center)
                    + tanh * tenorquant_core::Dual::from_f64(half_span);

                let mut res = Vec::with_capacity(vol_pillars.len());
                for &(tm, target_v) in vol_pillars {
                    let ad_d = tenorquant_core::Dual::from_f64(base.a_dom);
                    let af_d = tenorquant_core::Dual::from_f64(base.a_for);
                    let sd_d = tenorquant_core::Dual::from_f64(base.sigma_dom);
                    let sf_d = tenorquant_core::Dual::from_f64(base.sigma_for);
                    let iv =
                        sd_d.clone() * sd_d.clone() * hw_int_b_prod(ad_d.clone(), ad_d.clone(), tm)
                            + sf_d.clone()
                                * sf_d.clone()
                                * hw_int_b_prod(af_d.clone(), af_d.clone(), tm)
                            + sx.clone() * sx.clone() * tenorquant_core::Dual::from_f64(tm)
                            + tenorquant_core::Dual::from_f64(-2.0 * base.rho_df)
                                * sd_d.clone()
                                * sf_d.clone()
                                * hw_int_b_prod(ad_d.clone(), af_d.clone(), tm)
                            + rho_dx.clone()
                                * tenorquant_core::Dual::from_f64(2.0)
                                * sd_d
                                * sx.clone()
                                * hw_int_b(ad_d, tm)
                            + tenorquant_core::Dual::from_f64(-2.0 * base.rho_fx)
                                * sf_d
                                * sx.clone()
                                * hw_int_b(af_d, tm);
                    let mod_v = (iv.max(tenorquant_core::Dual::from_f64(1e-12))
                        / tenorquant_core::Dual::from_f64(tm))
                    .sqrt()?;
                    res.push(mod_v - tenorquant_core::Dual::from_f64(target_v));
                }
                Ok(res)
            },
        )?;
        let sx = sol.parameters[0].exp();
        let e2 = (2.0 * sol.parameters[1]).exp();
        let tanh = (e2 - 1.0) / (e2 + 1.0);
        let center = base.rho_df * base.rho_fx;
        let half_span = 0.95
            * ((1.0 - base.rho_df * base.rho_df) * (1.0 - base.rho_fx * base.rho_fx))
                .max(1e-8)
                .sqrt();
        let rho_dx = center + half_span * tanh;
        let corr = ThreeFactorCorrelation::new(base.rho_df, rho_dx, base.rho_fx)?;
        Self::new(
            id,
            spot_fx,
            domestic_curve,
            foreign_curve,
            TwoCurrencyRatesFxParams {
                a_dom: base.a_dom,
                sigma_dom: base.sigma_dom,
                a_for: base.a_for,
                sigma_for: base.sigma_for,
                sigma_fx: sx,
                correlation: corr,
            },
        )
    }
}

/// Parameters for [`AssetStochasticRatesModel`] (`HY01`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AssetStochasticRatesParams<T: Real> {
    /// Continuous dividend or convenience yield $q$.
    pub dividend_or_convenience_yield: T,
    /// Asset diffusive volatility $\sigma_S > 0$.
    pub sigma_asset: T,
    /// Domestic Hull–White mean reversion $a_r > 0$.
    pub a_rate: T,
    /// Domestic short-rate volatility $\sigma_r \ge 0$.
    pub sigma_rate: T,
    /// Asset–short-rate correlation $\rho_{Sr} \in (-1, 1)$.
    pub rho_asset_rate: T,
}

/// Joint Equity-or-Commodity + `HullWhite1F` Stochastic Domestic Interest-Rates model (`HY01`).
#[derive(Clone)]
pub struct AssetStochasticRatesModel<T: Real> {
    id: ModelId,
    spot: T,
    discount_curve: Arc<dyn Curve<T>>,
    params: AssetStochasticRatesParams<T>,
}

impl<T: Real> AssetStochasticRatesModel<T> {
    /// Creates a validated [`AssetStochasticRatesModel`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot <= 0`, `sigma_asset <= 0`, `a_rate <= 0`,
    /// `sigma_rate < 0`, or `|rho_asset_rate| >= 1`.
    pub fn new(
        id: ModelId,
        spot: T,
        discount_curve: Arc<dyn Curve<T>>,
        params: AssetStochasticRatesParams<T>,
    ) -> Result<Self> {
        if spot.value() <= 0.0
            || params.sigma_asset.value() <= 0.0
            || params.a_rate.value() <= 0.0
            || params.sigma_rate.value() < 0.0
            || params.rho_asset_rate.value().abs() >= 1.0
        {
            return Err(Error::InvalidSpecification(
                "AssetStochasticRatesModel invalid parameters".into(),
            ));
        }
        Ok(Self {
            id,
            spot,
            discount_curve,
            params,
        })
    }

    /// Model identifier.
    pub fn id(&self) -> &ModelId {
        &self.id
    }

    /// Exact integrated variance of the $T$-forward asset price $F_S(t, T) = S_t e^{-q(T-t)} / P(t, T)$:
    /// $V_S(T) = \sigma_S^2 T + \sigma_r^2 \int_0^T B_r(T-u)^2\,\mathrm{d}u + 2\rho_{Sr}\sigma_S\sigma_r \int_0^T B_r(T-u)\,\mathrm{d}u$.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `maturity < 0`.
    pub fn integrated_forward_variance(&self, maturity: f64) -> Result<T> {
        if maturity < 0.0 || !maturity.is_finite() {
            return Err(Error::InvalidSpecification(
                "integrated_forward_variance requires maturity >= 0".into(),
            ));
        }
        if maturity == 0.0 {
            return Ok(T::from_f64(0.0));
        }
        let ss = self.params.sigma_asset.clone();
        let ar = self.params.a_rate.clone();
        let sr = self.params.sigma_rate.clone();
        let rho = self.params.rho_asset_rate.clone();
        let var_s = ss.clone() * ss.clone() * T::from_f64(maturity);
        let var_r = sr.clone() * sr.clone() * hw_int_b_prod(ar.clone(), ar.clone(), maturity);
        let cov_sr = T::from_f64(2.0) * rho * ss * sr * hw_int_b(ar, maturity);
        Ok((var_s + var_r + cov_sr).max(T::from_f64(1e-14)))
    }

    /// Prices a European Call or Put under stochastic domestic Hull–White short rates (`HY01`).
    ///
    /// When `sigma_rate == 0`, recovers Black–Scholes–Merton identically (`P7 exit gate`).
    ///
    /// # Errors
    ///
    /// Propagates curve, variance, or Black-76 errors.
    pub fn price_european_option(
        &self,
        option_type: OptionType,
        maturity: f64,
        strike: T,
    ) -> Result<T> {
        if maturity <= 0.0 || strike.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "AssetStochasticRatesModel::price_european_option invalid maturity or strike"
                    .into(),
            ));
        }
        let d_mat = self
            .discount_curve
            .valuation_date()
            .add_days((maturity * 365.0).round() as i32)?;
        let df = self.discount_curve.value(d_mat)?;
        let df_q =
            (-self.params.dividend_or_convenience_yield.clone() * T::from_f64(maturity)).exp();
        let fwd = self.spot.clone() * df_q / df.clone();
        let iv = self.integrated_forward_variance(maturity)?;
        let vol = (iv / T::from_f64(maturity)).sqrt()?;
        Ok(black_price(
            fwd,
            strike,
            df,
            vol,
            T::from_f64(maturity),
            option_type,
        )?)
    }
}

impl<T: Real> Model<T> for AssetStochasticRatesModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        3
    }

    fn factor_dim(&self) -> usize {
        2
    }

    fn supports(&self, engine: EngineKind) -> bool {
        matches!(engine, EngineKind::ClosedForm | EngineKind::MonteCarlo)
    }

    fn initial_state(&self) -> Vec<T> {
        let ln_s0 = self.spot.clone().ln().unwrap_or_else(|_| T::from_f64(0.0));
        vec![T::from_f64(0.0), ln_s0, T::from_f64(0.0)]
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        if state.len() < 3 || shocks.len() < 2 || out_next.len() < 3 {
            return Err(Error::InvalidSpecification(
                "AssetStochasticRatesModel::evolve_step expects state_dim=3, factor_dim=2".into(),
            ));
        }
        let base = self.discount_curve.valuation_date();
        let d0 = base.add_days((t * 365.0).round() as i32)?;
        let d1 = base.add_days(((t + dt) * 365.0).round() as i32)?;
        let f_int = (self.discount_curve.value(d0)? / self.discount_curve.value(d1)?).ln()?;

        let ar = self.params.a_rate.clone();
        let sr = self.params.sigma_rate.clone();
        let ss = self.params.sigma_asset.clone();
        let rho = self.params.rho_asset_rate.clone();
        let q = self.params.dividend_or_convenience_yield.clone();

        let t_mid = t + 0.5 * dt;
        let one_m_e = T::from_f64(1.0) - (-ar.clone() * T::from_f64(t_mid)).exp();
        let phi_r = (sr.clone() * sr.clone() / (ar.clone() * ar.clone() * T::from_f64(2.0)))
            * one_m_e.clone()
            * one_m_e;
        let er = (-ar.clone() * T::from_f64(dt)).exp();
        let std_r = sr
            * ((T::from_f64(1.0) - (-ar.clone() * T::from_f64(2.0 * dt)).exp())
                / (ar * T::from_f64(2.0)))
            .sqrt()?;
        let dw_r = T::from_f64(shocks[0]);
        let rho_comp = (T::from_f64(1.0) - rho.clone() * rho.clone())
            .max(T::from_f64(1e-12))
            .sqrt()?;
        let dw_s = rho * dw_r.clone() + rho_comp * T::from_f64(shocks[1]);

        let xr_next = state[0].clone() * er + std_r * dw_r;
        let xr_avg = T::from_f64(0.5) * (state[0].clone() + xr_next.clone());
        let int_r_step = f_int + (phi_r + xr_avg) * T::from_f64(dt);
        let ln_s_next = state[1].clone() + int_r_step.clone()
            - q * T::from_f64(dt)
            - ss.clone() * ss.clone() * T::from_f64(0.5 * dt)
            + ss * T::from_f64(dt.sqrt()) * dw_s;
        out_next[0] = xr_next;
        out_next[1] = ln_s_next;
        out_next[2] = state[2].clone() + int_r_step;
        Ok(())
    }

    fn numeraire(&self, _t: f64, state: &[T]) -> Result<T> {
        if state.len() < 3 {
            return Err(Error::InvalidSpecification(
                "AssetStochasticRatesModel::numeraire invalid state".into(),
            ));
        }
        Ok(state[2].clone().exp())
    }

    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        if state.len() < 2 {
            return Err(Error::InvalidSpecification(
                "AssetStochasticRatesModel::spot_at_state invalid state".into(),
            ));
        }
        Ok(state[1].clone().exp())
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        let d = self
            .discount_curve
            .valuation_date()
            .add_days((maturity * 365.0).round() as i32)?;
        self.discount_curve.value(d)
    }

    fn closed_form_vanilla(&self, maturity: f64, strike: T, option_type: OptionType) -> Result<T> {
        self.price_european_option(option_type, maturity, strike)
    }
}

/// Parameters for [`CreditEquityJumpToDefaultModel`] (`HY01`, Linetsky 2006 / Carr–Linetsky `JDCEV`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CreditEquityJumpToDefaultParams<T: Real> {
    /// Initial equity spot $S_0 > 0$.
    pub spot0: T,
    /// Risk-free interest rate $r$.
    pub risk_free_rate: T,
    /// Continuous dividend yield $q$.
    pub dividend_yield: T,
    /// Pre-default diffusive equity volatility $\sigma_S > 0$.
    pub sigma_equity: T,
    /// Baseline hazard intensity $h_0 \ge 0$ at $S = S_0$.
    pub base_hazard: T,
    /// Equity-credit elasticity exponent $p \ge 0$ in $h(S) = h_0 (S_0 / S)^p$ (`p == 0` => constant hazard).
    pub hazard_elasticity: f64,
}

/// Default-jump equity-credit hybrid model (`JDCEV`, `HY01`).
#[derive(Debug, Clone)]
pub struct CreditEquityJumpToDefaultModel<T: Real> {
    id: ModelId,
    params: CreditEquityJumpToDefaultParams<T>,
}

impl<T: Real> CreditEquityJumpToDefaultModel<T> {
    /// Constructs a validated [`CreditEquityJumpToDefaultModel`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot0 <= 0`, `sigma_equity <= 0`, `base_hazard < 0`,
    /// or `hazard_elasticity < 0`.
    pub fn new(id: ModelId, params: CreditEquityJumpToDefaultParams<T>) -> Result<Self> {
        if params.spot0.value() <= 0.0
            || params.sigma_equity.value() <= 0.0
            || params.base_hazard.value() < 0.0
            || !params.hazard_elasticity.is_finite()
            || params.hazard_elasticity < 0.0
        {
            return Err(Error::InvalidSpecification(
                "CreditEquityJumpToDefaultModel invalid parameters".into(),
            ));
        }
        Ok(Self { id, params })
    }

    /// Model identifier.
    pub fn id(&self) -> &ModelId {
        &self.id
    }

    /// Closed-form European option price for constant hazard (`hazard_elasticity == 0`), where
    /// default sends $S_T \to 0$ (Calls pay `0` on default; Puts pay `K` on default).
    ///
    /// # Errors
    ///
    /// Returns an error if `hazard_elasticity > 1e-12`.
    pub fn price_constant_hazard_option(
        &self,
        option_type: OptionType,
        maturity: f64,
        strike: T,
    ) -> Result<T> {
        if self.params.hazard_elasticity > 1e-12 {
            return Err(Error::InvalidSpecification(
                "price_constant_hazard_option requires hazard_elasticity == 0; use price_mc for p > 0"
                    .into(),
            ));
        }
        let r = self.params.risk_free_rate.clone();
        let q = self.params.dividend_yield.clone();
        let h = self.params.base_hazard.clone();
        let df = (-r.clone() * T::from_f64(maturity)).exp();
        let surv = (-h.clone() * T::from_f64(maturity)).exp();
        let f_pre = self.params.spot0.clone() * ((r - q + h) * T::from_f64(maturity)).exp();
        let alive_opt = surv.clone()
            * black_price(
                f_pre,
                strike.clone(),
                df.clone(),
                self.params.sigma_equity.clone(),
                T::from_f64(maturity),
                option_type,
            )?;
        match option_type {
            OptionType::Call => Ok(alive_opt),
            OptionType::Put => Ok(alive_opt + df * (T::from_f64(1.0) - surv) * strike),
        }
    }

    /// Simulates survival probability and European equity option price `(survival_prob, option_pv)`
    /// for general state-dependent hazard elasticity $p \ge 0$ (`HY01`).
    ///
    /// # Errors
    ///
    /// Propagates validation or RNG errors.
    pub fn price_mc(
        &self,
        option_type: OptionType,
        maturity: f64,
        strike: T,
        steps: usize,
        paths: usize,
        seed: u64,
    ) -> Result<(T, T)> {
        if maturity <= 0.0 || strike.value() <= 0.0 || steps < 8 || paths < 16 {
            return Err(Error::InvalidSpecification(
                "CreditEquityJumpToDefaultModel::price_mc invalid inputs".into(),
            ));
        }
        let dt = maturity / (steps as f64);
        let sqrt_dt = dt.sqrt();
        let df = (-self.params.risk_free_rate.clone() * T::from_f64(maturity)).exp();
        let mut surv_sum = T::from_f64(0.0);
        let mut opt_sum = T::from_f64(0.0);

        for p_idx in 0..paths {
            let mut rng = Pcg64::for_path(seed, p_idx as u64, steps);
            let mut s = self.params.spot0.clone();
            let mut cum_h = T::from_f64(0.0);
            for _ in 0..steps {
                let z = inverse_normal_cdf(rng.next_open_u01())?;
                let ratio = (self.params.spot0.clone() / s.clone()).max(T::from_f64(1e-4));
                let h_curr = if self.params.hazard_elasticity == 0.0 {
                    self.params.base_hazard.clone()
                } else {
                    self.params.base_hazard.clone()
                        * (ratio.ln()? * T::from_f64(self.params.hazard_elasticity))
                            .min(T::from_f64(6.0))
                            .exp()
                };
                cum_h = cum_h + h_curr.clone() * T::from_f64(dt);
                let drift = self.params.risk_free_rate.clone() - self.params.dividend_yield.clone()
                    + h_curr
                    - self.params.sigma_equity.clone()
                        * self.params.sigma_equity.clone()
                        * T::from_f64(0.5);
                s = s
                    * (drift * T::from_f64(dt)
                        + self.params.sigma_equity.clone() * T::from_f64(sqrt_dt * z))
                    .exp();
            }
            let path_surv = (-cum_h).exp();
            surv_sum = surv_sum + path_surv.clone();
            let pay = match option_type {
                OptionType::Call => path_surv * (s - strike.clone()).max(T::from_f64(0.0)),
                OptionType::Put => {
                    path_surv.clone() * (strike.clone() - s).max(T::from_f64(0.0))
                        + (T::from_f64(1.0) - path_surv) * strike.clone()
                }
            };
            opt_sum = opt_sum + pay;
        }
        let inv_p = T::from_f64(1.0 / (paths as f64));
        Ok((surv_sum * inv_p.clone(), df * opt_sum * inv_p))
    }
}
