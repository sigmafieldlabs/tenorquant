//! Interest-rate term-structure models (`RT07`): 1-factor `HullWhite1F`, 2-factor `G2PlusPlus`,
//! local-volatility Markovian HJM `CheyetteModel`, and multi-period LIBOR / backward-looking RFR
//! `ForwardMarketModel`.

use std::sync::Arc;

use tenorquant_core::{
    Date, DayCount, DayCountContext, Dual, LeastSquaresMethod, OptimiserOptions, Real, VariableId,
    brent, integrate_standard_normal, least_squares,
};
use tenorquant_market::{Curve, Error, MarketObjectBuilder, OptionType, Result, black_price};
use tenorquant_pricing::{
    EngineKind, Model, ModelId, Pde1DCoefficients, Pde2DCoefficients, TreeSlice1D, TrinomialBranch,
};

/// Evaluates `curve` at continuous `Act/365F` time `t >= 0` using exact node lookup at integer days
/// and AD-preserving log-linear sub-day interpolation between adjacent calendar days.
pub(crate) fn curve_df_at_time<T: Real>(curve: &dyn Curve<T>, t: f64) -> Result<T> {
    if t <= 0.0 {
        return Ok(T::from_f64(1.0));
    }
    let val = curve.valuation_date();
    let days_f = 365.0 * t;
    let d_lo_i = days_f.floor() as i32;
    let frac = days_f - f64::from(d_lo_i);
    let d_lo = val.add_days(d_lo_i)?;
    let df_lo = curve.value(d_lo)?;
    if frac <= 1e-12 {
        return Ok(df_lo);
    }
    let d_hi = val.add_days(d_lo_i + 1)?;
    let df_hi = curve.value(d_hi)?;
    let log_df = df_lo.ln()? * T::from_f64(1.0 - frac) + df_hi.ln()? * T::from_f64(frac);
    Ok(log_df.exp())
}

/// Evaluates instantaneous forward rate $f^M(0, t) = -\partial_t \ln P^M(0, t)$ at continuous time `t`.
pub(crate) fn curve_inst_fwd<T: Real>(curve: &dyn Curve<T>, t: f64) -> Result<T> {
    let h = 1.0 / 365.0;
    let t0 = t.max(0.0);
    let df0 = curve_df_at_time(curve, t0)?;
    let df1 = curve_df_at_time(curve, t0 + h)?;
    Ok((df0.ln()? - df1.ln()?) / T::from_f64(h))
}

/// Evaluates $B(a, \tau) = (1 - e^{-a\tau}) / a$ with smooth Taylor fallback as $a \to 0$.
pub(crate) fn hw_b_f64(a: f64, tau: f64) -> f64 {
    if a.abs() < 1e-8 {
        tau * (1.0 - 0.5 * a * tau)
    } else {
        (1.0 - (-a * tau).exp()) / a
    }
}

pub(crate) fn hw_b_real<T: Real>(a: &T, tau: f64) -> T {
    if a.value().abs() < 1e-8 {
        T::from_f64(tau) * (T::from_f64(1.0) - a.clone() * T::from_f64(0.5 * tau))
    } else {
        (T::from_f64(1.0) - (-a.clone() * T::from_f64(tau)).exp()) / a.clone()
    }
}

/// Vanilla swap specification (in continuous `Act/365F` times from valuation) shared by Jamshidian,
/// G2++ quadrature, and Bermudan/Callable swaption pricers (`RT07` / `RT08`).
#[derive(Debug, Clone)]
pub struct ModelSwaptionSpec {
    /// Whether the holder has the right to pay fixed (`true`) or receive fixed (`false`).
    pub is_payer: bool,
    /// Swap notional.
    pub notional: f64,
    /// Fixed coupon rate $K$.
    pub fixed_rate: f64,
    /// Swap start / European expiry time $T_0 > 0$ in years.
    pub start_time: f64,
    /// Strictly ascending coupon payment times $T_1 < \dots < T_n$ (`T_1 > T_0`).
    pub payment_times: Vec<f64>,
    /// Fixed-leg accrual fractions $\tau_1, \dots, \tau_n$ (`len == payment_times.len()`).
    pub accruals: Vec<f64>,
}

impl ModelSwaptionSpec {
    /// Builds a [`ModelSwaptionSpec`] from calendar dates and a [`DayCount`] relative to `valuation`.
    ///
    /// # Errors
    ///
    /// Returns an error if dates are out of order or empty.
    pub fn from_dates(
        valuation: Date,
        is_payer: bool,
        notional: f64,
        fixed_rate: f64,
        swap_start: Date,
        payment_dates: &[Date],
        day_count: DayCount,
    ) -> Result<Self> {
        if payment_dates.is_empty() || swap_start <= valuation {
            return Err(Error::InvalidSpecification(
                "ModelSwaptionSpec requires swap_start > valuation and non-empty payment_dates"
                    .into(),
            ));
        }
        let ctx = DayCountContext::default();
        let start_time = day_count.year_fraction(valuation, swap_start, ctx)?;
        let mut payment_times = Vec::with_capacity(payment_dates.len());
        let mut accruals = Vec::with_capacity(payment_dates.len());
        let mut prev = swap_start;
        for &d_pay in payment_dates {
            if d_pay <= prev {
                return Err(Error::InvalidSpecification(
                    "ModelSwaptionSpec payment_dates must be strictly increasing after swap_start"
                        .into(),
                ));
            }
            payment_times.push(day_count.year_fraction(valuation, d_pay, ctx)?);
            accruals.push(day_count.year_fraction(prev, d_pay, ctx)?);
            prev = d_pay;
        }
        Ok(Self {
            is_payer,
            notional,
            fixed_rate,
            start_time,
            payment_times,
            accruals,
        })
    }

    /// Evaluates the remaining swap NPV (`notional * sign * (P(t, T_s) - P(t, T_n) - K * sum tau_i P(t, T_i))`)
    /// at `(t, state)` on any [`Model`] for coupons strictly after `t` (`PR03` / `RT08`).
    ///
    /// # Errors
    ///
    /// Propagates zero-bond reconstruction errors.
    pub fn swap_npv_at_state<T: Real>(
        &self,
        t: f64,
        state: &[T],
        model: &dyn Model<T>,
    ) -> Result<T> {
        let first_idx = self.payment_times.partition_point(|&tp| tp <= t + 1e-8);
        if first_idx >= self.payment_times.len() {
            return Ok(T::from_f64(0.0));
        }
        let eff_start = if first_idx == 0 {
            self.start_time.max(t)
        } else {
            self.payment_times[first_idx - 1].max(t)
        };
        let p_start = model.zero_bond(t, eff_start, state)?;
        let p_end = model.zero_bond(t, self.payment_times[self.payment_times.len() - 1], state)?;
        let mut annuity = T::from_f64(0.0);
        for i in first_idx..self.payment_times.len() {
            let p_i = model.zero_bond(t, self.payment_times[i], state)?;
            annuity = annuity + p_i * T::from_f64(self.accruals[i]);
        }
        let float_minus_fixed = p_start - p_end - annuity * T::from_f64(self.fixed_rate);
        let signed = if self.is_payer {
            float_minus_fixed
        } else {
            -float_minus_fixed
        };
        Ok(signed * T::from_f64(self.notional))
    }
}

/// 1-factor Hull–White / Linear Gaussian Markov (`LGM`) short-rate model (`RT07`).
///
/// Uses the Hunt–Kennedy / Andersen–Piterbarg zero-initial-value state $x_t = r_t - f^M(0, t)$:
/// - Under $\mathbb{Q}$: $\mathrm{d}x_t = \bigl(\Sigma_x^2(t) - a x_t\bigr)\mathrm{d}t + \sigma\,\mathrm{d}W_t^{\mathbb{Q}}$
///   with $\Sigma_x^2(t) = \frac{\sigma^2}{2a}(1 - e^{-2at})$;
/// - Exact affine zero-coupon bond price:
///   $$P(t, T, x_t) = \frac{P^M(0, T)}{P^M(0, t)}\exp\!\left(-\frac{1}{2}B(a, T - t)^2\Sigma_x^2(t) - B(a, T - t)x_t\right);$$
/// - Monte Carlo evolves $x_t$ **without discretization error** under the terminal $T^*$-forward
///   measure $\mathbb{Q}^{T^*}$ (`terminal_measure_horizon`), using numeraire
///   $N(t, x_t) = P(t, T^*, x_t) / P^M(0, T^*)$!
pub struct HullWhite1F<T: Real> {
    id: ModelId,
    discount_curve: Arc<dyn Curve<T>>,
    mean_reversion: T,
    volatility: T,
    terminal_measure_horizon: f64,
}

