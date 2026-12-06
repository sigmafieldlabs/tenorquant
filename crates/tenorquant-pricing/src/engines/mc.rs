//! Seeded pseudo-random (`Pcg64`) and quasi-random (`SobolGenerator` + `BrownianBridge`)
//! `MonteCarloEngine` supporting deterministic native-parallel/WASM path reduction, two-pass
//! Longstaff–Schwartz (`Lsmc`) Bermudan/American valuation, `PR02` `Payoff` simulation, and
//! checkpointed `AdjointTape` pathwise Monte Carlo Greeks (`PR03`).

use std::collections::BTreeMap;

use tenorquant_core::{
    Adjoint, AdjointGradient, BasisKind, BasisRegression, BrownianBridge, Currency, Date, DayCount,
    DayCountContext, Pcg64, Real, SampleStats, SobolGenerator, TapeScope, parallel,
};
use tenorquant_data::CurrencyPair;
use tenorquant_market::{Error, Market, Result, convert_to_quote};

use crate::engines::{BarrierKnock, BarrierMonitoring, ExerciseStyle, VanillaOptionSpec};
use crate::payoff::{
    ObservableRegistry, Payoff, PayoffPathProvider, SmoothingConfig, analyse_payoff,
    evaluate_payoff,
};
use crate::{EngineKind, EngineSpec, LsmcBasisSpec, Model, ProductState};

/// Summary of a primal Monte Carlo valuation (`PR03`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonteCarloResult {
    /// Discounted Monte Carlo mean present value.
    pub present_value: f64,
    /// Sample standard error of the Monte Carlo estimator.
    pub standard_error: f64,
    /// Number of effective path observations aggregated.
    pub paths: usize,
}

/// Summary of a two-pass Longstaff–Schwartz (`Lsmc`) Bermudan/American valuation (`PR03`).
///
/// Pass 1 fits the SVD basis continuation regressions on `paths` training paths (`in_sample_pv`);
/// Pass 2 evaluates the frozen continuation rule on an independent stream of `paths` valuation
/// paths (`out_of_sample_pv`), eliminating foresight bias!
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LsmcResult {
    /// Foresight-free Pass-2 out-of-sample present value (primary unbiased estimator).
    pub out_of_sample_pv: f64,
    /// Standard error of `out_of_sample_pv`.
    pub out_of_sample_se: f64,
    /// Pass-1 in-sample training present value (slight upward foresight bias).
    pub in_sample_pv: f64,
    /// Standard error of `in_sample_pv`.
    pub in_sample_se: f64,
}

/// Summary of a checkpointed reverse-mode `AdjointTape` pathwise Monte Carlo run (`PR03` / `AN01`).
#[derive(Debug, Clone)]
pub struct MonteCarloAdjointResult {
    /// Mean pathwise present value.
    pub present_value: f64,
    /// Sample standard error of `present_value`.
    pub standard_error: f64,
    /// Mean pathwise gradient mapped onto [`AdjointGradient`].
    pub gradient: AdjointGradient,
}

/// Deterministic pseudo-random / quasi-random Monte Carlo engine (`PR03`).
#[derive(Debug, Clone)]
pub struct MonteCarloEngine {
    /// Number of simulated paths (`>= 2`).
    pub paths: usize,
    /// 64-bit deterministic seed.
    pub seed: u64,
    /// Use `SobolGenerator` (`true`) or `Pcg64` (`false`).
    pub quasi_random: bool,
    /// Antithetic variance reduction (`+Z` paired with `-Z`).
    pub antithetic: bool,
    /// Construct Wiener increments via `BrownianBridge`.
    pub brownian_bridge: bool,
    /// Optional Longstaff–Schwartz polynomial basis.
    pub lsmc_basis: Option<LsmcBasisSpec>,
    /// Optional Savine–Andreasen ramp half-width for smoothed pathwise AD.
    pub smoothing_half_width: Option<f64>,
}

impl Default for MonteCarloEngine {
    fn default() -> Self {
        Self {
            paths: 4096,
            seed: 42,
            quasi_random: false,
            antithetic: true,
            brownian_bridge: false,
            lsmc_basis: Some(LsmcBasisSpec::WeightedLaguerre { degree: 3 }),
            smoothing_half_width: None,
        }
    }
}

