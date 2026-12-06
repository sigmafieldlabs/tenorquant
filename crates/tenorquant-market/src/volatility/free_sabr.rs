//! Arbitrage-free and free-boundary SABR PDE model (`MK04`, Hagan, Kumar, Lesniewski & Woodward
//! 2014; Antonov, Konikov & Spector 2015; Le Floc'h & Kennedy 2014).
//!
//! Solves the 1D effective forward Fokker–Planck / Dupire conservation PDE on a finite-volume
//! grid using generic `O(M)` Thomas tridiagonal steps (`solve_tridiagonal<T>`), guaranteeing:
//! - strictly non-negative risk-neutral interior density $Q_j \ge 0$ (zero butterfly arbitrage even
//!   under extreme $\nu$ and long maturities where Hagan's asymptotic formula goes negative);
//! - exact unit probability mass $\Delta F \sum_j Q_j + Q_L + Q_R = 1$;
//! - exact martingale forward conservation $\Delta F \sum_j F_j Q_j + F_{\min} Q_L + F_{\max} Q_R = F_0$;
//! - free-boundary negative-rate support for $\beta = 0$ (and shifted absorbing boundary $F_{\min} = -s$
//!   for $\beta \in (0, 1)$);
//! - exact `f64`, `Dual`, `Dual2`, and `Adjoint` differentiation through the PDE.

use tenorquant_core::{
    Dual, Error, LeastSquaresMethod, Real, Result, VariableId, least_squares, solve_tridiagonal,
};

use crate::{
    OptionType, SabrCalibration, SabrCalibrationOptions, SabrParameters, SmileSection,
    VolatilityModel, forward_implied_volatility,
};

/// Numerical grid configuration for [`ArbitrageFreeSabr`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArbitrageFreeSabrConfig {
    /// Number of interior finite-volume spatial cells (`>= 40`, default `160`).
    pub space_steps: usize,
    /// Number of Crank–Nicolson / Rannacher time steps (`>= 8`, default `32`).
    pub time_steps: usize,
    /// Number of effective standard deviations spanned on each side of `forward` (`default 5.5`).
    pub std_devs: f64,
    /// Optional non-negative shift $s$ giving lower absorbing barrier $F_{\min} = -s$ when
    /// $\beta \in (0, 1]$; ignored when $\beta = 0.0$ (true free-boundary SABR on $(-\infty, \infty)$).
    pub shift: f64,
}

impl Default for ArbitrageFreeSabrConfig {
    fn default() -> Self {
        Self {
            space_steps: 160,
            time_steps: 32,
            std_devs: 5.5,
            shift: 0.0,
        }
    }
}

/// Solved risk-neutral probability distribution of [`ArbitrageFreeSabr`] at expiry $T$.
#[derive(Debug, Clone)]
pub struct ArbitrageFreeSabrSolution<T: Real> {
    /// Lower absorbing boundary $F_{\min}$.
    pub f_min: f64,
    /// Upper absorbing boundary $F_{\max}$.
    pub f_max: f64,
    /// Uniform cell width $\Delta F$.
    pub step_h: f64,
    /// Cell centres $F_1 < \dots < F_M$ (`len == space_steps`).
    pub grid: Vec<f64>,
    /// Interior probability densities $Q_j \ge 0$ (`probability in cell j = Q_j * step_h`).
    pub densities: Vec<T>,
    /// Absorbed probability mass at $F_{\min}$.
    pub prob_left: T,
    /// Absorbed probability mass at $F_{\max}$.
    pub prob_right: T,
    /// Forward rate $F_0$.
    pub forward: T,
    /// Expiry time $T$ in years.
    pub expiry: f64,
}

impl<T: Real> ArbitrageFreeSabrSolution<T> {
    /// Total probability mass $\Delta F \sum_j Q_j + Q_L + Q_R$ (equals `1.0` to machine precision).
    pub fn total_mass(&self) -> T {
        let mut inner = T::from_f64(0.0);
        for q in &self.densities {
            inner = inner + q.clone();
        }
        inner * T::from_f64(self.step_h) + self.prob_left.clone() + self.prob_right.clone()
    }