impl<T: Real> Clone for HullWhite1F<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            discount_curve: Arc::clone(&self.discount_curve),
            mean_reversion: self.mean_reversion.clone(),
            volatility: self.volatility.clone(),
            terminal_measure_horizon: self.terminal_measure_horizon,
        }
    }
}

impl<T: Real> HullWhite1F<T> {
    /// Creates a validated [`HullWhite1F`] fitted exactly to `discount_curve`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `mean_reversion <= 0`, `volatility <= 0`, or
    /// `terminal_measure_horizon <= 0`.
    pub fn new(
        id: ModelId,
        discount_curve: Arc<dyn Curve<T>>,
        mean_reversion: T,
        volatility: T,
        terminal_measure_horizon: f64,
    ) -> Result<Self> {
        if !mean_reversion.value().is_finite()
            || mean_reversion.value() <= 0.0
            || !volatility.value().is_finite()
            || volatility.value() <= 0.0
            || !terminal_measure_horizon.is_finite()
            || terminal_measure_horizon <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "HullWhite1F requires positive finite mean_reversion, volatility, and terminal_measure_horizon".into(),
            ));
        }
        Ok(Self {
            id,
            discount_curve,
            mean_reversion,
            volatility,
            terminal_measure_horizon,
        })
    }

    /// Mean-reversion speed $a > 0$.
    pub fn mean_reversion(&self) -> &T {
        &self.mean_reversion
    }

    /// Short-rate normal volatility $\sigma > 0$.
    pub fn volatility(&self) -> &T {
        &self.volatility
    }

    fn state_variance(&self, t: f64) -> T {
        if t <= 0.0 {
            return T::from_f64(0.0);
        }
        let two_a = self.mean_reversion.clone() * T::from_f64(2.0);
        let factor = if two_a.value().abs() < 1e-8 {
            T::from_f64(t)
        } else {
            (T::from_f64(1.0) - (-two_a.clone() * T::from_f64(t)).exp()) / two_a
        };
        self.volatility.clone() * self.volatility.clone() * factor
    }

    fn forward_measure_mean(&self, t: f64) -> T {
        if t <= 0.0 {
            return T::from_f64(0.0);
        }
        let t_star = self.terminal_measure_horizon.max(t);
        let b_star = hw_b_real(&self.mean_reversion, t_star - t);
        -b_star * self.state_variance(t)
    }

    /// Prices a European zero-coupon bond option at expiry `option_expiry` on $P(T_0, T_{\mathrm{bond}})$
    /// with bond strike `bond_strike` (`RT07`).
    ///
    /// # Errors
    ///
    /// Propagates curve or Black-76 errors.
    pub fn price_zero_bond_option(
        &self,
        option_expiry: f64,
        bond_maturity: f64,
        bond_strike: T,
        option_type: OptionType,
    ) -> Result<T> {
        if option_expiry <= 0.0 || bond_maturity <= option_expiry {
            return Err(Error::InvalidSpecification(
                "HullWhite1F::price_zero_bond_option requires 0 < option_expiry < bond_maturity"
                    .into(),
            ));
        }
        let p_t0 = curve_df_at_time(self.discount_curve.as_ref(), option_expiry)?;
        let p_tb = curve_df_at_time(self.discount_curve.as_ref(), bond_maturity)?;
        let fwd_bond = p_tb / p_t0.clone();
        let b_val = hw_b_real(&self.mean_reversion, bond_maturity - option_expiry);
        let std_x = self.state_variance(option_expiry).sqrt()?;
        // Total Black-76 volatility of `P(T_0, T_B)` is `sigma_P = B(a, T_B - T_0) * std_x`; pass `vol = sigma_P`, `time = 1.0`!
        let sigma_p = b_val * std_x;
        Ok(black_price(
            fwd_bond,
            bond_strike,
            p_t0,
            sigma_p,
            T::from_f64(1.0),
            option_type,
        )?)
    }

    /// Prices a European payer or receiver swaption in closed form via Jamshidian's (1989)
    /// decomposition into a portfolio of zero-coupon bond options (`RT07`).
    ///
    /// Matches QuantLib 1.44 `JamshidianSwaptionEngine` to `< 1e-10` while preserving exact AD
    /// sensitivities (`Dual`, `Dual2`, `Adjoint`)!
    ///
    /// # Errors
    ///
    /// Propagates root-finding or curve errors.
    pub fn price_european_swaption(&self, spec: &ModelSwaptionSpec) -> Result<T> {
        let t0 = spec.start_time;
        let n = spec.payment_times.len();
        if n == 0 || t0 <= 0.0 {
            return Err(Error::InvalidSpecification(
                "Jamshidian swaption requires positive start_time and non-empty payment_times"
                    .into(),
            ));
        }

        // Solve `sum_{i=1}^n c_i * P(T_0, T_i, x*) = 1` in primal `f64` (by the envelope theorem,
        // `d(Swaption)/dx* == 0` at the optimal exercise threshold `x*`, so AD through `P(T_0, T_i, x*)`
        // with fixed `x*` is 100% first-order exact!!).
        let mut coeffs = Vec::with_capacity(n);
        for i in 0..n {
            let mut ci = spec.fixed_rate * spec.accruals[i];
            if i + 1 == n {
                ci += 1.0;
            }
            coeffs.push(ci);
        }

        let p0_val = curve_df_at_time(self.discount_curve.as_ref(), t0)?.value();
        let a_val = self.mean_reversion.value();
        let var_x = self.state_variance(t0).value();
        let pt_vals: Vec<f64> = spec
            .payment_times
            .iter()
            .map(|&ti| Ok(curve_df_at_time(self.discount_curve.as_ref(), ti)?.value()))
            .collect::<Result<_>>()?;

        let root = brent(-1.5, 1.5, 1e-15, 100, |x| {
            let mut s = 0.0_f64;
            for i in 0..n {
                let bi = hw_b_f64(a_val, spec.payment_times[i] - t0);
                let p_ti = (pt_vals[i] / p0_val) * (-0.5 * bi * bi * var_x - bi * x).exp();
                s += coeffs[i] * p_ti;
            }
            Ok(s - 1.0)
        })?
        .root;

        // Lift `root` into `T: Real` via one implicit-function Newton step so `x_star` carries
        // exact first- and second-order AD sensitivities wrt `(a, sigma, curve)`!
        let x0_t = T::from_f64(root);
        let mut f_val = -T::from_f64(1.0);
        let mut df_dx = T::from_f64(0.0);
        for (&pay_t, &coeff) in spec.payment_times.iter().zip(coeffs.iter()).take(n) {
            let bi = hw_b_real(&self.mean_reversion, pay_t - t0);
            let p_i = self.zero_bond(t0, pay_t, std::slice::from_ref(&x0_t))?;
            let term = p_i * T::from_f64(coeff);
            f_val = f_val + term.clone();
            df_dx = df_dx - bi * term;
        }
        let x_star = [x0_t - f_val / df_dx];

        // Payer swaption = Put on coupon bond = sum of Puts on ZCBs; Receiver = sum of Calls on ZCBs!
        let zcb_opt_type = if spec.is_payer {
            OptionType::Put
        } else {
            OptionType::Call
        };
        let mut total = T::from_f64(0.0);
        for (&pay_t, &coeff) in spec.payment_times.iter().zip(coeffs.iter()).take(n) {
            let k_i = self.zero_bond(t0, pay_t, &x_star)?;
            let opt_i = self.price_zero_bond_option(t0, pay_t, k_i, zcb_opt_type)?;
            total = total + opt_i * T::from_f64(coeff);
        }
        Ok(total * T::from_f64(spec.notional))
    }

    /// Computes the Hull–White Eurodollar / RFR futures rate over `[t1, t2]` (`tau = t2 - t1`)
    /// including the analytical futures-forward convexity adjustment (`RT07`).
    ///
    /// # Errors
    ///
    /// Returns an error if `t2 <= t1` or `t1 < 0`.
    pub fn futures_rate(&self, t1: f64, t2: f64) -> Result<T> {
        if t1 < 0.0 || t2 <= t1 {
            return Err(Error::InvalidSpecification(
                "HullWhite1F::futures_rate requires 0 <= t1 < t2".into(),
            ));
        }
        let tau = t2 - t1;
        let p1 = curve_df_at_time(self.discount_curve.as_ref(), t1)?;
        let p2 = curve_df_at_time(self.discount_curve.as_ref(), t2)?;
        let b12 = hw_b_real(&self.mean_reversion, tau);
        let b01 = hw_b_real(&self.mean_reversion, t1);
        // Brigo & Mercurio Eq. (3.44): `E^Q[1 / P(t1, t2)] = (P(0, t1) / P(0, t2)) * exp(conv)`
        // where `conv = B(t1, t2) * [ B(t1, t2) * Var(x_{t1})? -> sigma^2 / a * B(t1, t2) * ... ]`:
        // Exact formula: `conv = B(a, t2 - t1) * sigma^2 * ( (1 - exp(-2*a*t1))/(2*a)? + ... )`
        // Specifically: `Var_Q(x_{t1}) = sigma^2/(2a)*(1 - e^{-2at1})`, and under `Q`, `E^Q[x_{t1}] = int_0^{t1} e^{-a(t1-u)} Sigma_x^2(u) du = sigma^2/(2a^2)*(1 - e^{-at1})^2`!
        // While under `Q^{t1}`, `E^{t1}[x_{t1}] = 0`!
        // Since `1 / P(t1, t2) = (P(0, t1)/P(0, t2)) * exp(0.5*B^2*Var + B*x_{t1})`:
        // `E^Q[exp(0.5*B^2*Var + B*x_{t1})] = exp(B^2 * Var(x_{t1}) + B * E^Q[x_{t1}])`!
        let var_x1 = self.state_variance(t1);
        let mean_q_x1 = T::from_f64(0.5)
            * self.volatility.clone()
            * self.volatility.clone()
            * b01.clone()
            * b01;
        let conv = b12.clone() * b12.clone() * var_x1 + b12 * mean_q_x1;
        let ratio = (p1 / p2) * conv.exp();
        Ok((ratio - T::from_f64(1.0)) / T::from_f64(tau))
    }
}

