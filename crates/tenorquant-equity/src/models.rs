//! Equity stochastic, local, local-stochastic, and Merton (1976) jump-diffusion models with
//! discrete cash/proportional ex-dividend support and vanilla recovery (`EQ05`).

use std::sync::Arc;

use tenorquant_core::{Pcg64, Real, inverse_normal_cdf};
use tenorquant_market::{Curve, Error, OptionType, Result, black_price};
use tenorquant_pricing::{DiscreteDividendJump, EngineKind, Model, ModelId, Pde1DCoefficients};

use crate::EquitySsviSurface;

fn apply_ex_dividends_on_spot<T: Real>(
    mut spot: T,
    t0: f64,
    t1: f64,
    dividends: &[DiscreteDividendJump<f64>],
) -> T {
    for d in dividends {
        if d.time > t0 + 1e-12 && d.time <= t1 + 1e-12 {
            spot = (spot * T::from_f64(1.0 - d.proportional_yield) - T::from_f64(d.cash_amount))
                .max(T::from_f64(1e-8));
        }
    }
    spot
}

fn cont_rate_over<T: Real>(curve: &Arc<dyn Curve<T>>, t0: f64, t1: f64) -> Result<T> {
    let base = curve.valuation_date();
    let days0 = (t0 * 365.0).round() as i32;
    let days1 = ((t1 * 365.0).round() as i32).max(days0 + 1);
    let d0 = base.add_days(days0)?;
    let d1 = base.add_days(days1)?;
    let ratio = curve.value(d0)? / curve.value(d1)?;
    let span_years = f64::from(days1 - days0) / 365.0;
    Ok(ratio.ln()? / T::from_f64(span_years))
}

// ---------------------------------------------------------------------------
// 1. Equity Black-Scholes-Merton Model with Discrete Ex-Dividend Jumps (`EQ05`)
// ---------------------------------------------------------------------------

/// Black–Scholes–Merton equity model supporting discount + dividend/borrow curves and discrete
/// cash/proportional ex-dividend jumps (`EQ05`).
#[derive(Clone)]
pub struct EquityBlackScholesModel<T: Real> {
    id: ModelId,
    spot: T,
    discount_curve: Arc<dyn Curve<T>>,
    carry_leakage_curve: Arc<dyn Curve<T>>,
    volatility: T,
    discrete_dividends: Vec<DiscreteDividendJump<f64>>,
}

impl<T: Real> EquityBlackScholesModel<T> {
    /// Creates a validated [`EquityBlackScholesModel`].
    ///
    /// `carry_leakage_curve` represents $D_{q+b}(t) = \exp(-\int_0^t (q_s + b_s)\,\mathrm{d}s)$.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot <= 0` or `volatility <= 0`.
    pub fn new(
        id: ModelId,
        spot: T,
        discount_curve: Arc<dyn Curve<T>>,
        carry_leakage_curve: Arc<dyn Curve<T>>,
        volatility: T,
        discrete_dividends: Vec<DiscreteDividendJump<f64>>,
    ) -> Result<Self> {
        if !spot.value().is_finite()
            || spot.value() <= 0.0
            || !volatility.value().is_finite()
            || volatility.value() <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "EquityBlackScholesModel requires positive spot and volatility".into(),
            ));
        }
        Ok(Self {
            id,
            spot,
            discount_curve,
            carry_leakage_curve,
            volatility,
            discrete_dividends,
        })
    }

    /// Prepaid (escrowed) forward at `maturity` $T$.
    ///
    /// # Errors
    ///
    /// Propagates curve or negative escrowed-spot errors.
    pub fn forward(&self, maturity: f64) -> Result<T> {
        let base = self.discount_curve.valuation_date();
        let mat_d = base.add_days((maturity * 365.0).round() as i32)?;
        let df_r = self.discount_curve.value(mat_d)?;
        let df_q = self.carry_leakage_curve.value(mat_d)?;
        let mut prop = 1.0_f64;
        let mut cash_pv = T::from_f64(0.0);
        for d in &self.discrete_dividends {
            if d.time > 1e-10 && d.time <= maturity + 1e-10 {
                prop *= 1.0 - d.proportional_yield;
                let ex_d = base.add_days((d.time * 365.0).round() as i32)?;
                cash_pv = cash_pv + T::from_f64(d.cash_amount) * self.discount_curve.value(ex_d)?;
            }
        }
        let prepaid = self.spot.clone() * T::from_f64(prop) - cash_pv;
        if prepaid.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "escrowed discrete dividends exceed equity spot".into(),
            ));
        }
        Ok(prepaid * df_q / df_r)
    }
}