impl MonteCarloEngine {
    /// Constructs a [`MonteCarloEngine`] from an [`EngineSpec::MonteCarlo`].
    ///
    /// # Errors
    ///
    /// Returns an error if `spec` is not `EngineSpec::MonteCarlo` or fails validation.
    pub fn from_spec(spec: &EngineSpec) -> Result<Self> {
        spec.validate()?;
        match spec {
            EngineSpec::MonteCarlo {
                paths,
                seed,
                quasi_random,
                antithetic,
                brownian_bridge,
                lsmc_basis,
                smoothing_half_width,
            } => Ok(Self {
                paths: *paths,
                seed: *seed,
                quasi_random: *quasi_random,
                antithetic: *antithetic,
                brownian_bridge: *brownian_bridge,
                lsmc_basis: *lsmc_basis,
                smoothing_half_width: *smoothing_half_width,
            }),
            other => Err(Error::InvalidSpecification(format!(
                "expected EngineSpec::MonteCarlo, found {other:?}"
            ))),
        }
    }

    fn basis_kind(&self) -> BasisKind {
        match self.lsmc_basis {
            Some(LsmcBasisSpec::Monomial { degree }) => BasisKind::Monomial { degree },
            Some(LsmcBasisSpec::Laguerre { degree }) => BasisKind::Laguerre { degree },
            Some(LsmcBasisSpec::WeightedLaguerre { degree }) => {
                BasisKind::WeightedLaguerre { degree }
            }
            None => BasisKind::WeightedLaguerre { degree: 3 },
        }
    }

    /// Generates independent standard-normal shock matrix `[n_steps * factor_dim]` for path `path_idx`
    /// under `seed_offset` (`0` for Pass 1, `1` for Pass 2 out-of-sample).
    fn generate_path_shocks(
        &self,
        path_idx: usize,
        seed_offset: u64,
        times: &[f64],
        factor_dim: usize,
        sobol_opt: Option<&SobolGenerator>,
        bridge_opt: Option<&BrownianBridge>,
    ) -> Result<Vec<f64>> {
        let n_steps = times.len();
        let total_draws = n_steps * factor_dim;
        let base_idx = if self.antithetic {
            path_idx / 2
        } else {
            path_idx
        };
        let sign = if self.antithetic && path_idx % 2 == 1 {
            -1.0
        } else {
            1.0
        };

        let mut raw = vec![0.0_f64; total_draws];
        if let Some(sobol) = sobol_opt {
            sobol.normal_point_at(base_idx as u64, &mut raw)?;
        } else {
            let mut rng = Pcg64::for_path(
                self.seed
                    .wrapping_add(seed_offset.wrapping_mul(0x9E37_79B9_7F4A_7C15)),
                base_idx as u64,
                total_draws,
            );
            for slot in &mut raw {
                *slot = rng.next_standard_normal();
            }
        }
        if sign < 0.0 {
            for slot in &mut raw {
                *slot = -*slot;
            }
        }

        if let Some(bridge) = bridge_opt {
            // Apply Brownian bridge per factor `f` across `0..n_steps`, then normalize by `1 / sqrt(dt_k)`
            // so `evolve_step` (which expects standard normal `Z_k = dW_k / sqrt(dt_k)`) gets the exact bridged shocks!
            let mut bridged = vec![0.0_f64; total_draws];
            let mut factor_z = vec![0.0_f64; n_steps];
            let mut factor_dw = vec![0.0_f64; n_steps];
            for f in 0..factor_dim {
                for s in 0..n_steps {
                    factor_z[s] = raw[s * factor_dim + f];
                }
                bridge.build_increments(&factor_z, &mut factor_dw)?;
                for s in 0..n_steps {
                    let dt = if s == 0 {
                        times[0]
                    } else {
                        times[s] - times[s - 1]
                    };
                    bridged[s * factor_dim + f] = factor_dw[s] / dt.max(1e-15).sqrt();
                }
            }
            Ok(bridged)
        } else {
            Ok(raw)
        }
    }

    fn make_sobol_and_bridge(
        &self,
        times: &[f64],
        factor_dim: usize,
        seed_offset: u64,
    ) -> Result<(Option<SobolGenerator>, Option<BrownianBridge>)> {
        let total_dim = times.len() * factor_dim;
        let sobol = if self.quasi_random && total_dim <= SobolGenerator::MAX_DIMENSION {
            Some(SobolGenerator::with_scramble(
                total_dim,
                Some(self.seed.wrapping_add(seed_offset.wrapping_mul(1_000_003))),
            )?)
        } else {
            None
        };
        let bridge = if self.brownian_bridge {
            Some(BrownianBridge::new(times.to_vec())?)
        } else {
            None
        };
        Ok((sobol, bridge))
    }