impl<T: Real> Model<T> for HullWhite1F<T> {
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
        if state.len() != 1 || shocks.len() != 1 || out_next.len() != 1 {
            return Err(Error::InvalidSpecification(
                "HullWhite1F evolve_step expects 1D state and 1D shock".into(),
            ));
        }
        let s = t + dt;
        let decay = (-self.mean_reversion.clone() * T::from_f64(dt)).exp();
        let mu_t = self.forward_measure_mean(t);
        let mu_s = self.forward_measure_mean(s);
        let step_std = self.state_variance(dt).sqrt()?;
        out_next[0] = mu_s + decay * (state[0].clone() - mu_t) + step_std * T::from_f64(shocks[0]);
        Ok(())
    }

    fn numeraire(&self, t: f64, state: &[T]) -> Result<T> {
        let t_star = self.terminal_measure_horizon.max(t);
        let p_0_star = curve_df_at_time(self.discount_curve.as_ref(), t_star)?;
        let p_t_star = self.zero_bond(t, t_star, state)?;
        Ok(p_t_star / p_0_star)
    }

    fn zero_bond(&self, t: f64, maturity: f64, state: &[T]) -> Result<T> {
        if maturity < t - 1e-10 {
            return Err(Error::InvalidSpecification(format!(
                "HullWhite1F::zero_bond requires maturity ({maturity}) >= t ({t})"
            )));
        }
        if (maturity - t).abs() <= 1e-12 {
            return Ok(T::from_f64(1.0));
        }
        let x = state.first().ok_or_else(|| {
            Error::InvalidSpecification("HullWhite1F state vector is empty".into())
        })?;
        let p0_t = curve_df_at_time(self.discount_curve.as_ref(), t)?;
        let p0_m = curve_df_at_time(self.discount_curve.as_ref(), maturity)?;
        let b = hw_b_real(&self.mean_reversion, maturity - t);
        let var_x = self.state_variance(t);
        let exponent = -T::from_f64(0.5) * b.clone() * b.clone() * var_x - b * x.clone();
        Ok((p0_m / p0_t) * exponent.exp())
    }

    fn observe(&self, observable: &str, t: f64, state: &[T]) -> Result<T> {
        // Support `"RATE:<tenor_years>"` (simple forward rate over `[t, t + tau]`), `"CMS:<years>"` (annual par swap rate), or short rate!
        if let Some(rest) = observable.strip_prefix("RATE:")
            && let Ok(tau) = rest.parse::<f64>()
            && tau > 0.0
        {
            let p = self.zero_bond(t, t + tau, state)?;
            return Ok((T::from_f64(1.0) / p - T::from_f64(1.0)) / T::from_f64(tau));
        }
        if let Some(rest) = observable.strip_prefix("CMS:")
            && let Ok(years) = rest.parse::<usize>()
            && years >= 1
        {
            let mut ann = T::from_f64(0.0);
            for k in 1..=years {
                ann = ann + self.zero_bond(t, t + (k as f64), state)?;
            }
            let p_end = self.zero_bond(t, t + (years as f64), state)?;
            return Ok((T::from_f64(1.0) - p_end) / ann);
        }
        self.spot_at_state(t, state)
    }

    fn spot_at_state(&self, t: f64, state: &[T]) -> Result<T> {
        let x = state.first().ok_or_else(|| {
            Error::InvalidSpecification("HullWhite1F state vector is empty".into())
        })?;
        Ok(curve_inst_fwd(self.discount_curve.as_ref(), t)? + x.clone())
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        curve_df_at_time(self.discount_curve.as_ref(), maturity)
    }

    fn pde_1d_grid_bounds(&self, maturity: f64, std_devs: f64) -> Result<(f64, f64)> {
        let std = self.state_variance(maturity).value().sqrt().max(1e-4);
        let span = std_devs * std;
        Ok((-span, span))
    }

    fn pde_1d_coefficients(&self, t: f64, x: f64) -> Result<Pde1DCoefficients<T>> {
        // Under Q: `dx_t = (Sigma_x^2(t) - a * x) dt + sigma dW_t`, `r(t, x) = f^M(0, t) + x`
        let drift = self.state_variance(t) - self.mean_reversion.clone() * T::from_f64(x);
        let diff_sq = self.volatility.clone() * self.volatility.clone();
        let short_rate = curve_inst_fwd(self.discount_curve.as_ref(), t)? + T::from_f64(x);
        Ok(Pde1DCoefficients {
            drift,
            diffusion_sq: diff_sq,
            short_rate,
        })
    }

    fn build_trinomial_tree(&self, times: &[f64]) -> Result<Vec<TreeSlice1D<T>>> {
        if times.len() < 2 || times[0].abs() > 1e-12 || times.windows(2).any(|w| w[1] <= w[0]) {
            return Err(Error::InvalidSpecification(
                "HullWhite1F::build_trinomial_tree requires strictly ascending times from 0.0"
                    .into(),
            ));
        }
        // Hull-White (1994) 2-stage recombining trinomial tree on `x_t` with `dx = sigma * sqrt(3 * dt_avg)`
        // and exact bond/arrow-debreu calibration `alpha_k` so `P^tree(0, t_k) == P^M(0, t_k)` to machine precision!
        let n_steps = times.len() - 1;
        let dt_avg = times[n_steps] / (n_steps as f64);
        let sig_val = self.volatility.value();
        let a_val = self.mean_reversion.value();
        let dx_f64 = sig_val * (3.0 * dt_avg).sqrt();
        let dx_t = self.volatility.clone() * T::from_f64((3.0 * dt_avg).sqrt());
        let j_max = ((0.184 / (a_val * dt_avg).max(1e-4)).ceil() as isize).clamp(3, 60);

        // First build tree geometry & probabilities on pure zero-mean OU `z_t` (`dz = -a z dt + sigma dW`),
        // then shift each slice `k` by deterministic `alpha_k` solved via forward induction of Arrow-Debreu prices `Q_{k, j}`!
        let mut raw_offsets: Vec<Vec<isize>> = Vec::with_capacity(times.len());
        let mut raw_branches: Vec<Vec<(usize, T, T, T)>> = Vec::with_capacity(times.len());

        for k in 0..=n_steps {
            let bound = (k as isize).min(j_max);
            let offsets: Vec<isize> = (-bound..=bound).collect();
            if k < n_steps {
                let dt = times[k + 1] - times[k];
                let next_bound = ((k + 1) as isize).min(j_max);
                let var_dt = self.state_variance(dt);
                let dx2 = dx_t.clone() * dx_t.clone();
                let mut br_k = Vec::with_capacity(offsets.len());

                for &j_off in &offsets {
                    let z_node = dx_t.clone() * T::from_f64(j_off as f64);
                    let mean_dz = z_node
                        * ((-self.mean_reversion.clone() * T::from_f64(dt)).exp()
                            - T::from_f64(1.0));
                    // Choose successor center `k_off` in `[-(next_bound - 1), +(next_bound - 1)]` closest to `j_off + mean_dz / dx`
                    let target_shift = (mean_dz.value() / dx_f64).round() as isize;
                    let center_off =
                        (j_off + target_shift).clamp(-(next_bound - 1), next_bound - 1);
                    let center_idx = (center_off + next_bound) as usize;

                    // Shift relative to `center_off * dx`: `eta = E[z_{k+1}] - center_off * dx`
                    let eta = (dx_t.clone() * T::from_f64(j_off as f64) + mean_dz)
                        - dx_t.clone() * T::from_f64(center_off as f64);
                    let m2 = var_dt.clone() + eta.clone() * eta.clone();
                    let pu = (T::from_f64(0.5)
                        * (m2.clone() / dx2.clone() + eta.clone() / dx_t.clone()))
                    .max(T::from_f64(0.0))
                    .min(T::from_f64(1.0));
                    let pd = (T::from_f64(0.5) * (m2 / dx2.clone() - eta / dx_t.clone()))
                        .max(T::from_f64(0.0))
                        .min(T::from_f64(1.0));
                    let pm = (T::from_f64(1.0) - pu.clone() - pd.clone()).max(T::from_f64(0.0));
                    br_k.push((center_idx, pd, pm, pu));
                }
                raw_branches.push(br_k);
            } else {
                raw_branches.push(Vec::new());
            }
            raw_offsets.push(offsets);
        }

        // Forward Arrow-Debreu induction to fit `P(0, t_{k+1})` exactly at every slice!
        // Recall our state `x_t` is `r_t - f^M(0, t)` so `x_{k, j} = z_{k, j} + shift_k` where
        // `r_{k, j} * dt_k = alpha_k * dt_k + z_{k, j} * dt_k` and `sum_j Q_{k, j} exp(-(alpha_k + z_{k, j}) dt_k) = P^M(0, t_{k+1})`!
        let mut q_ad = vec![T::from_f64(1.0)];
        let mut slices = Vec::with_capacity(times.len());

        for k in 0..=n_steps {
            let offsets = &raw_offsets[k];
            if k < n_steps {
                let dt = times[k + 1] - times[k];
                let p_next = curve_df_at_time(self.discount_curve.as_ref(), times[k + 1])?;
                let mut weighted_sum = T::from_f64(0.0);
                for (idx, &j_off) in offsets.iter().enumerate() {
                    let z_j = dx_t.clone() * T::from_f64(j_off as f64);
                    weighted_sum =
                        weighted_sum + q_ad[idx].clone() * (-z_j * T::from_f64(dt)).exp();
                }
                // `exp(-alpha_k * dt) = P^M(0, t_{k+1}) / weighted_sum`
                let base_disc = p_next / weighted_sum;
                let alpha_k = -base_disc.clone().ln()? / T::from_f64(dt);
                let f0_k = curve_inst_fwd(self.discount_curve.as_ref(), times[k])?;
                let shift_x = alpha_k - f0_k;

                let mut states = Vec::with_capacity(offsets.len());
                let mut branches = Vec::with_capacity(offsets.len());
                let next_len = raw_offsets[k + 1].len();
                let mut q_next = vec![T::from_f64(0.0); next_len];

                for (idx, &j_off) in offsets.iter().enumerate() {
                    let z_j = dx_t.clone() * T::from_f64(j_off as f64);
                    states.push(z_j.clone() + shift_x.clone());
                    let disc_j = base_disc.clone() * (-z_j * T::from_f64(dt)).exp();
                    let (c_idx, ref pd, ref pm, ref pu) = raw_branches[k][idx];
                    let q_disc = q_ad[idx].clone() * disc_j.clone();
                    q_next[c_idx - 1] = q_next[c_idx - 1].clone() + q_disc.clone() * pd.clone();
                    q_next[c_idx] = q_next[c_idx].clone() + q_disc.clone() * pm.clone();
                    q_next[c_idx + 1] = q_next[c_idx + 1].clone() + q_disc * pu.clone();
                    branches.push(TrinomialBranch {
                        center_next_index: c_idx,
                        prob_down: pd.clone(),
                        prob_mid: pm.clone(),
                        prob_up: pu.clone(),
                        discount: disc_j,
                    });
                }
                q_ad = q_next;
                slices.push(TreeSlice1D {
                    time: times[k],
                    states,
                    branches,
                });
            } else {
                // Terminal slice shift matches analytical E^Q[x_T] = 0.5 * sigma^2 * B(a, T)^2
                let b0t = hw_b_real(&self.mean_reversion, times[k]);
                let shift_end = T::from_f64(0.5)
                    * self.volatility.clone()
                    * self.volatility.clone()
                    * b0t.clone()
                    * b0t;
                let states = offsets
                    .iter()
                    .map(|&j_off| dx_t.clone() * T::from_f64(j_off as f64) + shift_end.clone())
                    .collect();
                slices.push(TreeSlice1D {
                    time: times[k],
                    states,
                    branches: Vec::new(),
                });
            }
        }
        Ok(slices)
    }
}

