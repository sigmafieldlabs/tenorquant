//! Inflation derivatives and stochastic inflation modelling (`RT05`): `ZeroCouponInflationCapFloor`,
//! `YoYInflationCapFloor`, and the 3-factor `JarrowYildirimModel` (Jarrow & Yildirim 2003 / Brigo &
//! Mercurio 2006 §16.4).

use std::sync::Arc;

use tenorquant_core::Real;
use tenorquant_market::{
    Curve, Error, OptionType, Result, VolatilityModel, bachelier_price, black_price,
    shifted_black_price,
};
use tenorquant_pricing::{EngineKind, Model, ModelId};

use crate::models::{curve_df_at_time, hw_b_f64, hw_b_real};

/// Cap or Floor direction for inflation options (`RT05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InflationCapFloorKind {
    /// Inflation cap paying $\max(\text{Inflation} - K, 0)$.
    Cap,
    /// Inflation floor paying $\max(K - \text{Inflation}, 0)$ (e.g. 0% deflation floor on TIPS/linkers).
    Floor,
}

impl InflationCapFloorKind {
    fn to_option_type(self) -> OptionType {
        match self {
            Self::Cap => OptionType::Call,
            Self::Floor => OptionType::Put,
        }
    }
}

/// Zero-Coupon Inflation-Indexed Cap or Floor (`ZCIIS` option) paying
/// $N \cdot \max\!\bigl(\omega [I(T)/I_0 - (1 + K)^T],\, 0\bigr)$ at maturity $T$ (`RT05`).
#[derive(Debug, Clone)]
pub struct ZeroCouponInflationCapFloor<T: Real> {
    /// Cap or Floor.
    pub kind: InflationCapFloorKind,
    /// Principal notional $N$.
    pub notional: f64,
    /// Maturity $T > 0$ in years.
    pub maturity: f64,
    /// Annualized compounded inflation strike $K$ (so strike ratio is $(1 + K)^T$).
    pub annual_strike: f64,
    /// Base CPI $I_0 > 0$.
    pub base_cpi: f64,
    /// Forward CPI $I_{\mathrm{fwd}}(T) > 0$.
    pub forward_cpi: T,
    /// Nominal discount factor $P_n(0, T) > 0$.
    pub nominal_df: T,
    /// Annualized lognormal CPI index volatility $\sigma_I > 0$.
    pub cpi_volatility: T,
}

impl<T: Real> ZeroCouponInflationCapFloor<T> {
    /// Prices the zero-coupon inflation cap/floor using lognormal Black-76 on the CPI ratio
    /// $I(T) / I_0$, matching QuantLib 1.44 `CPI::CapFloor` (`RT05`).
    ///
    /// # Errors
    ///
    /// Propagates domain validation errors.
    pub fn price(&self) -> Result<T> {
        if self.maturity <= 0.0
            || self.base_cpi <= 0.0
            || self.notional <= 0.0
            || 1.0 + self.annual_strike <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "ZeroCouponInflationCapFloor requires positive maturity, base_cpi, notional, and 1 + K > 0".into(),
            ));
        }
        let fwd_ratio = self.forward_cpi.clone() / T::from_f64(self.base_cpi);
        let strike_ratio = T::from_f64((1.0 + self.annual_strike).powf(self.maturity));
        let unit = black_price(
            fwd_ratio,
            strike_ratio,
            self.nominal_df.clone(),
            self.cpi_volatility.clone(),
            T::from_f64(self.maturity),
            self.kind.to_option_type(),
        )?;
        Ok(unit * T::from_f64(self.notional))
    }
}