    /// Prices a [`VanillaOptionSpec`] for any `T: Real` (`f64`, `Dual`, `Dual2`, `DenseDual`, `Adjoint`).
    ///
    /// Uses deterministic parallel reduction when `T == f64`, two-pass `Lsmc` for Bermudan/American
    /// `f64` options, and sequential pathwise AD accumulation for non-`f64` scalars!
    ///
    /// # Errors
    ///
    /// Propagates simulation or regression errors.
    pub fn price_vanilla_generic<T: Real>(
        &self,
        model: &dyn Model<T>,
        spec: &VanillaOptionSpec<T>,
    ) -> Result<T> {
        if !model.supports(EngineKind::MonteCarlo) {
            return Err(Error::InvalidSpecification(format!(
                "model {} does not support MonteCarloEngine",
                model.id()
            )));
        }
        // Check if `spec` is Bermudan/American: run two-pass LSMC on primal `f64` exercise boundary
        // while keeping exercise cashflows in `T: Real`!
        if !matches!(spec.exercise, ExerciseStyle::European { .. }) && spec.barrier.is_none() {
            let ex_times: Vec<f64> = match &spec.exercise {
                ExerciseStyle::European { maturity } => vec![*maturity],
                ExerciseStyle::Bermudan { exercise_times } => exercise_times.clone(),
                ExerciseStyle::American { maturity } => {
                    let n = 16_usize;
                    (1..=n)
                        .map(|k| maturity * (k as f64) / (n as f64))
                        .collect()
                }
            };
            let res = self.price_bermudan_lsmc_generic(model, &ex_times, |t, st, m| {
                let spot = m.spot_at_state(t, st)?;
                Ok(spec.intrinsic(spot))
            })?;
            return Ok(res.0);
        }

        let maturity = spec.exercise.maturity();
        let times: Vec<f64> = match &spec.barrier {
            None => vec![maturity],
            Some(bar) => match &bar.monitoring {
                BarrierMonitoring::Discrete { times } => {
                    let mut v = times.clone();
                    if v.last().is_none_or(|&last| (last - maturity).abs() > 1e-10) {
                        v.push(maturity);
                    }
                    v
                }
                BarrierMonitoring::Continuous => {
                    let n_sub = 64_usize;
                    (1..=n_sub)
                        .map(|k| maturity * (k as f64) / (n_sub as f64))
                        .collect()
                }
            },
        };

        let f_dim = model.factor_dim();
        let s_dim = model.state_dim();
        let (sobol, bridge) = self.make_sobol_and_bridge(&times, f_dim, 0)?;

        // If `T` is `f64` (`TypeId::of::<T>() == TypeId::of::<f64>()`), run parallel deterministic MC!
        if std::any::TypeId::of::<T>() == std::any::TypeId::of::<f64>() {
            let indices: Vec<usize> = (0..self.paths).collect();
            let vals: Vec<f64> = parallel::try_map(&indices, |&idx| {
                let shocks = self.generate_path_shocks(
                    idx,
                    0,
                    &times,
                    f_dim,
                    sobol.as_ref(),
                    bridge.as_ref(),
                )?;
                let pv_t = eval_single_vanilla_path(model, spec, &times, &shocks, s_dim)?;
                Ok::<f64, Error>(pv_t.value())
            })?;
            let stats = SampleStats::from_slice(&vals)?;
            return Ok(T::from_f64(stats.mean()));
        }

        // Generic AD scalar (`Dual`, `Dual2`, `DenseDual`, `Adjoint`): sequential pathwise sum
        let mut acc = T::from_f64(0.0);
        for idx in 0..self.paths {
            let shocks =
                self.generate_path_shocks(idx, 0, &times, f_dim, sobol.as_ref(), bridge.as_ref())?;
            let pv_t = eval_single_vanilla_path(model, spec, &times, &shocks, s_dim)?;
            acc = acc + pv_t;
        }
        Ok(acc / T::from_f64(self.paths as f64))
    }