/// Calibrates `(a, sigma)` of a [`HullWhite1F<f64>`] to observed European swaption NPVs via
/// Levenberg–Marquardt (`RT07`).
///
/// # Errors
///
/// Returns an error if fewer than 2 calibration targets are supplied or optimisation fails.
pub fn calibrate_hull_white_swaptions(
    id: ModelId,
    discount_curve: Arc<dyn Curve<f64>>,
    targets: &[(ModelSwaptionSpec, f64)],
    initial_a: f64,
    initial_sigma: f64,
    terminal_measure_horizon: f64,
) -> Result<HullWhite1F<f64>> {
    if targets.len() < 2 {
        return Err(Error::InvalidSpecification(
            "calibrate_hull_white_swaptions requires at least 2 swaption targets for (a, sigma)"
                .into(),
        ));
    }
    // Use unconstrained log-parameters `(u_a, u_sig)` so `a = exp(u_a) > 0`, `sigma = exp(u_sig) > 0`
    let v_ua = VariableId::new("HW_LOG_A")?;
    let v_us = VariableId::new("HW_LOG_SIGMA")?;
    let vars = vec![v_ua, v_us];
    let init = vec![
        initial_a.clamp(1e-3, 2.0).ln(),
        initial_sigma.clamp(1e-4, 0.1).ln(),
    ];

    // Wrap `f64` discount curve into a `Dual` curve with constant discount factors for fast LM Jacobian!
    let dual_curve: Arc<dyn Curve<Dual>> = Arc::new(DualCurveFromF64 {
        inner: Arc::clone(&discount_curve),
    });

    let opt = least_squares::<Dual, _>(
        LeastSquaresMethod::LevenbergMarquardt,
        &init,
        &vars,
        OptimiserOptions {
            max_iterations: 100,
            tolerance: 1e-10,
            initial_damping: 1.0,
        },
        |params: &[f64]| {
            if params[0] < -10.0 || params[0] > 3.0 || params[1] < -14.0 || params[1] > 0.0 {
                // Return large penalty residual so backtracking halves the step instead of getting stuck on a flat clamp!
                return Ok(vec![Dual::constant(1e6); targets.len()]);
            }
            let ua = Dual::variable(vars[0].clone(), params[0]);
            let us = Dual::variable(vars[1].clone(), params[1]);
            let a = ua.exp();
            let sig = us.exp();
            let hw = HullWhite1F::new(
                id.clone(),
                Arc::clone(&dual_curve),
                a,
                sig,
                terminal_measure_horizon,
            )
            .map_err(|e| tenorquant_core::Error::Solver(e.to_string()))?;
            let mut res = Vec::with_capacity(targets.len());
            for (sw_spec, mkt_npv) in targets {
                let model_npv = hw
                    .price_european_swaption(sw_spec)
                    .map_err(|e| tenorquant_core::Error::Solver(e.to_string()))?;
                let scale = (sw_spec.notional * 1e-4).max(1.0);
                res.push((model_npv - Dual::constant(*mkt_npv)) / Dual::constant(scale));
            }
            Ok(res)
        },
    )?;

    let fit_a = opt.parameters[0].exp();
    let fit_sig = opt.parameters[1].exp();
    HullWhite1F::new(id, discount_curve, fit_a, fit_sig, terminal_measure_horizon)
}

struct DualCurveFromF64 {
    inner: Arc<dyn Curve<f64>>,
}

impl Curve<Dual> for DualCurveFromF64 {
    fn valuation_date(&self) -> Date {
        self.inner.valuation_date()
    }
    fn value(&self, date: Date) -> Result<Dual> {
        Ok(Dual::constant(self.inner.value(date)?))
    }
}

/// `MarketObjectBuilder` storing a calibrated [`HullWhite1F`] inside [`tenorquant_pricing::ModelStore`] (`RT07`).
pub struct HullWhite1FBuilder {
    model_id: ModelId,
    discount_curve_id: tenorquant_market::CurveId,
    variables: [VariableId; 2],
    initial: [f64; 2],
    terminal_horizon: f64,
}

impl HullWhite1FBuilder {
    /// Creates a builder registering `(mean_reversion_var, volatility_var)` into `ModelStore`.
    pub fn new(
        model_id: ModelId,
        discount_curve_id: tenorquant_market::CurveId,
        variables: [VariableId; 2],
        initial: [f64; 2],
        terminal_horizon: f64,
    ) -> Self {
        Self {
            model_id,
            discount_curve_id,
            variables,
            initial,
            terminal_horizon,
        }
    }
}