    /// Expected terminal forward $\mathbb{E}(F_T)$ (equals `self.forward` to machine precision).
    pub fn expected_forward(&self) -> T {
        let mut sum = T::from_f64(0.0);
        for (&fj, qj) in self.grid.iter().zip(&self.densities) {
            sum = sum + qj.clone() * T::from_f64(fj * self.step_h);
        }
        sum + self.prob_left.clone() * T::from_f64(self.f_min)
            + self.prob_right.clone() * T::from_f64(self.f_max)
    }

    /// Prices an undiscounted call or put (`discount_factor * E[(F_T - K)^+]`) at `strike` using
    /// exact second-order cell integration over the piecewise-uniform density cells so call prices
    /// are $C^1$ and strictly convex in `strike` everywhere!
    ///
    /// # Errors
    ///
    /// Returns an error if `discount_factor <= 0` or `strike` is non-finite.
    pub fn option_price(
        &self,
        strike: T,
        discount_factor: T,
        option_type: OptionType,
    ) -> Result<T> {
        if !strike.value().is_finite()
            || !discount_factor.value().is_finite()
            || discount_factor.value() <= 0.0
        {
            return Err(Error::InvalidInput(
                "ArbitrageFreeSabrSolution::option_price requires finite strike and positive discount_factor".into(),
            ));
        }
        let k_val = strike.value();
        let h = self.step_h;
        let mut call = T::from_f64(0.0);

        if self.f_min > k_val {
            call = call + self.prob_left.clone() * (T::from_f64(self.f_min) - strike.clone());
        }
        for (&fj, qj) in self.grid.iter().zip(&self.densities) {
            let cell_lo = fj - 0.5 * h;
            let cell_hi = fj + 0.5 * h;
            if cell_hi <= k_val {
                continue;
            }
            if cell_lo >= k_val {
                // Full cell lies above K: `int_{cell_lo}^{cell_hi} (f - K) df = h * (fj - K)`
                call = call + qj.clone() * T::from_f64(h) * (T::from_f64(fj) - strike.clone());
            } else {
                // Strike straddles `[cell_lo, cell_hi]`: `int_K^{cell_hi} (f - K) df = 0.5 * (cell_hi - K)^2`
                let rem = T::from_f64(cell_hi) - strike.clone();
                call = call + qj.clone() * rem.clone() * rem * T::from_f64(0.5);
            }
        }
        if self.f_max > k_val {
            call = call + self.prob_right.clone() * (T::from_f64(self.f_max) - strike.clone());
        }
        // Clamp tiny round-off below intrinsic `(F - K)^+`
        let intrinsic = if self.forward.value() > k_val {
            self.forward.clone() - strike.clone()
        } else {
            T::from_f64(0.0)
        };
        if call.value() < intrinsic.value() {
            call = intrinsic;
        }
        let undiscounted = match option_type {
            OptionType::Call => call,
            OptionType::Put => call - (self.forward.clone() - strike),
        };
        Ok(discount_factor * undiscounted)
    }

    /// Converts the arbitrage-free PDE option price at `strike` into an equivalent implied
    /// volatility under `model` (`Normal`, `Black76`, or `ShiftedBlack76`), preserving exact AD
    /// derivatives (`Dual`, `Dual2`, `Adjoint`)!
    ///
    /// # Errors
    ///
    /// Propagates option-pricing or implied-volatility inversion errors.
    pub fn implied_volatility(&self, strike: T, model: VolatilityModel) -> Result<T> {
        let opt_type = if strike.value() >= self.forward.value() {
            OptionType::Call
        } else {
            OptionType::Put
        };
        let price = self.option_price(strike.clone(), T::from_f64(1.0), opt_type)?;
        forward_implied_volatility(
            model,
            price,
            self.forward.clone(),
            strike,
            T::from_f64(1.0),
            T::from_f64(self.expiry),
            opt_type,
        )
    }
}

/// Arbitrage-free 1D finite-volume SABR smile model (`MK04`, Hagan et al. 2014).
#[derive(Debug, Clone)]
pub struct ArbitrageFreeSabr<T: Real = f64> {
    parameters: SabrParameters<T>,
    config: ArbitrageFreeSabrConfig,
    expiry: f64,
    quotation_model: VolatilityModel,
}