impl<T: Real> Model<T> for EquityBlackScholesModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        1
    }

    fn factor_dim(&self) -> usize {
        1
    }

    fn supports(&self, engine: EngineKind) -> bool {
        matches!(
            engine,
            EngineKind::ClosedForm
                | EngineKind::FourierCos
                | EngineKind::FourierCarrMadan
                | EngineKind::Pde1D
                | EngineKind::MonteCarlo
        )
    }

    fn initial_state(&self) -> Vec<T> {
        vec![self.spot.clone()]
    }

    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        Ok(state[0].clone())
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        let r = cont_rate_over(&self.discount_curve, t, t + dt)?;
        let q = cont_rate_over(&self.carry_leakage_curve, t, t + dt)?;
        let vol = self.volatility.clone();
        let drift = (r - q - T::from_f64(0.5) * vol.clone() * vol.clone()) * T::from_f64(dt);
        let diff = vol * T::from_f64(dt.sqrt() * shocks[0]);
        let s_cont = state[0].clone() * (drift + diff).exp();
        out_next[0] = apply_ex_dividends_on_spot(s_cont, t, t + dt, &self.discrete_dividends);
        Ok(())
    }

    fn numeraire(&self, t: f64, _state: &[T]) -> Result<T> {
        let d = self
            .discount_curve
            .valuation_date()
            .add_days((t * 365.0).round() as i32)?;
        Ok(T::from_f64(1.0) / self.discount_curve.value(d)?)
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        let d = self
            .discount_curve
            .valuation_date()
            .add_days((maturity * 365.0).round() as i32)?;
        self.discount_curve.value(d)
    }

    fn closed_form_vanilla(&self, maturity: f64, strike: T, option_type: OptionType) -> Result<T> {
        let fwd = self.forward(maturity)?;
        let df = self.discount_factor_0(maturity)?;
        Ok(black_price(
            fwd,
            strike,
            df,
            self.volatility.clone(),
            T::from_f64(maturity),
            option_type,
        )?)
    }

    fn cumulant_bounds(&self, maturity: f64, trunc_std: f64) -> Result<(f64, f64)> {
        let std = self.volatility.value() * maturity.max(1e-6).sqrt();
        let w = (trunc_std * std).max(0.5);
        Ok((-w, w))
    }

    fn characteristic_function(&self, maturity: f64, u_re: f64, u_im: f64) -> Result<(T, T)> {
        let fwd = self.forward(maturity)?;
        let var = self.volatility.clone() * self.volatility.clone() * T::from_f64(maturity);
        let mu = (fwd / self.spot.clone()).ln()? - T::from_f64(0.5) * var.clone();
        let exp_re = -mu.clone() * T::from_f64(u_im)
            - T::from_f64(0.5 * (u_re * u_re - u_im * u_im)) * var.clone();
        let exp_im = mu * T::from_f64(u_re) - T::from_f64(u_re * u_im) * var;
        let mag = exp_re.exp();
        Ok((mag.clone() * exp_im.clone().cos(), mag * exp_im.sin()))
    }

    fn pde_1d_grid_bounds(&self, maturity: f64, std_devs: f64) -> Result<(f64, f64)> {
        let w = (std_devs * self.volatility.value() * maturity.max(1e-6).sqrt()).max(0.75);
        Ok((-w, w))
    }

    fn pde_1d_spot(&self, _t: f64, x: f64) -> Result<T> {
        Ok(self.spot.clone() * T::from_f64(x.exp()))
    }

    fn pde_1d_state_from_spot(&self, _t: f64, spot: f64) -> Result<f64> {
        if spot <= 0.0 {
            return Err(Error::InvalidSpecification(
                "PDE spot barrier must be positive".into(),
            ));
        }
        Ok((spot / self.spot.value()).ln())
    }

    fn pde_1d_coefficients(&self, t: f64, _x: f64) -> Result<Pde1DCoefficients<T>> {
        let r = cont_rate_over(&self.discount_curve, t, t + 1e-3)?;
        let q = cont_rate_over(&self.carry_leakage_curve, t, t + 1e-3)?;
        let s2 = self.volatility.clone() * self.volatility.clone();
        Ok(Pde1DCoefficients {
            drift: r.clone() - q - T::from_f64(0.5) * s2.clone(),
            diffusion_sq: s2,
            short_rate: r,
        })
    }
}

// ---------------------------------------------------------------------------
// 2. Gatheral–Jacquier SSVI Dupire Local Volatility Model (`EQ05`)
// ---------------------------------------------------------------------------

/// Dupire local volatility model extracted analytically from an arbitrage-free [`EquitySsviSurface`]
/// with discrete ex-dividend jump support (`EQ05`).
#[derive(Clone)]
pub struct EquityDupireLocalVol<T: Real> {
    id: ModelId,
    spot: T,
    discount_curve: Arc<dyn Curve<T>>,
    carry_leakage_curve: Arc<dyn Curve<T>>,
    surface: EquitySsviSurface<T>,
    discrete_dividends: Vec<DiscreteDividendJump<f64>>,
}