    /// Evaluates a single path `path_idx` (`0 <= path_idx < self.paths`) of `spec` on `model`
    /// using the exact same `Pcg64` skip-ahead / `SobolGenerator` / `antithetic` / `BrownianBridge`
    /// shocks as [`Self::price_vanilla_generic`] (`PR03` / `AN01`).
    ///
    /// # Errors
    ///
    /// Propagates shock generation or path simulation errors.
    pub fn price_single_path_vanilla<T: Real>(
        &self,
        path_idx: usize,
        model: &dyn Model<T>,
        spec: &VanillaOptionSpec<T>,
    ) -> Result<T> {
        let maturity = spec.exercise.maturity();
        let times: Vec<f64> = match &spec.barrier {
            None => vec![maturity],
            Some(bar) => match &bar.monitoring {
                BarrierMonitoring::Discrete { times } => {
                    let mut v = times.clone();
                    if v.last().is_none_or(|&last| (last - maturity).abs() > 1e-10) {
                        v.push(maturity);
                    }
                    v
                }
                BarrierMonitoring::Continuous => {
                    let n_sub = 64_usize;
                    (1..=n_sub)
                        .map(|k| maturity * (k as f64) / (n_sub as f64))
                        .collect()
                }
            },
        };
        let f_dim = model.factor_dim();
        let s_dim = model.state_dim();
        let (sobol, bridge) = self.make_sobol_and_bridge(&times, f_dim, 0)?;
        let shocks =
            self.generate_path_shocks(path_idx, 0, &times, f_dim, sobol.as_ref(), bridge.as_ref())?;
        eval_single_vanilla_path(model, spec, &times, &shocks, s_dim)
    }

    /// Runs two-pass Longstaff–Schwartz (`Lsmc`) on a general `f64` Bermudan/American state payoff,
    /// returning both Pass-1 `in_sample_pv` and unbiased Pass-2 `out_of_sample_pv` (`PR03` / `RT08`).
    ///
    /// # Errors
    ///
    /// Propagates simulation or SVD regression errors.
    pub fn price_bermudan_lsmc<F>(
        &self,
        model: &dyn Model<f64>,
        exercise_times: &[f64],
        exercise_payoff: F,
    ) -> Result<LsmcResult>
    where
        F: Fn(f64, &[f64], &dyn Model<f64>) -> Result<f64> + Sync,
    {
        let (_, lsmc) = self.price_bermudan_lsmc_generic(model, exercise_times, exercise_payoff)?;
        Ok(lsmc)
    }