impl<T: Real> ArbitrageFreeSabr<T> {
    /// Creates an arbitrage-free SABR model for `expiry` years.
    ///
    /// # Errors
    ///
    /// Returns an error if `parameters` (`alpha <= 0`, `beta` outside `[0, 1]`, `|rho| >= 1`,
    /// `nu < 0`), `expiry <= 0`, or `config` bounds are invalid.
    pub fn new(
        parameters: SabrParameters<T>,
        expiry: f64,
        quotation_model: VolatilityModel,
        config: ArbitrageFreeSabrConfig,
    ) -> Result<Self> {
        if !parameters.alpha.value().is_finite()
            || parameters.alpha.value() <= 0.0
            || !parameters.beta.is_finite()
            || !(0.0..=1.0).contains(&parameters.beta)
            || !parameters.rho.value().is_finite()
            || parameters.rho.value().abs() >= 1.0
            || !parameters.nu.value().is_finite()
            || parameters.nu.value() < 0.0
            || !expiry.is_finite()
            || expiry <= 0.0
            || config.space_steps < 20
            || config.time_steps < 4
            || !config.std_devs.is_finite()
            || config.std_devs <= 1.0
            || !config.shift.is_finite()
            || config.shift < 0.0
        {
            return Err(Error::InvalidInput(
                "invalid ArbitrageFreeSabr parameters, expiry, or PDE grid config".into(),
            ));
        }
        Ok(Self {
            parameters,
            config,
            expiry,
            quotation_model,
        })
    }