impl<T: Real> EquityDupireLocalVol<T> {
    /// Creates an [`EquityDupireLocalVol`] model from a calibrated [`EquitySsviSurface`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot <= 0`.
    pub fn new(
        id: ModelId,
        spot: T,
        discount_curve: Arc<dyn Curve<T>>,
        carry_leakage_curve: Arc<dyn Curve<T>>,
        surface: EquitySsviSurface<T>,
        discrete_dividends: Vec<DiscreteDividendJump<f64>>,
    ) -> Result<Self> {
        if !spot.value().is_finite() || spot.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "EquityDupireLocalVol spot must be positive".into(),
            ));
        }
        Ok(Self {
            id,
            spot,
            discount_curve,
            carry_leakage_curve,
            surface,
            discrete_dividends,
        })
    }

    /// Evaluates local volatility $\sigma_{\mathrm{loc}}(t, S)$ at `(t, spot_level)`.
    ///
    /// # Errors
    ///
    /// Propagates surface or domain errors.
    pub fn local_volatility(&self, t: f64, spot_level: T) -> Result<T> {
        let t_eff = t.max(0.02);
        let dt = 0.005_f64;
        let base = self.discount_curve.valuation_date();
        let d_cur = base.add_days((t_eff * 365.0).round() as i32)?;
        let d_up = base.add_days(((t_eff + dt) * 365.0).round().max(1.0) as i32)?;
        let df_r = self.discount_curve.value(d_cur)?;
        let df_q = self.carry_leakage_curve.value(d_cur)?;
        let fwd = self.spot.clone() * df_q / df_r;
        let k_val = (spot_level.value().max(1e-6) / fwd.value().max(1e-6)).ln();

        let strike_cur = fwd.clone() * T::from_f64(k_val.exp());
        let iv_cur = self.surface.volatility(d_cur, fwd.clone(), strike_cur)?;
        let w_cur = iv_cur.clone() * iv_cur * T::from_f64(t_eff);

        let df_r_up = self.discount_curve.value(d_up)?;
        let df_q_up = self.carry_leakage_curve.value(d_up)?;
        let fwd_up = self.spot.clone() * df_q_up / df_r_up;
        let strike_up = fwd_up.clone() * T::from_f64(k_val.exp());
        let iv_up = self.surface.volatility(d_up, fwd_up, strike_up)?;
        let actual_dt =
            ((d_up.days_since_epoch() - d_cur.days_since_epoch()).max(1) as f64) / 365.0;
        let w_up = iv_up.clone() * iv_up * T::from_f64(t_eff + actual_dt);
        let dw_dt = ((w_up - w_cur.clone()) / T::from_f64(actual_dt)).max(T::from_f64(1e-5));

        let dk = 0.01_f64;
        let iv_kp = self.surface.volatility(
            d_cur,
            fwd.clone(),
            fwd.clone() * T::from_f64((k_val + dk).exp()),
        )?;
        let iv_km =
            self.surface
                .volatility(d_cur, fwd.clone(), fwd * T::from_f64((k_val - dk).exp()))?;
        let w_kp = iv_kp.clone() * iv_kp * T::from_f64(t_eff);
        let w_km = iv_km.clone() * iv_km * T::from_f64(t_eff);
        let dw_dk = (w_kp.clone() - w_km.clone()) / T::from_f64(2.0 * dk);
        let d2w_dk2 = (w_kp - T::from_f64(2.0) * w_cur.clone() + w_km) / T::from_f64(dk * dk);

        let k_t = T::from_f64(k_val);
        let w_safe = w_cur.max(T::from_f64(1e-6));
        let kw = k_t / w_safe.clone();
        let denom = T::from_f64(1.0) - kw.clone() * dw_dk.clone()
            + T::from_f64(0.25)
                * (T::from_f64(-0.25) - T::from_f64(1.0) / w_safe + kw.clone() * kw)
                * dw_dk.clone()
                * dw_dk
            + T::from_f64(0.5) * d2w_dk2;
        let loc_var = (dw_dt / denom.max(T::from_f64(0.05)))
            .max(T::from_f64(1e-4))
            .min(T::from_f64(4.0));
        Ok(loc_var.sqrt()?)
    }
}

impl<T: Real> Model<T> for EquityDupireLocalVol<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        1
    }

    fn factor_dim(&self) -> usize {
        1
    }

    fn supports(&self, engine: EngineKind) -> bool {
        matches!(engine, EngineKind::Pde1D | EngineKind::MonteCarlo)
    }

    fn initial_state(&self) -> Vec<T> {
        vec![self.spot.clone()]
    }

    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        Ok(state[0].clone())
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        let r = cont_rate_over(&self.discount_curve, t, t + dt)?;
        let q = cont_rate_over(&self.carry_leakage_curve, t, t + dt)?;
        let lv = self.local_volatility(t + 0.5 * dt, state[0].clone())?;
        let drift = (r - q - T::from_f64(0.5) * lv.clone() * lv.clone()) * T::from_f64(dt);
        let diff = lv * T::from_f64(dt.sqrt() * shocks[0]);
        let s_cont = state[0].clone() * (drift + diff).exp();
        out_next[0] = apply_ex_dividends_on_spot(s_cont, t, t + dt, &self.discrete_dividends);
        Ok(())
    }

    fn numeraire(&self, t: f64, _state: &[T]) -> Result<T> {
        let d = self
            .discount_curve
            .valuation_date()
            .add_days((t * 365.0).round() as i32)?;
        Ok(T::from_f64(1.0) / self.discount_curve.value(d)?)
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        let d = self
            .discount_curve
            .valuation_date()
            .add_days((maturity * 365.0).round() as i32)?;
        self.discount_curve.value(d)
    }

    fn pde_1d_grid_bounds(&self, maturity: f64, std_devs: f64) -> Result<(f64, f64)> {
        let atm = self
            .local_volatility(0.5 * maturity, self.spot.clone())?
            .value();
        let w = (std_devs * atm * maturity.max(1e-6).sqrt()).max(0.75);
        Ok((-w, w))
    }

    fn pde_1d_spot(&self, _t: f64, x: f64) -> Result<T> {
        Ok(self.spot.clone() * T::from_f64(x.exp()))
    }

    fn pde_1d_state_from_spot(&self, _t: f64, spot: f64) -> Result<f64> {
        Ok((spot.max(1e-8) / self.spot.value()).ln())
    }

    fn pde_1d_coefficients(&self, t: f64, x: f64) -> Result<Pde1DCoefficients<T>> {
        let r = cont_rate_over(&self.discount_curve, t, t + 1e-3)?;
        let q = cont_rate_over(&self.carry_leakage_curve, t, t + 1e-3)?;
        let lv = self.local_volatility(t, self.spot.clone() * T::from_f64(x.exp()))?;
        let s2 = lv.clone() * lv;
        Ok(Pde1DCoefficients {
            drift: r.clone() - q - T::from_f64(0.5) * s2.clone(),
            diffusion_sq: s2,
            short_rate: r,
        })
    }
}

