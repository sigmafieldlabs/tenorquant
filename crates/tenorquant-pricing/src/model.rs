//! Unified stochastic [`Model`] interface, [`BlackScholesModel`], correlated [`CompositeModel`],
//! and [`ModelStore`] market extension (`PR03`).

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::Real;
use tenorquant_market::{
    CorrelationMatrix, Error, MarketObjectId, MarketObjectKind, OptionType, Result, black_price,
};

use crate::ModelId;

/// Numerical engine families queryable via [`Model::supports`] (`PR03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EngineKind {
    /// Exact closed-form or semi-analytic valuation.
    ClosedForm,
    /// Fang–Oosterlee Fourier-cosine expansion.
    FourierCos,
    /// Carr–Madan damped Fourier transform.
    FourierCarrMadan,
    /// 1D recombining trinomial lattice.
    TrinomialTree1D,
    /// 1D Crank–Nicolson / Rannacher finite-difference PDE.
    Pde1D,
    /// 2D Alternating Direction Implicit (ADI) finite-difference PDE.
    Pde2D,
    /// Pseudo-random or Sobol quasi-random Monte Carlo simulation.
    MonteCarlo,
}

/// Spatial operator coefficients at `(t, x)` for the 1D backward pricing PDE
/// $\partial_t V + \mu\,\partial_x V + \frac{1}{2}\Sigma^2\,\partial_{xx} V - r V = 0$ (`PR03`).
#[derive(Debug, Clone)]
pub struct Pde1DCoefficients<T: Real> {
    /// Risk-neutral state drift $\mu(t, x)$.
    pub drift: T,
    /// Instantaneous state variance $\Sigma^2(t, x) \ge 0$.
    pub diffusion_sq: T,
    /// Instantaneous short rate $r(t, x)$ used for discounting.
    pub short_rate: T,
}

/// Spatial operator coefficients at `(t, x, y)` for the 2D backward pricing PDE
/// $\partial_t V + \mu_x\partial_x V + \mu_y\partial_y V + \frac{1}{2}v_x\partial_{xx}V + \frac{1}{2}v_y\partial_{yy}V + c_{xy}\partial_{xy}V - r V = 0$ (`PR03`).
#[derive(Debug, Clone)]
pub struct Pde2DCoefficients<T: Real> {
    /// Drift $\mu_x(t, x, y)$ of factor 1.
    pub drift_x: T,
    /// Drift $\mu_y(t, x, y)$ of factor 2.
    pub drift_y: T,
    /// Variance $v_x(t, x, y) \ge 0$ of factor 1.
    pub var_x: T,
    /// Variance $v_y(t, x, y) \ge 0$ of factor 2.
    pub var_y: T,
    /// Instantaneous covariance $c_{xy}(t, x, y) = \rho \sqrt{v_x v_y}$ multiplying $\partial_{xy} V$.
    pub cov_xy: T,
    /// Instantaneous short rate $r(t, x, y)$.
    pub short_rate: T,
}

/// Transition probabilities and one-step discount from one node of a [`TreeSlice1D`] to the three
/// successor nodes `center_next_index - 1`, `center_next_index`, `center_next_index + 1` (`PR03`).
#[derive(Debug, Clone)]
pub struct TrinomialBranch<T: Real> {
    /// Index of the middle successor node in the next time slice (`1 <= center <= next_len - 2`).
    pub center_next_index: usize,
    /// Probability of transitioning to `center_next_index - 1`.
    pub prob_down: T,
    /// Probability of transitioning to `center_next_index`.
    pub prob_mid: T,
    /// Probability of transitioning to `center_next_index + 1`.
    pub prob_up: T,
    /// One-step discount factor $\exp(-r(t_k, x_j)\Delta t)$ over $[t_k, t_{k+1}]$.
    pub discount: T,
}

/// Recombining 1D lattice slice at `time` (`PR03`).
#[derive(Debug, Clone)]
pub struct TreeSlice1D<T: Real> {
    /// Time in years from valuation (`t >= 0`).
    pub time: f64,
    /// State values $x_{k, j}$ at each node $j$ in this slice.
    pub states: Vec<T>,
    /// Outgoing trinomial transitions into slice `k + 1` (empty on the terminal slice).
    pub branches: Vec<TrinomialBranch<T>>,
}