    /// Generic two-pass Longstaff–Schwartz (`Lsmc`) returning `(out_of_sample_pv_in_T, LsmcResult)`.
    ///
    /// Fits basis regressions on primal `f64` values in Pass 1, then evaluates Pass 2 using those
    /// frozen exercise rules while keeping cashflows and numeraires in `T: Real` so pathwise AD works!
    ///
    /// # Errors
    ///
    /// Propagates simulation or regression errors.
    pub fn price_bermudan_lsmc_generic<T, F>(
        &self,
        model: &dyn Model<T>,
        exercise_times: &[f64],
        exercise_payoff: F,
    ) -> Result<(T, LsmcResult)>
    where
        T: Real,
        F: Fn(f64, &[T], &dyn Model<T>) -> Result<T>,
    {
        if exercise_times.is_empty()
            || exercise_times.iter().any(|t| !t.is_finite() || *t <= 0.0)
            || exercise_times.windows(2).any(|w| w[1] <= w[0])
        {
            return Err(Error::InvalidSpecification(
                "LSMC requires non-empty strictly ascending positive exercise_times".into(),
            ));
        }
        let m_dates = exercise_times.len();
        let n_paths = self.paths;
        let s_dim = model.state_dim();
        let f_dim = model.factor_dim();

        // Single exercise date == European!
        if m_dates == 1 {
            let t_mat = exercise_times[0];
            let (sobol, bridge) = self.make_sobol_and_bridge(exercise_times, f_dim, 1)?;
            let mut sum_t = T::from_f64(0.0);
            let mut vals = Vec::with_capacity(n_paths);
            for p in 0..n_paths {
                let shocks = self.generate_path_shocks(
                    p,
                    1,
                    exercise_times,
                    f_dim,
                    sobol.as_ref(),
                    bridge.as_ref(),
                )?;
                let mut st = model.initial_state();
                let mut next = st.clone();
                model.evolve_step(0.0, t_mat, &st, &shocks[0..f_dim], &mut next)?;
                st = next;
                let cf = exercise_payoff(t_mat, &st, model)?;
                let num = model.numeraire(t_mat, &st)?;
                let pv = cf / num;
                vals.push(pv.value());
                sum_t = sum_t + pv;
            }
            let stats = SampleStats::from_slice(&vals)?;
            return Ok((
                sum_t / T::from_f64(n_paths as f64),
                LsmcResult {
                    out_of_sample_pv: stats.mean(),
                    out_of_sample_se: stats.standard_error(),
                    in_sample_pv: stats.mean(),
                    in_sample_se: stats.standard_error(),
                },
            ));
        }

        // --- PASS 1 (Training paths, seed_offset = 0) ---
        let (sobol1, bridge1) = self.make_sobol_and_bridge(exercise_times, f_dim, 0)?;
        // Store primal states `[p][k]` and numeraire-deflated exercise payoffs `[p][k]`
        let mut train_states: Vec<Vec<Vec<f64>>> = vec![vec![vec![0.0; s_dim]; m_dates]; n_paths];
        let mut train_deflated_ex: Vec<Vec<f64>> = vec![vec![0.0; m_dates]; n_paths];
        let mut train_numeraire: Vec<Vec<f64>> = vec![vec![1.0; m_dates]; n_paths];

        for p in 0..n_paths {
            let shocks = self.generate_path_shocks(
                p,
                0,
                exercise_times,
                f_dim,
                sobol1.as_ref(),
                bridge1.as_ref(),
            )?;
            let mut st = model.initial_state();
            let mut next = st.clone();
            let mut t_prev = 0.0_f64;
            for k in 0..m_dates {
                let t_k = exercise_times[k];
                let dt = t_k - t_prev;
                model.evolve_step(
                    t_prev,
                    dt,
                    &st,
                    &shocks[k * f_dim..(k + 1) * f_dim],
                    &mut next,
                )?;
                st.clone_from_slice(&next);
                t_prev = t_k;

                for (slot, s_val) in train_states[p][k].iter_mut().zip(st.iter().take(s_dim)) {
                    *slot = s_val.value();
                }
                let ex_v = exercise_payoff(t_k, &st, model)?.value();
                let num_v = model.numeraire(t_k, &st)?.value();
                train_numeraire[p][k] = num_v;
                train_deflated_ex[p][k] = ex_v / num_v;
            }
        }

        // Backward induction on Pass 1 to fit continuation value `E[CF_{tau} * N(t_k) / N(tau) | X_{t_k}]`
        let basis_kind = self.basis_kind();
        let mut regressions: Vec<Option<BasisRegression>> = vec![None; m_dates];
        let mut cashflow_deflated: Vec<f64> = (0..n_paths)
            .map(|p| train_deflated_ex[p][m_dates - 1])
            .collect();

        for k in (0..m_dates - 1).rev() {
            let mut itm_states = Vec::new();
            let mut itm_targets = Vec::new();
            let mut itm_paths = Vec::new();
            for p in 0..n_paths {
                let ex_unscaled = train_deflated_ex[p][k] * train_numeraire[p][k];
                if ex_unscaled > 1e-12 {
                    itm_states.push(train_states[p][k].clone());
                    // Continuation value in time-`t_k` currency units: `cashflow_deflated[p] * N(t_k)`
                    itm_targets.push(cashflow_deflated[p] * train_numeraire[p][k]);
                    itm_paths.push(p);
                }
            }
            if itm_states.len() >= 6 {
                let reg = BasisRegression::fit(basis_kind, &itm_states, &itm_targets)?;
                for &p in &itm_paths {
                    let cont = reg.predict(&train_states[p][k])?;
                    let ex_now = train_deflated_ex[p][k] * train_numeraire[p][k];
                    if ex_now > cont {
                        cashflow_deflated[p] = train_deflated_ex[p][k];
                    }
                }
                regressions[k] = Some(reg);
            }
        }
        let pass1_stats = SampleStats::from_slice(&cashflow_deflated)?;

        // --- PASS 2 (Independent out-of-sample valuation paths, seed_offset = 1) ---
        let (sobol2, bridge2) = self.make_sobol_and_bridge(exercise_times, f_dim, 1)?;
        let mut oos_sum_t = T::from_f64(0.0);
        let mut oos_vals = Vec::with_capacity(n_paths);
        let mut st_f64 = vec![0.0_f64; s_dim];

        for p in 0..n_paths {
            let shocks = self.generate_path_shocks(
                p,
                1,
                exercise_times,
                f_dim,
                sobol2.as_ref(),
                bridge2.as_ref(),
            )?;
            let mut st = model.initial_state();
            let mut next = st.clone();
            let mut t_prev = 0.0_f64;
            let mut path_pv = T::from_f64(0.0);

            for k in 0..m_dates {
                let t_k = exercise_times[k];
                let dt = t_k - t_prev;
                model.evolve_step(
                    t_prev,
                    dt,
                    &st,
                    &shocks[k * f_dim..(k + 1) * f_dim],
                    &mut next,
                )?;
                st.clone_from_slice(&next);
                t_prev = t_k;

                let ex_t = exercise_payoff(t_k, &st, model)?;
                if k + 1 == m_dates {
                    let num = model.numeraire(t_k, &st)?;
                    path_pv = ex_t / num;
                    break;
                }
                if ex_t.value() > 1e-12
                    && let Some(reg) = &regressions[k]
                {
                    for d in 0..s_dim {
                        st_f64[d] = st[d].value();
                    }
                    let cont = reg.predict(&st_f64)?;
                    if ex_t.value() > cont {
                        let num = model.numeraire(t_k, &st)?;
                        path_pv = ex_t / num;
                        break;
                    }
                }
            }
            oos_vals.push(path_pv.value());
            oos_sum_t = oos_sum_t + path_pv;
        }
        let pass2_stats = SampleStats::from_slice(&oos_vals)?;

        Ok((
            oos_sum_t / T::from_f64(n_paths as f64),
            LsmcResult {
                out_of_sample_pv: pass2_stats.mean(),
                out_of_sample_se: pass2_stats.standard_error(),
                in_sample_pv: pass1_stats.mean(),
                in_sample_se: pass1_stats.standard_error(),
            },
        ))
    }