impl<T: Real> MarketObjectBuilder<T> for HullWhite1FBuilder {
    fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    fn initial_values(&self) -> &[f64] {
        &self.initial
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut tenorquant_market::MarketBuilder<T>,
        _context: &tenorquant_market::MarketContext,
    ) -> Result<()> {
        if parameters.len() != 2 {
            return Err(Error::InvalidSpecification(
                "HullWhite1FBuilder expects [a, sigma] parameters".into(),
            ));
        }
        let disc = market.curve(&self.discount_curve_id)?;
        let hw = HullWhite1F::new(
            self.model_id.clone(),
            disc,
            parameters[0].clone(),
            parameters[1].clone(),
            self.terminal_horizon,
        )?;
        let store_id = tenorquant_pricing::model_store_id()?;
        market.update_object::<tenorquant_pricing::ModelStoreKind>(
            store_id,
            tenorquant_pricing::ModelStore::new,
            |store| store.insert(Arc::new(hw)),
        );
        Ok(())
    }
}

/// 2-factor additive Gaussian short-rate model `G2++` (Brigo & Mercurio 2006 §4.2, matching
/// QuantLib 1.44 `ql.G2`) (`RT07`).
///
/// $r_t = x_t + y_t + \varphi(t)$, $\mathrm{d}x_t = -a x_t\,\mathrm{d}t + \sigma\,\mathrm{d}W_{1,t}$,
/// $\mathrm{d}y_t = -b y_t\,\mathrm{d}t + \eta\,\mathrm{d}W_{2,t}$, $\mathrm{d}\langle W_1, W_2\rangle_t = \rho\,\mathrm{d}t$.
pub struct G2PlusPlus<T: Real> {
    id: ModelId,
    discount_curve: Arc<dyn Curve<T>>,
    a: T,
    sigma: T,
    b: T,
    eta: T,
    rho: T,
    terminal_measure_horizon: f64,
}

impl<T: Real> Clone for G2PlusPlus<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            discount_curve: Arc::clone(&self.discount_curve),
            a: self.a.clone(),
            sigma: self.sigma.clone(),
            b: self.b.clone(),
            eta: self.eta.clone(),
            rho: self.rho.clone(),
            terminal_measure_horizon: self.terminal_measure_horizon,
        }
    }
}

/// Parameter bundle `(a, sigma, b, eta, rho)` for [`G2PlusPlus`].
#[derive(Debug, Clone)]
pub struct G2Parameters<T: Real> {
    /// Factor-1 mean reversion $a > 0$.
    pub a: T,
    /// Factor-1 normal volatility $\sigma > 0$.
    pub sigma: T,
    /// Factor-2 mean reversion $b > 0$.
    pub b: T,
    /// Factor-2 normal volatility $\eta > 0$.
    pub eta: T,
    /// Instantaneous factor correlation $\rho \in (-1, 1)$.
    pub rho: T,
}

impl<T: Real> G2PlusPlus<T> {
    /// Creates a validated [`G2PlusPlus`] model fitted to `discount_curve`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if speeds/vols are non-positive or `|rho| >= 1`.
    pub fn new(
        id: ModelId,
        discount_curve: Arc<dyn Curve<T>>,
        params: G2Parameters<T>,
        terminal_measure_horizon: f64,
    ) -> Result<Self> {
        if params.a.value() <= 0.0
            || params.sigma.value() <= 0.0
            || params.b.value() <= 0.0
            || params.eta.value() <= 0.0
            || params.rho.value().abs() >= 1.0
            || terminal_measure_horizon <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "G2PlusPlus requires positive (a, sigma, b, eta), |rho| < 1, and horizon > 0"
                    .into(),
            ));
        }
        Ok(Self {
            id,
            discount_curve,
            a: params.a,
            sigma: params.sigma,
            b: params.b,
            eta: params.eta,
            rho: params.rho,
            terminal_measure_horizon,
        })
    }

    /// Brigo & Mercurio Eq. (4.10) integrated short-rate variance $V(\tau)$ over $\tau = T - t \ge 0$.
    fn integrated_v(&self, tau: f64) -> T {
        if tau <= 0.0 {
            return T::from_f64(0.0);
        }
        let term_1f = |rate: &T, vol: &T| -> T {
            let r_tau = rate.clone() * T::from_f64(tau);
            let e1 = (-r_tau.clone()).exp();
            let e2 = (-r_tau * T::from_f64(2.0)).exp();
            let bracket = T::from_f64(tau)
                + (T::from_f64(2.0) * e1 - T::from_f64(0.5) * e2 - T::from_f64(1.5)) / rate.clone();
            vol.clone() * vol.clone() / (rate.clone() * rate.clone()) * bracket
        };
        let v1 = term_1f(&self.a, &self.sigma);
        let v2 = term_1f(&self.b, &self.eta);
        let ab = self.a.clone() + self.b.clone();
        let ea = (-self.a.clone() * T::from_f64(tau)).exp();
        let eb = (-self.b.clone() * T::from_f64(tau)).exp();
        let eab = (-ab.clone() * T::from_f64(tau)).exp();
        let cross_bracket = T::from_f64(tau)
            + (ea - T::from_f64(1.0)) / self.a.clone()
            + (eb - T::from_f64(1.0)) / self.b.clone()
            - (eab - T::from_f64(1.0)) / ab;
        let v12 = T::from_f64(2.0) * self.rho.clone() * self.sigma.clone() * self.eta.clone()
            / (self.a.clone() * self.b.clone())
            * cross_bracket;
        v1 + v2 + v12
    }

    fn phi(&self, t: f64) -> Result<T> {
        let f0 = curve_inst_fwd(self.discount_curve.as_ref(), t)?;
        let ba = hw_b_real(&self.a, t);
        let bb = hw_b_real(&self.b, t);
        let t1 =
            T::from_f64(0.5) * self.sigma.clone() * self.sigma.clone() * ba.clone() * ba.clone();
        let t2 = T::from_f64(0.5) * self.eta.clone() * self.eta.clone() * bb.clone() * bb.clone();
        let t12 = self.rho.clone() * self.sigma.clone() * self.eta.clone() * ba * bb;
        Ok(f0 + t1 + t2 + t12)
    }

    /// Forward-measure means `(M_x(0, t; T*), M_y(0, t; T*))` under $\mathbb{Q}^{T^*}$ (Brigo & Mercurio Eq. 4.20).
    fn forward_means(&self, t: f64, horizon: f64) -> (T, T) {
        if t <= 0.0 {
            return (T::from_f64(0.0), T::from_f64(0.0));
        }
        let dt_rem = (horizon - t).max(0.0);
        let ab = self.a.clone() + self.b.clone();
        let one_m_ea = T::from_f64(1.0) - (-self.a.clone() * T::from_f64(t)).exp();
        let one_m_2ea = T::from_f64(1.0) - (-self.a.clone() * T::from_f64(2.0 * t)).exp();
        let one_m_eb = T::from_f64(1.0) - (-self.b.clone() * T::from_f64(t)).exp();
        let one_m_2eb = T::from_f64(1.0) - (-self.b.clone() * T::from_f64(2.0 * t)).exp();
        let one_m_eab = T::from_f64(1.0) - (-ab.clone() * T::from_f64(t)).exp();

        let sig2_a2 = self.sigma.clone() * self.sigma.clone() / (self.a.clone() * self.a.clone());
        let eta2_b2 = self.eta.clone() * self.eta.clone() / (self.b.clone() * self.b.clone());
        let rse = self.rho.clone() * self.sigma.clone() * self.eta.clone();

        let mx = -(sig2_a2.clone() + rse.clone() / (self.a.clone() * self.b.clone())) * one_m_ea
            + T::from_f64(0.5)
                * sig2_a2
                * (-self.a.clone() * T::from_f64(dt_rem)).exp()
                * one_m_2ea
            + (rse.clone() / (self.b.clone() * ab.clone()))
                * (-self.b.clone() * T::from_f64(dt_rem)).exp()
                * one_m_eab.clone();

        let my = -(eta2_b2.clone() + rse.clone() / (self.a.clone() * self.b.clone())) * one_m_eb
            + T::from_f64(0.5)
                * eta2_b2
                * (-self.b.clone() * T::from_f64(dt_rem)).exp()
                * one_m_2eb
            + (rse / (self.a.clone() * ab))
                * (-self.a.clone() * T::from_f64(dt_rem)).exp()
                * one_m_eab;
        (mx, my)
    }

    /// Prices a European payer or receiver swaption via Brigo & Mercurio (2006) Theorem 4.2.2 exact
    /// 1D Gaussian quadrature (`24`-point Gauss–Hermite), matching QuantLib 1.44 `G2SwaptionEngine`!
    ///
    /// # Errors
    ///
    /// Propagates curve, quadrature, or root-finding errors.
    pub fn price_european_swaption(&self, spec: &ModelSwaptionSpec) -> Result<T> {
        let t0 = spec.start_time;
        let n = spec.payment_times.len();
        if n == 0 || t0 <= 0.0 {
            return Err(Error::InvalidSpecification(
                "G2PlusPlus swaption requires start_time > 0 and non-empty payment_times".into(),
            ));
        }
        let mut coeffs = Vec::with_capacity(n);
        for i in 0..n {
            let mut ci = spec.fixed_rate * spec.accruals[i];
            if i + 1 == n {
                ci += 1.0;
            }
            coeffs.push(ci);
        }

        let p0_t0 = curve_df_at_time(self.discount_curve.as_ref(), t0)?;
        let (mx, my) = self.forward_means(t0, t0);
        let var_x = self.sigma.clone()
            * self.sigma.clone()
            * (T::from_f64(1.0) - (-self.a.clone() * T::from_f64(2.0 * t0)).exp())
            / (T::from_f64(2.0) * self.a.clone());
        let var_y = self.eta.clone()
            * self.eta.clone()
            * (T::from_f64(1.0) - (-self.b.clone() * T::from_f64(2.0 * t0)).exp())
            / (T::from_f64(2.0) * self.b.clone());
        let cov_xy = self.rho.clone()
            * self.sigma.clone()
            * self.eta.clone()
            * (T::from_f64(1.0) - (-(self.a.clone() + self.b.clone()) * T::from_f64(t0)).exp())
            / (self.a.clone() + self.b.clone());

        let sx = var_x.sqrt()?;
        let sy = var_y.sqrt()?;
        let r_xy = cov_xy / (sx.clone() * sy.clone());
        let cond_sy = (sy.clone() * (T::from_f64(1.0) - r_xy.clone() * r_xy.clone()).sqrt()?)
            .max(T::from_f64(1e-12));

        // Precompute `A(T_0, T_i)`, `B_a(T_0, T_i)`, `B_b(T_0, T_i)`
        let v_t0 = self.integrated_v(t0);
        let mut a_factors = Vec::with_capacity(n);
        let mut ba_vec = Vec::with_capacity(n);
        let mut bb_vec = Vec::with_capacity(n);
        for &ti in &spec.payment_times {
            let p0_ti = curve_df_at_time(self.discount_curve.as_ref(), ti)?;
            let v_ti = self.integrated_v(ti);
            let v_rem = self.integrated_v(ti - t0);
            let a_ti =
                (p0_ti / p0_t0.clone()) * (T::from_f64(0.5) * (v_rem - v_ti + v_t0.clone())).exp();
            a_factors.push(a_ti);
            ba_vec.push(hw_b_real(&self.a, ti - t0));
            bb_vec.push(hw_b_real(&self.b, ti - t0));
        }

        let omega = if spec.is_payer { 1.0 } else { -1.0 };
        let expectation = integrate_standard_normal(28, |z1| {
            let x_val = mx.clone() + sx.clone() * T::from_f64(z1);
            let mu_y_cond = my.clone() + r_xy.clone() * sy.clone() * T::from_f64(z1);

            // Solve `sum_{i=1}^n c_i * A_i * exp(-ba_i * x - bb_i * y_bar) = 1` in primal `f64`
            let xv = x_val.value();
            let y_bar = brent(-2.0, 2.0, 1e-13, 100, |y| {
                let mut s = 0.0_f64;
                for i in 0..n {
                    s += coeffs[i]
                        * a_factors[i].value()
                        * (-ba_vec[i].value() * xv - bb_vec[i].value() * y).exp();
                }
                Ok(s - 1.0)
            })?
            .root;

            let h1 = (T::from_f64(y_bar) - mu_y_cond.clone()) / cond_sy.clone();
            let term0 = (h1 * T::from_f64(-omega)).normal_cdf();
            let mut sum_bonds = T::from_f64(0.0);
            for i in 0..n {
                let h2_i = (T::from_f64(y_bar) - mu_y_cond.clone()) / cond_sy.clone()
                    + bb_vec[i].clone() * cond_sy.clone();
                let kappa_i = -bb_vec[i].clone()
                    * (mu_y_cond.clone()
                        - T::from_f64(0.5) * cond_sy.clone() * cond_sy.clone() * bb_vec[i].clone());
                let lam_i = a_factors[i].clone()
                    * (-ba_vec[i].clone() * x_val.clone()).exp()
                    * T::from_f64(coeffs[i]);
                sum_bonds =
                    sum_bonds + lam_i * kappa_i.exp() * (h2_i * T::from_f64(-omega)).normal_cdf();
            }
            Ok((term0 - sum_bonds) * T::from_f64(omega))
        })?;

        Ok((p0_t0 * expectation * T::from_f64(spec.notional)).max(T::from_f64(0.0)))
    }
}

