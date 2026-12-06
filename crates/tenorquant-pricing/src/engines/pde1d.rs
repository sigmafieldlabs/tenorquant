//! 1D Crank–Nicolson finite-difference PDE engine with Rannacher initial implicit damping,
//! continuous/discrete barrier alignment, Bermudan/American exercise, and generic `T: Real` AD (`PR03`).

use tenorquant_core::{Real, solve_tridiagonal};
use tenorquant_market::{Error, Result};

use crate::engines::{BarrierKnock, BarrierMonitoring, ExerciseStyle, VanillaOptionSpec};
use crate::{EngineKind, Model};

/// 1D Crank–Nicolson / Rannacher finite-difference backward PDE pricing engine (`PR03`).
#[derive(Debug, Clone, Copy)]
pub struct Pde1DEngine {
    /// Number of spatial grid intervals (`>= 10`, default `160`).
    pub space_steps: usize,
    /// Minimum number of backward time steps (`>= 2`, default `80`).
    pub time_steps: usize,
    /// Half-width in model standard deviations when unclipped by barriers (`default 5.5`).
    pub std_devs: f64,
    /// Number of initial fully-implicit (`theta = 1.0`) Rannacher steps near maturity/payoff kinks (`default 2`).
    pub rannacher_steps: usize,
}

impl Default for Pde1DEngine {
    fn default() -> Self {
        Self {
            space_steps: 160,
            time_steps: 80,
            std_devs: 5.5,
            rannacher_steps: 2,
        }
    }
}

impl Pde1DEngine {
    fn build_time_grid(&self, maturity: f64, extra_times: &[f64]) -> Result<Vec<f64>> {
        if !maturity.is_finite() || maturity <= 0.0 || self.space_steps < 10 || self.time_steps < 2
        {
            return Err(Error::InvalidSpecification(
                "Pde1DEngine requires maturity > 0, space_steps >= 10, and time_steps >= 2".into(),
            ));
        }
        let mut grid = Vec::with_capacity(self.time_steps + 1 + extra_times.len());
        for k in 0..=self.time_steps {
            grid.push(maturity * (k as f64) / (self.time_steps as f64));
        }
        for &t in extra_times {
            if t > 0.0 && t <= maturity + 1e-12 {
                grid.push(t.min(maturity));
            }
        }
        grid.sort_by(|a, b| a.total_cmp(b));
        let mut dedup: Vec<f64> = Vec::with_capacity(grid.len());
        for t in grid {
            if dedup.last().is_none_or(|&prev| (t - prev).abs() > 1e-10) {
                dedup.push(t);
            }
        }
        Ok(dedup)
    }

    /// Prices a general 1D state-dependent European, Bermudan, or American claim on `model` (`PR03` / `RT08`).
    ///
    /// # Errors
    ///
    /// Propagates PDE operator, tridiagonal solver, or payoff errors.
    pub fn price_state_claim<T, F>(
        &self,
        model: &dyn Model<T>,
        exercise: &ExerciseStyle,
        exercise_payoff: F,
    ) -> Result<T>
    where
        T: Real,
        F: Fn(f64, &[T], &dyn Model<T>) -> Result<T>,
    {
        if !model.supports(EngineKind::Pde1D) {
            return Err(Error::InvalidSpecification(format!(
                "model {} does not support Pde1D",
                model.id()
            )));
        }
        let maturity = exercise.maturity();
        let extra: Vec<f64> = match exercise {
            ExerciseStyle::Bermudan { exercise_times } => exercise_times.clone(),
            _ => Vec::new(),
        };
        let times = self.build_time_grid(maturity, &extra)?;
        let (x_min, x_max) = model.pde_1d_grid_bounds(maturity, self.std_devs)?;
        let m_nodes = self.space_steps + 1;
        let dx = (x_max - x_min) / (self.space_steps as f64);
        let x_grid: Vec<f64> = (0..m_nodes).map(|i| x_min + (i as f64) * dx).collect();

        let t_end = times[times.len() - 1];
        let mut v = Vec::with_capacity(m_nodes);
        for &x in &x_grid {
            let st = [T::from_f64(x)];
            v.push(exercise_payoff(t_end, &st, model)?);
        }

        let n_steps = times.len() - 1;
        for step_rev in 0..n_steps {
            let k = n_steps - 1 - step_rev;
            let t_lo = times[k];
            let t_hi = times[k + 1];
            let dt = t_hi - t_lo;
            let theta = if step_rev < self.rannacher_steps {
                1.0
            } else {
                0.5
            };
            let t_mid = t_lo + (1.0 - theta) * dt;
            v = step_1d_theta(model, (t_mid, dt, theta, dx), &x_grid, &v, None)?;

            let is_ex = match exercise {
                ExerciseStyle::European { .. } => false,
                ExerciseStyle::American { .. } => true,
                ExerciseStyle::Bermudan { exercise_times } => {
                    exercise_times.iter().any(|&et| (et - t_lo).abs() <= 1e-8)
                }
            };
            if is_ex {
                for (i, &x) in x_grid.iter().enumerate() {
                    let st = [T::from_f64(x)];
                    let ex_val = exercise_payoff(t_lo, &st, model)?;
                    v[i] = v[i].clone().max(ex_val);
                }
            }
        }

        let x0 = model
            .initial_state()
            .into_iter()
            .next()
            .ok_or_else(|| Error::InvalidSpecification("empty 1D initial_state".into()))?;
        interpolate_linear_1d(&x_grid, &v, x0)
    }

