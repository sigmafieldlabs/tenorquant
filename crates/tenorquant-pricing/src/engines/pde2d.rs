//! 2D Hundsdorfer–Verwer Alternating Direction Implicit (`ADI`) finite-difference PDE engine
//! supporting correlated 2-factor models (`HestonModel`, `LocalStochasticVol`, `G2PlusPlus`) with
//! European, Bermudan/American, and Knock-Out barrier payoffs in generic `T: Real` (`PR03`).

use tenorquant_core::{Real, solve_tridiagonal};
use tenorquant_market::{Error, Result};

use crate::engines::{BarrierKnock, BarrierMonitoring, ExerciseStyle, VanillaOptionSpec};
use crate::{EngineKind, Model};

/// 2D Hundsdorfer–Verwer Alternating Direction Implicit (`ADI`) PDE pricing engine (`PR03`).
#[derive(Debug, Clone, Copy)]
pub struct Pde2DEngine {
    /// Number of spatial intervals along factor 1 (`>= 8`, default `50`).
    pub x_steps: usize,
    /// Number of spatial intervals along factor 2 (`>= 8`, default `30`).
    pub y_steps: usize,
    /// Number of backward ADI time steps (`>= 2`, default `40`).
    pub time_steps: usize,
    /// Domain half-width in standard deviations (`default 4.5`).
    pub std_devs: f64,
    /// Hundsdorfer–Verwer implicitness weight `theta in [0.5, 1.0]` (`default 0.5 + 0.5*(1 - 1/sqrt(3)) ≈ 0.7113`).
    pub theta: f64,
}

impl Default for Pde2DEngine {
    fn default() -> Self {
        Self {
            x_steps: 50,
            y_steps: 30,
            time_steps: 40,
            std_devs: 4.5,
            theta: 0.711_324_865_405_187_1,
        }
    }
}

struct Grid2D {
    x: Vec<f64>,
    y: Vec<f64>,
    dx: f64,
    dy: f64,
    dirichlet_x_lo: Option<f64>,
    dirichlet_x_hi: Option<f64>,
}

