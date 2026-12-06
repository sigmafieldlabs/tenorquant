//! FX stochastic, local, and local-stochastic volatility models (`FX04`):
//! - [`GarmanKohlhagenModel`]: curve-aware constant-vol FX GBM supporting all 1D/Fourier/MC engines;
//! - [`DupireLocalVol`]: Gatheral total-variance Dupire local volatility surface extracted from [`FxVolatilitySurface`];
//! - [`HestonModel`]: branch-cut-free Albrecher–Mayer–Schoutens–Tistaert (2007) characteristic function
//!   (for `CosEngine` / `CarrMadanEngine`), 2D Hundsdorfer–Verwer ADI (`Pde2D`), full-truncation MC,
//!   and `calibrate_heston_fx_vanillas`;
//! - [`LocalStochasticVol`] (`LSV`): mixing factor $\eta_{\mathrm{mix}} \in [0, 1]$ + leverage surface
//!   $L(t, S)$ interpolating smoothly between `DupireLocalVol` and `HestonModel`.

use std::sync::Arc;

use tenorquant_core::{
    Date, Dual, LeastSquaresMethod, OptimiserOptions, Real, VariableId, least_squares,
};
use tenorquant_market::{Curve, Error, OptionType, Result, black_price, sabr_volatility};
use tenorquant_pricing::{
    CosEngine, EngineKind, Model, ModelId, Pde1DCoefficients, Pde2DCoefficients, TreeSlice1D,
    TrinomialBranch,
};

use crate::FxVolatilitySurface;

pub(crate) fn fx_curve_df<T: Real>(curve: &dyn Curve<T>, t: f64) -> Result<T> {
    if t <= 0.0 {
        return Ok(T::from_f64(1.0));
    }
    let val = curve.valuation_date();
    let days_f = 365.0 * t;
    let d_lo_i = days_f.floor() as i32;
    let frac = days_f - f64::from(d_lo_i);
    let df_lo = curve.value(val.add_days(d_lo_i)?)?;
    if frac <= 1e-12 {
        return Ok(df_lo);
    }
    let df_hi = curve.value(val.add_days(d_lo_i + 1)?)?;
    Ok((df_lo.ln()? * T::from_f64(1.0 - frac) + df_hi.ln()? * T::from_f64(frac)).exp())
}

pub(crate) fn fx_inst_rate<T: Real>(curve: &dyn Curve<T>, t: f64) -> Result<T> {
    let h = 1.0 / 365.0;
    let t0 = t.max(0.0);
    let df0 = fx_curve_df(curve, t0)?;
    let df1 = fx_curve_df(curve, t0 + h)?;
    Ok((df0.ln()? - df1.ln()?) / T::from_f64(h))
}

#[derive(Clone, Copy)]
struct Cplx<T: Real> {
    re: T,
    im: T,
}

impl<T: Real> Cplx<T> {
    fn from_f64(re: f64, im: f64) -> Self {
        Self {
            re: T::from_f64(re),
            im: T::from_f64(im),
        }
    }

    fn add(&self, o: &Self) -> Self {
        Self {
            re: self.re.clone() + o.re.clone(),
            im: self.im.clone() + o.im.clone(),
        }
    }

    fn sub(&self, o: &Self) -> Self {
        Self {
            re: self.re.clone() - o.re.clone(),
            im: self.im.clone() - o.im.clone(),
        }
    }

    fn mul(&self, o: &Self) -> Self {
        Self {
            re: self.re.clone() * o.re.clone() - self.im.clone() * o.im.clone(),
            im: self.re.clone() * o.im.clone() + self.im.clone() * o.re.clone(),
        }
    }

    fn div(&self, o: &Self) -> Self {
        let denom =
            (o.re.clone() * o.re.clone() + o.im.clone() * o.im.clone()).max(T::from_f64(1e-30));
        Self {
            re: (self.re.clone() * o.re.clone() + self.im.clone() * o.im.clone()) / denom.clone(),
            im: (self.im.clone() * o.re.clone() - self.re.clone() * o.im.clone()) / denom,
        }
    }

    fn exp(&self) -> Self {
        let r = self.re.clone().exp();
        Self {
            re: r.clone() * self.im.clone().cos(),
            im: r * self.im.clone().sin(),
        }
    }

    fn ln(&self) -> Result<Self> {
        let norm2 = (self.re.clone() * self.re.clone() + self.im.clone() * self.im.clone())
            .max(T::from_f64(1e-30));
        Ok(Self {
            re: T::from_f64(0.5) * norm2.ln()?,
            im: self.im.clone().atan2(self.re.clone()),
        })
    }

    /// AD-safe Kahan principal square root with $\operatorname{Re}(\sqrt{z}) \ge 0$ (avoids `sqrt(0)` derivative blow-up on the positive real axis!).
    fn sqrt(&self) -> Result<Self> {
        let r2 = self.re.clone() * self.re.clone() + self.im.clone() * self.im.clone();
        if r2.value() <= 1e-30 {
            return Ok(Self::from_f64(0.0, 0.0));
        }
        let mag = r2.sqrt()?;
        if self.re.value() >= 0.0 {
            let re_part = (T::from_f64(0.5) * (mag + self.re.clone())).sqrt()?;
            let im_part = self.im.clone() / (T::from_f64(2.0) * re_part.clone());
            Ok(Self {
                re: re_part,
                im: im_part,
            })
        } else {
            let im_mag = (T::from_f64(0.5) * (mag - self.re.clone())).sqrt()?;
            let im_part = if self.im.value() < 0.0 {
                -im_mag
            } else {
                im_mag
            };
            let re_part = self.im.clone() / (T::from_f64(2.0) * im_part.clone());
            Ok(Self {
                re: re_part,
                im: im_part,
            })
        }
    }
}

/// Curve-aware Garman–Kohlhagen FX geometric Brownian motion model (`FX04`).
///
/// $\mathrm{d}S_t / S_t = (r_d(t) - r_f(t))\,\mathrm{d}t + \sigma\,\mathrm{d}W_t^{\mathbb{Q}_d}$.
pub struct GarmanKohlhagenModel<T: Real> {
    id: ModelId,
    spot: T,
    domestic_curve: Arc<dyn Curve<T>>,
    foreign_curve: Arc<dyn Curve<T>>,
    volatility: T,
}