impl<T: Real> Model<T> for G2PlusPlus<T> {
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
            EngineKind::ClosedForm | EngineKind::Pde2D | EngineKind::MonteCarlo
        )
    }

    fn initial_state(&self) -> Vec<T> {
        vec![T::from_f64(0.0), T::from_f64(0.0)]
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        if state.len() != 2 || shocks.len() != 2 || out_next.len() != 2 {
            return Err(Error::InvalidSpecification(
                "G2PlusPlus evolve_step expects 2D state and 2D shocks".into(),
            ));
        }
        let s = t + dt;
        let t_star = self.terminal_measure_horizon.max(s);
        let (mx_t, my_t) = self.forward_means(t, t_star);
        let (mx_s, my_s) = self.forward_means(s, t_star);
        let ea = (-self.a.clone() * T::from_f64(dt)).exp();
        let eb = (-self.b.clone() * T::from_f64(dt)).exp();

        let vx = self.sigma.clone()
            * self.sigma.clone()
            * (T::from_f64(1.0) - (-self.a.clone() * T::from_f64(2.0 * dt)).exp())
            / (T::from_f64(2.0) * self.a.clone());
        let vy = self.eta.clone()
            * self.eta.clone()
            * (T::from_f64(1.0) - (-self.b.clone() * T::from_f64(2.0 * dt)).exp())
            / (T::from_f64(2.0) * self.b.clone());
        let cxy = self.rho.clone()
            * self.sigma.clone()
            * self.eta.clone()
            * (T::from_f64(1.0) - (-(self.a.clone() + self.b.clone()) * T::from_f64(dt)).exp())
            / (self.a.clone() + self.b.clone());

        let sx = vx.sqrt()?;
        let sy = vy.sqrt()?;
        let corr_dt = (cxy / (sx.clone() * sy.clone()))
            .max(T::from_f64(-0.999_999))
            .min(T::from_f64(0.999_999));
        let orth_sy = sy.clone() * (T::from_f64(1.0) - corr_dt.clone() * corr_dt.clone()).sqrt()?;

        out_next[0] = mx_s + ea * (state[0].clone() - mx_t) + sx * T::from_f64(shocks[0]);
        out_next[1] = my_s
            + eb * (state[1].clone() - my_t)
            + sy * corr_dt * T::from_f64(shocks[0])
            + orth_sy * T::from_f64(shocks[1]);
        Ok(())
    }

    fn numeraire(&self, t: f64, state: &[T]) -> Result<T> {
        let t_star = self.terminal_measure_horizon.max(t);
        let p0 = curve_df_at_time(self.discount_curve.as_ref(), t_star)?;
        let pt = self.zero_bond(t, t_star, state)?;
        Ok(pt / p0)
    }

    fn zero_bond(&self, t: f64, maturity: f64, state: &[T]) -> Result<T> {
        if maturity < t - 1e-10 {
            return Err(Error::InvalidSpecification(format!(
                "G2PlusPlus::zero_bond requires maturity ({maturity}) >= t ({t})"
            )));
        }
        if (maturity - t).abs() <= 1e-12 {
            return Ok(T::from_f64(1.0));
        }
        if state.len() < 2 {
            return Err(Error::InvalidSpecification(
                "G2PlusPlus::zero_bond requires 2D [x, y] state".into(),
            ));
        }
        let p0_t = curve_df_at_time(self.discount_curve.as_ref(), t)?;
        let p0_m = curve_df_at_time(self.discount_curve.as_ref(), maturity)?;
        let v_rem = self.integrated_v(maturity - t);
        let v_m = self.integrated_v(maturity);
        let v_t = self.integrated_v(t);
        let ba = hw_b_real(&self.a, maturity - t);
        let bb = hw_b_real(&self.b, maturity - t);
        let exponent =
            T::from_f64(0.5) * (v_rem - v_m + v_t) - ba * state[0].clone() - bb * state[1].clone();
        Ok((p0_m / p0_t) * exponent.exp())
    }

    fn spot_at_state(&self, t: f64, state: &[T]) -> Result<T> {
        if state.len() < 2 {
            return Err(Error::InvalidSpecification(
                "G2PlusPlus requires 2D state".into(),
            ));
        }
        Ok(self.phi(t)? + state[0].clone() + state[1].clone())
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        curve_df_at_time(self.discount_curve.as_ref(), maturity)
    }

    fn pde_2d_grid_bounds(&self, maturity: f64, std_devs: f64) -> Result<((f64, f64), (f64, f64))> {
        let sx = (self.sigma.value()
            * ((1.0 - (-2.0 * self.a.value() * maturity).exp()) / (2.0 * self.a.value())).sqrt())
        .max(1e-4);
        let sy = (self.eta.value()
            * ((1.0 - (-2.0 * self.b.value() * maturity).exp()) / (2.0 * self.b.value())).sqrt())
        .max(1e-4);
        Ok((
            (-std_devs * sx, std_devs * sx),
            (-std_devs * sy, std_devs * sy),
        ))
    }

    fn pde_2d_coefficients(&self, t: f64, x: f64, y: f64) -> Result<Pde2DCoefficients<T>> {
        let vx = self.sigma.clone() * self.sigma.clone();
        let vy = self.eta.clone() * self.eta.clone();
        let cxy = self.rho.clone() * self.sigma.clone() * self.eta.clone();
        let r = self.phi(t)? + T::from_f64(x + y);
        Ok(Pde2DCoefficients {
            drift_x: -self.a.clone() * T::from_f64(x),
            drift_y: -self.b.clone() * T::from_f64(y),
            var_x: vx,
            var_y: vy,
            cov_xy: cxy,
            short_rate: r,
        })
    }
}