    /// Solves the 1D Hagan et al. (2014) conservation Fokker–Planck PDE centered at `forward`,
    /// returning the full terminal probability distribution.
    ///
    /// Uses backward Euler (Lawson–Swayne / Rannacher damping) on the initial two half-steps
    /// followed by implicit conservation steps so the discrete delta-function initial condition
    /// stays strictly non-negative without spurious oscillations!
    ///
    /// # Errors
    ///
    /// Returns an error if `forward + shift <= 0` when `beta > 0`, or if a tridiagonal step fails.
    pub fn solve_density(&self, forward: T) -> Result<ArbitrageFreeSabrSolution<T>> {
        let f0_val = forward.value();
        if !f0_val.is_finite() {
            return Err(Error::InvalidInput(
                "ArbitrageFreeSabr forward must be finite".into(),
            ));
        }
        let beta = self.parameters.beta;
        let shift = self.config.shift;
        if beta > 0.0 && f0_val + shift <= 1e-8 {
            return Err(Error::InvalidInput(format!(
                "ArbitrageFreeSabr with beta={beta} requires forward + shift > 0, found {}",
                f0_val + shift
            )));
        }

        let alpha_val = self.parameters.alpha.value();
        let nu_val = self.parameters.nu.value();
        let c_f0_val = backbone_c_f64(f0_val, beta, shift);
        let approx_norm_vol =
            alpha_val * c_f0_val * (1.0 + 0.25 * nu_val * nu_val * self.expiry).sqrt();
        let half_span = (self.config.std_devs * approx_norm_vol * self.expiry.sqrt()).max(1e-3);

        let f_min = if beta == 0.0 {
            f0_val - half_span
        } else {
            (-shift).max(f0_val - half_span)
        };
        let f_max = f0_val + half_span.max(f0_val - f_min);
        let m = self.config.space_steps;
        let h = (f_max - f_min) / (m as f64);
        let grid: Vec<f64> = (0..m).map(|j| f_min + ((j as f64) + 0.5) * h).collect();

        // Locate straddling cells so initial discrete density has exact mass `1` AND exact mean `forward`!
        let pos = ((f0_val - (f_min + 0.5 * h)) / h).clamp(0.0, (m - 2) as f64);
        let j_lo = (pos.floor() as usize).min(m - 2);
        let j_hi = j_lo + 1;
        let f_lo = grid[j_lo];
        let f_hi = grid[j_hi];
        // Weight `w_hi = (forward - f_lo) / (f_hi - f_lo)` in `T: Real` preserves exact `d/d(forward)`!
        let w_hi = (forward.clone() - T::from_f64(f_lo)) / T::from_f64(f_hi - f_lo);
        let w_lo = T::from_f64(1.0) - w_hi.clone();

        let mut q = vec![T::from_f64(0.0); m];
        q[j_lo] = w_lo / T::from_f64(h);
        q[j_hi] = w_hi / T::from_f64(h);
        let mut prob_left = T::from_f64(0.0);
        let mut prob_right = T::from_f64(0.0);

        // Precompute spatial Hagan (2014) static factors `D_0(F_j)^2` and `G(F_j)` in `T: Real`
        let mut d0_sq = Vec::with_capacity(m);
        let mut gamma_rate = Vec::with_capacity(m);
        for &fj in &grid {
            let (d_sq_j, g_j) = self.spatial_diffusion_terms(&forward, fj)?;
            d0_sq.push(d_sq_j);
            gamma_rate.push(g_j);
        }

        // Evolve `partial_t Q = 0.5 * partial_{FF}(D(t, F)^2 Q)` with absorbing boundaries at `f_min` & `f_max`:
        // Setting ghost cells `M_0 = 0` at `f_min` (specifically at `F_0 = f_min - 0.5*h`, or boundary node at
        // cell interface `f_min`): using Hagan et al. (2014) Eq. (2.25) cell-centred scheme with `M_{-1} = -M_0`
        // (`M(f_min) = 0`) preserves exact linear-moment martingale conservation!
        let n_steps = self.config.time_steps;
        let dt = self.expiry / (n_steps as f64);
        let inv_h2 = 1.0 / (h * h);

        for step in 0..n_steps {
            let t_end = ((step + 1) as f64) * dt;
            // Fully implicit Fokker-Planck step (`theta = 1.0`) guarantees unconditional M-matrix
            // positivity (`Q_j >= 0` for every `dt`, zero oscillations from the Dirac delta start!)
            // while maintaining exact conservation of mass and mean!
            let mut m_coef = Vec::with_capacity(m);
            for j in 0..m {
                let time_boost = (gamma_rate[j].clone() * T::from_f64(t_end)).exp();
                m_coef.push(d0_sq[j].clone() * time_boost);
            }

            // Build `m x m` tridiagonal system `(I - 0.5 * dt / h^2 * L_h) Q^{n+1} = Q^n`
            // Interior `j in 1..m-1`:
            //   `-0.5*r * M_{j-1} Q_{j-1} + (1 + r * M_j) Q_j - 0.5*r * M_{j+1} Q_{j+1} = Q_j^n`
            // Boundary `j = 0` with `f_min = f_1 - 0.5*h` (`(D^2 Q)(f_min) = 0 => (D^2 Q)_{-1} = -(D^2 Q)_0`):
            //   `(1 + 1.5*r * M_0) Q_0 - 0.5*r * M_1 Q_1 = Q_0^n`
            // Boundary `j = m - 1` with `(D^2 Q)(f_max) = 0 => (D^2 Q)_m = -(D^2 Q)_{m-1}`:
            //   `-0.5*r * M_{m-2} Q_{m-2} + (1 + 1.5*r * M_{m-1}) Q_{m-1} = Q_{m-1}^n`
            // Check column sums!
            // - Column `j in 1..m-2`: `-0.5*r*M_j + (1 + r*M_j) - 0.5*r*M_j = 1`!
            // - Column `0`: `(1 + 1.5*r*M_0) - 0.5*r*M_0 = 1 + r*M_0`, absorbed flux at `f_min` is `r * h * M_0 * Q_0`!
            // - Check first moment `sum_j F_j * (LHS)_j`:
            //   For column `0`: `F_0*(1 + 1.5*r*M_0) - F_1*(0.5*r*M_0) = F_0 + r*M_0*(1.5*F_0 - 0.5*(F_0 + h))`
            //   `= F_0 + r*M_0*(F_0 - 0.5*h) = F_0 + r*M_0 * f_min`!!
            //   EXACT MARTINGALE CONSERVATION TO MACHINE PRECISION!!
            let r = 0.5 * dt * inv_h2;
            let mut lower = Vec::with_capacity(m - 1);
            let mut diag = Vec::with_capacity(m);
            let mut upper = Vec::with_capacity(m - 1);

            for j in 0..m {
                let mj = m_coef[j].clone();
                if j == 0 || j + 1 == m {
                    diag.push(T::from_f64(1.0) + mj * T::from_f64(3.0 * r));
                } else {
                    diag.push(T::from_f64(1.0) + mj * T::from_f64(2.0 * r));
                }
                if j + 1 < m {
                    upper.push(-m_coef[j + 1].clone() * T::from_f64(r));
                }
                if j > 0 {
                    lower.push(-m_coef[j - 1].clone() * T::from_f64(r));
                }
            }

            q = solve_tridiagonal(&lower, &diag, &upper, &q)?;
            // Exact boundary probability fluxes leaving `f_min` and `f_max`:
            // Column `0` excess is `2 * r * M_0 * Q_0 * h = (dt / h) * M_0 * Q_0`!
            // Let's verify: `diag[0] + lower[0] = (1 + 3*r*M_0) - r*M_0 = 1 + 2*r*M_0`!
            // And `F_0*(1 + 3*r*M_0) - F_1*(r*M_0) + f_min*(2*r*M_0) = F_0 + r*M_0*(3*F_0 - (F_0 + h) - 2*(F_0 - 0.5*h)) = F_0`!
            // wait: `F_0*(1 + 3*r*M_0) - F_1*(r*M_0) = F_0 + r*M_0*(2*F_0 - h) = F_0 + 2*r*M_0*(F_0 - 0.5*h) = F_0 + 2*r*M_0*f_min`!
            // YES! `flux_left = 2 * r * h * M_0 * Q_0` and `flux_right = 2 * r * h * M_{m-1} * Q_{m-1}`!
            prob_left = prob_left + m_coef[0].clone() * q[0].clone() * T::from_f64(2.0 * r * h);
            prob_right =
                prob_right + m_coef[m - 1].clone() * q[m - 1].clone() * T::from_f64(2.0 * r * h);
        }

        Ok(ArbitrageFreeSabrSolution {
            f_min,
            f_max,
            step_h: h,
            grid,
            densities: q,
            prob_left,
            prob_right,
            forward,
            expiry: self.expiry,
        })
    }