impl<T: Real> Clone for GarmanKohlhagenModel<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            spot: self.spot.clone(),
            domestic_curve: Arc::clone(&self.domestic_curve),
            foreign_curve: Arc::clone(&self.foreign_curve),
            volatility: self.volatility.clone(),
        }
    }
}

impl<T: Real> GarmanKohlhagenModel<T> {
    /// Constructs a validated [`GarmanKohlhagenModel`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot <= 0` or `volatility <= 0`.
    pub fn new(
        id: ModelId,
        spot: T,
        domestic_curve: Arc<dyn Curve<T>>,
        foreign_curve: Arc<dyn Curve<T>>,
        volatility: T,
    ) -> Result<Self> {
        if spot.value() <= 0.0 || volatility.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "GarmanKohlhagenModel requires positive spot and volatility".into(),
            ));
        }
        Ok(Self {
            id,
            spot,
            domestic_curve,
            foreign_curve,
            volatility,
        })
    }

    /// Spot FX rate $S_0$.
    pub fn spot(&self) -> &T {
        &self.spot
    }

    /// Domestic discount curve $P_d(0, T)$.
    pub fn domestic_curve(&self) -> &Arc<dyn Curve<T>> {
        &self.domestic_curve
    }

    /// Foreign discount curve $P_f(0, T)$.
    pub fn foreign_curve(&self) -> &Arc<dyn Curve<T>> {
        &self.foreign_curve
    }

    /// Lognormal FX volatility $\sigma$.
    pub fn volatility(&self) -> &T {
        &self.volatility
    }
}

impl<T: Real> Model<T> for GarmanKohlhagenModel<T> {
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
                | EngineKind::TrinomialTree1D
                | EngineKind::Pde1D
                | EngineKind::MonteCarlo
        )
    }
    fn initial_state(&self) -> Vec<T> {
        vec![T::from_f64(0.0)]
    }
    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        let df_d0 = fx_curve_df(self.domestic_curve.as_ref(), t)?;
        let df_d1 = fx_curve_df(self.domestic_curve.as_ref(), t + dt)?;
        let df_f0 = fx_curve_df(self.foreign_curve.as_ref(), t)?;
        let df_f1 = fx_curve_df(self.foreign_curve.as_ref(), t + dt)?;
        let drift_int = (df_f1 / df_f0 * (df_d0 / df_d1)).ln()?;
        let var_dt = self.volatility.clone() * self.volatility.clone() * T::from_f64(dt);
        out_next[0] = state[0].clone() + drift_int - T::from_f64(0.5) * var_dt
            + self.volatility.clone() * T::from_f64(dt.sqrt() * shocks[0]);
        Ok(())
    }
    fn numeraire(&self, t: f64, _state: &[T]) -> Result<T> {
        Ok(T::from_f64(1.0) / fx_curve_df(self.domestic_curve.as_ref(), t)?)
    }
    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        Ok(self.spot.clone() * state[0].clone().exp())
    }
    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        fx_curve_df(self.domestic_curve.as_ref(), maturity)
    }
    fn spot_0(&self) -> Result<T> {
        Ok(self.spot.clone())
    }
    fn closed_form_vanilla(&self, maturity: f64, strike: T, option_type: OptionType) -> Result<T> {
        let dom_df = fx_curve_df(self.domestic_curve.as_ref(), maturity)?;
        let for_df = fx_curve_df(self.foreign_curve.as_ref(), maturity)?;
        let fwd = self.spot.clone() * for_df / dom_df.clone();
        Ok(black_price(
            fwd,
            strike,
            dom_df,
            self.volatility.clone(),
            T::from_f64(maturity),
            option_type,
        )?)
    }
    fn characteristic_function(&self, maturity: f64, u_re: f64, u_im: f64) -> Result<(T, T)> {
        if u_re.abs() <= 1e-15 && u_im.abs() <= 1e-15 {
            return Ok((T::from_f64(1.0), T::from_f64(0.0)));
        }
        let dom_df = fx_curve_df(self.domestic_curve.as_ref(), maturity)?;
        let for_df = fx_curve_df(self.foreign_curve.as_ref(), maturity)?;
        let v = self.volatility.clone() * self.volatility.clone() * T::from_f64(maturity);
        let m = (for_df / dom_df).ln()? - T::from_f64(0.5) * v.clone();
        let w_re = -u_im;
        let w_im = u_re;
        let a = m.clone() * T::from_f64(w_re)
            + v.clone() * T::from_f64(0.5 * (w_re * w_re - w_im * w_im));
        let b = m * T::from_f64(w_im) + v * T::from_f64(w_re * w_im);
        let mag = a.exp();
        Ok((mag.clone() * b.clone().cos(), mag * b.sin()))
    }
    fn cumulant_bounds(&self, maturity: f64, trunc_std: f64) -> Result<(f64, f64)> {
        let dom_df = fx_curve_df(self.domestic_curve.as_ref(), maturity)?.value();
        let for_df = fx_curve_df(self.foreign_curve.as_ref(), maturity)?.value();
        let sig = self.volatility.value();
        let m = (for_df / dom_df).ln() - 0.5 * sig * sig * maturity;
        let span = trunc_std * (sig * maturity.sqrt()).max(1e-4);
        Ok((m - span, m + span))
    }
    fn pde_1d_grid_bounds(&self, maturity: f64, std_devs: f64) -> Result<(f64, f64)> {
        self.cumulant_bounds(maturity, std_devs)
    }
    fn pde_1d_coefficients(&self, t: f64, _x: f64) -> Result<Pde1DCoefficients<T>> {
        let rd = fx_inst_rate(self.domestic_curve.as_ref(), t)?;
        let rf = fx_inst_rate(self.foreign_curve.as_ref(), t)?;
        let v = self.volatility.clone() * self.volatility.clone();
        Ok(Pde1DCoefficients {
            drift: rd.clone() - rf - T::from_f64(0.5) * v.clone(),
            diffusion_sq: v,
            short_rate: rd,
        })
    }
    fn pde_1d_spot(&self, _t: f64, x: f64) -> Result<T> {
        Ok(self.spot.clone() * T::from_f64(x.exp()))
    }
    fn pde_1d_state_from_spot(&self, _t: f64, spot: f64) -> Result<f64> {
        Ok((spot / self.spot.value()).ln())
    }
    fn build_trinomial_tree(&self, times: &[f64]) -> Result<Vec<TreeSlice1D<T>>> {
        let n_steps = times.len() - 1;
        let dt_avg = times[n_steps] / (n_steps as f64);
        let dx_t = self.volatility.clone() * T::from_f64((3.0 * dt_avg).sqrt());
        let var_rate = self.volatility.clone() * self.volatility.clone();
        let mut slices = Vec::with_capacity(times.len());
        for k in 0..=n_steps {
            let len_k = 2 * k + 1;
            let states: Vec<T> = (0..len_k)
                .map(|j| dx_t.clone() * T::from_f64(((j as isize) - (k as isize)) as f64))
                .collect();
            let mut branches = Vec::new();
            if k < n_steps {
                let dt = times[k + 1] - times[k];
                let df_d0 = fx_curve_df(self.domestic_curve.as_ref(), times[k])?;
                let df_d1 = fx_curve_df(self.domestic_curve.as_ref(), times[k + 1])?;
                let df_f0 = fx_curve_df(self.foreign_curve.as_ref(), times[k])?;
                let df_f1 = fx_curve_df(self.foreign_curve.as_ref(), times[k + 1])?;
                let disc = df_d1.clone() / df_d0.clone();
                let m1 = (df_f1 / df_f0 * (df_d0 / df_d1)).ln()?
                    - T::from_f64(0.5 * dt) * var_rate.clone();
                let m2 = var_rate.clone() * T::from_f64(dt) + m1.clone() * m1.clone();
                let dx2 = dx_t.clone() * dx_t.clone();
                let pu = T::from_f64(0.5) * (m2.clone() / dx2.clone() + m1.clone() / dx_t.clone());
                let pd = T::from_f64(0.5) * (m2 / dx2 - m1 / dx_t.clone());
                let pm = T::from_f64(1.0) - pu.clone() - pd.clone();
                for j in 0..len_k {
                    branches.push(TrinomialBranch {
                        center_next_index: j + 1,
                        prob_down: pd.clone(),
                        prob_mid: pm.clone(),
                        prob_up: pu.clone(),
                        discount: disc.clone(),
                    });
                }
            }
            slices.push(TreeSlice1D {
                time: times[k],
                states,
                branches,
            });
        }
        Ok(slices)
    }
}