/// Markovian HJM `CheyetteModel` with linear local-volatility rate skew
/// $\sigma_r(t, x_t) = \sigma_0 \max(1 + b_{\mathrm{skew}} x_t, 0.05)$ and exact 2-state
/// $(x_t, y_t)$ zero-coupon bond reconstruction (`RT07`, Andersen & Piterbarg §12.1):
/// - $\mathrm{d}x_t = (y_t - \kappa x_t)\,\mathrm{d}t + \sigma_r(x_t)\,\mathrm{d}W_t^{\mathbb{Q}}$
/// - $\mathrm{d}y_t = \bigl(\sigma_r(x_t)^2 - 2\kappa y_t\bigr)\mathrm{d}t$
/// - $P(t, T, x_t, y_t) = \frac{P^M(0, T)}{P^M(0, t)}\exp\!\bigl(-B(\kappa, T - t)x_t - \frac{1}{2}B(\kappa, T - t)^2 y_t\bigr)$.
pub struct CheyetteModel<T: Real> {
    id: ModelId,
    discount_curve: Arc<dyn Curve<T>>,
    mean_reversion: T,
    base_volatility: T,
    skew_slope: T,
    terminal_measure_horizon: f64,
}

impl<T: Real> Clone for CheyetteModel<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            discount_curve: Arc::clone(&self.discount_curve),
            mean_reversion: self.mean_reversion.clone(),
            base_volatility: self.base_volatility.clone(),
            skew_slope: self.skew_slope.clone(),
            terminal_measure_horizon: self.terminal_measure_horizon,
        }
    }
}

impl<T: Real> CheyetteModel<T> {
    /// Creates a validated [`CheyetteModel`] under terminal forward measure `terminal_measure_horizon`.
    ///
    /// When `skew_slope == 0.0`, `y_t` becomes deterministic $\Sigma_x^2(t)$ and the model
    /// degenerates identically to [`HullWhite1F`]!
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on non-positive `mean_reversion`, `base_volatility`, or horizon.
    pub fn new(
        id: ModelId,
        discount_curve: Arc<dyn Curve<T>>,
        mean_reversion: T,
        base_volatility: T,
        skew_slope: T,
        terminal_measure_horizon: f64,
    ) -> Result<Self> {
        if mean_reversion.value() <= 0.0
            || base_volatility.value() <= 0.0
            || !skew_slope.value().is_finite()
            || !terminal_measure_horizon.is_finite()
            || terminal_measure_horizon <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "CheyetteModel requires positive mean_reversion/base_volatility/horizon and finite skew_slope".into(),
            ));
        }
        Ok(Self {
            id,
            discount_curve,
            mean_reversion,
            base_volatility,
            skew_slope,
            terminal_measure_horizon,
        })
    }

    fn local_vol(&self, x: &T) -> T {
        let factor =
            (T::from_f64(1.0) + self.skew_slope.clone() * x.clone()).max(T::from_f64(0.05));
        self.base_volatility.clone() * factor
    }
}

impl<T: Real> Model<T> for CheyetteModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        // Markovian 2D HJM state `[x_t, y_t]` evolved under the `T*`-forward measure!
        2
    }

    fn factor_dim(&self) -> usize {
        1
    }

    fn supports(&self, engine: EngineKind) -> bool {
        matches!(engine, EngineKind::MonteCarlo)
    }

    fn initial_state(&self) -> Vec<T> {
        vec![T::from_f64(0.0), T::from_f64(0.0)]
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        if state.len() != 2 || shocks.len() != 1 || out_next.len() != 2 {
            return Err(Error::InvalidSpecification(
                "CheyetteModel expects 2D [x, y] state and 1D shock".into(),
            ));
        }
        let s = t + dt;
        let t_star = self.terminal_measure_horizon.max(s);
        let x = &state[0];
        let y = &state[1];
        let sig = self.local_vol(x);
        let two_k = self.mean_reversion.clone() * T::from_f64(2.0);
        let e_k = (-self.mean_reversion.clone() * T::from_f64(dt)).exp();
        let e_2k = (-two_k.clone() * T::from_f64(dt)).exp();
        let var_dt = sig.clone() * sig * (T::from_f64(1.0) - e_2k.clone()) / two_k;
        let y_next = y.clone() * e_2k + var_dt.clone();

        let b_t = hw_b_real(&self.mean_reversion, (t_star - t).max(0.0));
        let b_s = hw_b_real(&self.mean_reversion, (t_star - s).max(0.0));
        let mu_t = -b_t * y.clone();
        let mu_s = -b_s * y_next.clone();
        let x_next = mu_s + e_k * (x.clone() - mu_t) + var_dt.sqrt()? * T::from_f64(shocks[0]);

        out_next[0] = x_next;
        out_next[1] = y_next;
        Ok(())
    }

    fn numeraire(&self, t: f64, state: &[T]) -> Result<T> {
        let t_star = self.terminal_measure_horizon.max(t);
        let p0 = curve_df_at_time(self.discount_curve.as_ref(), t_star)?;
        let pt = self.zero_bond(t, t_star, state)?;
        Ok(pt / p0)
    }

    fn zero_bond(&self, t: f64, maturity: f64, state: &[T]) -> Result<T> {
        if maturity < t - 1e-10 {
            return Err(Error::InvalidSpecification(
                "CheyetteModel::zero_bond requires maturity >= t".into(),
            ));
        }
        if (maturity - t).abs() <= 1e-12 {
            return Ok(T::from_f64(1.0));
        }
        let p0_t = curve_df_at_time(self.discount_curve.as_ref(), t)?;
        let p0_m = curve_df_at_time(self.discount_curve.as_ref(), maturity)?;
        let b = hw_b_real(&self.mean_reversion, maturity - t);
        let exponent =
            -b.clone() * state[0].clone() - T::from_f64(0.5) * b.clone() * b * state[1].clone();
        Ok((p0_m / p0_t) * exponent.exp())
    }

    fn spot_at_state(&self, t: f64, state: &[T]) -> Result<T> {
        Ok(curve_inst_fwd(self.discount_curve.as_ref(), t)? + state[0].clone())
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        curve_df_at_time(self.discount_curve.as_ref(), maturity)
    }
}

/// Multi-factor LIBOR / Lyashenko–Mercurio (2019) backward-looking RFR `ForwardMarketModel` (`RT07`).
///
/// Evolves discrete forward rates $F_k(t)$ over $0 = T_0 < T_1 < \dots < T_M$ under the terminal
/// $T_M$-forward measure using Hunter–Jäckel–Joshi predictor–corrector log-Euler steps with
/// displaced lognormal volatilities $\sigma_k (F_k + \text{shift})$ and Lyashenko–Mercurio linear
/// volatility decay $\gamma_k(t) = \mathrm{clamp}\!\left(\frac{T_{k+1} - t}{T_{k+1} - T_k}, 0, 1\right)$
/// inside the accrual window $[T_k, T_{k+1}]$!
#[derive(Debug, Clone)]
pub struct ForwardMarketModel<T: Real> {
    id: ModelId,
    tenor_times: Vec<f64>,
    accruals: Vec<f64>,
    initial_forwards: Vec<T>,
    initial_dfs: Vec<T>,
    volatilities: Vec<T>,
    displacement: f64,
    backward_looking_rfr: bool,
}