// ---------------------------------------------------------------------------
// 3. Equity Heston Stochastic Volatility & LSV Models (`EQ05`)
// ---------------------------------------------------------------------------

/// Heston (1993) stochastic-volatility parameters (`EQ05`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EquityHestonParams {
    /// Initial instantaneous variance $v_0 > 0$.
    pub v0: f64,
    /// Mean-reversion speed $\kappa > 0$.
    pub kappa: f64,
    /// Long-run variance $\theta > 0$.
    pub theta: f64,
    /// Vol-of-variance $\xi > 0$.
    pub xi: f64,
    /// Spot-variance correlation $\rho \in (-1, 1)$.
    pub rho: f64,
}

impl EquityHestonParams {
    /// Validates positivity and $|\rho| < 1$.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on invalid parameters.
    pub fn validate(&self) -> Result<()> {
        if !self.v0.is_finite()
            || self.v0 <= 0.0
            || !self.kappa.is_finite()
            || self.kappa <= 0.0
            || !self.theta.is_finite()
            || self.theta <= 0.0
            || !self.xi.is_finite()
            || self.xi <= 0.0
            || !self.rho.is_finite()
            || self.rho.abs() >= 1.0
        {
            return Err(Error::InvalidSpecification(
                "invalid EquityHestonParams".into(),
            ));
        }
        Ok(())
    }
}

fn c_add<T: Real>(a: (T, T), b: (T, T)) -> (T, T) {
    (a.0 + b.0, a.1 + b.1)
}
fn c_sub<T: Real>(a: (T, T), b: (T, T)) -> (T, T) {
    (a.0 - b.0, a.1 - b.1)
}
fn c_mul<T: Real>(a: (T, T), b: (T, T)) -> (T, T) {
    (
        a.0.clone() * b.0.clone() - a.1.clone() * b.1.clone(),
        a.0 * b.1 + a.1 * b.0,
    )
}
fn c_div<T: Real>(a: (T, T), b: (T, T)) -> (T, T) {
    let den = (b.0.clone() * b.0.clone() + b.1.clone() * b.1.clone()).max(T::from_f64(1e-30));
    (
        (a.0.clone() * b.0.clone() + a.1.clone() * b.1.clone()) / den.clone(),
        (a.1 * b.0 - a.0 * b.1) / den,
    )
}
fn c_exp<T: Real>(z: (T, T)) -> (T, T) {
    let r = z.0.exp();
    (r.clone() * z.1.clone().cos(), r * z.1.sin())
}
fn c_ln<T: Real>(z: (T, T)) -> Result<(T, T)> {
    let mag = (z.0.clone() * z.0.clone() + z.1.clone() * z.1.clone())
        .max(T::from_f64(1e-30))
        .sqrt()?;
    let arg = z.1.atan2(z.0);
    Ok((mag.ln()?, arg))
}
fn c_sqrt<T: Real>(z: (T, T)) -> Result<(T, T)> {
    let mag = (z.0.clone() * z.0.clone() + z.1.clone() * z.1.clone()).sqrt()?;
    let re = (T::from_f64(0.5) * (mag.clone() + z.0.clone()))
        .max(T::from_f64(0.0))
        .sqrt()?;
    let im_mag = (T::from_f64(0.5) * (mag - z.0))
        .max(T::from_f64(0.0))
        .sqrt()?;
    let im = if z.1.value() >= 0.0 { im_mag } else { -im_mag };
    Ok((re, im))
}

/// Equity Heston (1993) stochastic-volatility model using the Albrecher et al. (2007) Little-Heston-Trap
/// characteristic function and full-truncation Monte Carlo with discrete ex-dividend jumps (`EQ05`).
#[derive(Clone)]
pub struct EquityHestonModel<T: Real> {
    id: ModelId,
    spot: T,
    discount_curve: Arc<dyn Curve<T>>,
    carry_leakage_curve: Arc<dyn Curve<T>>,
    params: EquityHestonParams,
    discrete_dividends: Vec<DiscreteDividendJump<f64>>,
}

impl<T: Real> EquityHestonModel<T> {
    /// Creates a validated [`EquityHestonModel`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot <= 0` or `params` are invalid.
    pub fn new(
        id: ModelId,
        spot: T,
        discount_curve: Arc<dyn Curve<T>>,
        carry_leakage_curve: Arc<dyn Curve<T>>,
        params: EquityHestonParams,
        discrete_dividends: Vec<DiscreteDividendJump<f64>>,
    ) -> Result<Self> {
        if !spot.value().is_finite() || spot.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "EquityHestonModel spot must be positive".into(),
            ));
        }
        params.validate()?;
        Ok(Self {
            id,
            spot,
            discount_curve,
            carry_leakage_curve,
            params,
            discrete_dividends,
        })
    }

    fn forward_at(&self, maturity: f64) -> Result<T> {
        let base = self.discount_curve.valuation_date();
        let mat_d = base.add_days((maturity * 365.0).round() as i32)?;
        let df_r = self.discount_curve.value(mat_d)?;
        let df_q = self.carry_leakage_curve.value(mat_d)?;
        let mut prop = 1.0_f64;
        let mut cash_pv = T::from_f64(0.0);
        for d in &self.discrete_dividends {
            if d.time > 1e-10 && d.time <= maturity + 1e-10 {
                prop *= 1.0 - d.proportional_yield;
                let ex_d = base.add_days((d.time * 365.0).round() as i32)?;
                cash_pv = cash_pv + T::from_f64(d.cash_amount) * self.discount_curve.value(ex_d)?;
            }
        }
        let prepaid = self.spot.clone() * T::from_f64(prop) - cash_pv;
        if prepaid.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "escrowed dividends exceed spot in EquityHestonModel".into(),
            ));
        }
        Ok(prepaid * df_q / df_r)
    }
}