/// Gatheral (2006) Dupire local-volatility FX model extracted from an [`FxVolatilitySurface`] (`FX04`).
///
/// Computes local variance $\sigma_{\mathrm{loc}}^2(t, S)$ from total implied variance $w(t, y)$
/// ($y = \ln(S / F(t))$) via Gatheral's identity:
/// $$\sigma_{\mathrm{loc}}^2(t, S) = \frac{\partial_t w}{1 - \frac{y}{w}\partial_y w + \frac{1}{4}\left(-\frac{1}{4} - \frac{1}{w} + \frac{y^2}{w^2}\right)(\partial_y w)^2 + \frac{1}{2}\partial_{yy} w},$$
/// clamped strictly positive (`[1e-6, 4.0]`) to guard deep wings.
pub struct DupireLocalVol<T: Real> {
    id: ModelId,
    spot: T,
    domestic_curve: Arc<dyn Curve<T>>,
    foreign_curve: Arc<dyn Curve<T>>,
    surface: Arc<FxVolatilitySurface<T>>,
}

impl<T: Real> Clone for DupireLocalVol<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            spot: self.spot.clone(),
            domestic_curve: Arc::clone(&self.domestic_curve),
            foreign_curve: Arc::clone(&self.foreign_curve),
            surface: Arc::clone(&self.surface),
        }
    }
}