    /// Evaluates a `PR02` [`Payoff`] program by Monte Carlo simulation on `(model, market)` (`PR03`).
    ///
    /// Historical observations (`date < valuation`) are resolved from `market.fixings()` via
    /// `registry`, while future observations (`date >= valuation`) are simulated on `model`!
    ///
    /// # Errors
    ///
    /// Propagates analysis, fixing, simulation, or payoff evaluation errors.
    pub fn price_payoff<T: Real>(
        &self,
        model: &dyn Model<T>,
        market: &Market<T>,
        valuation: Date,
        payoff: &Payoff,
        registry: &ObservableRegistry,
        product_state: Option<&ProductState>,
    ) -> Result<T> {
        let analysis = analyse_payoff(payoff)?;
        let smoothing = match self.smoothing_half_width {
            Some(hw) => Some(SmoothingConfig::new(hw)?),
            None => None,
        };

        // Collect strictly positive future simulation dates (`date > valuation`)
        let mut sim_dates: Vec<Date> = analysis
            .observation_dates
            .iter()
            .chain(analysis.payment_dates.iter())
            .copied()
            .filter(|&d| d > valuation)
            .collect();
        sim_dates.sort();
        sim_dates.dedup();

        if sim_dates.is_empty() {
            let prov = SimulatedPathProvider {
                valuation,
                market,
                registry,
                model,
                date_to_step: &BTreeMap::new(),
                states_along_path: &[],
                times_along_path: &[],
                initial_state: &model.initial_state(),
            };
            return Ok(evaluate_payoff(payoff, &prov, product_state, smoothing)?.present_value);
        }

        let mut times = Vec::with_capacity(sim_dates.len());
        let mut date_to_step = BTreeMap::new();
        for (idx, &d) in sim_dates.iter().enumerate() {
            let t = DayCount::Act365F.year_fraction(valuation, d, DayCountContext::default())?;
            times.push(t);
            date_to_step.insert(d, idx);
        }

        let f_dim = model.factor_dim();
        let s_dim = model.state_dim();
        let (sobol, bridge) = self.make_sobol_and_bridge(&times, f_dim, 0)?;
        let init_state = model.initial_state();

        if std::any::TypeId::of::<T>() == std::any::TypeId::of::<f64>() {
            let indices: Vec<usize> = (0..self.paths).collect();
            let vals: Vec<f64> = parallel::try_map(&indices, |&p_idx| {
                let shocks = self.generate_path_shocks(
                    p_idx,
                    0,
                    &times,
                    f_dim,
                    sobol.as_ref(),
                    bridge.as_ref(),
                )?;
                let states = rollout_path(model, &init_state, &times, &shocks, s_dim, f_dim)?;
                let prov = SimulatedPathProvider {
                    valuation,
                    market,
                    registry,
                    model,
                    date_to_step: &date_to_step,
                    states_along_path: &states,
                    times_along_path: &times,
                    initial_state: &init_state,
                };
                Ok::<f64, Error>(
                    evaluate_payoff(payoff, &prov, product_state, smoothing)?
                        .present_value
                        .value(),
                )
            })?;
            let stats = SampleStats::from_slice(&vals)?;
            return Ok(T::from_f64(stats.mean()));
        }

        let mut acc = T::from_f64(0.0);
        for p_idx in 0..self.paths {
            let shocks = self.generate_path_shocks(
                p_idx,
                0,
                &times,
                f_dim,
                sobol.as_ref(),
                bridge.as_ref(),
            )?;
            let states = rollout_path(model, &init_state, &times, &shocks, s_dim, f_dim)?;
            let prov = SimulatedPathProvider {
                valuation,
                market,
                registry,
                model,
                date_to_step: &date_to_step,
                states_along_path: &states,
                times_along_path: &times,
                initial_state: &init_state,
            };
            acc = acc + evaluate_payoff(payoff, &prov, product_state, smoothing)?.present_value;
        }
        Ok(acc / T::from_f64(self.paths as f64))
    }