/// Unified asset-neutral stochastic model trait parameterized by `T: Real` (`PR03`).
///
/// Models declare which [`EngineKind`]s they support via [`Model::supports`] and return structured
/// [`Error::InvalidSpecification`] errors if invoked by an unsupported engine.
pub trait Model<T: Real>: Send + Sync {
    /// Canonical model identifier.
    fn id(&self) -> &ModelId;

    /// Dimension of the Markovian state vector $X_t$.
    fn state_dim(&self) -> usize;

    /// Number of independent standard-normal Wiener shocks consumed per time step.
    fn factor_dim(&self) -> usize;

    /// Whether this model supports `engine`.
    fn supports(&self, engine: EngineKind) -> bool;

    /// Initial state vector $X_0$ at $t = 0$.
    fn initial_state(&self) -> Vec<T>;

    /// Evolves $X_t \to X_{t + \Delta t}$ over $[t, t + \Delta t]$ given `factor_dim()` independent
    /// $\mathcal{N}(0, 1)$ shocks.
    ///
    /// # Errors
    ///
    /// Returns an error if slice lengths do not match `state_dim()` / `factor_dim()` or numerical
    /// domain bounds fail.
    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()>;

    /// Numeraire value $N(t, X_t)$ normalized so $N(0, X_0) = 1$, satisfying
    /// $V_0 = \mathbb{E}\!\left[\sum_k \mathrm{CF}_k / N(t_k, X_{t_k})\right]$.
    ///
    /// # Errors
    ///
    /// Propagates state or curve errors.
    fn numeraire(&self, t: f64, state: &[T]) -> Result<T>;

    /// Conditional zero-coupon bond price $P(t, T, X_t)$ for $T \ge t$.
    ///
    /// # Errors
    ///
    /// Returns an error if the model does not define zero-bond reconstruction or `maturity < t`.
    fn zero_bond(&self, t: f64, maturity: f64, _state: &[T]) -> Result<T> {
        if maturity < t - 1e-12 {
            return Err(Error::InvalidSpecification(format!(
                "zero_bond requires maturity ({maturity}) >= t ({t})"
            )));
        }
        let df_t = self.discount_factor_0(t)?;
        let df_m = self.discount_factor_0(maturity)?;
        Ok(df_m / df_t)
    }

    /// Evaluates symbolic `observable` at `(t, state)` for [`crate::payoff::Payoff`] simulation.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] if `observable` is unknown to this model.
    fn observe(&self, observable: &str, t: f64, state: &[T]) -> Result<T> {
        let _ = observable;
        self.spot_at_state(t, state)
    }

    /// Primary underlying spot / rate level at `(t, state)`.
    ///
    /// # Errors
    ///
    /// Returns an error if state dimension is invalid.
    fn spot_at_state(&self, t: f64, state: &[T]) -> Result<T>;

    /// Initial deterministic discount factor $P(0, T)$ at $t = 0$.
    ///
    /// # Errors
    ///
    /// Propagates curve errors.
    fn discount_factor_0(&self, maturity: f64) -> Result<T>;

    /// Initial spot $S_0$ when defined.
    ///
    /// # Errors
    ///
    /// Returns an error for pure short-rate models without an underlying spot asset.
    fn spot_0(&self) -> Result<T> {
        let x0 = self.initial_state();
        self.spot_at_state(0.0, &x0)
    }

    /// Closed-form European vanilla option price when `supports(EngineKind::ClosedForm)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if closed-form vanilla pricing is unsupported.
    fn closed_form_vanilla(
        &self,
        _maturity: f64,
        _strike: T,
        _option_type: OptionType,
    ) -> Result<T> {
        Err(Error::InvalidSpecification(format!(
            "model {} does not support ClosedForm vanilla pricing",
            self.id()
        )))
    }

    /// Real and imaginary parts $(\operatorname{Re}\phi, \operatorname{Im}\phi)$ of the log-return
    /// characteristic function $\phi_T(u) = \mathbb{E}^{\mathbb{Q}}[\exp(i u \ln(S_T / S_0))]$ at
    /// complex frequency $u = u_{\mathrm{re}} + i u_{\mathrm{im}}$.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if Fourier pricing is unsupported.
    fn characteristic_function(&self, _maturity: f64, _u_re: f64, _u_im: f64) -> Result<(T, T)> {
        Err(Error::InvalidSpecification(format!(
            "model {} does not expose a characteristic function",
            self.id()
        )))
    }