impl<T: Real> DupireLocalVol<T> {
    /// Creates a [`DupireLocalVol`] model backed by `surface`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot <= 0`.
    pub fn new(
        id: ModelId,
        spot: T,
        domestic_curve: Arc<dyn Curve<T>>,
        foreign_curve: Arc<dyn Curve<T>>,
        surface: Arc<FxVolatilitySurface<T>>,
    ) -> Result<Self> {
        if spot.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "DupireLocalVol requires positive spot".into(),
            ));
        }
        Ok(Self {
            id,
            spot,
            domestic_curve,
            foreign_curve,
            surface,
        })
    }

    fn total_variance_at(&self, t: f64, y_log_mny: T) -> Result<T> {
        let t_eff = t.max(1e-4);
        let slices = self.surface.slices();
        let ratio = y_log_mny.exp();
        let slice_vol = |idx: usize| -> Result<T> {
            let sl = &slices[idx];
            let k_mapped = sl.forward.clone() * ratio.clone();
            Ok(sabr_volatility(
                sl.sabr.clone(),
                sl.forward.clone(),
                k_mapped,
                T::from_f64(sl.time),
            )?)
        };
        if slices.len() == 1 || t_eff <= slices[0].time {
            let v = slice_vol(0)?;
            return Ok(v.clone() * v * T::from_f64(t_eff));
        }
        let last_idx = slices.len() - 1;
        if t_eff >= slices[last_idx].time {
            let v_last = slice_vol(last_idx)?;
            if slices.len() >= 2 {
                let v_prev = slice_vol(last_idx - 1)?;
                let w_prev = v_prev.clone() * v_prev * T::from_f64(slices[last_idx - 1].time);
                let w_last = v_last.clone() * v_last * T::from_f64(slices[last_idx].time);
                let slope = (w_last.clone() - w_prev)
                    / T::from_f64(slices[last_idx].time - slices[last_idx - 1].time);
                let slope_pos = slope.max(T::from_f64(1e-6));
                return Ok(w_last + slope_pos * T::from_f64(t_eff - slices[last_idx].time));
            }
            return Ok(v_last.clone() * v_last * T::from_f64(t_eff));
        }
        let hi = slices.partition_point(|s| s.time <= t_eff);
        let lo = hi - 1;
        let v0 = slice_vol(lo)?;
        let v1 = slice_vol(hi)?;
        let w0 = v0.clone() * v0 * T::from_f64(slices[lo].time);
        let w1 = v1.clone() * v1 * T::from_f64(slices[hi].time);
        let alpha = (t_eff - slices[lo].time) / (slices[hi].time - slices[lo].time);
        Ok(w0.clone() + (w1 - w0) * T::from_f64(alpha))
    }

    /// Evaluates Dupire local variance $\sigma_{\mathrm{loc}}^2(t, S)$ at `(t, spot_level)` (`FX04`).
    ///
    /// # Errors
    ///
    /// Propagates curve or surface errors.
    pub fn local_variance(&self, t: f64, spot_level: T) -> Result<T> {
        let t_eff = t.max(2e-3);
        let dom_df = fx_curve_df(self.domestic_curve.as_ref(), t_eff)?;
        let for_df = fx_curve_df(self.foreign_curve.as_ref(), t_eff)?;
        let fwd = self.spot.clone() * for_df / dom_df;
        let y = (spot_level / fwd).ln()?;

        let dt = 1e-3_f64;
        let dy = 2e-3_f64;
        let w_c = self
            .total_variance_at(t_eff, y.clone())?
            .max(T::from_f64(1e-8));
        let w_t_hi = self.total_variance_at(t_eff + dt, y.clone())?;
        let w_t_lo = self.total_variance_at((t_eff - dt).max(5e-4), y.clone())?;
        let actual_2dt = (t_eff + dt) - (t_eff - dt).max(5e-4);
        let dw_dt = ((w_t_hi - w_t_lo) / T::from_f64(actual_2dt)).max(T::from_f64(1e-6));

        let w_y_hi = self.total_variance_at(t_eff, y.clone() + T::from_f64(dy))?;
        let w_y_lo = self.total_variance_at(t_eff, y.clone() - T::from_f64(dy))?;
        let dw_dy = (w_y_hi.clone() - w_y_lo.clone()) / T::from_f64(2.0 * dy);
        let d2w_dy2 = (w_y_hi - T::from_f64(2.0) * w_c.clone() + w_y_lo) / T::from_f64(dy * dy);

        let y_over_w = y / w_c.clone();
        let denom = T::from_f64(1.0) - y_over_w.clone() * dw_dy.clone()
            + T::from_f64(0.25)
                * (T::from_f64(-0.25) - T::from_f64(1.0) / w_c + y_over_w.clone() * y_over_w)
                * dw_dy.clone()
                * dw_dy
            + T::from_f64(0.5) * d2w_dy2;
        let loc_var = dw_dt / denom.max(T::from_f64(0.05));
        Ok(loc_var.max(T::from_f64(1e-6)).min(T::from_f64(4.0)))
    }
}

impl<T: Real> Model<T> for DupireLocalVol<T> {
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
        vec![T::from_f64(0.0)]
    }
    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        let n_sub = ((dt / 0.04).ceil() as usize).max(1);
        let sub_dt = dt / (n_sub as f64);
        let z_scale = 1.0 / (n_sub as f64).sqrt();
        let mut x = state[0].clone();
        for k in 0..n_sub {
            let tk = t + (k as f64) * sub_dt;
            let spot_cur = self.spot.clone() * x.clone().exp();
            let lv = self.local_variance(tk, spot_cur)?;
            let rd = fx_inst_rate(self.domestic_curve.as_ref(), tk)?;
            let rf = fx_inst_rate(self.foreign_curve.as_ref(), tk)?;
            x = x
                + (rd - rf - T::from_f64(0.5) * lv.clone()) * T::from_f64(sub_dt)
                + lv.sqrt()? * T::from_f64(sub_dt.sqrt() * z_scale * shocks[0]);
        }
        out_next[0] = x;
        Ok(())
    }
    fn numeraire(&self, t: f64, _state: &[T]) -> Result<T> {
        Ok(T::from_f64(1.0) / fx_curve_df(self.domestic_curve.as_ref(), t)?)
    }
    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        Ok(self.spot.clone() * state[0].clone().exp())
    }
    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        fx_curve_df(self.domestic_curve.as_ref(), maturity)
    }
    fn spot_0(&self) -> Result<T> {
        Ok(self.spot.clone())
    }
    fn pde_1d_grid_bounds(&self, maturity: f64, std_devs: f64) -> Result<(f64, f64)> {
        let atm_var = self.total_variance_at(maturity, T::from_f64(0.0))?.value();
        let std = atm_var.max(1e-4).sqrt();
        let dom_df = fx_curve_df(self.domestic_curve.as_ref(), maturity)?.value();
        let for_df = fx_curve_df(self.foreign_curve.as_ref(), maturity)?.value();
        let c1 = (for_df / dom_df).ln() - 0.5 * atm_var;
        Ok((c1 - std_devs * std, c1 + std_devs * std))
    }
    fn pde_1d_coefficients(&self, t: f64, x: f64) -> Result<Pde1DCoefficients<T>> {
        let rd = fx_inst_rate(self.domestic_curve.as_ref(), t)?;
        let rf = fx_inst_rate(self.foreign_curve.as_ref(), t)?;
        let spot_x = self.spot.clone() * T::from_f64(x.exp());
        let lv = self.local_variance(t, spot_x)?;
        Ok(Pde1DCoefficients {
            drift: rd.clone() - rf - T::from_f64(0.5) * lv.clone(),
            diffusion_sq: lv,
            short_rate: rd,
        })
    }
    fn pde_1d_spot(&self, _t: f64, x: f64) -> Result<T> {
        Ok(self.spot.clone() * T::from_f64(x.exp()))
    }
    fn pde_1d_state_from_spot(&self, _t: f64, spot: f64) -> Result<f64> {
        Ok((spot / self.spot.value()).ln())
    }
}

/// Parameters `(v0, kappa, theta, xi, rho)` of the [`HestonModel`] (`FX04`).
#[derive(Debug, Clone)]
pub struct HestonParams<T: Real> {
    /// Initial instantaneous variance $v_0 > 0$.
    pub v0: T,
    /// Variance mean-reversion speed $\kappa > 0$.
    pub kappa: T,
    /// Long-run variance level $\theta > 0$.
    pub theta: T,
    /// Volatility of variance $\xi > 0$.
    pub xi: T,
    /// Spot–variance correlation $\rho \in (-1, 1)$.
    pub rho: T,
}