impl<T: Real> Model<T> for EquityHestonModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        2
    }

    fn factor_dim(&self) -> usize {
        2
    }

    fn supports(&self, engine: EngineKind) -> bool {
        matches!(
            engine,
            EngineKind::ClosedForm
                | EngineKind::FourierCos
                | EngineKind::FourierCarrMadan
                | EngineKind::MonteCarlo
        )
    }

    fn initial_state(&self) -> Vec<T> {
        vec![self.spot.clone(), T::from_f64(self.params.v0)]
    }

    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        Ok(state[0].clone())
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        let r = cont_rate_over(&self.discount_curve, t, t + dt)?;
        let q = cont_rate_over(&self.carry_leakage_curve, t, t + dt)?;
        let v_pos = state[1].clone().max(T::from_f64(0.0));
        let root_v = v_pos.clone().sqrt()?;
        let rho = self.params.rho;
        let z1 = shocks[0];
        let z2 = rho * z1 + (1.0 - rho * rho).sqrt() * shocks[1];
        let s_cont = state[0].clone()
            * ((r - q - T::from_f64(0.5) * v_pos.clone()) * T::from_f64(dt)
                + root_v.clone() * T::from_f64(dt.sqrt() * z1))
            .exp();
        out_next[0] = apply_ex_dividends_on_spot(s_cont, t, t + dt, &self.discrete_dividends);
        out_next[1] = (state[1].clone()
            + T::from_f64(self.params.kappa)
                * (T::from_f64(self.params.theta) - v_pos)
                * T::from_f64(dt)
            + T::from_f64(self.params.xi) * root_v * T::from_f64(dt.sqrt() * z2))
        .max(T::from_f64(1e-8));
        Ok(())
    }

    fn numeraire(&self, t: f64, _state: &[T]) -> Result<T> {
        let d = self
            .discount_curve
            .valuation_date()
            .add_days((t * 365.0).round() as i32)?;
        Ok(T::from_f64(1.0) / self.discount_curve.value(d)?)
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        let d = self
            .discount_curve
            .valuation_date()
            .add_days((maturity * 365.0).round() as i32)?;
        self.discount_curve.value(d)
    }

    fn cumulant_bounds(&self, maturity: f64, trunc_std: f64) -> Result<(f64, f64)> {
        let eff_vol = self.params.v0.max(self.params.theta).sqrt() + 0.5 * self.params.xi;
        let w = (trunc_std * eff_vol * maturity.max(1e-6).sqrt()).max(0.75);
        Ok((-w, w))
    }

    fn closed_form_vanilla(&self, maturity: f64, strike: T, option_type: OptionType) -> Result<T> {
        let cos = tenorquant_pricing::CosEngine {
            expansion_terms: 160,
            truncation_std_devs: 12.0,
        };
        cos.price_european(self, maturity, strike, option_type)
    }

    fn characteristic_function(&self, maturity: f64, u_re: f64, u_im: f64) -> Result<(T, T)> {
        let fwd = self.forward_at(maturity)?;
        let log_f_over_s = (fwd / self.spot.clone()).ln()?;
        let u = (T::from_f64(u_re), T::from_f64(u_im));
        let i_u = (-u.1.clone(), u.0.clone());
        let xi = T::from_f64(self.params.xi);
        let kappa = T::from_f64(self.params.kappa);
        let rho = T::from_f64(self.params.rho);
        let theta = T::from_f64(self.params.theta);
        let v0 = T::from_f64(self.params.v0);
        let tau = T::from_f64(maturity);

        let beta = (
            kappa.clone() - rho.clone() * xi.clone() * i_u.0.clone(),
            -rho * xi.clone() * i_u.1.clone(),
        );
        let u2 = c_mul(u.clone(), u);
        let u2_plus_iu = c_add(u2, i_u.clone());
        let xi2 = xi.clone() * xi;
        let d = c_sqrt(c_add(
            c_mul(beta.clone(), beta.clone()),
            (xi2.clone() * u2_plus_iu.0, xi2.clone() * u2_plus_iu.1),
        ))?;

        // Little Heston Trap: g = (beta - d) / (beta + d)
        let b_minus_d = c_sub(beta.clone(), d.clone());
        let b_plus_d = c_add(beta, d.clone());
        let g = c_div(b_minus_d.clone(), b_plus_d);
        let exp_neg_dt = c_exp((-d.0 * tau.clone(), -d.1 * tau.clone()));
        let one = (T::from_f64(1.0), T::from_f64(0.0));
        let g_exp = c_mul(g.clone(), exp_neg_dt.clone());
        let ln_term = c_ln(c_div(
            c_sub(one.clone(), g_exp.clone()),
            c_sub(one.clone(), g),
        ))?;

        let kt_over_xi2 = kappa * theta / xi2.clone();
        let c_term = (
            kt_over_xi2.clone()
                * (b_minus_d.0.clone() * tau.clone() - T::from_f64(2.0) * ln_term.0),
            kt_over_xi2 * (b_minus_d.1.clone() * tau - T::from_f64(2.0) * ln_term.1),
        );
        let d_term = c_mul(
            (b_minus_d.0 / xi2.clone(), b_minus_d.1 / xi2),
            c_div(c_sub(one.clone(), exp_neg_dt), c_sub(one, g_exp)),
        );
        let drift_iu = (i_u.0 * log_f_over_s.clone(), i_u.1 * log_f_over_s);
        let vd = (d_term.0 * v0.clone(), d_term.1 * v0);
        Ok(c_exp(c_add(drift_iu, c_add(c_term, vd))))
    }
}