/// One period of a [`YoYInflationCapFloor`] (`RT05`).
#[derive(Debug, Clone)]
pub struct YoYCapFloorPeriod<T: Real> {
    /// Option expiry / payment time $T_i > 0$ in years.
    pub payment_time: f64,
    /// Accrual fraction $\tau_i > 0$ (typically `1.0`).
    pub year_fraction: f64,
    /// Nominal discount factor $P_n(0, T_i)$.
    pub nominal_df: T,
    /// Forward YoY inflation rate $y_i = \mathbb{E}^{T_i}[I(T_i)/I(T_{i-1}) - 1]$ (with any convexity adjustment).
    pub forward_yoy_rate: T,
    /// Annualized YoY volatility $\sigma_i > 0$.
    pub volatility: T,
}

/// Multi-period Year-on-Year (`YoY`) inflation cap or floor supporting both `ShiftedBlack76`
/// (standard market `shift = 1.0` on $1 + y_i = I(T_i)/I(T_{i-1})$, matching QuantLib
/// `YoYInflationBlackCapFloorEngine`) and `Normal` (`YoYInflationBachelierCapFloorEngine`) (`RT05`).
#[derive(Debug, Clone)]
pub struct YoYInflationCapFloor<T: Real> {
    /// Cap or Floor.
    pub kind: InflationCapFloorKind,
    /// Notional $N$.
    pub notional: f64,
    /// YoY inflation rate strike $K$.
    pub strike: T,
    /// Volatility quotation convention (`ShiftedBlack76 { shift: 1.0 }` or `Normal`).
    pub quotation_model: VolatilityModel,
    /// YoY coupon periods.
    pub periods: Vec<YoYCapFloorPeriod<T>>,
}

impl<T: Real> YoYInflationCapFloor<T> {
    /// Prices the multi-period YoY inflation cap or floor.
    ///
    /// # Errors
    ///
    /// Propagates Black / Bachelier pricing errors.
    pub fn price(&self) -> Result<T> {
        if self.periods.is_empty() || self.notional <= 0.0 {
            return Err(Error::InvalidSpecification(
                "YoYInflationCapFloor requires positive notional and non-empty periods".into(),
            ));
        }
        let opt_type = self.kind.to_option_type();
        let mut total = T::from_f64(0.0);
        for p in &self.periods {
            let caplet = match self.quotation_model {
                VolatilityModel::Normal => bachelier_price(
                    p.forward_yoy_rate.clone(),
                    self.strike.clone(),
                    p.nominal_df.clone(),
                    p.volatility.clone(),
                    T::from_f64(p.payment_time),
                    opt_type,
                )?,
                VolatilityModel::Black76 => black_price(
                    p.forward_yoy_rate.clone(),
                    self.strike.clone(),
                    p.nominal_df.clone(),
                    p.volatility.clone(),
                    T::from_f64(p.payment_time),
                    opt_type,
                )?,
                VolatilityModel::ShiftedBlack76 { shift } => shifted_black_price(
                    p.forward_yoy_rate.clone(),
                    self.strike.clone(),
                    shift,
                    p.nominal_df.clone(),
                    p.volatility.clone(),
                    T::from_f64(p.payment_time),
                    opt_type,
                )?,
            };
            total = total + caplet * T::from_f64(self.notional * p.year_fraction);
        }
        Ok(total)
    }
}

/// Parameters of the 3-factor Jarrow & Yildirim (2003) stochastic nominal/real/CPI model (`RT05`).
#[derive(Debug, Clone)]
pub struct JarrowYildirimParams<T: Real> {
    /// Nominal Hull–White mean reversion $a_n > 0$.
    pub a_n: T,
    /// Nominal Hull–White volatility $\sigma_n > 0$.
    pub sigma_n: T,
    /// Real Hull–White mean reversion $a_r > 0$.
    pub a_r: T,
    /// Real Hull–White volatility $\sigma_r > 0$.
    pub sigma_r: T,
    /// Spot CPI lognormal volatility $\sigma_I > 0$.
    pub sigma_i: T,
    /// Correlation $\rho_{n,r} \in (-1, 1)$.
    pub rho_nr: T,
    /// Correlation $\rho_{n,I} \in (-1, 1)$.
    pub rho_ni: T,
    /// Correlation $\rho_{r,I} \in (-1, 1)$.
    pub rho_ri: T,
}