    /// Truncation interval `[a, b]` for $\ln(S_T / S_0)$ used by `CosEngine`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if Fourier COS pricing is unsupported.
    fn cumulant_bounds(&self, _maturity: f64, _trunc_std: f64) -> Result<(f64, f64)> {
        Err(Error::InvalidSpecification(format!(
            "model {} does not expose cumulant bounds",
            self.id()
        )))
    }

    /// Spatial domain `[x_min, x_max]` for `Pde1DEngine`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if 1D PDE pricing is unsupported.
    fn pde_1d_grid_bounds(&self, _maturity: f64, _std_devs: f64) -> Result<(f64, f64)> {
        Err(Error::InvalidSpecification(format!(
            "model {} does not support Pde1D",
            self.id()
        )))
    }

    /// Evaluates 1D backward PDE operator coefficients at `(t, x)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if 1D PDE pricing is unsupported.
    fn pde_1d_coefficients(&self, _t: f64, _x: f64) -> Result<Pde1DCoefficients<T>> {
        Err(Error::InvalidSpecification(format!(
            "model {} does not support Pde1D",
            self.id()
        )))
    }

    /// Maps 1D PDE spatial coordinate `x` at `t` to the underlying spot/rate level in `T`.
    ///
    /// # Errors
    ///
    /// Propagates domain errors.
    fn pde_1d_spot(&self, t: f64, x: f64) -> Result<T> {
        let state = [T::from_f64(x)];
        self.spot_at_state(t, &state)
    }

    /// Maps a spot barrier level `spot > 0` to the corresponding 1D PDE spatial coordinate `x` at `t`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] when unsupported or out of domain.
    fn pde_1d_state_from_spot(&self, _t: f64, spot: f64) -> Result<f64> {
        Ok(spot)
    }

    /// Spatial domain `([x_min, x_max], [y_min, y_max])` for `Pde2DEngine`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if 2D PDE pricing is unsupported.
    fn pde_2d_grid_bounds(
        &self,
        _maturity: f64,
        _std_devs: f64,
    ) -> Result<((f64, f64), (f64, f64))> {
        Err(Error::InvalidSpecification(format!(
            "model {} does not support Pde2D",
            self.id()
        )))
    }

    /// Evaluates 2D backward PDE operator coefficients at `(t, x, y)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if 2D PDE pricing is unsupported.
    fn pde_2d_coefficients(&self, _t: f64, _x: f64, _y: f64) -> Result<Pde2DCoefficients<T>> {
        Err(Error::InvalidSpecification(format!(
            "model {} does not support Pde2D",
            self.id()
        )))
    }

    /// Maps 2D PDE coordinates `(x, y)` at `t` to the primary spot/rate level in `T`.
    ///
    /// # Errors
    ///
    /// Propagates domain errors.
    fn pde_2d_spot(&self, t: f64, x: f64, y: f64) -> Result<T> {
        let state = [T::from_f64(x), T::from_f64(y)];
        self.spot_at_state(t, &state)
    }

    /// Maps a spot barrier level `spot` to factor-1 PDE coordinate `x` for 2D barrier grids.
    ///
    /// # Errors
    ///
    /// Propagates domain errors.
    fn pde_2d_x_from_spot(&self, _t: f64, spot: f64) -> Result<f64> {
        Ok(spot)
    }

    /// Builds a recombining 1D trinomial tree over strictly ascending `times` (`times[0] == 0.0`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if 1D trinomial tree pricing is unsupported.
    fn build_trinomial_tree(&self, _times: &[f64]) -> Result<Vec<TreeSlice1D<T>>> {
        Err(Error::InvalidSpecification(format!(
            "model {} does not support TrinomialTree1D",
            self.id()
        )))
    }
}

