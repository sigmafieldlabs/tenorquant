//! Equity structured products with Savine–Andreasen fuzzy barrier smoothing for stable `Dual` and
//! `AdjointTape` Greeks (`EQ06`):
//! - [`AutocallableNote`] (Phoenix / Athena step-down memory-coupon autocallable with KI put),
//! - [`EquityLinkedNote`] (`ELN` / reverse convertible / capped bull participation note),
//! - [`EquityAccumulator`] (discounted periodic share accumulator with $2\times$ downside gearing & KO),
//! - [`EquityBarrierOption`] (single/double KI/KO equity option with discrete dividends),
//! - [`CliquetOption`] (locally & globally capped/floored forward-starting return sum),
//! - [`WorstOfBasketNote`] (correlated multi-asset worst-of option & autocallable note with smooth soft-min).

use tenorquant_core::{Pcg64, Real, SobolGenerator, inverse_normal_cdf};
use tenorquant_market::{Error, OptionType, Result};
use tenorquant_pricing::{
    BarrierSpec, EngineSpec, ExerciseStyle, Model, SmoothingConfig, VanillaOptionSpec,
    price_vanilla_with_engine, smooth_heaviside,
};

/// Step-down Phoenix / Athena Equity Autocallable Note (`EQ06`).
///
/// Supports memory ("snowball") or non-memory conditional coupons above `coupon_barrier_ratio * initial_spot`,
/// early autocall redemption (`1.0 + coupon`) above `autocall_barrier_ratios[j] * initial_spot`,
/// and terminal European knock-in put downside below `put_knock_in_ratio * initial_spot`.
#[derive(Debug, Clone)]
pub struct AutocallableNote {
    /// Principal notional (`> 0`).
    pub notional: f64,
    /// Initial fixing spot $S_0 > 0$.
    pub initial_spot: f64,
    /// Strictly ascending observation/payment times in years (`len == M >= 1`).
    pub observation_times: Vec<f64>,
    /// Step-down autocall barrier ratios (`len == M`, e.g. `[1.05, 1.00, 0.95, 0.90]`).
    pub autocall_barrier_ratios: Vec<f64>,
    /// Conditional coupon barrier ratio (e.g. `0.75` for Phoenix, or equal to autocall barrier for Athena).
    pub coupon_barrier_ratio: f64,
    /// Periodic coupon rate paid when `S(t_j) >= coupon_barrier_ratio * S_0` (e.g. `0.025` = 2.5% per quarter).
    pub periodic_coupon: f64,
    /// Whether unpaid missed coupons accumulate and pay out when the coupon barrier is next breached (`Memory`).
    pub memory_coupon: bool,
    /// Terminal downside European knock-in barrier ratio (e.g. `0.65` = 65% of $S_0$).
    pub put_knock_in_ratio: f64,
    /// Downside put strike ratio (typically `1.00` or `0.80` for buffered airbag autocallables).
    pub put_strike_ratio: f64,
    /// Relative barrier smoothing half-width (`0.01` = 1% of $S_0$) for smooth `Dual`/`Adjoint` Greeks (`0.0` = sharp).
    pub smoothing_width_ratio: f64,
}

impl AutocallableNote {
    fn validate(&self) -> Result<()> {
        let m = self.observation_times.len();
        if !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.initial_spot.is_finite()
            || self.initial_spot <= 0.0
            || m == 0
            || self.autocall_barrier_ratios.len() != m
            || self.put_strike_ratio <= 0.0
            || self.smoothing_width_ratio < 0.0
        {
            return Err(Error::InvalidSpecification(
                "invalid AutocallableNote parameters".into(),
            ));
        }
        for (i, &t) in self.observation_times.iter().enumerate() {
            if !t.is_finite() || t <= 0.0 || (i > 0 && t <= self.observation_times[i - 1]) {
                return Err(Error::InvalidSpecification(
                    "AutocallableNote observation_times must be strictly ascending and positive"
                        .into(),
                ));
            }
        }
        Ok(())
    }