/// Equity Local-Stochastic Volatility (`LSV`) model combining [`EquityDupireLocalVol`] leverage
/// scaling with Heston stochastic variance (`EQ05`).
#[derive(Clone)]
pub struct EquityLocalStochasticVol<T: Real> {
    id: ModelId,
    dupire: EquityDupireLocalVol<T>,
    heston_params: EquityHestonParams,
}

impl<T: Real> EquityLocalStochasticVol<T> {
    /// Creates a calibrated [`EquityLocalStochasticVol`] model over `dupire` and `heston_params`.
    ///
    /// # Errors
    ///
    /// Propagates `heston_params` validation errors.
    pub fn new(
        id: ModelId,
        dupire: EquityDupireLocalVol<T>,
        heston_params: EquityHestonParams,
    ) -> Result<Self> {
        heston_params.validate()?;
        Ok(Self {
            id,
            dupire,
            heston_params,
        })
    }

    fn expected_heston_var(&self, t: f64) -> f64 {
        let p = &self.heston_params;
        p.theta + (p.v0 - p.theta) * (-p.kappa * t.max(0.0)).exp()
    }
}

impl<T: Real> Model<T> for EquityLocalStochasticVol<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        2
    }

    fn factor_dim(&self) -> usize {
        2
    }

    fn supports(&self, engine: EngineKind) -> bool {
        matches!(engine, EngineKind::MonteCarlo)
    }

    fn initial_state(&self) -> Vec<T> {
        vec![self.dupire.spot.clone(), T::from_f64(self.heston_params.v0)]
    }

    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        Ok(state[0].clone())
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        let r = cont_rate_over(&self.dupire.discount_curve, t, t + dt)?;
        let q = cont_rate_over(&self.dupire.carry_leakage_curve, t, t + dt)?;
        let v_pos = state[1].clone().max(T::from_f64(1e-8));
        let root_v = v_pos.clone().sqrt()?;
        let lv = self
            .dupire
            .local_volatility(t + 0.5 * dt, state[0].clone())?;
        let ev_bar = self.expected_heston_var(t + 0.5 * dt).max(1e-8).sqrt();
        let leverage = lv / T::from_f64(ev_bar);
        let eff_vol = (leverage * root_v.clone()).min(T::from_f64(2.5));

        let rho = self.heston_params.rho;
        let z1 = shocks[0];
        let z2 = rho * z1 + (1.0 - rho * rho).sqrt() * shocks[1];
        let s_cont = state[0].clone()
            * ((r - q - T::from_f64(0.5) * eff_vol.clone() * eff_vol.clone()) * T::from_f64(dt)
                + eff_vol * T::from_f64(dt.sqrt() * z1))
            .exp();
        out_next[0] =
            apply_ex_dividends_on_spot(s_cont, t, t + dt, &self.dupire.discrete_dividends);
        out_next[1] = (state[1].clone()
            + T::from_f64(self.heston_params.kappa)
                * (T::from_f64(self.heston_params.theta) - v_pos)
                * T::from_f64(dt)
            + T::from_f64(self.heston_params.xi) * root_v * T::from_f64(dt.sqrt() * z2))
        .max(T::from_f64(1e-8));
        Ok(())
    }

    fn numeraire(&self, t: f64, state: &[T]) -> Result<T> {
        self.dupire.numeraire(t, state)
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        self.dupire.discount_factor_0(maturity)
    }
}

// ---------------------------------------------------------------------------
// 4. Merton (1976) Jump-Diffusion Equity Model (`EQ05`)
// ---------------------------------------------------------------------------

/// Merton (1976) jump-diffusion parameters (`EQ05`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MertonJumpParams {
    /// Diffusive volatility $\sigma > 0$.
    pub sigma: f64,
    /// Annual Poisson jump arrival intensity $\lambda \ge 0$.
    pub jump_intensity: f64,
    /// Mean of log-jump size $\mu_J$.
    pub jump_mean: f64,
    /// Standard deviation of log-jump size $\sigma_J \ge 0$.
    pub jump_std: f64,
}

impl MertonJumpParams {
    /// Expected relative jump size $\bar{k} = \exp(\mu_J + \tfrac{1}{2}\sigma_J^2) - 1$.
    pub fn expected_relative_jump(&self) -> f64 {
        (self.jump_mean + 0.5 * self.jump_std * self.jump_std).exp() - 1.0
    }

    /// Validates parameter bounds.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on invalid parameters.
    pub fn validate(&self) -> Result<()> {
        if !self.sigma.is_finite()
            || self.sigma <= 0.0
            || !self.jump_intensity.is_finite()
            || self.jump_intensity < 0.0
            || !self.jump_mean.is_finite()
            || !self.jump_std.is_finite()
            || self.jump_std < 0.0
        {
            return Err(Error::InvalidSpecification(
                "invalid MertonJumpParams".into(),
            ));
        }
        Ok(())
    }
}