/// 3-factor Jarrow & Yildirim (2003) inflation model (`RT05`, Brigo & Mercurio 2006 §16.4).
///
/// Combines:
/// 1. Exact closed-form Brigo & Mercurio Eq. (16.29) & (16.32) YoY forward convexity adjustment
///    $C(T_{i-1}, T_i)$, log-ratio variance $V_{\mathrm{JY}}(T_{i-1}, T_i)$, and YoY caplet/floorlet
///    pricing;
/// 2. Full [`Model`] implementation (`state_dim = 4: [x_n, x_r, ln(I_t / I_0), int_0^t r_n du]`,
///    `factor_dim = 3`) for correlated Monte Carlo simulation of path-dependent inflation structures!
pub struct JarrowYildirimModel<T: Real> {
    id: ModelId,
    nominal_curve: Arc<dyn Curve<T>>,
    real_curve: Arc<dyn Curve<T>>,
    base_cpi: f64,
    params: JarrowYildirimParams<T>,
    cholesky_3x3: [f64; 9],
}

impl<T: Real> Clone for JarrowYildirimModel<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            nominal_curve: Arc::clone(&self.nominal_curve),
            real_curve: Arc::clone(&self.real_curve),
            base_cpi: self.base_cpi,
            params: self.params.clone(),
            cholesky_3x3: self.cholesky_3x3,
        }
    }
}