    /// Evaluates pathwise `Adjoint` Monte Carlo sensitivities inside an active [`TapeScope`] using
    /// `scope.checkpoint()` + `scope.accumulate_and_rewind(...)` so tape memory stays strictly
    /// `O(1 path)` regardless of `self.paths` (`PR03` / `AN01`)!
    ///
    /// # Errors
    ///
    /// Propagates path pricing or tape checkpoint errors.
    pub fn price_adjoint_checkpointed<F>(
        &self,
        scope: &TapeScope,
        times: &[f64],
        factor_dim: usize,
        mut path_pricer: F,
    ) -> Result<MonteCarloAdjointResult>
    where
        F: FnMut(usize, &[f64]) -> Result<Adjoint>,
    {
        let (sobol, bridge) = self.make_sobol_and_bridge(times, factor_dim, 0)?;
        let checkpoint = scope.checkpoint()?;
        let n_paths = self.paths;
        let weight = 1.0 / (n_paths as f64);
        let mut pv_stats = SampleStats::new();

        for p_idx in 0..n_paths {
            let shocks = self.generate_path_shocks(
                p_idx,
                0,
                times,
                factor_dim,
                sobol.as_ref(),
                bridge.as_ref(),
            )?;
            let pv_adj = path_pricer(p_idx, &shocks)?;
            pv_stats.push(pv_adj.value())?;
            scope.accumulate_and_rewind(pv_adj, weight, checkpoint)?;
        }

        let gradient = scope.finish_checkpoint_gradient(checkpoint)?;
        Ok(MonteCarloAdjointResult {
            present_value: pv_stats.mean(),
            standard_error: pv_stats.standard_error(),
            gradient,
        })
    }
}

fn eval_single_vanilla_path<T: Real>(
    model: &dyn Model<T>,
    spec: &VanillaOptionSpec<T>,
    times: &[f64],
    shocks: &[f64],
    s_dim: usize,
) -> Result<T> {
    let f_dim = model.factor_dim();
    let mut state = model.initial_state();
    let mut next = vec![T::from_f64(0.0); s_dim];
    let mut t_prev = 0.0_f64;
    let mut breached = false;
    let mut hit_time = times[times.len() - 1];

    if let Some(bar) = &spec.barrier
        && matches!(bar.monitoring, BarrierMonitoring::Continuous)
        && bar.is_breached(model.spot_at_state(0.0, &state)?.value())
    {
        breached = true;
        hit_time = 0.0;
    }

    for (k, &t_k) in times.iter().enumerate() {
        let dt = t_k - t_prev;
        model.evolve_step(
            t_prev,
            dt,
            &state,
            &shocks[k * f_dim..(k + 1) * f_dim],
            &mut next,
        )?;
        state.clone_from_slice(&next);
        t_prev = t_k;

        if !breached
            && let Some(bar) = &spec.barrier
            && bar.is_breached(model.spot_at_state(t_k, &state)?.value())
        {
            breached = true;
            hit_time = t_k;
        }
    }

    let t_mat = times[times.len() - 1];
    let num_mat = model.numeraire(t_mat, &state)?;
    match &spec.barrier {
        None => {
            let spot = model.spot_at_state(t_mat, &state)?;
            Ok(spec.intrinsic(spot) / num_mat)
        }
        Some(bar) => match bar.knock {
            BarrierKnock::Out => {
                if breached {
                    if bar.rebate.abs() > 0.0 {
                        let df_hit = model.discount_factor_0(hit_time)?;
                        Ok(df_hit * T::from_f64(bar.rebate * spec.notional))
                    } else {
                        Ok(T::from_f64(0.0))
                    }
                } else {
                    let spot = model.spot_at_state(t_mat, &state)?;
                    Ok(spec.intrinsic(spot) / num_mat)
                }
            }
            BarrierKnock::In => {
                if breached {
                    let spot = model.spot_at_state(t_mat, &state)?;
                    Ok(spec.intrinsic(spot) / num_mat)
                } else if bar.rebate.abs() > 0.0 {
                    Ok(T::from_f64(bar.rebate * spec.notional) / num_mat)
                } else {
                    Ok(T::from_f64(0.0))
                }
            }
        },
    }
}