/// Merton (1976) lognormal jump-diffusion equity model supporting exact closed-form Poisson-series
/// European option pricing, Fourier characteristic function (`CosEngine` / `CarrMadanEngine`), and
/// compound-Poisson Monte Carlo with discrete ex-dividend jumps (`EQ05`).
#[derive(Clone)]
pub struct MertonJumpDiffusionModel<T: Real> {
    id: ModelId,
    spot: T,
    discount_curve: Arc<dyn Curve<T>>,
    carry_leakage_curve: Arc<dyn Curve<T>>,
    params: MertonJumpParams,
    discrete_dividends: Vec<DiscreteDividendJump<f64>>,
}

impl<T: Real> MertonJumpDiffusionModel<T> {
    /// Creates a validated [`MertonJumpDiffusionModel`].
    ///
    /// # Errors
    ///
    /// Propagates spot or parameter validation errors.
    pub fn new(
        id: ModelId,
        spot: T,
        discount_curve: Arc<dyn Curve<T>>,
        carry_leakage_curve: Arc<dyn Curve<T>>,
        params: MertonJumpParams,
        discrete_dividends: Vec<DiscreteDividendJump<f64>>,
    ) -> Result<Self> {
        if !spot.value().is_finite() || spot.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "MertonJumpDiffusionModel spot must be positive".into(),
            ));
        }
        params.validate()?;
        Ok(Self {
            id,
            spot,
            discount_curve,
            carry_leakage_curve,
            params,
            discrete_dividends,
        })
    }

    /// Simulates paths via exact compound-Poisson jump-diffusion + discrete ex-dividends using [`Pcg64`].
    ///
    /// # Errors
    ///
    /// Propagates curve or RNG domain errors.
    pub fn simulate_mc_paths(
        &self,
        maturity: f64,
        steps: usize,
        paths: usize,
        seed: u64,
    ) -> Result<Vec<Vec<f64>>> {
        if maturity <= 0.0 || steps == 0 || paths == 0 {
            return Err(Error::InvalidSpecification(
                "simulate_mc_paths requires positive maturity, steps, and paths".into(),
            ));
        }
        let dt = maturity / (steps as f64);
        let k_bar = self.params.expected_relative_jump();
        let lam = self.params.jump_intensity;
        let mut all_paths = Vec::with_capacity(paths);

        for p_idx in 0..paths {
            let mut rng = Pcg64::new(seed, p_idx as u64);
            let mut path = Vec::with_capacity(steps + 1);
            let mut s = self.spot.value();
            path.push(s);
            for step in 0..steps {
                let t = (step as f64) * dt;
                let r = cont_rate_over(&self.discount_curve, t, t + dt)?.value();
                let q = cont_rate_over(&self.carry_leakage_curve, t, t + dt)?.value();
                let z = inverse_normal_cdf(rng.next_open_u01())?;
                let l_exp = (-lam * dt).exp();
                let mut n_jumps = 0_u32;
                let mut prod = rng.next_open_u01();
                while prod > l_exp && n_jumps < 32 {
                    n_jumps += 1;
                    prod *= rng.next_open_u01();
                }
                let mut jump_sum = 0.0_f64;
                for _ in 0..n_jumps {
                    let zj = inverse_normal_cdf(rng.next_open_u01())?;
                    jump_sum += self.params.jump_mean + self.params.jump_std * zj;
                }
                let drift =
                    (r - q - lam * k_bar - 0.5 * self.params.sigma * self.params.sigma) * dt;
                let diff = self.params.sigma * dt.sqrt() * z;
                s *= (drift + diff + jump_sum).exp();
                s = apply_ex_dividends_on_spot(s, t, t + dt, &self.discrete_dividends);
                path.push(s);
            }
            all_paths.push(path);
        }
        Ok(all_paths)
    }

    fn prepaid_spot_and_rates(&self, maturity: f64) -> Result<(T, T, T)> {
        let base = self.discount_curve.valuation_date();
        let mat_d = base.add_days((maturity * 365.0).round() as i32)?;
        let df_r = self.discount_curve.value(mat_d)?;
        let df_q = self.carry_leakage_curve.value(mat_d)?;
        let r_eff = -df_r.ln()? / T::from_f64(maturity);
        let q_eff = -df_q.ln()? / T::from_f64(maturity);
        let mut prop = 1.0_f64;
        let mut cash_pv = T::from_f64(0.0);
        for d in &self.discrete_dividends {
            if d.time > 1e-10 && d.time <= maturity + 1e-10 {
                prop *= 1.0 - d.proportional_yield;
                let ex_d = base.add_days((d.time * 365.0).round() as i32)?;
                cash_pv = cash_pv + T::from_f64(d.cash_amount) * self.discount_curve.value(ex_d)?;
            }
        }
        let s_tilde = self.spot.clone() * T::from_f64(prop) - cash_pv;
        if s_tilde.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "escrowed dividends exceed spot in MertonJumpDiffusionModel".into(),
            ));
        }
        Ok((s_tilde, r_eff, q_eff))
    }
}