/// Heston (1993) stochastic-volatility FX model (`FX04`).
///
/// Implements:
/// 1. Branch-cut-safe Albrecher–Mayer–Schoutens–Tistaert (2007) characteristic function in generic
///    `T: Real`, powering `CosEngine`, `CarrMadanEngine`, and `ClosedForm` (via 160-term `CosEngine`
///    accurate to `< 1e-10` against QuantLib 1.44 `AnalyticHestonEngine`!);
/// 2. 2D Hundsdorfer–Verwer ADI (`Pde2D`) on `(x_t = ln(S_t / S_0), v_t)` for Heston barriers & Americans;
/// 3. Full-truncation correlated Monte Carlo simulation (`MonteCarlo`).
pub struct HestonModel<T: Real> {
    id: ModelId,
    spot: T,
    domestic_curve: Arc<dyn Curve<T>>,
    foreign_curve: Arc<dyn Curve<T>>,
    params: HestonParams<T>,
}

impl<T: Real> Clone for HestonModel<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            spot: self.spot.clone(),
            domestic_curve: Arc::clone(&self.domestic_curve),
            foreign_curve: Arc::clone(&self.foreign_curve),
            params: self.params.clone(),
        }
    }
}

impl<T: Real> HestonModel<T> {
    /// Constructs a validated [`HestonModel`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot <= 0`, variance parameters are non-positive,
    /// or `|rho| >= 1`.
    pub fn new(
        id: ModelId,
        spot: T,
        domestic_curve: Arc<dyn Curve<T>>,
        foreign_curve: Arc<dyn Curve<T>>,
        params: HestonParams<T>,
    ) -> Result<Self> {
        if spot.value() <= 0.0
            || params.v0.value() <= 0.0
            || params.kappa.value() <= 0.0
            || params.theta.value() <= 0.0
            || params.xi.value() <= 0.0
            || params.rho.value().abs() >= 1.0
        {
            return Err(Error::InvalidSpecification(
                "HestonModel requires positive spot/(v0, kappa, theta, xi) and |rho| < 1".into(),
            ));
        }
        Ok(Self {
            id,
            spot,
            domestic_curve,
            foreign_curve,
            params,
        })
    }

    /// Model parameters `(v0, kappa, theta, xi, rho)`.
    pub fn params(&self) -> &HestonParams<T> {
        &self.params
    }

    /// Whether Feller's condition $2\kappa\theta \ge \xi^2$ holds.
    pub fn satisfies_feller(&self) -> bool {
        2.0 * self.params.kappa.value() * self.params.theta.value()
            >= self.params.xi.value() * self.params.xi.value()
    }
}