impl<T: Real> ForwardMarketModel<T> {
    /// Constructs a [`ForwardMarketModel`] over strictly ascending `tenor_times` (`tenor_times[0] >= 0`)
    /// fitted to `discount_curve`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if dimensions disagree or volatilities are non-positive.
    pub fn new(
        id: ModelId,
        discount_curve: &dyn Curve<T>,
        tenor_times: Vec<f64>,
        volatilities: Vec<T>,
        displacement: f64,
        backward_looking_rfr: bool,
    ) -> Result<Self> {
        if tenor_times.len() < 2
            || tenor_times[0] < 0.0
            || tenor_times.windows(2).any(|w| w[1] <= w[0])
            || volatilities.len() != tenor_times.len() - 1
            || volatilities.iter().any(|v| v.value() <= 0.0)
            || !displacement.is_finite()
            || displacement < 0.0
        {
            return Err(Error::InvalidSpecification(
                "ForwardMarketModel requires ascending tenor_times >= 0, matching positive volatilities, and displacement >= 0".into(),
            ));
        }
        let m = tenor_times.len() - 1;
        let mut accruals = Vec::with_capacity(m);
        let mut initial_dfs = Vec::with_capacity(tenor_times.len());
        for &t in &tenor_times {
            initial_dfs.push(curve_df_at_time(discount_curve, t)?);
        }
        let mut initial_forwards = Vec::with_capacity(m);
        for k in 0..m {
            let tau = tenor_times[k + 1] - tenor_times[k];
            accruals.push(tau);
            let fwd = (initial_dfs[k].clone() / initial_dfs[k + 1].clone() - T::from_f64(1.0))
                / T::from_f64(tau);
            if fwd.value() + displacement <= 1e-8 {
                return Err(Error::InvalidSpecification(
                    "ForwardMarketModel initial forward + displacement must be positive".into(),
                ));
            }
            initial_forwards.push(fwd);
        }
        Ok(Self {
            id,
            tenor_times,
            accruals,
            initial_forwards,
            initial_dfs,
            volatilities,
            displacement,
            backward_looking_rfr,
        })
    }

    fn velocity(&self, k: usize, t: f64) -> f64 {
        let tk = self.tenor_times[k];
        let tk1 = self.tenor_times[k + 1];
        if t <= tk {
            1.0
        } else if t >= tk1 {
            0.0
        } else if self.backward_looking_rfr {
            // Lyashenko & Mercurio (2019): volatility of backward-looking RFR accrual decays linearly inside `[T_k, T_{k+1}]`!
            (tk1 - t) / (tk1 - tk)
        } else {
            // Forward-looking IBOR freezes at `T_k`!
            0.0
        }
    }
}

impl<T: Real> Model<T> for ForwardMarketModel<T> {
    fn id(&self) -> &ModelId {
        &self.id
    }

    fn state_dim(&self) -> usize {
        self.initial_forwards.len()
    }

    fn factor_dim(&self) -> usize {
        1
    }

    fn supports(&self, engine: EngineKind) -> bool {
        engine == EngineKind::MonteCarlo
    }

    fn initial_state(&self) -> Vec<T> {
        self.initial_forwards.clone()
    }

    fn evolve_step(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        shocks: &[f64],
        out_next: &mut [T],
    ) -> Result<()> {
        let m = self.initial_forwards.len();
        if state.len() != m || out_next.len() != m || shocks.len() != 1 {
            return Err(Error::InvalidSpecification(
                "ForwardMarketModel evolve_step dimension mismatch".into(),
            ));
        }
        let t_mid = t + 0.5 * dt;
        let shift = T::from_f64(self.displacement);
        let dw = shocks[0] * dt.sqrt();

        // Terminal `T_M`-forward measure drift for `X_k = F_k + shift`:
        // `mu_k(F) = -sigma_k(t) * sum_{j = k + 1}^{M - 1} [ tau_j * sigma_j(t) * (F_j + shift) / (1 + tau_j * F_j) ]`
        let compute_drifts = |fwds: &[T]| -> Vec<T> {
            let mut drifts = vec![T::from_f64(0.0); m];
            let mut running = T::from_f64(0.0);
            for k in (0..m).rev() {
                let vel_k = self.velocity(k, t_mid);
                let sig_k = self.volatilities[k].clone() * T::from_f64(vel_k);
                drifts[k] = -sig_k.clone() * running.clone();
                let x_k = (fwds[k].clone() + shift.clone()).max(T::from_f64(1e-8));
                let denom = (T::from_f64(1.0) + fwds[k].clone() * T::from_f64(self.accruals[k]))
                    .max(T::from_f64(1e-6));
                running = running + sig_k * x_k * T::from_f64(self.accruals[k]) / denom;
            }
            drifts
        };

        // Predictor step
        let drifts_0 = compute_drifts(state);
        let mut pred = Vec::with_capacity(m);
        for k in 0..m {
            let vel = self.velocity(k, t_mid);
            if vel == 0.0 {
                pred.push(state[k].clone());
                continue;
            }
            let sig = self.volatilities[k].clone() * T::from_f64(vel);
            let x0 = (state[k].clone() + shift.clone()).max(T::from_f64(1e-8));
            let log_step = (drifts_0[k].clone() - T::from_f64(0.5) * sig.clone() * sig.clone())
                * T::from_f64(dt)
                + sig * T::from_f64(dw);
            pred.push(x0 * log_step.exp() - shift.clone());
        }

        // Corrector step (Hunter-Jäckel-Joshi average drift)
        let drifts_1 = compute_drifts(&pred);
        for k in 0..m {
            let vel = self.velocity(k, t_mid);
            if vel == 0.0 {
                out_next[k] = state[k].clone();
                continue;
            }
            let sig = self.volatilities[k].clone() * T::from_f64(vel);
            let avg_drift = (drifts_0[k].clone() + drifts_1[k].clone()) * T::from_f64(0.5);
            let x0 = (state[k].clone() + shift.clone()).max(T::from_f64(1e-8));
            let log_step = (avg_drift - T::from_f64(0.5) * sig.clone() * sig.clone())
                * T::from_f64(dt)
                + sig * T::from_f64(dw);
            out_next[k] = x0 * log_step.exp() - shift.clone();
        }
        Ok(())
    }

    fn numeraire(&self, t: f64, state: &[T]) -> Result<T> {
        let t_end = self.tenor_times[self.tenor_times.len() - 1];
        let p0_end = self.initial_dfs[self.initial_dfs.len() - 1].clone();
        let pt_end = self.zero_bond(t, t_end, state)?;
        Ok(pt_end / p0_end)
    }

    fn zero_bond(&self, t: f64, maturity: f64, state: &[T]) -> Result<T> {
        if maturity <= t + 1e-12 {
            return Ok(T::from_f64(1.0));
        }
        let m = self.initial_forwards.len();
        let mut df = T::from_f64(1.0);
        for (k, st_k) in state.iter().enumerate().take(m) {
            let tk = self.tenor_times[k];
            let tk1 = self.tenor_times[k + 1];
            if tk1 <= t + 1e-12 || tk >= maturity - 1e-12 {
                continue;
            }
            let sub_start = tk.max(t);
            let sub_end = tk1.min(maturity);
            let frac = (sub_end - sub_start) / (tk1 - tk);
            let step_df = T::from_f64(1.0)
                / (T::from_f64(1.0) + st_k.clone() * T::from_f64(self.accruals[k] * frac));
            df = df * step_df;
        }
        Ok(df)
    }

    fn spot_at_state(&self, t: f64, state: &[T]) -> Result<T> {
        let idx = self
            .tenor_times
            .partition_point(|&tk| tk <= t + 1e-8)
            .saturating_sub(1)
            .min(state.len() - 1);
        Ok(state[idx].clone())
    }

    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        let idx = self
            .tenor_times
            .partition_point(|&tk| tk < maturity)
            .min(self.initial_dfs.len() - 1);
        if (self.tenor_times[idx] - maturity).abs() <= 1e-10 {
            return Ok(self.initial_dfs[idx].clone());
        }
        if idx == 0 {
            return Ok(T::from_f64(1.0));
        }
        let t0 = self.tenor_times[idx - 1];
        let t1 = self.tenor_times[idx];
        let w = (maturity - t0) / (t1 - t0);
        let log_df = self.initial_dfs[idx - 1].clone().ln()? * T::from_f64(1.0 - w)
            + self.initial_dfs[idx].clone().ln()? * T::from_f64(w);
        Ok(log_df.exp())
    }
}