    /// Prices the [`AutocallableNote`] on any generic [`Model<T>`] (`BlackScholes`, `Dupire`,
    /// `Heston`, `LSV`, or `MertonJumpDiffusion`) via deterministic scrambled Sobol / PCG Monte Carlo,
    /// preserving smooth `T: Real` sensitivities (`Dual` & `AdjointTape`).
    ///
    /// # Errors
    ///
    /// Propagates validation or model simulation errors.
    pub fn price_mc<T: Real>(
        &self,
        model: &dyn Model<T>,
        paths: usize,
        steps_per_period: usize,
        seed: u64,
    ) -> Result<T> {
        self.validate()?;
        if paths < 16 || steps_per_period == 0 {
            return Err(Error::InvalidSpecification(
                "AutocallableNote::price_mc requires paths >= 16 and steps_per_period >= 1".into(),
            ));
        }
        let m = self.observation_times.len();
        let fdim = model.factor_dim();
        let sdim = model.state_dim();
        let eps = self.smoothing_width_ratio * self.initial_spot;
        let sm = if eps > 0.0 {
            Some(SmoothingConfig::new(eps)?)
        } else {
            None
        };

        // Pre-fetch observation discount factors
        let mut dfs = Vec::with_capacity(m);
        for &t_obs in &self.observation_times {
            dfs.push(model.discount_factor_0(t_obs)?);
        }

        let mut total_pv = T::from_f64(0.0);
        let mut normals = vec![0.0_f64; fdim];

        for p_idx in 0..paths {
            let mut rng = Pcg64::new(seed, p_idx as u64);
            let mut state = model.initial_state();
            let mut next_state = state.clone();
            let mut alive = T::from_f64(1.0);
            let mut unpaid_coupons = T::from_f64(0.0);
            let mut path_pv = T::from_f64(0.0);
            let mut t_prev = 0.0_f64;

            for (obs_idx, df_obs) in dfs.iter().enumerate().take(m) {
                let t_obs = self.observation_times[obs_idx];
                let dt = (t_obs - t_prev) / (steps_per_period as f64);
                for _ in 0..steps_per_period {
                    for slot in &mut normals {
                        *slot = inverse_normal_cdf(rng.next_open_u01())?;
                    }
                    model.evolve_step(t_prev, dt, &state, &normals, &mut next_state)?;
                    state.clone_from_slice(&next_state[..sdim]);
                    t_prev += dt;
                }
                t_prev = t_obs;

                let spot_j = model.spot_at_state(t_obs, &state)?;
                let cpn_bar = T::from_f64(self.coupon_barrier_ratio * self.initial_spot);
                let hit_cpn = smooth_heaviside(spot_j.clone() - cpn_bar, false, sm);

                let accrued = unpaid_coupons.clone() + T::from_f64(self.periodic_coupon);
                let paid_cpn = if self.memory_coupon {
                    hit_cpn.clone() * accrued.clone()
                } else {
                    hit_cpn.clone() * T::from_f64(self.periodic_coupon)
                };
                unpaid_coupons = if self.memory_coupon {
                    (T::from_f64(1.0) - hit_cpn) * accrued
                } else {
                    T::from_f64(0.0)
                };

                path_pv = path_pv
                    + alive.clone() * paid_cpn * T::from_f64(self.notional) * df_obs.clone();

                let call_bar =
                    T::from_f64(self.autocall_barrier_ratios[obs_idx] * self.initial_spot);
                let hit_call = smooth_heaviside(spot_j.clone() - call_bar, false, sm);
                // Early / final autocall principal redemption
                path_pv = path_pv
                    + alive.clone()
                        * hit_call.clone()
                        * T::from_f64(self.notional)
                        * df_obs.clone();
                alive = alive * (T::from_f64(1.0) - hit_call);

                // On final observation `m - 1`, any surviving `alive` weight receives `(1 - KI_loss)`
                if obs_idx + 1 == m {
                    let ki_bar = T::from_f64(self.put_knock_in_ratio * self.initial_spot);
                    let knocked_in = smooth_heaviside(ki_bar - spot_j.clone(), false, sm);
                    let perf = spot_j / T::from_f64(self.initial_spot * self.put_strike_ratio);
                    let put_loss = (T::from_f64(1.0) - perf).max(T::from_f64(0.0));
                    let redemption_frac = T::from_f64(1.0) - knocked_in * put_loss;
                    path_pv = path_pv
                        + alive.clone()
                            * redemption_frac
                            * T::from_f64(self.notional)
                            * dfs[obs_idx].clone();
                }
            }
            total_pv = total_pv + path_pv;
        }
        Ok(total_pv / T::from_f64(paths as f64))
    }
}