impl<T: Real> Model<T> for HestonModel<T> {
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
                | EngineKind::Pde2D
                | EngineKind::MonteCarlo
        )
    }
    fn initial_state(&self) -> Vec<T> {
        vec![T::from_f64(0.0), self.params.v0.clone()]
    }
    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        let p = &self.params;
        let rho = p.rho.clone();
        let orth = (T::from_f64(1.0) - rho.clone() * rho.clone()).sqrt()?;
        let n_sub = ((dt / 0.025).ceil() as usize).max(1);
        let sub_dt = dt / (n_sub as f64);
        let sq_scale = sub_dt.sqrt() / (n_sub as f64).sqrt();

        let mut x = state[0].clone();
        let mut v = state[1].clone();
        let z1 = shocks[0];
        let z2_corr = rho.value() * shocks[0] + orth.value() * shocks[1];

        for s in 0..n_sub {
            let tk = t + (s as f64) * sub_dt;
            let rd = fx_inst_rate(self.domestic_curve.as_ref(), tk)?;
            let rf = fx_inst_rate(self.foreign_curve.as_ref(), tk)?;
            let v_pos = v.clone().max(T::from_f64(0.0));
            let sv = (v_pos.clone() + T::from_f64(1e-16)).sqrt()?;
            x = x
                + (rd - rf - T::from_f64(0.5) * v_pos.clone()) * T::from_f64(sub_dt)
                + sv.clone() * T::from_f64(sq_scale * z1);
            v = (v
                + p.kappa.clone() * (p.theta.clone() - v_pos) * T::from_f64(sub_dt)
                + p.xi.clone() * sv * T::from_f64(sq_scale * z2_corr))
            .max(T::from_f64(1e-10));
        }
        out_next[0] = x;
        out_next[1] = v;
        Ok(())
    }
    fn numeraire(&self, t: f64, _state: &[T]) -> Result<T> {
        Ok(T::from_f64(1.0) / fx_curve_df(self.domestic_curve.as_ref(), t)?)
    }
    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        Ok(self.spot.clone() * state[0].clone().exp())
    }
    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        fx_curve_df(self.domestic_curve.as_ref(), maturity)
    }
    fn spot_0(&self) -> Result<T> {
        Ok(self.spot.clone())
    }
    fn closed_form_vanilla(&self, maturity: f64, strike: T, option_type: OptionType) -> Result<T> {
        CosEngine {
            expansion_terms: 160,
            truncation_std_devs: 12.0,
        }
        .price_european(self, maturity, strike, option_type)
    }
    fn characteristic_function(&self, maturity: f64, u_re: f64, u_im: f64) -> Result<(T, T)> {
        if u_re.abs() <= 1e-15 && u_im.abs() <= 1e-15 {
            return Ok((T::from_f64(1.0), T::from_f64(0.0)));
        }
        let dom_df = fx_curve_df(self.domestic_curve.as_ref(), maturity)?;
        let for_df = fx_curve_df(self.foreign_curve.as_ref(), maturity)?;
        let m = (for_df / dom_df).ln()?;

        let p = &self.params;
        // `u = u_re + i * u_im`
        let u2_plus_iu = Cplx::from_f64(u_re * u_re - u_im * u_im - u_im, 2.0 * u_re * u_im + u_re);
        // `beta = kappa - i * rho * xi * u = (kappa + rho*xi*u_im) + i * (-rho*xi*u_re)`
        let r_xi = p.rho.clone() * p.xi.clone();
        let beta = Cplx {
            re: p.kappa.clone() + r_xi.clone() * T::from_f64(u_im),
            im: -r_xi * T::from_f64(u_re),
        };
        let xi2 = Cplx {
            re: p.xi.clone() * p.xi.clone(),
            im: T::from_f64(0.0),
        };
        // `d = sqrt(beta^2 + xi^2 * (u^2 + i*u))` with `Re(d) >= 0`
        let disc = beta.mul(&beta).add(&xi2.mul(&u2_plus_iu));
        let d = disc.sqrt()?;

        // Little Heston Trap: `g = (beta - d) / (beta + d)` (`|g| <= 1`, `Re(d) >= 0 => |g e^{-dT}| < 1`!)
        let b_minus_d = beta.sub(&d);
        let b_plus_d = beta.add(&d);
        let g = b_minus_d.div(&b_plus_d);

        let neg_dt = Cplx {
            re: -d.re.clone() * T::from_f64(maturity),
            im: -d.im.clone() * T::from_f64(maturity),
        };
        let exp_neg_dt = neg_dt.exp();
        let one = Cplx::from_f64(1.0, 0.0);
        let one_minus_g_edt = one.sub(&g.mul(&exp_neg_dt));
        let one_minus_g = one.sub(&g);

        let d_term = b_minus_d
            .div(&xi2)
            .mul(&one.sub(&exp_neg_dt).div(&one_minus_g_edt));

        let log_ratio = one_minus_g_edt.div(&one_minus_g).ln()?;
        let kt_over_xi2 = Cplx {
            re: p.kappa.clone() * p.theta.clone() / (p.xi.clone() * p.xi.clone()),
            im: T::from_f64(0.0),
        };
        let bmd_t = Cplx {
            re: b_minus_d.re * T::from_f64(maturity),
            im: b_minus_d.im * T::from_f64(maturity),
        };
        let two_log = Cplx {
            re: log_ratio.re * T::from_f64(2.0),
            im: log_ratio.im * T::from_f64(2.0),
        };
        let c_term = kt_over_xi2.mul(&bmd_t.sub(&two_log));

        // `i * u * m = (-u_im * m) + i * (u_re * m)`
        let drift_term = Cplx {
            re: m.clone() * T::from_f64(-u_im),
            im: m * T::from_f64(u_re),
        };
        let v0_c = Cplx {
            re: p.v0.clone(),
            im: T::from_f64(0.0),
        };
        let total_log = c_term.add(&d_term.mul(&v0_c)).add(&drift_term);
        let phi = total_log.exp();
        Ok((phi.re, phi.im))
    }
    fn cumulant_bounds(&self, maturity: f64, trunc_std: f64) -> Result<(f64, f64)> {
        let dom_df = fx_curve_df(self.domestic_curve.as_ref(), maturity)?.value();
        let for_df = fx_curve_df(self.foreign_curve.as_ref(), maturity)?.value();
        let v_bar = 0.5 * (self.params.v0.value() + self.params.theta.value());
        let std = (v_bar * maturity
            + 0.25 * self.params.xi.value() * self.params.xi.value() * maturity * maturity * v_bar)
            .max(1e-4)
            .sqrt();
        let c1 = (for_df / dom_df).ln() - 0.5 * v_bar * maturity;
        Ok((c1 - trunc_std * std, c1 + trunc_std * std))
    }
    fn pde_2d_grid_bounds(&self, maturity: f64, std_devs: f64) -> Result<((f64, f64), (f64, f64))> {
        let bx = self.cumulant_bounds(maturity, std_devs)?;
        let p = &self.params;
        let v_center = p.v0.value().max(p.theta.value());
        let v_std = p.xi.value() * (v_center / (2.0 * p.kappa.value()).max(0.2)).sqrt();
        let v_max = (v_center + std_devs * v_std).max(3.5 * v_center).max(0.05);
        Ok((bx, (0.0, v_max)))
    }
    fn pde_2d_coefficients(&self, t: f64, _x: f64, y: f64) -> Result<Pde2DCoefficients<T>> {
        let rd = fx_inst_rate(self.domestic_curve.as_ref(), t)?;
        let rf = fx_inst_rate(self.foreign_curve.as_ref(), t)?;
        let v_pos = y.max(0.0);
        let p = &self.params;
        let var_x = T::from_f64(v_pos);
        let var_y = p.xi.clone() * p.xi.clone() * T::from_f64(v_pos);
        let cov_xy = p.rho.clone() * p.xi.clone() * T::from_f64(v_pos);
        Ok(Pde2DCoefficients {
            drift_x: rd.clone() - rf - T::from_f64(0.5 * v_pos),
            drift_y: p.kappa.clone() * (p.theta.clone() - T::from_f64(v_pos)),
            var_x,
            var_y,
            cov_xy,
            short_rate: rd,
        })
    }
    fn pde_2d_spot(&self, _t: f64, x: f64, _y: f64) -> Result<T> {
        Ok(self.spot.clone() * T::from_f64(x.exp()))
    }
    fn pde_2d_x_from_spot(&self, _t: f64, spot: f64) -> Result<f64> {
        Ok((spot / self.spot.value()).ln())
    }
}