    /// Prices a [`VanillaOptionSpec`] (European, Bermudan, American, and continuous/discrete
    /// Knock-Out barriers; Knock-In is handled via exact In–Out parity in `price_vanilla_with_engine`).
    ///
    /// Continuous Knock-Out barriers align `[x_min, x_max]` directly onto the barrier coordinate(s)
    /// so boundary conditions are second-order exact without staircase oscillation!
    ///
    /// # Errors
    ///
    /// Propagates PDE operator or solver errors.
    pub fn price_vanilla<T: Real>(
        &self,
        model: &dyn Model<T>,
        spec: &VanillaOptionSpec<T>,
    ) -> Result<T> {
        if !model.supports(EngineKind::Pde1D) {
            return Err(Error::InvalidSpecification(format!(
                "model {} does not support Pde1D",
                model.id()
            )));
        }
        if let Some(bar) = &spec.barrier
            && bar.knock != BarrierKnock::Out
        {
            return Err(Error::InvalidSpecification(
                "Pde1DEngine::price_vanilla expects Knock-Out barrier".into(),
            ));
        }

        let maturity = spec.exercise.maturity();
        // Early return if initial spot already breaches a continuous barrier
        if let Some(bar) = &spec.barrier
            && matches!(bar.monitoring, BarrierMonitoring::Continuous)
        {
            let s0_val = model.spot_0()?.value();
            if bar.is_breached(s0_val) {
                return Ok(T::from_f64(bar.rebate * spec.notional));
            }
        }

        let mut extra = Vec::new();
        if let ExerciseStyle::Bermudan { exercise_times } = &spec.exercise {
            extra.extend_from_slice(exercise_times);
        }
        if let Some(bar) = &spec.barrier
            && let BarrierMonitoring::Discrete { times } = &bar.monitoring
        {
            extra.extend_from_slice(times);
        }
        let times = self.build_time_grid(maturity, &extra)?;

        let (mut x_min, mut x_max) = model.pde_1d_grid_bounds(maturity, self.std_devs)?;
        let mut dirichlet_lo: Option<f64> = None;
        let mut dirichlet_hi: Option<f64> = None;

        if let Some(bar) = &spec.barrier
            && matches!(bar.monitoring, BarrierMonitoring::Continuous)
        {
            if let Some(lo_spot) = bar.lower_level {
                let x_lo = model.pde_1d_state_from_spot(0.0, lo_spot)?;
                x_min = x_lo;
                dirichlet_lo = Some(bar.rebate * spec.notional);
            }
            if let Some(hi_spot) = bar.upper_level {
                let x_hi = model.pde_1d_state_from_spot(0.0, hi_spot)?;
                x_max = x_hi;
                dirichlet_hi = Some(bar.rebate * spec.notional);
            }
        }
        if x_max <= x_min + 1e-8 {
            return Err(Error::InvalidSpecification(
                "degenerate 1D PDE spatial domain after barrier alignment".into(),
            ));
        }

        let m_nodes = self.space_steps + 1;
        let dx = (x_max - x_min) / (self.space_steps as f64);
        let x_grid: Vec<f64> = (0..m_nodes).map(|i| x_min + (i as f64) * dx).collect();

        let t_end = times[times.len() - 1];
        let gl_u = [
            -0.430_568_155_797_026_3_f64,
            -0.169_990_521_792_428_1,
            0.169_990_521_792_428_1,
            0.430_568_155_797_026_3,
        ];
        let gl_w = [
            0.173_927_422_568_726_9_f64,
            0.326_072_577_431_273_1,
            0.326_072_577_431_273_1,
            0.173_927_422_568_726_9,
        ];
        let mut v = Vec::with_capacity(m_nodes);
        for (i, &x) in x_grid.iter().enumerate() {
            if i == 0 || i + 1 == m_nodes {
                let spot = model.pde_1d_spot(t_end, x)?;
                if let Some(bar) = &spec.barrier
                    && bar.is_breached(spot.value())
                {
                    v.push(T::from_f64(bar.rebate * spec.notional));
                } else {
                    v.push(spec.intrinsic(spot));
                }
            } else {
                // Cell-average terminal payoff over `[x - 0.5*dx, x + 0.5*dx]` (Pooley-Vetzal-Forsyth)
                // for smooth second-order O(dx^2) price and AD Delta/Vega convergence!
                let mut cell_avg = T::from_f64(0.0);
                for (&u_off, &w_q) in gl_u.iter().zip(&gl_w) {
                    let x_sub = x + u_off * dx;
                    let spot = model.pde_1d_spot(t_end, x_sub)?;
                    let val_q = if let Some(bar) = &spec.barrier
                        && bar.is_breached(spot.value())
                    {
                        T::from_f64(bar.rebate * spec.notional)
                    } else {
                        spec.intrinsic(spot)
                    };
                    cell_avg = cell_avg + val_q * T::from_f64(w_q);
                }
                v.push(cell_avg);
            }
        }
        if let Some(reb) = dirichlet_lo {
            v[0] = T::from_f64(reb);
        }
        if let Some(reb) = dirichlet_hi {
            v[m_nodes - 1] = T::from_f64(reb);
        }

        let n_steps = times.len() - 1;
        for step_rev in 0..n_steps {
            let k = n_steps - 1 - step_rev;
            let t_lo = times[k];
            let t_hi = times[k + 1];
            let dt = t_hi - t_lo;
            let theta = if step_rev < self.rannacher_steps {
                1.0
            } else {
                0.5
            };
            let t_mid = t_lo + (1.0 - theta) * dt;
            v = step_1d_theta(
                model,
                (t_mid, dt, theta, dx),
                &x_grid,
                &v,
                Some((dirichlet_lo, dirichlet_hi)),
            )?;

            // Discrete barrier projection
            if let Some(bar) = &spec.barrier
                && let BarrierMonitoring::Discrete { times: b_times } = &bar.monitoring
                && b_times.iter().any(|&bt| (bt - t_lo).abs() <= 1e-8)
            {
                for (i, &x) in x_grid.iter().enumerate() {
                    let spot = model.pde_1d_spot(t_lo, x)?;
                    if bar.is_breached(spot.value()) {
                        v[i] = T::from_f64(bar.rebate * spec.notional);
                    }
                }
            }

            // Early exercise projection
            let is_ex = match &spec.exercise {
                ExerciseStyle::European { .. } => false,
                ExerciseStyle::American { .. } => true,
                ExerciseStyle::Bermudan { exercise_times } => {
                    exercise_times.iter().any(|&et| (et - t_lo).abs() <= 1e-8)
                }
            };
            if is_ex {
                for (i, &x) in x_grid.iter().enumerate() {
                    if (i == 0 && dirichlet_lo.is_some())
                        || (i + 1 == m_nodes && dirichlet_hi.is_some())
                    {
                        continue;
                    }
                    let spot = model.pde_1d_spot(t_lo, x)?;
                    v[i] = v[i].clone().max(spec.intrinsic(spot));
                }
            }
        }

        // Note on barrier AD: when `[x_min, x_max]` was aligned using primal `pde_1d_state_from_spot`
        // (e.g. `ln(B / S_0_primal)`), evaluating at `x_0_dual = ln(S_0 / S_0_primal)` captures the
        // exact moving-boundary spot sensitivity!
        let s0_t = model.spot_0()?;
        let x0_init = model
            .initial_state()
            .into_iter()
            .next()
            .unwrap_or_else(|| T::from_f64(0.0));
        let test_spot_0 = model.pde_1d_spot(0.0, 0.0)?;
        let uses_rel_log_spot =
            (test_spot_0.value() - s0_t.value()).abs() <= 1e-12 && s0_t.value() > 0.0;
        let x_base = if uses_rel_log_spot {
            T::from_f64(0.0)
        } else {
            x0_init
        };
        let x_query = if (dirichlet_lo.is_some() || dirichlet_hi.is_some()) && uses_rel_log_spot {
            x_base + (s0_t.clone() / T::from_f64(s0_t.value())).ln()?
        } else {
            x_base
        };
        interpolate_linear_1d(&x_grid, &v, x_query)
    }
}