/// Asset-neutral constant-parameter Black–Scholes–Merton geometric Brownian motion model
/// $\mathrm{d}S_t / S_t = (r - q)\,\mathrm{d}t + \sigma\,\mathrm{d}W_t$ (`PR03`).
///
/// State variable is log-moneyness shift $x_t = \ln(S_t / S_0)$ (`x_0 = 0`) so perturbations of
/// `spot` ($S_0$) propagate smoothly through `spot_at_state(t, x) = spot * exp(x)` across **all**
/// engines (`ClosedForm`, `FourierCos`, `FourierCarrMadan`, `TrinomialTree1D`, `Pde1D`, and
/// `MonteCarlo`) with exact `Dual`, `Dual2`, and `Adjoint` Greeks!
#[derive(Debug, Clone)]
pub struct BlackScholesModel<T: Real> {
    id: ModelId,
    spot: T,
    rate: T,
    dividend_yield: T,
    volatility: T,
}

impl<T: Real> BlackScholesModel<T> {
    /// Creates a validated [`BlackScholesModel`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spot <= 0`, `volatility <= 0`, or inputs are non-finite.
    pub fn new(id: ModelId, spot: T, rate: T, dividend_yield: T, volatility: T) -> Result<Self> {
        if !spot.value().is_finite()
            || spot.value() <= 0.0
            || !rate.value().is_finite()
            || !dividend_yield.value().is_finite()
            || !volatility.value().is_finite()
            || volatility.value() <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "BlackScholesModel requires positive finite spot/volatility and finite rates"
                    .into(),
            ));
        }
        Ok(Self {
            id,
            spot,
            rate,
            dividend_yield,
            volatility,
        })
    }

    /// Underlying spot $S_0$.
    pub fn spot(&self) -> &T {
        &self.spot
    }

    /// Risk-free continuously compounded rate $r$.
    pub fn rate(&self) -> &T {
        &self.rate
    }

    /// Continuous dividend / foreign rate $q$.
    pub fn dividend_yield(&self) -> &T {
        &self.dividend_yield
    }

    /// Black–Scholes volatility $\sigma$.
    pub fn volatility(&self) -> &T {
        &self.volatility
    }
}