/// Principal-protected or yield-enhanced Equity-Linked Note (`ELN`, `EQ06`).
///
/// Combines a guaranteed floor redemption (`protection_ratio` in `[0, 1]`, e.g. `1.0` for 100%
/// principal-protected bull note, or `0.0` with short put for reverse convertible) plus capped
/// upside participation $\min(\mathrm{cap}, \alpha \max(S_T / S_0 - K_{\mathrm{call}}, 0))$ and
/// fixed coupon `fixed_coupon_rate`.
#[derive(Debug, Clone)]
pub struct EquityLinkedNote {
    /// Principal notional (`> 0`).
    pub notional: f64,
    /// Initial reference spot $S_0 > 0$.
    pub initial_spot: f64,
    /// Maturity in years (`> 0`).
    pub maturity: f64,
    /// Fixed guaranteed coupon fraction paid at maturity (`>= 0`).
    pub fixed_coupon: f64,
    /// Upside call strike ratio (`1.0` = ATM).
    pub upside_strike_ratio: f64,
    /// Upside participation factor (`>= 0`, e.g. `1.20` = 120%).
    pub participation: f64,
    /// Optional cap on upside return (`None` = uncapped; `Some(0.25)` = capped at +25%).
    pub upside_cap_return: Option<f64>,
    /// Optional short downside put strike ratio (`None` = 100% principal protected; `Some(0.85)` = 85% reverse convertible).
    pub downside_put_strike_ratio: Option<f64>,
}

impl EquityLinkedNote {
    /// Prices the [`EquityLinkedNote`] analytically or via any [`EngineSpec`] on `model` by
    /// decomposing into zero-coupon bond + call spread - geared downside put!
    ///
    /// # Errors
    ///
    /// Propagates validation or vanilla-engine errors.
    pub fn price<T: Real>(&self, model: &dyn Model<T>, engine: &EngineSpec) -> Result<T> {
        if !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.initial_spot.is_finite()
            || self.initial_spot <= 0.0
            || !self.maturity.is_finite()
            || self.maturity <= 0.0
            || self.participation < 0.0
        {
            return Err(Error::InvalidSpecification(
                "invalid EquityLinkedNote parameters".into(),
            ));
        }
        let df = model.discount_factor_0(self.maturity)?;
        let mut pv = T::from_f64(self.notional * (1.0 + self.fixed_coupon)) * df;

        if self.participation > 0.0 {
            let k1 = self.initial_spot * self.upside_strike_ratio;
            let call1 = price_vanilla_with_engine(
                model,
                &VanillaOptionSpec::european(OptionType::Call, T::from_f64(k1), self.maturity),
                engine,
            )?;
            let mut upside_unit = call1 / T::from_f64(self.initial_spot);
            if let Some(cap_ret) = self.upside_cap_return {
                if cap_ret <= 0.0 {
                    return Err(Error::InvalidSpecification(
                        "EquityLinkedNote upside_cap_return must be positive".into(),
                    ));
                }
                let k2 =
                    self.initial_spot * (self.upside_strike_ratio + cap_ret / self.participation);
                let call2 = price_vanilla_with_engine(
                    model,
                    &VanillaOptionSpec::european(OptionType::Call, T::from_f64(k2), self.maturity),
                    engine,
                )?;
                upside_unit = upside_unit - call2 / T::from_f64(self.initial_spot);
            }
            pv = pv + T::from_f64(self.notional * self.participation) * upside_unit;
        }

        if let Some(put_ratio) = self.downside_put_strike_ratio {
            if put_ratio <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "EquityLinkedNote downside_put_strike_ratio must be positive".into(),
                ));
            }
            let kp = self.initial_spot * put_ratio;
            let put_pv = price_vanilla_with_engine(
                model,
                &VanillaOptionSpec::european(OptionType::Put, T::from_f64(kp), self.maturity),
                engine,
            )?;
            // Gearing `1 / kp` so at S_T = 0 the investor loses 100% of notional!
            pv = pv - T::from_f64(self.notional / kp) * put_pv;
        }
        Ok(pv)
    }
}