impl Pde2DEngine {
    fn build_time_grid(&self, maturity: f64, extra_times: &[f64]) -> Result<Vec<f64>> {
        if !maturity.is_finite()
            || maturity <= 0.0
            || self.x_steps < 8
            || self.y_steps < 8
            || self.time_steps < 2
        {
            return Err(Error::InvalidSpecification(
                "Pde2DEngine requires maturity > 0, x_steps/y_steps >= 8, and time_steps >= 2"
                    .into(),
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

    /// Prices a general 2D state-dependent European, Bermudan, or American claim on `model` (`PR03` / `RT08`).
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
        if !model.supports(EngineKind::Pde2D) {
            return Err(Error::InvalidSpecification(format!(
                "model {} does not support Pde2D",
                model.id()
            )));
        }
        let maturity = exercise.maturity();
        let extra: Vec<f64> = match exercise {
            ExerciseStyle::Bermudan { exercise_times } => exercise_times.clone(),
            _ => Vec::new(),
        };
        let times = self.build_time_grid(maturity, &extra)?;
        let ((x_min, x_max), (y_min, y_max)) = model.pde_2d_grid_bounds(maturity, self.std_devs)?;
        let nx = self.x_steps + 1;
        let ny = self.y_steps + 1;
        let dx = (x_max - x_min) / (self.x_steps as f64);
        let dy = (y_max - y_min) / (self.y_steps as f64);
        let grid = Grid2D {
            x: (0..nx).map(|i| x_min + (i as f64) * dx).collect(),
            y: (0..ny).map(|j| y_min + (j as f64) * dy).collect(),
            dx,
            dy,
            dirichlet_x_lo: None,
            dirichlet_x_hi: None,
        };

        let t_end = times[times.len() - 1];
        let mut u = Vec::with_capacity(nx * ny);
        for &xi in &grid.x {
            for &yj in &grid.y {
                let st = [T::from_f64(xi), T::from_f64(yj)];
                u.push(exercise_payoff(t_end, &st, model)?);
            }
        }

        let n_steps = times.len() - 1;
        for step_rev in 0..n_steps {
            let k = n_steps - 1 - step_rev;
            let t_lo = times[k];
            let dt = times[k + 1] - t_lo;
            let eff_theta = if step_rev == 0 { 1.0 } else { self.theta };
            u = adi_step_hv(model, &grid, &u, (t_lo + 0.5 * dt, dt, eff_theta))?;

            let is_ex = match exercise {
                ExerciseStyle::European { .. } => false,
                ExerciseStyle::American { .. } => true,
                ExerciseStyle::Bermudan { exercise_times } => {
                    exercise_times.iter().any(|&et| (et - t_lo).abs() <= 1e-8)
                }
            };
            if is_ex {
                for (i, &xi) in grid.x.iter().enumerate() {
                    for (j, &yj) in grid.y.iter().enumerate() {
                        let st = [T::from_f64(xi), T::from_f64(yj)];
                        let ex_val = exercise_payoff(t_lo, &st, model)?;
                        let idx = i * ny + j;
                        u[idx] = u[idx].clone().max(ex_val);
                    }
                }
            }
        }

        let init = model.initial_state();
        if init.len() < 2 {
            return Err(Error::InvalidSpecification(
                "Pde2DEngine requires model initial_state of length >= 2".into(),
            ));
        }
        interpolate_bilinear_2d(&grid.x, &grid.y, &u, init[0].clone(), init[1].clone())
    }

    /// Prices a [`VanillaOptionSpec`] (European, Bermudan, American, and Knock-Out barriers) on a
    /// 2-factor [`Model`].
    ///
    /// # Errors
    ///
    /// Propagates PDE operator or solver errors.
    pub fn price_vanilla<T: Real>(
        &self,
        model: &dyn Model<T>,
        spec: &VanillaOptionSpec<T>,
    ) -> Result<T> {
        if !model.supports(EngineKind::Pde2D) {
            return Err(Error::InvalidSpecification(format!(
                "model {} does not support Pde2D",
                model.id()
            )));
        }
        if let Some(bar) = &spec.barrier
            && bar.knock != BarrierKnock::Out
        {
            return Err(Error::InvalidSpecification(
                "Pde2DEngine::price_vanilla expects Knock-Out barrier".into(),
            ));
        }

        let maturity = spec.exercise.maturity();
        if let Some(bar) = &spec.barrier
            && matches!(bar.monitoring, BarrierMonitoring::Continuous)
            && bar.is_breached(model.spot_0()?.value())
        {
            return Ok(T::from_f64(bar.rebate * spec.notional));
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

        let ((mut x_min, mut x_max), (y_min, y_max)) =
            model.pde_2d_grid_bounds(maturity, self.std_devs)?;
        let mut dirichlet_x_lo = None;
        let mut dirichlet_x_hi = None;
        if let Some(bar) = &spec.barrier
            && matches!(bar.monitoring, BarrierMonitoring::Continuous)
        {
            if let Some(lo_s) = bar.lower_level {
                x_min = model.pde_2d_x_from_spot(0.0, lo_s)?;
                dirichlet_x_lo = Some(bar.rebate * spec.notional);
            }
            if let Some(hi_s) = bar.upper_level {
                x_max = model.pde_2d_x_from_spot(0.0, hi_s)?;
                dirichlet_x_hi = Some(bar.rebate * spec.notional);
            }
        }
        let nx = self.x_steps + 1;
        let ny = self.y_steps + 1;
        let dx = (x_max - x_min) / (self.x_steps as f64);
        let dy = (y_max - y_min) / (self.y_steps as f64);
        let grid = Grid2D {
            x: (0..nx).map(|i| x_min + (i as f64) * dx).collect(),
            y: (0..ny).map(|j| y_min + (j as f64) * dy).collect(),
            dx,
            dy,
            dirichlet_x_lo,
            dirichlet_x_hi,
        };

        let t_end = times[times.len() - 1];
        let mut u = Vec::with_capacity(nx * ny);
        for (i, &xi) in grid.x.iter().enumerate() {
            for &yj in &grid.y {
                if i == 0
                    && let Some(reb) = dirichlet_x_lo
                {
                    u.push(T::from_f64(reb));
                    continue;
                }
                if i + 1 == nx
                    && let Some(reb) = dirichlet_x_hi
                {
                    u.push(T::from_f64(reb));
                    continue;
                }
                let spot = model.pde_2d_spot(t_end, xi, yj)?;
                if let Some(bar) = &spec.barrier
                    && bar.is_breached(spot.value())
                {
                    u.push(T::from_f64(bar.rebate * spec.notional));
                } else {
                    u.push(spec.intrinsic(spot));
                }
            }
        }

        let n_steps = times.len() - 1;
        for step_rev in 0..n_steps {
            let k = n_steps - 1 - step_rev;
            let t_lo = times[k];
            let dt = times[k + 1] - t_lo;
            let eff_theta = if step_rev == 0 { 1.0 } else { self.theta };
            u = adi_step_hv(model, &grid, &u, (t_lo + 0.5 * dt, dt, eff_theta))?;

            if let Some(bar) = &spec.barrier
                && let BarrierMonitoring::Discrete { times: b_times } = &bar.monitoring
                && b_times.iter().any(|&bt| (bt - t_lo).abs() <= 1e-8)
            {
                for (i, &xi) in grid.x.iter().enumerate() {
                    for (j, &yj) in grid.y.iter().enumerate() {
                        let spot = model.pde_2d_spot(t_lo, xi, yj)?;
                        if bar.is_breached(spot.value()) {
                            u[i * ny + j] = T::from_f64(bar.rebate * spec.notional);
                        }
                    }
                }
            }

            let is_ex = match &spec.exercise {
                ExerciseStyle::European { .. } => false,
                ExerciseStyle::American { .. } => true,
                ExerciseStyle::Bermudan { exercise_times } => {
                    exercise_times.iter().any(|&et| (et - t_lo).abs() <= 1e-8)
                }
            };
            if is_ex {
                for (i, &xi) in grid.x.iter().enumerate() {
                    if (i == 0 && dirichlet_x_lo.is_some())
                        || (i + 1 == nx && dirichlet_x_hi.is_some())
                    {
                        continue;
                    }
                    for (j, &yj) in grid.y.iter().enumerate() {
                        let spot = model.pde_2d_spot(t_lo, xi, yj)?;
                        let idx = i * ny + j;
                        u[idx] = u[idx].clone().max(spec.intrinsic(spot));
                    }
                }
            }
        }

        let init = model.initial_state();
        if init.len() < 2 {
            return Err(Error::InvalidSpecification(
                "Pde2DEngine requires 2D initial_state".into(),
            ));
        }
        let s0_t = model.spot_0()?;
        let x_query = if dirichlet_x_lo.is_some() || dirichlet_x_hi.is_some() {
            let test_s = model.pde_2d_spot(0.0, 0.0, init[1].value())?;
            if (test_s.value() - s0_t.value()).abs() <= 1e-12 && s0_t.value() > 0.0 {
                init[0].clone() + (s0_t.clone() / T::from_f64(s0_t.value())).ln()?
            } else {
                init[0].clone()
            }
        } else {
            init[0].clone()
        };
        interpolate_bilinear_2d(&grid.x, &grid.y, &u, x_query, init[1].clone())
    }
}

struct CoeffCache2D<T: Real> {
    ax_lo: Vec<T>,
    ax_diag: Vec<T>,
    ax_hi: Vec<T>,
    ay_lo: Vec<T>,
    ay_diag: Vec<T>,
    ay_hi: Vec<T>,
    cov_xy: Vec<T>,
}

fn build_2d_cache<T: Real>(
    model: &dyn Model<T>,
    grid: &Grid2D,
    t_eval: f64,
) -> Result<CoeffCache2D<T>> {
    let nx = grid.x.len();
    let ny = grid.y.len();
    let n_tot = nx * ny;
    let mut ax_lo = vec![T::from_f64(0.0); n_tot];
    let mut ax_diag = vec![T::from_f64(0.0); n_tot];
    let mut ax_hi = vec![T::from_f64(0.0); n_tot];
    let mut ay_lo = vec![T::from_f64(0.0); n_tot];
    let mut ay_diag = vec![T::from_f64(0.0); n_tot];
    let mut ay_hi = vec![T::from_f64(0.0); n_tot];
    let mut cov_xy = vec![T::from_f64(0.0); n_tot];

    let inv_2dx = 0.5 / grid.dx;
    let inv_dx2 = 1.0 / (grid.dx * grid.dx);
    let inv_2dy = 0.5 / grid.dy;
    let inv_dy2 = 1.0 / (grid.dy * grid.dy);

    for i in 0..nx {
        for j in 0..ny {
            let idx = i * ny + j;
            let c = model.pde_2d_coefficients(t_eval, grid.x[i], grid.y[j])?;
            cov_xy[idx] = c.cov_xy;

            // Split `-r * u` evenly (`-0.5 * r` in A_1 along x, `-0.5 * r` in A_2 along y)
            let half_r = c.short_rate * T::from_f64(0.5);

            // X operator `A_1` (`i = 0` and `i = nx - 1` use linear/zero-curvature `u_{xx} = 0` or Dirichlet)
            if (i == 0 && grid.dirichlet_x_lo.is_some())
                || (i + 1 == nx && grid.dirichlet_x_hi.is_some())
            {
                // Zero time derivative on constant Dirichlet boundary
                ax_diag[idx] = T::from_f64(0.0);
            } else if i == 0 {
                // One-sided forward drift `(u_1 - u_0) / dx - 0.5 * r * u_0`
                let d_fwd = c.drift_x * T::from_f64(1.0 / grid.dx);
                ax_diag[idx] = -d_fwd.clone() - half_r.clone();
                ax_hi[idx] = d_fwd;
            } else if i + 1 == nx {
                // One-sided backward drift `(u_{nx-1} - u_{nx-2}) / dx - 0.5 * r * u_{nx-1}`
                let d_bwd = c.drift_x * T::from_f64(1.0 / grid.dx);
                ax_lo[idx] = -d_bwd.clone();
                ax_diag[idx] = d_bwd - half_r.clone();
            } else {
                let diff = c.var_x * T::from_f64(0.5 * inv_dx2);
                let conv = c.drift_x * T::from_f64(inv_2dx);
                ax_lo[idx] = diff.clone() - conv.clone();
                ax_diag[idx] = -diff.clone() * T::from_f64(2.0) - half_r.clone();
                ax_hi[idx] = diff + conv;
            }

            // Y operator `A_2` (upwind one-sided drift at `j = 0` and `j = ny - 1`, central interior —
            // automatically preserves Feller boundary `v = 0` in Heston!)
            if (i == 0 && grid.dirichlet_x_lo.is_some())
                || (i + 1 == nx && grid.dirichlet_x_hi.is_some())
            {
                ay_diag[idx] = T::from_f64(0.0);
            } else if j == 0 {
                let d_fwd = c.drift_y * T::from_f64(1.0 / grid.dy);
                ay_diag[idx] = -d_fwd.clone() - half_r;
                ay_hi[idx] = d_fwd;
            } else if j + 1 == ny {
                let d_bwd = c.drift_y * T::from_f64(1.0 / grid.dy);
                ay_lo[idx] = -d_bwd.clone();
                ay_diag[idx] = d_bwd - half_r;
            } else {
                let diff = c.var_y * T::from_f64(0.5 * inv_dy2);
                let conv = c.drift_y * T::from_f64(inv_2dy);
                ay_lo[idx] = diff.clone() - conv.clone();
                ay_diag[idx] = -diff.clone() * T::from_f64(2.0) - half_r;
                ay_hi[idx] = diff + conv;
            }
        }
    }

    Ok(CoeffCache2D {
        ax_lo,
        ax_diag,
        ax_hi,
        ay_lo,
        ay_diag,
        ay_hi,
        cov_xy,
    })
}

fn apply_a0<T: Real>(cache: &CoeffCache2D<T>, grid: &Grid2D, u: &[T]) -> Vec<T> {
    let nx = grid.x.len();
    let ny = grid.y.len();
    let mut out = vec![T::from_f64(0.0); nx * ny];
    let inv_4dxdy = 1.0 / (4.0 * grid.dx * grid.dy);
    for i in 1..(nx - 1) {
        for j in 1..(ny - 1) {
            let idx = i * ny + j;
            let cross = u[(i + 1) * ny + (j + 1)].clone()
                - u[(i + 1) * ny + (j - 1)].clone()
                - u[(i - 1) * ny + (j + 1)].clone()
                + u[(i - 1) * ny + (j - 1)].clone();
            out[idx] = cache.cov_xy[idx].clone() * cross * T::from_f64(inv_4dxdy);
        }
    }
    out
}

fn apply_a1<T: Real>(cache: &CoeffCache2D<T>, grid: &Grid2D, u: &[T]) -> Vec<T> {
    let nx = grid.x.len();
    let ny = grid.y.len();
    let mut out = vec![T::from_f64(0.0); nx * ny];
    for i in 0..nx {
        for j in 0..ny {
            let idx = i * ny + j;
            let mut val = cache.ax_diag[idx].clone() * u[idx].clone();
            if i > 0 {
                val = val + cache.ax_lo[idx].clone() * u[(i - 1) * ny + j].clone();
            }
            if i + 1 < nx {
                val = val + cache.ax_hi[idx].clone() * u[(i + 1) * ny + j].clone();
            }
            out[idx] = val;
        }
    }
    out
}

fn apply_a2<T: Real>(cache: &CoeffCache2D<T>, grid: &Grid2D, u: &[T]) -> Vec<T> {
    let nx = grid.x.len();
    let ny = grid.y.len();
    let mut out = vec![T::from_f64(0.0); nx * ny];
    for i in 0..nx {
        for j in 0..ny {
            let idx = i * ny + j;
            let mut val = cache.ay_diag[idx].clone() * u[idx].clone();
            if j > 0 {
                val = val + cache.ay_lo[idx].clone() * u[i * ny + (j - 1)].clone();
            }
            if j + 1 < ny {
                val = val + cache.ay_hi[idx].clone() * u[i * ny + (j + 1)].clone();
            }
            out[idx] = val;
        }
    }
    out
}

fn solve_x_sweep<T: Real>(
    cache: &CoeffCache2D<T>,
    grid: &Grid2D,
    rhs: &[T],
    alpha_dt: f64,
) -> Result<Vec<T>> {
    // Solves `(I - alpha_dt * A_1) w = rhs` line-by-line for each fixed `j`
    let nx = grid.x.len();
    let ny = grid.y.len();
    let mut out = vec![T::from_f64(0.0); nx * ny];
    let mut lo = Vec::with_capacity(nx - 1);
    let mut diag = Vec::with_capacity(nx);
    let mut hi = Vec::with_capacity(nx - 1);
    let mut line_rhs = Vec::with_capacity(nx);

    for j in 0..ny {
        lo.clear();
        diag.clear();
        hi.clear();
        line_rhs.clear();
        for i in 0..nx {
            let idx = i * ny + j;
            diag.push(T::from_f64(1.0) - cache.ax_diag[idx].clone() * T::from_f64(alpha_dt));
            if i > 0 {
                lo.push(-cache.ax_lo[idx].clone() * T::from_f64(alpha_dt));
            }
            if i + 1 < nx {
                hi.push(-cache.ax_hi[idx].clone() * T::from_f64(alpha_dt));
            }
            line_rhs.push(rhs[idx].clone());
        }
        let sol = solve_tridiagonal(&lo, &diag, &hi, &line_rhs)?;
        for (i, val) in sol.into_iter().enumerate() {
            out[i * ny + j] = val;
        }
    }
    Ok(out)
}

fn solve_y_sweep<T: Real>(
    cache: &CoeffCache2D<T>,
    grid: &Grid2D,
    rhs: &[T],
    alpha_dt: f64,
) -> Result<Vec<T>> {
    // Solves `(I - alpha_dt * A_2) w = rhs` line-by-line for each fixed `i`
    let nx = grid.x.len();
    let ny = grid.y.len();
    let mut out = vec![T::from_f64(0.0); nx * ny];
    let mut lo = Vec::with_capacity(ny - 1);
    let mut diag = Vec::with_capacity(ny);
    let mut hi = Vec::with_capacity(ny - 1);

    for i in 0..nx {
        lo.clear();
        diag.clear();
        hi.clear();
        let row_start = i * ny;
        for j in 0..ny {
            let idx = row_start + j;
            diag.push(T::from_f64(1.0) - cache.ay_diag[idx].clone() * T::from_f64(alpha_dt));
            if j > 0 {
                lo.push(-cache.ay_lo[idx].clone() * T::from_f64(alpha_dt));
            }
            if j + 1 < ny {
                hi.push(-cache.ay_hi[idx].clone() * T::from_f64(alpha_dt));
            }
        }
        let sol = solve_tridiagonal(&lo, &diag, &hi, &rhs[row_start..row_start + ny])?;
        for (j, val) in sol.into_iter().enumerate() {
            out[row_start + j] = val;
        }
    }
    Ok(out)
}

fn adi_step_hv<T: Real>(
    model: &dyn Model<T>,
    grid: &Grid2D,
    u_n: &[T],
    step_params: (f64, f64, f64),
) -> Result<Vec<T>> {
    // Hundsdorfer-Verwer (2003) 2-stage second-order unconditionally stable ADI scheme:
    //   `Y_0 = U_n + dt * (A_0 + A_1 + A_2) U_n`
    //   `(I - theta*dt*A_1) Y_1 = Y_0 - theta*dt*A_1 U_n`
    //   `(I - theta*dt*A_2) Y_2 = Y_1 - theta*dt*A_2 U_n`
    //   `Y_tilde_0 = Y_0 + 0.5 * dt * (A_0 + A_1 + A_2) (Y_2 - U_n)`
    //   `(I - theta*dt*A_1) Y_tilde_1 = Y_tilde_0 - theta*dt*A_1 Y_2`
    //   `(I - theta*dt*A_2) U_{n+1} = Y_tilde_1 - theta*dt*A_2 Y_2`
    let (t_eval, dt, theta) = step_params;
    let cache = build_2d_cache(model, grid, t_eval)?;
    let n_tot = u_n.len();
    let alpha_dt = theta * dt;

    let a0_un = apply_a0(&cache, grid, u_n);
    let a1_un = apply_a1(&cache, grid, u_n);
    let a2_un = apply_a2(&cache, grid, u_n);

    let mut y0 = Vec::with_capacity(n_tot);
    let mut rhs1 = Vec::with_capacity(n_tot);
    for k in 0..n_tot {
        let f_un = a0_un[k].clone() + a1_un[k].clone() + a2_un[k].clone();
        let y0_k = u_n[k].clone() + f_un * T::from_f64(dt);
        rhs1.push(y0_k.clone() - a1_un[k].clone() * T::from_f64(alpha_dt));
        y0.push(y0_k);
    }
    let y1 = solve_x_sweep(&cache, grid, &rhs1, alpha_dt)?;

    let mut rhs2 = Vec::with_capacity(n_tot);
    for k in 0..n_tot {
        rhs2.push(y1[k].clone() - a2_un[k].clone() * T::from_f64(alpha_dt));
    }
    let y2 = solve_y_sweep(&cache, grid, &rhs2, alpha_dt)?;

    // Second HV stage (skip when `theta == 1.0` Rannacher damping step)
    if (theta - 1.0).abs() <= 1e-12 {
        return Ok(y2);
    }

    let a0_y2 = apply_a0(&cache, grid, &y2);
    let a1_y2 = apply_a1(&cache, grid, &y2);
    let a2_y2 = apply_a2(&cache, grid, &y2);

    let mut rhs_tilde1 = Vec::with_capacity(n_tot);
    for k in 0..n_tot {
        let f_diff = (a0_y2[k].clone() - a0_un[k].clone())
            + (a1_y2[k].clone() - a1_un[k].clone())
            + (a2_y2[k].clone() - a2_un[k].clone());
        let yt0 = y0[k].clone() + f_diff * T::from_f64(0.5 * dt);
        rhs_tilde1.push(yt0 - a1_y2[k].clone() * T::from_f64(alpha_dt));
    }
    let yt1 = solve_x_sweep(&cache, grid, &rhs_tilde1, alpha_dt)?;

    let mut rhs_tilde2 = Vec::with_capacity(n_tot);
    for k in 0..n_tot {
        rhs_tilde2.push(yt1[k].clone() - a2_y2[k].clone() * T::from_f64(alpha_dt));
    }
    solve_y_sweep(&cache, grid, &rhs_tilde2, alpha_dt)
}

fn interpolate_bilinear_2d<T: Real>(
    x_grid: &[f64],
    y_grid: &[f64],
    u: &[T],
    xq: T,
    yq: T,
) -> Result<T> {
    let nx = x_grid.len();
    let ny = y_grid.len();
    let xv = xq.value().clamp(x_grid[0], x_grid[nx - 1]);
    let yv = yq.value().clamp(y_grid[0], y_grid[ny - 1]);

    let ix = x_grid
        .partition_point(|&x| x < xv)
        .saturating_sub(1)
        .min(nx - 2);
    let iy = y_grid
        .partition_point(|&y| y < yv)
        .saturating_sub(1)
        .min(ny - 2);

    let wx = ((xq - T::from_f64(x_grid[ix])) / T::from_f64(x_grid[ix + 1] - x_grid[ix]))
        .max(T::from_f64(0.0))
        .min(T::from_f64(1.0));
    let wy = ((yq - T::from_f64(y_grid[iy])) / T::from_f64(y_grid[iy + 1] - y_grid[iy]))
        .max(T::from_f64(0.0))
        .min(T::from_f64(1.0));

    let u00 = u[ix * ny + iy].clone();
    let u10 = u[(ix + 1) * ny + iy].clone();
    let u01 = u[ix * ny + (iy + 1)].clone();
    let u11 = u[(ix + 1) * ny + (iy + 1)].clone();

    let ux0 = u00.clone() + wx.clone() * (u10 - u00);
    let ux1 = u01.clone() + wx * (u11 - u01);
    Ok(ux0.clone() + wy * (ux1 - ux0))
}