impl<T: Real> Model<T> for MertonJumpDiffusionModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        1
    }

    fn factor_dim(&self) -> usize {
        2
    }

    fn supports(&self, engine: EngineKind) -> bool {
        matches!(
            engine,
            EngineKind::ClosedForm
                | EngineKind::FourierCos
                | EngineKind::FourierCarrMadan
                | EngineKind::MonteCarlo
        )
    }

    fn initial_state(&self) -> Vec<T> {
        vec![self.spot.clone()]
    }

    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        Ok(state[0].clone())
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        let r = cont_rate_over(&self.discount_curve, t, t + dt)?;
        let q = cont_rate_over(&self.carry_leakage_curve, t, t + dt)?;
        let k_bar = self.params.expected_relative_jump();
        let lam = self.params.jump_intensity;
        let u_p = shocks[1].normal_cdf().clamp(1e-12, 1.0 - 1e-12);
        let p0 = (-lam * dt).exp();
        let jump_log = if u_p <= p0 {
            0.0
        } else {
            let z_j =
                inverse_normal_cdf(((u_p - p0) / (1.0 - p0).max(1e-12)).clamp(1e-9, 1.0 - 1e-9))?;
            self.params.jump_mean + self.params.jump_std * z_j
        };
        let s2 = self.params.sigma * self.params.sigma;
        let drift = (r - q - T::from_f64(lam * k_bar + 0.5 * s2)) * T::from_f64(dt);
        let diff = T::from_f64(self.params.sigma * dt.sqrt() * shocks[0] + jump_log);
        let s_cont = state[0].clone() * (drift + diff).exp();
        out_next[0] = apply_ex_dividends_on_spot(s_cont, t, t + dt, &self.discrete_dividends);
        Ok(())
    }

    fn numeraire(&self, t: f64, _state: &[T]) -> Result<T> {
        let d = self
            .discount_curve
            .valuation_date()
            .add_days((t * 365.0).round() as i32)?;
        Ok(T::from_f64(1.0) / self.discount_curve.value(d)?)
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        let d = self
            .discount_curve
            .valuation_date()
            .add_days((maturity * 365.0).round() as i32)?;
        self.discount_curve.value(d)
    }

    fn cumulant_bounds(&self, maturity: f64, trunc_std: f64) -> Result<(f64, f64)> {
        let jump_var = self.params.jump_intensity
            * (self.params.jump_mean * self.params.jump_mean
                + self.params.jump_std * self.params.jump_std);
        let std = ((self.params.sigma * self.params.sigma + jump_var) * maturity.max(1e-6)).sqrt();
        let w = (trunc_std * std).max(0.75);
        Ok((-w, w))
    }

    fn closed_form_vanilla(&self, maturity: f64, strike: T, option_type: OptionType) -> Result<T> {
        let (s_tilde, r_eff, q_eff) = self.prepaid_spot_and_rates(maturity)?;
        let k_bar = self.params.expected_relative_jump();
        let lam_p = self.params.jump_intensity * (1.0 + k_bar);
        let mut total = T::from_f64(0.0);
        let mut log_fact = 0.0_f64;
        for n in 0..60_usize {
            if n > 0 {
                log_fact += (n as f64).ln();
            }
            let w_n = (-lam_p * maturity + (n as f64) * (lam_p * maturity).max(1e-300).ln()
                - log_fact)
                .exp();
            if n > 5 && w_n < 1e-16 {
                break;
            }
            let sigma_n = (self.params.sigma * self.params.sigma
                + (n as f64) * self.params.jump_std * self.params.jump_std / maturity)
                .sqrt();
            let r_n = r_eff.clone()
                + T::from_f64(
                    -self.params.jump_intensity * k_bar
                        + (n as f64) * (1.0 + k_bar).ln() / maturity,
                );
            let fwd_n =
                s_tilde.clone() * ((r_n.clone() - q_eff.clone()) * T::from_f64(maturity)).exp();
            let df_n = (-r_n * T::from_f64(maturity)).exp();
            let bs_n = black_price(
                fwd_n,
                strike.clone(),
                df_n,
                T::from_f64(sigma_n),
                T::from_f64(maturity),
                option_type,
            )?;
            total = total + T::from_f64(w_n) * bs_n;
        }
        Ok(total)
    }

    fn characteristic_function(&self, maturity: f64, u_re: f64, u_im: f64) -> Result<(T, T)> {
        let (s_tilde, r_eff, q_eff) = self.prepaid_spot_and_rates(maturity)?;
        let k_bar = self.params.expected_relative_jump();
        let lam = self.params.jump_intensity;
        let s2 = self.params.sigma * self.params.sigma;
        let log_adj = (s_tilde / self.spot.clone()).ln()?;
        let mu =
            log_adj + (r_eff - q_eff - T::from_f64(lam * k_bar + 0.5 * s2)) * T::from_f64(maturity);
        let u = (u_re, u_im);
        let u2_re = u.0 * u.0 - u.1 * u.1;
        let u2_im = 2.0 * u.0 * u.1;
        let j_re = -u.1 * self.params.jump_mean
            - 0.5 * u2_re * self.params.jump_std * self.params.jump_std;
        let j_im =
            u.0 * self.params.jump_mean - 0.5 * u2_im * self.params.jump_std * self.params.jump_std;
        let j_mag = j_re.exp();
        let jump_cf_re = lam * maturity * (j_mag * j_im.cos() - 1.0);
        let jump_cf_im = lam * maturity * (j_mag * j_im.sin());

        let exp_re =
            -mu.clone() * T::from_f64(u.1) + T::from_f64(-0.5 * u2_re * s2 * maturity + jump_cf_re);
        let exp_im = mu * T::from_f64(u.0) + T::from_f64(-0.5 * u2_im * s2 * maturity + jump_cf_im);
        let mag = exp_re.exp();
        Ok((mag.clone() * exp_im.clone().cos(), mag * exp_im.sin()))
    }
}