/// Discounted Share Equity Accumulator (`EQ06`).
///
/// On each observation date $t_j$:
/// - If $S_{t_j} \ge B_{\mathrm{KO}}$ (and `j >= guaranteed_periods`), the contract knocks out early;
/// - Otherwise the investor buys `shares_per_period` (when $S_{t_j} \ge K_{\mathrm{acc}}$) or
///   `downside_gearing * shares_per_period` (when $S_{t_j} < K_{\mathrm{acc}}$, typically $2\times$)
///   at discounted `accumulation_strike` $K_{\mathrm{acc}} < S_0$.
#[derive(Debug, Clone)]
pub struct EquityAccumulator {
    /// Base shares accumulated per period (`> 0`).
    pub shares_per_period: f64,
    /// Discounted accumulation strike $K_{\mathrm{acc}} > 0$.
    pub accumulation_strike: f64,
    /// Up-and-out knock-out barrier $B_{\mathrm{KO}} > K_{\mathrm{acc}}$.
    pub knock_out_barrier: f64,
    /// Downside gearing multiplier when $S_t < K_{\mathrm{acc}}$ (`2.0` standard "double-up").
    pub downside_gearing: f64,
    /// Number of initial periods guaranteed even if $S_t \ge B_{\mathrm{KO}}$.
    pub guaranteed_periods: usize,
    /// Strictly ascending fixing/settlement times in years.
    pub observation_times: Vec<f64>,
    /// Smoothing half-width in share price units for smooth barrier AD Greeks.
    pub smoothing_half_width: f64,
}

impl EquityAccumulator {
    /// Prices the [`EquityAccumulator`] from the investor's perspective via Monte Carlo on `model`.
    ///
    /// # Errors
    ///
    /// Propagates validation or simulation errors.
    pub fn price_mc<T: Real>(&self, model: &dyn Model<T>, paths: usize, seed: u64) -> Result<T> {
        let m = self.observation_times.len();
        if self.shares_per_period <= 0.0
            || self.accumulation_strike <= 0.0
            || self.knock_out_barrier <= self.accumulation_strike
            || self.downside_gearing < 1.0
            || m == 0
            || paths < 16
        {
            return Err(Error::InvalidSpecification(
                "invalid EquityAccumulator specification".into(),
            ));
        }
        let mut dfs = Vec::with_capacity(m);
        for &t in &self.observation_times {
            dfs.push(model.discount_factor_0(t)?);
        }

        let fdim = model.factor_dim();
        let sdim = model.state_dim();
        let mut normals = vec![0.0_f64; fdim];
        let eps = self.smoothing_half_width.max(0.0);
        let sm = if eps > 0.0 {
            Some(SmoothingConfig::new(eps)?)
        } else {
            None
        };
        let mut total = T::from_f64(0.0);

        for p_idx in 0..paths {
            let mut rng = Pcg64::new(seed, p_idx as u64);
            let mut state = model.initial_state();
            let mut next_state = state.clone();
            let mut alive = T::from_f64(1.0);
            let mut path_pv = T::from_f64(0.0);
            let mut t_prev = 0.0_f64;

            for (j, &t_obs) in self.observation_times.iter().enumerate() {
                let dt = t_obs - t_prev;
                for slot in &mut normals {
                    *slot = inverse_normal_cdf(rng.next_open_u01())?;
                }
                model.evolve_step(t_prev, dt, &state, &normals, &mut next_state)?;
                state.clone_from_slice(&next_state[..sdim]);
                t_prev = t_obs;

                let s_j = model.spot_at_state(t_obs, &state)?;
                let hit_ko =
                    smooth_heaviside(s_j.clone() - T::from_f64(self.knock_out_barrier), false, sm);
                if j >= self.guaranteed_periods {
                    alive = alive * (T::from_f64(1.0) - hit_ko);
                }
                let below_strike = smooth_heaviside(
                    T::from_f64(self.accumulation_strike) - s_j.clone(),
                    true,
                    sm,
                );
                let qty_mult =
                    T::from_f64(1.0) + T::from_f64(self.downside_gearing - 1.0) * below_strike;
                let flow = qty_mult
                    * T::from_f64(self.shares_per_period)
                    * (s_j - T::from_f64(self.accumulation_strike));
                let eff_alive = if j < self.guaranteed_periods {
                    T::from_f64(1.0)
                } else {
                    alive.clone()
                };
                path_pv = path_pv + eff_alive * flow * dfs[j].clone();
            }
            total = total + path_pv;
        }
        Ok(total / T::from_f64(paths as f64))
    }
}