fn step_1d_theta<T: Real>(
    model: &dyn Model<T>,
    step_params: (f64, f64, f64, f64),
    x_grid: &[f64],
    v_hi: &[T],
    dirichlet: Option<(Option<f64>, Option<f64>)>,
) -> Result<Vec<T>> {
    let (t_eval, dt, theta, dx) = step_params;
    let m = x_grid.len();
    let inv_2dx = 0.5 / dx;
    let inv_dx2 = 1.0 / (dx * dx);
    let (dir_lo, dir_hi) = dirichlet.unwrap_or((None, None));

    // Build spatial operator entries `(a_lo[i], a_diag[i], a_hi[i])` for `L V_i`:
    //   `L V_i = a_lo[i] V_{i-1} + a_diag[i] V_i + a_hi[i] V_{i+1}`
    let mut a_lo = vec![T::from_f64(0.0); m];
    let mut a_diag = vec![T::from_f64(0.0); m];
    let mut a_hi = vec![T::from_f64(0.0); m];

    for (i, &x) in x_grid.iter().enumerate() {
        if (i == 0 && dir_lo.is_some()) || (i + 1 == m && dir_hi.is_some()) {
            continue;
        }
        let c = model.pde_1d_coefficients(t_eval, x)?;
        if i == 0 {
            // Linear linearity / zero-gamma boundary (`V_{xx} = 0`, forward first derivative)
            let d_fwd = c.drift * T::from_f64(1.0 / dx);
            a_diag[0] = -d_fwd.clone() - c.short_rate;
            a_hi[0] = d_fwd;
        } else if i + 1 == m {
            // Linear linearity / zero-gamma boundary (`V_{xx} = 0`, backward first derivative)
            let d_bwd = c.drift * T::from_f64(1.0 / dx);
            a_lo[m - 1] = -d_bwd.clone();
            a_diag[m - 1] = d_bwd - c.short_rate;
        } else {
            let diff = c.diffusion_sq * T::from_f64(0.5 * inv_dx2);
            let conv = c.drift * T::from_f64(inv_2dx);
            a_lo[i] = diff.clone() - conv.clone();
            a_diag[i] = -diff.clone() * T::from_f64(2.0) - c.short_rate;
            a_hi[i] = diff + conv;
        }
    }

    // `(I - theta * dt * L) V^{lo} = (I + (1 - theta) * dt * L) V^{hi}`
    let imp_w = theta * dt;
    let exp_w = (1.0 - theta) * dt;
    let mut lower = Vec::with_capacity(m - 1);
    let mut diag = Vec::with_capacity(m);
    let mut upper = Vec::with_capacity(m - 1);
    let mut rhs = Vec::with_capacity(m);

    for i in 0..m {
        if i == 0
            && let Some(reb) = dir_lo
        {
            diag.push(T::from_f64(1.0));
            upper.push(T::from_f64(0.0));
            rhs.push(T::from_f64(reb));
            continue;
        }
        if i + 1 == m
            && let Some(reb) = dir_hi
        {
            lower.push(T::from_f64(0.0));
            diag.push(T::from_f64(1.0));
            rhs.push(T::from_f64(reb));
            continue;
        }

        diag.push(T::from_f64(1.0) - a_diag[i].clone() * T::from_f64(imp_w));
        if i > 0 {
            lower.push(-a_lo[i].clone() * T::from_f64(imp_w));
        }
        if i + 1 < m {
            upper.push(-a_hi[i].clone() * T::from_f64(imp_w));
        }

        let mut r_val =
            (T::from_f64(1.0) + a_diag[i].clone() * T::from_f64(exp_w)) * v_hi[i].clone();
        if exp_w > 0.0 {
            if i > 0 {
                r_val = r_val + a_lo[i].clone() * T::from_f64(exp_w) * v_hi[i - 1].clone();
            }
            if i + 1 < m {
                r_val = r_val + a_hi[i].clone() * T::from_f64(exp_w) * v_hi[i + 1].clone();
            }
        }
        rhs.push(r_val);
    }

    Ok(solve_tridiagonal(&lower, &diag, &upper, &rhs)?)
}

fn interpolate_linear_1d<T: Real>(x_grid: &[f64], v: &[T], x_query: T) -> Result<T> {
    let m = x_grid.len();
    let xv = x_query.value().clamp(x_grid[0], x_grid[m - 1]);
    let idx = x_grid
        .partition_point(|&x| x < xv)
        .saturating_sub(1)
        .min(m - 2);
    let x_lo = x_grid[idx];
    let x_hi = x_grid[idx + 1];
    let w = ((x_query - T::from_f64(x_lo)) / T::from_f64(x_hi - x_lo))
        .max(T::from_f64(0.0))
        .min(T::from_f64(1.0));
    Ok(v[idx].clone() + w * (v[idx + 1].clone() - v[idx].clone()))
}