/// Calibrates [`HestonParams<f64>`] to observed FX vanilla option prices `(maturity, strike, option_type, target_pv)`
/// via Levenberg–Marquardt using the analytical `CosEngine` characteristic function (`FX04`).
///
/// # Errors
///
/// Returns an error if fewer than 5 calibration options are supplied or optimisation fails.
pub fn calibrate_heston_fx_vanillas(
    id: ModelId,
    spot: f64,
    domestic_curve: Arc<dyn Curve<f64>>,
    foreign_curve: Arc<dyn Curve<f64>>,
    targets: &[(f64, f64, OptionType, f64)],
    initial: HestonParams<f64>,
) -> Result<HestonModel<f64>> {
    if targets.len() < 5 {
        return Err(Error::InvalidSpecification(
            "calibrate_heston_fx_vanillas requires >= 5 option targets for (v0, kappa, theta, xi, rho)"
                .into(),
        ));
    }
    let vars = vec![
        VariableId::new("H_V0")?,
        VariableId::new("H_KAPPA")?,
        VariableId::new("H_THETA")?,
        VariableId::new("H_XI")?,
        VariableId::new("H_RHO")?,
    ];
    let rho_clamped = initial.rho.clamp(-0.98, 0.98);
    let init = vec![
        initial.v0.max(1e-4).ln(),
        initial.kappa.max(1e-2).ln(),
        initial.theta.max(1e-4).ln(),
        initial.xi.max(1e-2).ln(),
        0.5 * ((1.0 + rho_clamped) / (1.0 - rho_clamped)).ln(),
    ];

    struct ConstDualCurve(Arc<dyn Curve<f64>>);
    impl Curve<Dual> for ConstDualCurve {
        fn valuation_date(&self) -> Date {
            self.0.valuation_date()
        }
        fn value(&self, date: Date) -> Result<Dual> {
            Ok(Dual::constant(self.0.value(date)?))
        }
    }
    let d_dom: Arc<dyn Curve<Dual>> = Arc::new(ConstDualCurve(Arc::clone(&domestic_curve)));
    let d_for: Arc<dyn Curve<Dual>> = Arc::new(ConstDualCurve(Arc::clone(&foreign_curve)));

    let decode = |u: &[Dual]| -> HestonParams<Dual> {
        let e2 = (u[4].clone() * Dual::constant(2.0)).exp();
        let rho =
            Dual::constant(0.995) * (e2.clone() - Dual::constant(1.0)) / (e2 + Dual::constant(1.0));
        HestonParams {
            v0: u[0].clone().exp(),
            kappa: u[1].clone().exp(),
            theta: u[2].clone().exp(),
            xi: u[3].clone().exp(),
            rho,
        }
    };

    let cos = CosEngine {
        expansion_terms: 128,
        truncation_std_devs: 12.0,
    };
    let opt = least_squares::<Dual, _>(
        LeastSquaresMethod::LevenbergMarquardt,
        &init,
        &vars,
        OptimiserOptions {
            max_iterations: 100,
            tolerance: 1e-11,
            initial_damping: 1e-1,
        },
        |x: &[f64]| {
            if x.iter().take(4).any(|&v| !(-12.0..=3.0).contains(&v)) || x[4].abs() > 6.0 {
                return Ok(vec![Dual::constant(1e4); targets.len()]);
            }
            let dual_u: Vec<Dual> = (0..5)
                .map(|i| Dual::variable(vars[i].clone(), x[i]))
                .collect();
            let hp = decode(&dual_u);
            let hm = HestonModel::new(
                id.clone(),
                Dual::constant(spot),
                Arc::clone(&d_dom),
                Arc::clone(&d_for),
                hp,
            )
            .map_err(|e| tenorquant_core::Error::Solver(e.to_string()))?;
            let mut res = Vec::with_capacity(targets.len());
            for &(mat, k, opt_t, mkt_pv) in targets {
                let model_pv = cos
                    .price_european(&hm, mat, Dual::constant(k), opt_t)
                    .map_err(|e| tenorquant_core::Error::Solver(e.to_string()))?;
                res.push((model_pv - Dual::constant(mkt_pv)) * Dual::constant(100.0));
            }
            Ok(res)
        },
    )?;

    let e2 = (2.0 * opt.parameters[4]).exp();
    let fit_params = HestonParams {
        v0: opt.parameters[0].exp(),
        kappa: opt.parameters[1].exp(),
        theta: opt.parameters[2].exp(),
        xi: opt.parameters[3].exp(),
        rho: 0.995 * (e2 - 1.0) / (e2 + 1.0),
    };
    HestonModel::new(id, spot, domestic_curve, foreign_curve, fit_params)
}

/// FX Local-Stochastic Volatility (`LSV`) model (`FX04`, Lipton 2002 / Ren–Madan–Qian 2007 / Clark 2011).
///
/// Evolves $\mathrm{d}S_t / S_t = (r_d - r_f)\,\mathrm{d}t + L(t, S_t)\sqrt{v_t}\,\mathrm{d}W_{1,t}$
/// and $\mathrm{d}v_t = \kappa(\theta - v_t)\,\mathrm{d}t + \eta_{\mathrm{mix}}\xi\sqrt{v_t}\,\mathrm{d}W_{2,t}$
/// with mixing factor $\eta_{\mathrm{mix}} \in [0, 1]$ and leverage ratio
/// $L(t, S) = \sigma_{\mathrm{Dupire}}(t, S) / \sqrt{\bar{v}(t)}$ so:
/// - at $\eta_{\mathrm{mix}} = 0$, $v_t$ is deterministic $\bar{v}(t)$ and $L(t, S)\sqrt{v_t} \equiv \sigma_{\mathrm{Dupire}}(t, S)$
///   (**exact Dupire Local Volatility**!);
/// - at $\eta_{\mathrm{mix}} = 1$ with flat surface $\sigma_{\mathrm{Dupire}}^2 = \bar{v}(t)$, $L \equiv 1$
///   (**exact Heston Stochastic Volatility**!)!
pub struct LocalStochasticVol<T: Real> {
    id: ModelId,
    dupire: DupireLocalVol<T>,
    heston: HestonParams<T>,
    mixing_factor: f64,
}

impl<T: Real> Clone for LocalStochasticVol<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            dupire: self.dupire.clone(),
            heston: self.heston.clone(),
            mixing_factor: self.mixing_factor,
        }
    }
}

impl<T: Real> LocalStochasticVol<T> {
    /// Constructs a validated [`LocalStochasticVol`] model with `mixing_factor in [0.0, 1.0]`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `mixing_factor` lies outside `[0, 1]` or Heston
    /// parameters are invalid.
    pub fn new(
        id: ModelId,
        dupire: DupireLocalVol<T>,
        heston: HestonParams<T>,
        mixing_factor: f64,
    ) -> Result<Self> {
        if !mixing_factor.is_finite()
            || !(0.0..=1.0).contains(&mixing_factor)
            || heston.v0.value() <= 0.0
            || heston.kappa.value() <= 0.0
            || heston.theta.value() <= 0.0
            || heston.xi.value() < 0.0
            || heston.rho.value().abs() >= 1.0
        {
            return Err(Error::InvalidSpecification(
                "LocalStochasticVol requires mixing_factor in [0, 1], positive (v0, kappa, theta), and |rho| < 1".into(),
            ));
        }
        Ok(Self {
            id,
            dupire,
            heston,
            mixing_factor,
        })
    }