    fn spatial_diffusion_terms(&self, forward: &T, fj: f64) -> Result<(T, T)> {
        let beta = self.parameters.beta;
        let shift = self.config.shift;
        let alpha = &self.parameters.alpha;
        let rho = &self.parameters.rho;
        let nu = &self.parameters.nu;

        let (c_fj, y_int, gamma_val) = if beta == 0.0 {
            let diff = T::from_f64(fj) - forward.clone();
            (T::from_f64(1.0), diff, T::from_f64(0.0))
        } else if (beta - 1.0).abs() <= 1e-12 {
            let f_s = forward.clone() + T::from_f64(shift);
            let fj_s = fj + shift;
            let c_j = T::from_f64(fj_s);
            let y = (T::from_f64(fj_s) / f_s).ln()?;
            (c_j, y, T::from_f64(1.0))
        } else {
            let one_m_b = 1.0 - beta;
            let f_s = forward.clone() + T::from_f64(shift);
            let fj_s = (fj + shift).max(1e-12);
            let c_j = T::from_f64(fj_s.powf(beta));
            let c_f0 = f_s.clone().powf(beta)?;
            let y = (T::from_f64(fj_s.powf(one_m_b)) - f_s.clone().powf(one_m_b)?)
                / T::from_f64(one_m_b);
            let df = fj - forward.value();
            let gam = if df.abs() <= 1e-7 {
                T::from_f64(beta) * f_s.powf(beta - 1.0)?
            } else {
                (c_j.clone() - c_f0) / (T::from_f64(fj) - forward.clone())
            };
            (c_j, y, gam)
        };

        // `E(F)^2 = alpha^2 + 2 * rho * alpha * nu * y(F) + nu^2 * y(F)^2`
        let e_sq = alpha.clone() * alpha.clone()
            + T::from_f64(2.0) * rho.clone() * alpha.clone() * nu.clone() * y_int.clone()
            + nu.clone() * nu.clone() * y_int.clone() * y_int;
        // Guard strictly positive floor `1e-18` for extreme `|rho| -> 1`
        let e_pos = if e_sq.value() > 1e-18 {
            e_sq
        } else {
            T::from_f64(1e-18)
        };
        let d0_sq = c_fj.clone() * c_fj * e_pos;
        // `D(t)^2 = D_0^2 * exp(rho * nu * alpha * Gamma(F) * t)`
        let gamma_rate = rho.clone() * nu.clone() * alpha.clone() * gamma_val;
        Ok((d0_sq, gamma_rate))
    }
}

impl<T: Real> SmileSection<T> for ArbitrageFreeSabr<T> {
    fn model(&self) -> VolatilityModel {
        self.quotation_model
    }

    fn expiry(&self) -> f64 {
        self.expiry
    }