/// Single or double Knock-In / Knock-Out Equity Barrier Option (`EQ06`).
#[derive(Debug, Clone)]
pub struct EquityBarrierOption {
    /// Call or Put.
    pub option_type: OptionType,
    /// Strike price $K > 0$.
    pub strike: f64,
    /// Share/notional multiplier (`> 0`).
    pub multiplier: f64,
    /// Expiry in years (`> 0`).
    pub maturity: f64,
    /// Barrier specification (`Up`/`Down`, `In`/`Out`, `Continuous`/`Discrete`).
    pub barrier: BarrierSpec,
}

impl EquityBarrierOption {
    /// Prices the [`EquityBarrierOption`] on `model` via `engine_spec` (`Pde1D` or `MonteCarlo`).
    ///
    /// # Errors
    ///
    /// Propagates engine validation or pricing errors.
    pub fn price<T: Real>(&self, model: &dyn Model<T>, engine_spec: &EngineSpec) -> Result<T> {
        let spec = VanillaOptionSpec {
            option_type: self.option_type,
            strike: T::from_f64(self.strike),
            notional: self.multiplier,
            exercise: ExerciseStyle::European {
                maturity: self.maturity,
            },
            barrier: Some(self.barrier.clone()),
        };
        price_vanilla_with_engine(model, &spec, engine_spec)
    }
}

/// Forward-starting Ratchet / Napoleon Equity Cliquet Option (`EQ06`):
///
/// $$\mathrm{Payoff}_T = N \cdot \max\!\left(F_{\mathrm{global}},\; \min\!\left(C_{\mathrm{global}},\; c_{\mathrm{base}} + \sum_{k=1}^{m} \max\!\left(f_{\mathrm{local}}, \min\!\left(c_{\mathrm{local}}, \frac{S_{t_k}}{S_{t_{k-1}}} - 1\right)\right)\right)\right).$$
#[derive(Debug, Clone)]
pub struct CliquetOption {
    /// Principal notional (`> 0`).
    pub notional: f64,
    /// Strictly ascending reset times $t_1 < \dots < t_m$ (`t_0 = 0.0`).
    pub reset_times: Vec<f64>,
    /// Periodic local floor $f_{\mathrm{local}}$ (e.g. `-0.05` or `0.0`).
    pub local_floor: f64,
    /// Periodic local cap $c_{\mathrm{local}}$ (e.g. `0.04`).
    pub local_cap: f64,
    /// Global floor $F_{\mathrm{global}}$ (e.g. `0.0`).
    pub global_floor: f64,
    /// Optional global cap $C_{\mathrm{global}}$.
    pub global_cap: Option<f64>,
    /// Optional fixed base coupon $c_{\mathrm{base}}$ (used in Napoleon structures, e.g. `0.08` + negative capped returns).
    pub base_coupon: f64,
}