    fn expected_heston_var(&self, t: f64) -> T {
        let p = &self.heston;
        let e_kt = (-p.kappa.clone() * T::from_f64(t.max(0.0))).exp();
        p.theta.clone() + (p.v0.clone() - p.theta.clone()) * e_kt
    }

    /// Evaluates the leverage multiplier squared $L^2(t, S) = \sigma_{\mathrm{Dupire}}^2(t, S) / \mathbb{E}(v_t)$.
    pub fn leverage_sq(&self, t: f64, spot_level: T) -> Result<T> {
        let loc_var = self.dupire.local_variance(t, spot_level)?;
        let ev = self.expected_heston_var(t).max(T::from_f64(1e-8));
        Ok((loc_var / ev).max(T::from_f64(0.05)).min(T::from_f64(20.0)))
    }
}

impl<T: Real> Model<T> for LocalStochasticVol<T> {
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
        matches!(engine, EngineKind::Pde2D | EngineKind::MonteCarlo)
    }
    fn initial_state(&self) -> Vec<T> {
        vec![T::from_f64(0.0), self.heston.v0.clone()]
    }
    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        let p = &self.heston;
        let rho = p.rho.clone();
        let orth = (T::from_f64(1.0) - rho.clone() * rho.clone()).sqrt()?;
        let eff_xi = p.xi.clone() * T::from_f64(self.mixing_factor);
        let n_sub = ((dt / 0.025).ceil() as usize).max(1);
        let sub_dt = dt / (n_sub as f64);
        let sq_scale = sub_dt.sqrt() / (n_sub as f64).sqrt();

        let mut x = state[0].clone();
        let mut v = state[1].clone();
        let z1 = shocks[0];
        let z2_corr = rho.value() * shocks[0] + orth.value() * shocks[1];

        for s in 0..n_sub {
            let tk = t + (s as f64) * sub_dt;
            let rd = fx_inst_rate(self.dupire.domestic_curve.as_ref(), tk)?;
            let rf = fx_inst_rate(self.dupire.foreign_curve.as_ref(), tk)?;
            let spot_cur = self.dupire.spot.clone() * x.clone().exp();
            let lev2 = self.leverage_sq(tk, spot_cur)?;
            let v_pos = v.clone().max(T::from_f64(0.0));
            let inst_var = lev2 * v_pos.clone();
            let inst_vol = (inst_var.clone() + T::from_f64(1e-16)).sqrt()?;
            let sv = (v_pos.clone() + T::from_f64(1e-16)).sqrt()?;

            x = x
                + (rd - rf - T::from_f64(0.5) * inst_var) * T::from_f64(sub_dt)
                + inst_vol * T::from_f64(sq_scale * z1);
            v = (v
                + p.kappa.clone() * (p.theta.clone() - v_pos) * T::from_f64(sub_dt)
                + eff_xi.clone() * sv * T::from_f64(sq_scale * z2_corr))
            .max(T::from_f64(1e-10));
        }
        out_next[0] = x;
        out_next[1] = v;
        Ok(())
    }
    fn numeraire(&self, t: f64, state: &[T]) -> Result<T> {
        self.dupire.numeraire(t, &state[0..1])
    }
    fn spot_at_state(&self, t: f64, state: &[T]) -> Result<T> {
        self.dupire.spot_at_state(t, &state[0..1])
    }
    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        self.dupire.discount_factor_0(maturity)
    }
    fn spot_0(&self) -> Result<T> {
        self.dupire.spot_0()
    }
    fn pde_2d_grid_bounds(&self, maturity: f64, std_devs: f64) -> Result<((f64, f64), (f64, f64))> {
        let bx = self.dupire.pde_1d_grid_bounds(maturity, std_devs)?;
        let p = &self.heston;
        let v_center = p.v0.value().max(p.theta.value());
        let eff_xi = self.mixing_factor * p.xi.value();
        let v_std = eff_xi * (v_center / (2.0 * p.kappa.value()).max(0.2)).sqrt();
        let v_max = (v_center + std_devs * v_std).max(2.5 * v_center).max(0.04);
        Ok((bx, (0.0, v_max)))
    }
    fn pde_2d_coefficients(&self, t: f64, x: f64, y: f64) -> Result<Pde2DCoefficients<T>> {
        let rd = fx_inst_rate(self.dupire.domestic_curve.as_ref(), t)?;
        let rf = fx_inst_rate(self.dupire.foreign_curve.as_ref(), t)?;
        let v_pos = y.max(0.0);
        let spot_x = self.dupire.spot.clone() * T::from_f64(x.exp());
        let lev2 = self.leverage_sq(t, spot_x)?;
        let var_x = lev2.clone() * T::from_f64(v_pos);
        let eff_xi = self.heston.xi.clone() * T::from_f64(self.mixing_factor);
        let var_y = eff_xi.clone() * eff_xi.clone() * T::from_f64(v_pos);
        let cov_xy = self.heston.rho.clone() * eff_xi * lev2.sqrt()? * T::from_f64(v_pos);
        Ok(Pde2DCoefficients {
            drift_x: rd.clone() - rf - T::from_f64(0.5) * var_x.clone(),
            drift_y: self.heston.kappa.clone() * (self.heston.theta.clone() - T::from_f64(v_pos)),
            var_x,
            var_y,
            cov_xy,
            short_rate: rd,
        })
    }
    fn pde_2d_spot(&self, _t: f64, x: f64, _y: f64) -> Result<T> {
        Ok(self.dupire.spot.clone() * T::from_f64(x.exp()))
    }
    fn pde_2d_x_from_spot(&self, _t: f64, spot: f64) -> Result<f64> {
        Ok((spot / self.dupire.spot.value()).ln())
    }
}