fn rollout_path<T: Real>(
    model: &dyn Model<T>,
    init_state: &[T],
    times: &[f64],
    shocks: &[f64],
    s_dim: usize,
    f_dim: usize,
) -> Result<Vec<Vec<T>>> {
    let mut out = Vec::with_capacity(times.len());
    let mut cur = init_state.to_vec();
    let mut next = vec![T::from_f64(0.0); s_dim];
    let mut t_prev = 0.0_f64;
    for (k, &t_k) in times.iter().enumerate() {
        let dt = t_k - t_prev;
        model.evolve_step(
            t_prev,
            dt,
            &cur,
            &shocks[k * f_dim..(k + 1) * f_dim],
            &mut next,
        )?;
        cur.clone_from_slice(&next);
        out.push(cur.clone());
        t_prev = t_k;
    }
    Ok(out)
}

struct SimulatedPathProvider<'a, T: Real> {
    valuation: Date,
    market: &'a Market<T>,
    registry: &'a ObservableRegistry,
    model: &'a dyn Model<T>,
    date_to_step: &'a BTreeMap<Date, usize>,
    states_along_path: &'a [Vec<T>],
    times_along_path: &'a [f64],
    initial_state: &'a [T],
}

impl<T: Real> PayoffPathProvider<T> for SimulatedPathProvider<'_, T> {
    fn valuation_date(&self) -> Date {
        self.valuation
    }

    fn observe(&self, observable: &str, date: Date) -> Result<T> {
        if date < self.valuation {
            if let Some(spec) = self.registry.get(observable)
                && let Some(idx_id) = &spec.index_id
                && let Some(fix) = self.market.fixings().get(idx_id, date)
            {
                return Ok(T::from_f64(fix.value));
            }
            return Err(Error::MissingData(format!(
                "missing historical fixing for observable {observable:?} on {date}"
            )));
        }
        if date == self.valuation {
            return self.model.observe(observable, 0.0, self.initial_state);
        }
        let &step_idx = self.date_to_step.get(&date).ok_or_else(|| {
            Error::InvalidSpecification(format!(
                "observation date {date} missing from simulation timeline"
            ))
        })?;
        self.model.observe(
            observable,
            self.times_along_path[step_idx],
            &self.states_along_path[step_idx],
        )
    }

    fn discount_to_reporting(
        &self,
        currency: Currency,
        reporting_currency: Currency,
        payment_date: Date,
    ) -> Result<T> {
        let df_numeraire = if let Some(&step_idx) = self.date_to_step.get(&payment_date) {
            let num = self.model.numeraire(
                self.times_along_path[step_idx],
                &self.states_along_path[step_idx],
            )?;
            T::from_f64(1.0) / num
        } else {
            let t = DayCount::Act365F.year_fraction(
                self.valuation,
                payment_date,
                DayCountContext::default(),
            )?;
            self.model.discount_factor_0(t)?
        };
        if currency == reporting_currency {
            Ok(df_numeraire)
        } else {
            let pair = CurrencyPair::new(currency, reporting_currency)?;
            convert_to_quote(self.market, &pair, df_numeraire, self.valuation)
        }
    }
}