impl CliquetOption {
    /// Prices the [`CliquetOption`] on `model` via Monte Carlo, exposing forward-smile sensitivity
    /// across `EquityDupireLocalVol`, `EquityHestonModel`, and `EquityLocalStochasticVol`.
    ///
    /// # Errors
    ///
    /// Propagates validation or simulation errors.
    pub fn price_mc<T: Real>(
        &self,
        model: &dyn Model<T>,
        paths: usize,
        steps_per_period: usize,
        seed: u64,
    ) -> Result<T> {
        let m = self.reset_times.len();
        if self.notional <= 0.0
            || m == 0
            || self.local_cap < self.local_floor
            || paths < 16
            || steps_per_period == 0
        {
            return Err(Error::InvalidSpecification(
                "invalid CliquetOption specification".into(),
            ));
        }
        let t_final = self.reset_times[m - 1];
        let df_final = model.discount_factor_0(t_final)?;
        let fdim = model.factor_dim();
        let sdim = model.state_dim();
        let mut normals = vec![0.0_f64; fdim];
        let mut total = T::from_f64(0.0);

        for p_idx in 0..paths {
            let mut rng = Pcg64::new(seed, p_idx as u64);
            let mut state = model.initial_state();
            let mut next_state = state.clone();
            let mut s_prev = model.spot_at_state(0.0, &state)?;
            let mut t_prev = 0.0_f64;
            let mut sum_ret = T::from_f64(self.base_coupon);

            for &t_obs in &self.reset_times {
                let dt = (t_obs - t_prev) / (steps_per_period as f64);
                for _ in 0..steps_per_period {
                    for slot in &mut normals {
                        *slot = inverse_normal_cdf(rng.next_open_u01())?;
                    }
                    model.evolve_step(t_prev, dt, &state, &normals, &mut next_state)?;
                    state.clone_from_slice(&next_state[..sdim]);
                    t_prev += dt;
                }
                t_prev = t_obs;
                let s_cur = model.spot_at_state(t_obs, &state)?;
                let ret = s_cur.clone() / s_prev - T::from_f64(1.0);
                let clamped = ret
                    .max(T::from_f64(self.local_floor))
                    .min(T::from_f64(self.local_cap));
                sum_ret = sum_ret + clamped;
                s_prev = s_cur;
            }
            let mut payoff = sum_ret.max(T::from_f64(self.global_floor));
            if let Some(g_cap) = self.global_cap {
                payoff = payoff.min(T::from_f64(g_cap));
            }
            total = total + payoff * T::from_f64(self.notional) * df_final.clone();
        }
        Ok(total / T::from_f64(paths as f64))
    }
}

/// Multi-asset Correlated Worst-Of Basket Option / Reverse Convertible Note (`EQ06`).
///
/// Uses exact Cholesky factorisation of the $d \times d$ correlation matrix, scrambled
/// [`SobolGenerator`] quasi-Monte Carlo, and an optional smooth `soft_min_temperature`
/// ($\mathrm{softmin}_\tau(x_1, \dots, x_d) = -\tau \ln \frac{1}{d}\sum_i e^{-x_i / \tau}$) so
/// cross-asset delta, vega, and correlation sensitivity $\partial V / \partial \rho$ are smooth!
#[derive(Debug, Clone)]
pub struct WorstOfBasketNote {
    /// Principal notional (`> 0`).
    pub notional: f64,
    /// Initial spot prices $S_{i, 0} > 0$ (`len == d >= 2`).
    pub spots: Vec<f64>,
    /// Annualised forward growth rates $r - q_i - b_i$ per asset (`len == d`).
    pub forward_drifts: Vec<f64>,
    /// Annualised volatilities $\sigma_i > 0$ per asset (`len == d`).
    pub volatilities: Vec<f64>,
    /// Row-major $d \times d$ symmetric positive-definite correlation matrix (`len == d * d`).
    pub correlation_matrix: Vec<f64>,
    /// Risk-free discount rate $r$.
    pub discount_rate: f64,
    /// Maturity in years (`> 0`).
    pub maturity: f64,
    /// Call or Put on the worst-performing relative ratio $\min_i (S_{i, T} / S_{i, 0})$.
    pub option_type: OptionType,
    /// Relative performance strike (e.g. `1.00` for ATM worst-of call/put).
    pub strike_ratio: f64,
    /// Optional soft-min temperature $\tau > 0$ (`None` = exact sharp $\min_i$).
    pub soft_min_temperature: Option<f64>,
}

fn cholesky_lower<T: Real>(corr: &[T], d: usize) -> Result<Vec<T>> {
    let mut l = vec![T::from_f64(0.0); d * d];
    for i in 0..d {
        for j in 0..=i {
            let mut sum = corr[i * d + j].clone();
            for k in 0..j {
                sum = sum - l[i * d + k].clone() * l[j * d + k].clone();
            }
            if i == j {
                if sum.value() <= 1e-12 {
                    return Err(Error::InvalidSpecification(
                        "WorstOfBasketNote correlation matrix is not positive definite".into(),
                    ));
                }
                l[i * d + j] = sum.sqrt()?;
            } else {
                l[i * d + j] = sum / l[j * d + j].clone();
            }
        }
    }
    Ok(l)
}