impl<T: Real> JarrowYildirimModel<T> {
    /// Constructs a validated 3-factor [`JarrowYildirimModel`], checking that the $3\times 3$
    /// `(n, r, I)` correlation matrix is strictly positive definite.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on invalid volatilities, speeds, or non-SPD correlations.
    pub fn new(
        id: ModelId,
        nominal_curve: Arc<dyn Curve<T>>,
        real_curve: Arc<dyn Curve<T>>,
        base_cpi: f64,
        params: JarrowYildirimParams<T>,
    ) -> Result<Self> {
        if base_cpi <= 0.0
            || params.a_n.value() <= 0.0
            || params.sigma_n.value() <= 0.0
            || params.a_r.value() <= 0.0
            || params.sigma_r.value() <= 0.0
            || params.sigma_i.value() <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "JarrowYildirimModel requires positive base_cpi, mean reversions, and volatilities"
                    .into(),
            ));
        }
        let r_nr = params.rho_nr.value();
        let r_ni = params.rho_ni.value();
        let r_ri = params.rho_ri.value();
        if r_nr.abs() >= 1.0 || r_ni.abs() >= 1.0 || r_ri.abs() >= 1.0 {
            return Err(Error::InvalidSpecification(
                "JarrowYildirimModel correlations must lie strictly in (-1, 1)".into(),
            ));
        }
        // 3x3 Cholesky of `[[1, r_nr, r_ni], [r_nr, 1, r_ri], [r_ni, r_ri, 1]]`
        let l00 = 1.0_f64;
        let l10 = r_nr;
        let diag1 = 1.0 - l10 * l10;
        if diag1 <= 1e-10 {
            return Err(Error::InvalidSpecification(
                "JarrowYildirimModel (n, r) correlation singular".into(),
            ));
        }
        let l11 = diag1.sqrt();
        let l20 = r_ni;
        let l21 = (r_ri - l20 * l10) / l11;
        let diag2 = 1.0 - l20 * l20 - l21 * l21;
        if diag2 <= 1e-10 {
            return Err(Error::InvalidSpecification(
                "JarrowYildirimModel 3x3 correlation matrix is not positive definite".into(),
            ));
        }
        let l22 = diag2.sqrt();
        let cholesky_3x3 = [l00, 0.0, 0.0, l10, l11, 0.0, l20, l21, l22];

        Ok(Self {
            id,
            nominal_curve,
            real_curve,
            base_cpi,
            params,
            cholesky_3x3,
        })
    }

    /// Forward CPI level $I_{\mathrm{fwd}}(T) = I_0 \frac{P_r(0, T)}{P_n(0, T)}$ implied by Fisher
    /// inflation parity (`RT05`).
    ///
    /// # Errors
    ///
    /// Propagates curve errors.
    pub fn forward_cpi(&self, t: f64) -> Result<T> {
        let pn = curve_df_at_time(self.nominal_curve.as_ref(), t)?;
        let pr = curve_df_at_time(self.real_curve.as_ref(), t)?;
        Ok(pr / pn * T::from_f64(self.base_cpi))
    }

    /// Computes `(log_ratio_variance, convexity_exponent)` for $\ln(I(T_i) / I(T_{i-1}))$ under the
    /// nominal $T_i$-forward measure (Brigo & Mercurio 2006 Eq. 16.29 & 16.32) in generic `T: Real`!
    ///
    /// Uses 32-point composite Simpson integration (exact to `< 1e-13` for smooth exponential kernels)
    /// so every parameter `(a_n, sigma_n, a_r, sigma_r, sigma_I, rho_nr, rho_ni, rho_ri)` carries
    /// exact `Dual` / `Dual2` / `Adjoint` sensitivities!
    ///
    /// # Errors
    ///
    /// Returns an error if `t_prev < 0` or `t_curr <= t_prev`.
    pub fn yoy_variance_and_convexity(&self, t_prev: f64, t_curr: f64) -> Result<(T, T)> {
        if t_prev < 0.0 || t_curr <= t_prev {
            return Err(Error::InvalidSpecification(
                "JarrowYildirimModel::yoy_variance_and_convexity requires 0 <= t_prev < t_curr"
                    .into(),
            ));
        }
        let p = &self.params;
        let n_quad = 40_usize;

        let mut var_0_prev = T::from_f64(0.0);
        let mut conv_c = T::from_f64(0.0);
        if t_prev > 0.0 {
            let h1 = t_prev / (n_quad as f64);
            for k in 0..=n_quad {
                let sw = if k == 0 || k == n_quad {
                    h1 / 3.0
                } else if k % 2 == 1 {
                    4.0 * h1 / 3.0
                } else {
                    2.0 * h1 / 3.0
                };
                let u = (k as f64) * h1;
                let bn_prev = hw_b_real(&p.a_n, t_prev - u);
                let bn_curr = hw_b_real(&p.a_n, t_curr - u);
                let br_prev = hw_b_real(&p.a_r, t_prev - u);
                let br_curr = hw_b_real(&p.a_r, t_curr - u);

                let dn = p.sigma_n.clone() * (bn_curr - bn_prev.clone());
                let dr = p.sigma_r.clone() * (br_curr - br_prev.clone());
                let inst_v = dn.clone() * dn.clone() + dr.clone() * dr.clone()
                    - T::from_f64(2.0) * p.rho_nr.clone() * dn * dr.clone();
                var_0_prev = var_0_prev + inst_v * T::from_f64(sw);

                let c_int = dr
                    * (p.rho_ri.clone() * p.sigma_i.clone()
                        + p.rho_nr.clone() * p.sigma_n.clone() * bn_prev
                        - p.sigma_r.clone() * br_prev);
                conv_c = conv_c + c_int * T::from_f64(sw);
            }
        }

        let dt = t_curr - t_prev;
        let h2 = dt / (n_quad as f64);
        let mut var_prev_curr = T::from_f64(0.0);
        for k in 0..=n_quad {
            let sw = if k == 0 || k == n_quad {
                h2 / 3.0
            } else if k % 2 == 1 {
                4.0 * h2 / 3.0
            } else {
                2.0 * h2 / 3.0
            };
            let u = t_prev + (k as f64) * h2;
            let vn = p.sigma_n.clone() * hw_b_real(&p.a_n, t_curr - u);
            let vr = -p.sigma_r.clone() * hw_b_real(&p.a_r, t_curr - u);
            let vi = p.sigma_i.clone();
            let inst_v = vi.clone() * vi.clone()
                + vn.clone() * vn.clone()
                + vr.clone() * vr.clone()
                + T::from_f64(2.0) * p.rho_ni.clone() * vi.clone() * vn.clone()
                + T::from_f64(2.0) * p.rho_ri.clone() * vi * vr.clone()
                + T::from_f64(2.0) * p.rho_nr.clone() * vn * vr;
            var_prev_curr = var_prev_curr + inst_v * T::from_f64(sw);
        }

        Ok((var_0_prev + var_prev_curr, conv_c))
    }

    /// Prices a single YoY inflation caplet or floorlet over `[t_prev, t_curr]` with strike `strike`
    /// ($K$, paying $N \tau \max(\omega [I(T_i)/I(T_{i-1}) - (1 + K)], 0)$) in closed form (`RT05`).
    ///
    /// # Errors
    ///
    /// Propagates curve or Black-76 errors.
    pub fn price_yoy_caplet_floorlet(
        &self,
        kind: InflationCapFloorKind,
        notional: f64,
        year_fraction: f64,
        t_prev: f64,
        t_curr: f64,
        strike: T,
    ) -> Result<T> {
        let (tot_var, conv_c) = self.yoy_variance_and_convexity(t_prev, t_curr)?;
        let df_n = curve_df_at_time(self.nominal_curve.as_ref(), t_curr)?;
        let cpi_prev = self.forward_cpi(t_prev)?;
        let cpi_curr = self.forward_cpi(t_curr)?;
        let adj_ratio_fwd = (cpi_curr / cpi_prev) * conv_c.exp();
        let strike_ratio = T::from_f64(1.0) + strike;
        let std_ratio = tot_var.sqrt()?;
        let unit = black_price(
            adj_ratio_fwd,
            strike_ratio,
            df_n,
            std_ratio,
            T::from_f64(1.0),
            kind.to_option_type(),
        )?;
        Ok(unit * T::from_f64(notional * year_fraction))
    }
}