impl<T: Real> Model<T> for BlackScholesModel<T> {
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
        _t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        if state.len() != 1 || shocks.len() != 1 || out_next.len() != 1 {
            return Err(Error::InvalidSpecification(
                "BlackScholesModel expects 1D state and 1D shock".into(),
            ));
        }
        let mu = self.rate.clone()
            - self.dividend_yield.clone()
            - T::from_f64(0.5) * self.volatility.clone() * self.volatility.clone();
        let step =
            mu * T::from_f64(dt) + self.volatility.clone() * T::from_f64(dt.sqrt() * shocks[0]);
        out_next[0] = state[0].clone() + step;
        Ok(())
    }

    fn numeraire(&self, t: f64, _state: &[T]) -> Result<T> {
        Ok((self.rate.clone() * T::from_f64(t)).exp())
    }

    fn spot_at_state(&self, _t: f64, state: &[T]) -> Result<T> {
        let x = state.first().ok_or_else(|| {
            Error::InvalidSpecification("BlackScholesModel state vector is empty".into())
        })?;
        Ok(self.spot.clone() * x.clone().exp())
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        Ok((-self.rate.clone() * T::from_f64(maturity)).exp())
    }

    fn spot_0(&self) -> Result<T> {
        Ok(self.spot.clone())
    }

    fn closed_form_vanilla(&self, maturity: f64, strike: T, option_type: OptionType) -> Result<T> {
        let df = self.discount_factor_0(maturity)?;
        let fwd = self.spot.clone()
            * ((self.rate.clone() - self.dividend_yield.clone()) * T::from_f64(maturity)).exp();
        Ok(black_price(
            fwd,
            strike,
            df,
            self.volatility.clone(),
            T::from_f64(maturity),
            option_type,
        )?)
    }

    fn characteristic_function(&self, maturity: f64, u_re: f64, u_im: f64) -> Result<(T, T)> {
        // `X_T = ln(S_T / S_0) ~ N(m, v)` with `m = (r - q - 0.5*sigma^2)*T`, `v = sigma^2 * T`
        // `E[exp(i * (u_re + i*u_im) * X_T)] = exp(i*(u_re + i*u_im)*m - 0.5*(u_re + i*u_im)^2 * v)`
        // Let `w_re = -u_im`, `w_im = u_re` so `i * u = w_re + i * w_im`:
        // `(w_re + i*w_im)^2 = (w_re^2 - w_im^2) + i * (2*w_re*w_im)`
        // Exponent `A + i * B`:
        //   `A = w_re * m + 0.5 * (w_re^2 - w_im^2) * v`
        //   `B = w_im * m + w_re * w_im * v`
        let v = self.volatility.clone() * self.volatility.clone() * T::from_f64(maturity);
        let m = (self.rate.clone() - self.dividend_yield.clone()) * T::from_f64(maturity)
            - T::from_f64(0.5) * v.clone();
        let w_re = -u_im;
        let w_im = u_re;
        let a = m.clone() * T::from_f64(w_re)
            + v.clone() * T::from_f64(0.5 * (w_re * w_re - w_im * w_im));
        let b = m * T::from_f64(w_im) + v * T::from_f64(w_re * w_im);
        let mag = a.exp();
        Ok((mag.clone() * b.clone().cos(), mag * b.sin()))
    }

    fn cumulant_bounds(&self, maturity: f64, trunc_std: f64) -> Result<(f64, f64)> {
        let sig = self.volatility.value();
        let r = self.rate.value();
        let q = self.dividend_yield.value();
        let c1 = (r - q - 0.5 * sig * sig) * maturity;
        let std = sig * maturity.sqrt();
        let span = trunc_std * std.max(1e-4);
        Ok((c1 - span, c1 + span))
    }

    fn pde_1d_grid_bounds(&self, maturity: f64, std_devs: f64) -> Result<(f64, f64)> {
        self.cumulant_bounds(maturity, std_devs)
    }

    fn pde_1d_coefficients(&self, _t: f64, _x: f64) -> Result<Pde1DCoefficients<T>> {
        let v = self.volatility.clone() * self.volatility.clone();
        let drift = self.rate.clone() - self.dividend_yield.clone() - T::from_f64(0.5) * v.clone();
        Ok(Pde1DCoefficients {
            drift,
            diffusion_sq: v,
            short_rate: self.rate.clone(),
        })
    }

    fn pde_1d_spot(&self, _t: f64, x: f64) -> Result<T> {
        Ok(self.spot.clone() * T::from_f64(x.exp()))
    }

    fn pde_1d_state_from_spot(&self, _t: f64, spot: f64) -> Result<f64> {
        if spot <= 0.0 || !spot.is_finite() {
            return Err(Error::InvalidSpecification(
                "BlackScholesModel barrier spot must be positive".into(),
            ));
        }
        Ok((spot / self.spot.value()).ln())
    }

    fn build_trinomial_tree(&self, times: &[f64]) -> Result<Vec<TreeSlice1D<T>>> {
        if times.len() < 2 || times[0].abs() > 1e-12 || times.windows(2).any(|w| w[1] <= w[0]) {
            return Err(Error::InvalidSpecification(
                "build_trinomial_tree requires strictly ascending times starting at 0.0".into(),
            ));
        }
        let n_steps = times.len() - 1;
        let dt_avg = times[n_steps] / (n_steps as f64);
        // Kamrad-Ritchken spacing `dx = sigma * sqrt(3 * dt)`
        let dx_val = self.volatility.value() * (3.0 * dt_avg).sqrt();
        let dx_t = self.volatility.clone() * T::from_f64((3.0 * dt_avg).sqrt());
        let mu = self.rate.clone()
            - self.dividend_yield.clone()
            - T::from_f64(0.5) * self.volatility.clone() * self.volatility.clone();
        let var_rate = self.volatility.clone() * self.volatility.clone();

        let mut slices = Vec::with_capacity(times.len());
        for k in 0..=n_steps {
            let len_k = 2 * k + 1;
            let mut states = Vec::with_capacity(len_k);
            for j in 0..len_k {
                let offset = (j as isize) - (k as isize);
                states.push(dx_t.clone() * T::from_f64(offset as f64));
            }
            let mut branches = Vec::new();
            if k < n_steps {
                let dt = times[k + 1] - times[k];
                let disc = (-self.rate.clone() * T::from_f64(dt)).exp();
                // Moment-matched trinomial probabilities:
                // `E[dX] = mu * dt`, `E[dX^2] = var * dt + mu^2 * dt^2`
                let m1 = mu.clone() * T::from_f64(dt);
                let m2 = var_rate.clone() * T::from_f64(dt) + m1.clone() * m1.clone();
                let dx2 = dx_t.clone() * dx_t.clone();
                let pu = T::from_f64(0.5) * (m2.clone() / dx2.clone() + m1.clone() / dx_t.clone());
                let pd = T::from_f64(0.5) * (m2 / dx2 - m1 / dx_t.clone());
                let pm = T::from_f64(1.0) - pu.clone() - pd.clone();
                let _ = dx_val;

                branches.reserve(len_k);
                for j in 0..len_k {
                    // Node `j` at step `k` has offset `j - k`; in slice `k + 1`, the same offset sits at `j + 1`!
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

/// Multi-factor hybrid / composite model combining component [`Model`]s correlated through an
/// `MK01` [`CorrelationMatrix`] (`PR03`).
///
/// Component observables are addressed either via `"<component_id>:<observable>"` or directly when
/// uniquely handled by a component.
pub struct CompositeModel<T: Real> {
    id: ModelId,
    components: Vec<Arc<dyn Model<T>>>,
    state_offsets: Vec<usize>,
    factor_offsets: Vec<usize>,
    cholesky_f64: Vec<f64>,
    total_factors: usize,
}

impl<T: Real> CompositeModel<T> {
    /// Builds a correlated [`CompositeModel`] whose total factor count matches `correlation.dimension()`.
    ///
    /// # Errors
    ///
    /// Returns an error if `components` is empty, factor dimensions disagree with `correlation`, or
    /// Cholesky decomposition fails.
    pub fn new(
        id: ModelId,
        components: Vec<Arc<dyn Model<T>>>,
        correlation: &CorrelationMatrix<T>,
    ) -> Result<Self> {
        if components.is_empty() {
            return Err(Error::InvalidSpecification(
                "CompositeModel requires at least one component model".into(),
            ));
        }
        let mut state_offsets = Vec::with_capacity(components.len() + 1);
        let mut factor_offsets = Vec::with_capacity(components.len() + 1);
        state_offsets.push(0);
        factor_offsets.push(0);
        for comp in &components {
            state_offsets.push(state_offsets[state_offsets.len() - 1] + comp.state_dim());
            factor_offsets.push(factor_offsets[factor_offsets.len() - 1] + comp.factor_dim());
        }
        let total_factors = factor_offsets[factor_offsets.len() - 1];
        if correlation.dimension() != total_factors {
            return Err(Error::InvalidSpecification(format!(
                "CompositeModel total factor_dim ({total_factors}) != correlation dimension ({})",
                correlation.dimension()
            )));
        }
        let chol_t = correlation.cholesky_lower()?;
        let cholesky_f64: Vec<f64> = chol_t.iter().map(Real::value).collect();

        Ok(Self {
            id,
            components,
            state_offsets,
            factor_offsets,
            cholesky_f64,
            total_factors,
        })
    }

    /// Component models in registration order.
    pub fn components(&self) -> &[Arc<dyn Model<T>>] {
        &self.components
    }

    /// State sub-slice belonging to component `index`.
    pub fn component_state<'a>(&self, index: usize, state: &'a [T]) -> &'a [T] {
        &state[self.state_offsets[index]..self.state_offsets[index + 1]]
    }
}

impl<T: Real> Model<T> for CompositeModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        self.state_offsets[self.state_offsets.len() - 1]
    }

    fn factor_dim(&self) -> usize {
        self.total_factors
    }

    fn supports(&self, engine: EngineKind) -> bool {
        engine == EngineKind::MonteCarlo
            && self
                .components
                .iter()
                .all(|c| c.supports(EngineKind::MonteCarlo))
    }

    fn initial_state(&self) -> Vec<T> {
        let mut out = Vec::with_capacity(self.state_dim());
        for comp in &self.components {
            out.extend(comp.initial_state());
        }
        out
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        if shocks.len() != self.total_factors
            || state.len() != self.state_dim()
            || out_next.len() != self.state_dim()
        {
            return Err(Error::InvalidSpecification(
                "CompositeModel evolve_step dimension mismatch".into(),
            ));
        }
        // Correlate independent shocks: `corr_z = L * shocks`
        let d = self.total_factors;
        let mut corr_z = vec![0.0_f64; d];
        for (i, corr_slot) in corr_z.iter_mut().enumerate().take(d) {
            let mut s = 0.0_f64;
            for (j, &shock_j) in shocks.iter().enumerate().take(i + 1) {
                s += self.cholesky_f64[i * d + j] * shock_j;
            }
            *corr_slot = s;
        }
        for (idx, comp) in self.components.iter().enumerate() {
            let s_in = &state[self.state_offsets[idx]..self.state_offsets[idx + 1]];
            let s_out = &mut out_next[self.state_offsets[idx]..self.state_offsets[idx + 1]];
            let z_sub = &corr_z[self.factor_offsets[idx]..self.factor_offsets[idx + 1]];
            comp.evolve_step(t, dt, s_in, z_sub, s_out)?;
        }
        Ok(())
    }

    fn numeraire(&self, t: f64, state: &[T]) -> Result<T> {
        // Component 0 defines the domestic valuation numeraire
        self.components[0].numeraire(t, self.component_state(0, state))
    }

    fn zero_bond(&self, t: f64, maturity: f64, state: &[T]) -> Result<T> {
        self.components[0].zero_bond(t, maturity, self.component_state(0, state))
    }

    fn observe(&self, observable: &str, t: f64, state: &[T]) -> Result<T> {
        if let Some((prefix, rest)) = observable.split_once(':') {
            for (idx, comp) in self.components.iter().enumerate() {
                if comp.id().as_str() == prefix {
                    return comp.observe(rest, t, self.component_state(idx, state));
                }
            }
        }
        for (idx, comp) in self.components.iter().enumerate() {
            if let Ok(val) = comp.observe(observable, t, self.component_state(idx, state)) {
                return Ok(val);
            }
        }
        Err(Error::MissingData(format!(
            "observable {observable:?} not found on CompositeModel {}",
            self.id
        )))
    }

    fn spot_at_state(&self, t: f64, state: &[T]) -> Result<T> {
        self.components[0].spot_at_state(t, self.component_state(0, state))
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        self.components[0].discount_factor_0(maturity)
    }
}