impl WorstOfBasketNote {
    /// Generic pricing kernel over scalar `T: Real` (supporting `Dual` / `Adjoint` differentiation
    /// with respect to `spots`, `volatilities`, and off-diagonal `correlation`!).
    ///
    /// # Errors
    ///
    /// Returns an error if dimensions mismatch, correlation is non-SPD, or `paths < 16`.
    pub fn price_generic<T: Real>(
        &self,
        spots: &[T],
        volatilities: &[T],
        corr: &[T],
        paths: usize,
        seed: u64,
    ) -> Result<T> {
        let d = spots.len();
        if d < 2
            || volatilities.len() != d
            || self.forward_drifts.len() != d
            || corr.len() != d * d
            || self.notional <= 0.0
            || self.maturity <= 0.0
            || paths < 16
        {
            return Err(Error::InvalidSpecification(
                "invalid WorstOfBasketNote dimensions or parameters".into(),
            ));
        }
        let chol = cholesky_lower(corr, d)?;
        let mut sobol = SobolGenerator::with_scramble(d, Some(seed))?;
        let mut u_buf = vec![0.0_f64; d];
        let mut z_indep = vec![0.0_f64; d];
        let root_t = self.maturity.sqrt();
        let df = (-self.discount_rate * self.maturity).exp();
        let s0_ref = &self.spots;
        if s0_ref.len() != d {
            return Err(Error::InvalidSpecification(
                "WorstOfBasketNote initial spots length mismatch".into(),
            ));
        }

        let mut total = T::from_f64(0.0);
        for _ in 0..paths {
            sobol.next_point(&mut u_buf)?;
            for k in 0..d {
                z_indep[k] = inverse_normal_cdf(u_buf[k].clamp(1e-12, 1.0 - 1e-12))?;
            }
            let mut perfs = Vec::with_capacity(d);
            for i in 0..d {
                let mut z_corr = T::from_f64(0.0);
                for k in 0..=i {
                    z_corr = z_corr + chol[i * d + k].clone() * T::from_f64(z_indep[k]);
                }
                let vol_i = &volatilities[i];
                let drift = T::from_f64(self.forward_drifts[i] * self.maturity)
                    - T::from_f64(0.5 * self.maturity) * vol_i.clone() * vol_i.clone();
                let s_t =
                    spots[i].clone() * (drift + vol_i.clone() * T::from_f64(root_t) * z_corr).exp();
                perfs.push(s_t / T::from_f64(s0_ref[i]));
            }

            let worst_perf = match self.soft_min_temperature {
                None => {
                    let mut m_val = perfs[0].clone();
                    for p in perfs.into_iter().skip(1) {
                        m_val = m_val.min(p);
                    }
                    m_val
                }
                Some(tau) => {
                    let tau_eff = tau.max(1e-4);
                    let mut m_min = perfs[0].value();
                    for p in &perfs[1..] {
                        m_min = m_min.min(p.value());
                    }
                    let shift = T::from_f64(m_min);
                    let mut sum_exp = T::from_f64(0.0);
                    for p in perfs {
                        sum_exp = sum_exp + (-(p - shift.clone()) / T::from_f64(tau_eff)).exp();
                    }
                    // Normalized unbiased LogSumExp (`softmin(c, ..., c) == c`!)
                    shift - T::from_f64(tau_eff) * (sum_exp / T::from_f64(d as f64)).ln()?
                }
            };

            let k_t = T::from_f64(self.strike_ratio);
            let intr = match self.option_type {
                OptionType::Call => (worst_perf - k_t).max(T::from_f64(0.0)),
                OptionType::Put => (k_t - worst_perf).max(T::from_f64(0.0)),
            };
            total = total + intr;
        }
        Ok(total * T::from_f64(self.notional * df / (paths as f64)))
    }

    /// Evaluates [`WorstOfBasketNote`] in `f64`.
    ///
    /// # Errors
    ///
    /// Propagates [`Self::price_generic`] errors.
    pub fn price(&self, paths: usize, seed: u64) -> Result<f64> {
        self.price_generic(
            &self.spots,
            &self.volatilities,
            &self.correlation_matrix,
            paths,
            seed,
        )
    }
}