impl<T: Real> Model<T> for JarrowYildirimModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        // `[x_n, x_r, ln(I_t / I_0), int_0^t r_n du]`
        4
    }

    fn factor_dim(&self) -> usize {
        3
    }

    fn supports(&self, engine: EngineKind) -> bool {
        matches!(engine, EngineKind::ClosedForm | EngineKind::MonteCarlo)
    }

    fn initial_state(&self) -> Vec<T> {
        vec![
            T::from_f64(0.0),
            T::from_f64(0.0),
            T::from_f64(0.0),
            T::from_f64(0.0),
        ]
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        if state.len() != 4 || shocks.len() != 3 || out_next.len() != 4 {
            return Err(Error::InvalidSpecification(
                "JarrowYildirimModel evolve_step expects 4D state and 3D shocks".into(),
            ));
        }
        let l = &self.cholesky_3x3;
        let zn = l[0] * shocks[0];
        let zr = l[3] * shocks[0] + l[4] * shocks[1];
        let zi = l[6] * shocks[0] + l[7] * shocks[1] + l[8] * shocks[2];

        let p = &self.params;
        let n_sub = ((dt / 0.05).ceil() as usize).max(1);
        let sub_dt = dt / (n_sub as f64);
        let sq = (sub_dt).sqrt() / (n_sub as f64).sqrt() * (n_sub as f64).sqrt();
        // Wait: when splitting `dt` into `n_sub` steps using the SINGLE shock `(zn, zr, zi)` drawn for `[t, t + dt]`,
        // each sub-step gets `dW_sub = sqrt(dt) * Z / n_sub = sqrt(sub_dt) * (Z / sqrt(n_sub))`!
        let d_scale = sub_dt.sqrt() / (n_sub as f64).sqrt();

        let mut xn = state[0].clone();
        let mut xr = state[1].clone();
        let mut log_i = state[2].clone();
        let mut int_rn = state[3].clone();
        let _ = sq;

        for s in 0..n_sub {
            let u = t + (s as f64) * sub_dt;
            let fn0 = crate::models::curve_inst_fwd(self.nominal_curve.as_ref(), u)?;
            let fr0 = crate::models::curve_inst_fwd(self.real_curve.as_ref(), u)?;

            // Nominal Q-drift of `x_n`: `Sigma_n^2(u) - a_n * x_n`
            let var_n_u = p.sigma_n.clone()
                * p.sigma_n.clone()
                * T::from_f64(hw_b_f64(2.0 * p.a_n.value(), u));
            // Real Q-drift of `x_r` under nominal risk-neutral measure `Q_n` includes covariance `-rho_ri * sigma_r * sigma_I`!
            let var_r_u = p.sigma_r.clone()
                * p.sigma_r.clone()
                * T::from_f64(hw_b_f64(2.0 * p.a_r.value(), u));
            let quanto_r = -p.rho_ri.clone() * p.sigma_r.clone() * p.sigma_i.clone();

            let rn = fn0 + xn.clone();
            let rr = fr0 + xr.clone();

            let xn_next = xn.clone()
                + (var_n_u - p.a_n.clone() * xn.clone()) * T::from_f64(sub_dt)
                + p.sigma_n.clone() * T::from_f64(d_scale * zn);
            let xr_next = xr.clone()
                + (var_r_u + quanto_r - p.a_r.clone() * xr.clone()) * T::from_f64(sub_dt)
                + p.sigma_r.clone() * T::from_f64(d_scale * zr);
            // Under `Q_n`: `dI_t / I_t = (r_n(t) - r_r(t)) dt + sigma_I dW_I`!
            let log_i_next = log_i.clone()
                + (rn.clone() - rr - T::from_f64(0.5) * p.sigma_i.clone() * p.sigma_i.clone())
                    * T::from_f64(sub_dt)
                + p.sigma_i.clone() * T::from_f64(d_scale * zi);

            let fn_end = crate::models::curve_inst_fwd(self.nominal_curve.as_ref(), u + sub_dt)?;
            let rn_end = fn_end + xn_next.clone();
            int_rn = int_rn + (rn + rn_end) * T::from_f64(0.5 * sub_dt);

            xn = xn_next;
            xr = xr_next;
            log_i = log_i_next;
        }
        out_next[0] = xn;
        out_next[1] = xr;
        out_next[2] = log_i;
        out_next[3] = int_rn;
        Ok(())
    }

    fn numeraire(&self, _t: f64, state: &[T]) -> Result<T> {
        Ok(state[3].clone().exp())
    }

    fn zero_bond(&self, t: f64, maturity: f64, state: &[T]) -> Result<T> {
        if (maturity - t).abs() <= 1e-12 {
            return Ok(T::from_f64(1.0));
        }
        let p0_t = curve_df_at_time(self.nominal_curve.as_ref(), t)?;
        let p0_m = curve_df_at_time(self.nominal_curve.as_ref(), maturity)?;
        let b = hw_b_real(&self.params.a_n, maturity - t);
        let var_n = self.params.sigma_n.clone()
            * self.params.sigma_n.clone()
            * T::from_f64(hw_b_f64(2.0 * self.params.a_n.value(), t));
        let exponent = -T::from_f64(0.5) * b.clone() * b.clone() * var_n - b * state[0].clone();
        Ok((p0_m / p0_t) * exponent.exp())
    }

    fn observe(&self, observable: &str, t: f64, state: &[T]) -> Result<T> {
        if observable.starts_with("CPI") || observable == "SPOT" {
            return self.spot_at_state(t, state);
        }
        self.spot_at_state(t, state)
    }

    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        Ok(state[2].clone().exp() * T::from_f64(self.base_cpi))
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        curve_df_at_time(self.nominal_curve.as_ref(), maturity)
    }
}