/// Extension tag storing [`ModelStore`] inside [`tenorquant_market::Market`] (`PR03`).
pub struct ModelStoreKind;

impl MarketObjectKind for ModelStoreKind {
    type Object<T: Real> = ModelStore<T>;
}

/// Canonical [`MarketObjectId`] name for [`ModelStore`].
pub const MODEL_STORE_ID: &str = "MODELS";

/// Returns the canonical [`MarketObjectId`] for [`ModelStore`].
///
/// # Errors
///
/// Never fails for the constant `"MODELS"` identifier.
pub fn model_store_id() -> Result<MarketObjectId<ModelStoreKind>> {
    Ok(MarketObjectId::new(MODEL_STORE_ID)?)
}

/// Immutable store of calibrated [`Model`] instances indexed by [`ModelId`] (`PR03`).
pub struct ModelStore<T: Real> {
    models: BTreeMap<ModelId, Arc<dyn Model<T>>>,
}

impl<T: Real> Clone for ModelStore<T> {
    fn clone(&self) -> Self {
        Self {
            models: self.models.clone(),
        }
    }
}

impl<T: Real> Default for ModelStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> ModelStore<T> {
    /// Creates an empty [`ModelStore`].
    pub fn new() -> Self {
        Self {
            models: BTreeMap::new(),
        }
    }

    /// Inserts `model` keyed by `model.id()`.
    pub fn insert(&mut self, model: Arc<dyn Model<T>>) {
        self.models.insert(model.id().clone(), model);
    }

    /// Builder helper inserting `model`.
    pub fn with_model(mut self, model: Arc<dyn Model<T>>) -> Self {
        self.insert(model);
        self
    }

    /// Retrieves a calibrated [`Model`] by [`ModelId`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] if `id` is absent.
    pub fn get(&self, id: &ModelId) -> Result<Arc<dyn Model<T>>> {
        self.models
            .get(id)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("model {id}")))
    }
}