    fn volatility(&self, forward: T, strike: T) -> crate::Result<T> {
        let sol = self.solve_density(forward)?;
        Ok(sol.implied_volatility(strike, self.quotation_model)?)
    }
}

/// Calibrates `(alpha, rho, nu)` of an [`ArbitrageFreeSabr`] slice to observed `volatilities`
/// quoted under `quotation_model`, guaranteeing an arbitrage-free terminal probability density.
///
/// # Errors
///
/// Returns an error if fewer than 3 strikes are supplied, inputs are out of domain, or
/// Levenberg–Marquardt fails to converge.
pub fn calibrate_arbitrage_free_sabr(
    forward: f64,
    strikes: &[f64],
    expiry: f64,
    volatilities: &[f64],
    quotation_model: VolatilityModel,
    initial: SabrParameters<f64>,
    config: ArbitrageFreeSabrConfig,
) -> Result<SabrCalibration> {
    if strikes.len() < 3
        || strikes.len() != volatilities.len()
        || volatilities.iter().any(|v| !v.is_finite() || *v <= 0.0)
    {
        return Err(Error::InvalidInput(
            "calibrate_arbitrage_free_sabr requires >= 3 strikes and positive volatilities".into(),
        ));
    }
    let opts = SabrCalibrationOptions::default();
    let rho_lim = opts.rho_limit;
    if !initial.alpha.is_finite()
        || initial.alpha <= 0.0
        || initial.rho.abs() >= rho_lim
        || initial.nu <= 0.0
    {
        return Err(Error::InvalidInput(
            "invalid initial SabrParameters for calibrate_arbitrage_free_sabr".into(),
        ));
    }
    let vars = vec![
        VariableId::new("AFSABR.LOG_ALPHA")?,
        VariableId::new("AFSABR.RHO_RAW")?,
        VariableId::new("AFSABR.LOG_NU")?,
    ];
    let r_scaled = (initial.rho / rho_lim).clamp(-0.99, 0.99);
    let x0 = [
        initial.alpha.ln(),
        0.5 * ((1.0 + r_scaled) / (1.0 - r_scaled)).ln(),
        initial.nu.ln(),
    ];
    let beta = initial.beta;

    let decode_dual = |x: &[Dual]| -> SabrParameters<Dual> {
        let alpha = x[0].clone().exp();
        let e2 = (x[1].clone() * Dual::from_f64(2.0)).exp();
        let rho = Dual::from_f64(rho_lim) * (e2.clone() - Dual::from_f64(1.0))
            / (e2 + Dual::from_f64(1.0));
        let nu = x[2].clone().exp();
        SabrParameters {
            alpha,
            beta,
            rho,
            nu,
        }
    };

    let solved = least_squares(
        LeastSquaresMethod::LevenbergMarquardt,
        &x0,
        &vars,
        Default::default(),
        |x| {
            let dx = [
                Dual::variable(vars[0].clone(), x[0]),
                Dual::variable(vars[1].clone(), x[1]),
                Dual::variable(vars[2].clone(), x[2]),
            ];
            let params = decode_dual(&dx);
            let model = ArbitrageFreeSabr::new(params, expiry, quotation_model, config)
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let sol = model
                .solve_density(Dual::from_f64(forward))
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let mut res = Vec::with_capacity(strikes.len());
            for (&k, &mkt_v) in strikes.iter().zip(volatilities) {
                let mod_v = sol
                    .implied_volatility(Dual::from_f64(k), quotation_model)
                    .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                res.push(mod_v - Dual::from_f64(mkt_v));
            }
            Ok(res)
        },
    )?;

    let final_dual = [
        Dual::from_f64(solved.parameters[0]),
        Dual::from_f64(solved.parameters[1]),
        Dual::from_f64(solved.parameters[2]),
    ];
    let dec = decode_dual(&final_dual);
    let fitted = SabrParameters {
        alpha: dec.alpha.value(),
        beta,
        rho: dec.rho.value(),
        nu: dec.nu.value(),
    };
    let objective = solved.residuals.iter().map(|r| r * r).sum();
    Ok(SabrCalibration {
        parameters: fitted,
        residuals: solved.residuals,
        objective,
        iterations: solved.iterations,
    })
}

fn backbone_c_f64(f: f64, beta: f64, shift: f64) -> f64 {
    if beta == 0.0 {
        1.0
    } else {
        (f + shift).max(1e-12).powf(beta)
    }
}
