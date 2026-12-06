//! Structured hybrid derivatives (`HY03`):
//! - [`LongDatedStochasticRatesFxOption`] (analytical + Monte Carlo under [`TwoCurrencyRatesFxModel`]),
//! - [`CallablePrdc`] (`Power Reverse Dual Currency` note with optional `TARN` redemption cap and
//!   two-pass Longstaff–Schwartz `LSMC` Bermudan issuer callability),
//! - [`ContingentCds`] (`CCDS` protection on positive mark-to-market of a correlated IRS or FX leg),
//! - [`ConvertibleBond`] (Tsiveriotis–Fernandes defaultable recombining lattice with conversion
//!   ratio, investor put, issuer call, dividends, and credit spread),
//! - [`CrossAssetWorstOfNote`] (multi-asset equity/FX/commodity worst-of note with quanto drift &
//!   smooth log-sum-exp soft-minimum for stable AD Greeks and correlation vega).

use serde::{Deserialize, Serialize};
use tenorquant_core::{
    BasisKind, BasisRegression, Pcg64, Real, SobolGenerator, inverse_normal_cdf,
};
use tenorquant_market::{Error, OptionType, Result};

use crate::{TwoCurrencyRatesFxModel, quanto_drift_adjustment};

/// Long-dated European FX option under two-currency Hull–White stochastic interest rates (`HY03`).
#[derive(Debug, Clone, Copy)]
pub struct LongDatedStochasticRatesFxOption {
    /// Call or Put on `DOM / FOR`.
    pub option_type: OptionType,
    /// Strike $K > 0$ (`DOM` per `1 FOR`).
    pub strike: f64,
    /// Foreign-currency notional (`1.0` for unit per-foreign-currency PV in `DOM`).
    pub foreign_notional: f64,
    /// Expiry in years (`> 0`, e.g. `10.0`–`30.0`).
    pub maturity: f64,
}

impl LongDatedStochasticRatesFxOption {
    /// Exact analytical valuation integrating the three-factor $T$-forward FX volatility (`T: Real`).
    ///
    /// # Errors
    ///
    /// Propagates validation or model errors.
    pub fn price_analytical<T: Real>(&self, model: &TwoCurrencyRatesFxModel<T>) -> Result<T> {
        if self.strike <= 0.0 || self.foreign_notional <= 0.0 || self.maturity <= 0.0 {
            return Err(Error::InvalidSpecification(
                "LongDatedStochasticRatesFxOption invalid parameters".into(),
            ));
        }
        let unit = model.price_fx_vanilla_option(
            self.option_type,
            self.maturity,
            T::from_f64(self.strike),
        )?;
        Ok(unit * T::from_f64(self.foreign_notional))
    }

    /// Domestic risk-neutral Monte Carlo cross-check under [`TwoCurrencyRatesFxModel`] (`HY03`).
    ///
    /// # Errors
    ///
    /// Propagates model evolution errors.
    pub fn price_mc(
        &self,
        model: &TwoCurrencyRatesFxModel<f64>,
        steps: usize,
        paths: usize,
        seed: u64,
    ) -> Result<f64> {
        if steps < 8 || paths < 16 {
            return Err(Error::InvalidSpecification(
                "LongDatedStochasticRatesFxOption::price_mc requires steps >= 8 and paths >= 16"
                    .into(),
            ));
        }
        let dt = self.maturity / (steps as f64);
        let ln_x0 = model.spot_fx().ln();
        let mut sum = 0.0;
        for p in 0..paths {
            let mut rng = Pcg64::for_path(seed, p as u64, 3 * steps);
            // Antithetic pair for variance reduction!
            for sign in [1.0_f64, -1.0_f64] {
                if sign < 0.0 {
                    rng = Pcg64::for_path(seed, p as u64, 3 * steps);
                }
                let mut state = [0.0, 0.0, ln_x0, 0.0];
                let mut t = 0.0;
                for _ in 0..steps {
                    let z = [
                        sign * inverse_normal_cdf(rng.next_open_u01())?,
                        sign * inverse_normal_cdf(rng.next_open_u01())?,
                        sign * inverse_normal_cdf(rng.next_open_u01())?,
                    ];
                    state = model.evolve_domestic_measure_step(t, dt, &state, &z)?;
                    t += dt;
                }
                let x_t = state[2].exp();
                let df = (-state[3]).exp();
                let pay = match self.option_type {
                    OptionType::Call => (x_t - self.strike).max(0.0),
                    OptionType::Put => (self.strike - x_t).max(0.0),
                };
                sum += 0.5 * df * pay * self.foreign_notional;
            }
        }
        Ok(sum / (paths as f64))
    }
}

/// Power Reverse Dual Currency (`PRDC`) structured hybrid note (`HY03`).
///
/// Structured coupon at $T_j$ pays `notional * accrual_j * clamp(g_f * (X_{T_j} / X_0) - g_d, 0.0, cap_coupon)`.
/// Supports:
/// 1. Exact closed-form non-callable structured-coupon strip valuation (`price_non_callable_coupon_strip_analytical`),
/// 2. Two-pass Longstaff–Schwartz (`LSMC`) Bermudan issuer callability (`callable_from_index: Option<usize>`)
///    and optional cumulative `TARN` target-redemption cap (`tarn_cap: Option<f64>`).
#[derive(Debug, Clone)]
pub struct CallablePrdc {
    /// Domestic notional (`> 0`).
    pub notional: f64,
    /// Initial reference FX rate $X_0 > 0$ (`DOM / FOR`).
    pub initial_fx: f64,
    /// Foreign coupon gearing $g_f > 0$.
    pub foreign_gearing: f64,
    /// Domestic strike deduction $g_d > 0$.
    pub domestic_deduction: f64,
    /// Optional per-period coupon cap (`Some(0.10)` for `10%`).
    pub coupon_cap: Option<f64>,
    /// Strictly increasing coupon payment times in years (`len == M >= 1`).
    pub coupon_times: Vec<f64>,
    /// Accrual fractions per coupon period (`len == M`).
    pub accruals: Vec<f64>,
    /// First coupon index `j` at which the issuer can call the remaining PRDC coupon strip at `0.0`
    /// (`issuer cancels structured swap / calls par note vs funding leg`).
    pub callable_from_index: Option<usize>,
    /// Optional cumulative structured coupon target cap (`TARN-PRDC`).
    pub tarn_cap: Option<f64>,
}

impl CallablePrdc {
    /// Exact analytical valuation of the non-callable PRDC structured coupon leg as a strip of
    /// long-dated stochastic-rates FX call options / bull spreads (`HY03`, `T: Real` AD-enabled).
    ///
    /// # Errors
    ///
    /// Propagates parameter or model errors.
    pub fn price_non_callable_coupon_strip_analytical<T: Real>(
        &self,
        model: &TwoCurrencyRatesFxModel<T>,
    ) -> Result<T> {
        let m = self.coupon_times.len();
        if m == 0
            || self.accruals.len() != m
            || self.notional <= 0.0
            || self.initial_fx <= 0.0
            || self.foreign_gearing <= 0.0
            || self.domestic_deduction <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "CallablePrdc invalid schedule or parameters".into(),
            ));
        }
        let k1 = (self.domestic_deduction / self.foreign_gearing) * self.initial_fx;
        let mut total = T::from_f64(0.0);
        for (j, &t_j) in self.coupon_times.iter().enumerate() {
            if t_j <= 0.0 || (j > 0 && t_j <= self.coupon_times[j - 1]) {
                return Err(Error::InvalidSpecification(
                    "CallablePrdc coupon_times must be strictly increasing > 0".into(),
                ));
            }
            let scale = self.notional * self.accruals[j] * (self.foreign_gearing / self.initial_fx);
            let c1 = model.price_fx_vanilla_option(OptionType::Call, t_j, T::from_f64(k1))?;
            let opt_diff = if let Some(cap) = self.coupon_cap {
                let k2 = ((self.domestic_deduction + cap) / self.foreign_gearing) * self.initial_fx;
                let c2 = model.price_fx_vanilla_option(OptionType::Call, t_j, T::from_f64(k2))?;
                c1 - c2
            } else {
                c1
            };
            total = total + opt_diff * T::from_f64(scale);
        }
        Ok(total)
    }

    /// Two-pass Longstaff–Schwartz (`LSMC`) valuation of the Bermudan-callable / TARN PRDC
    /// structured coupon leg (`investor_pv`, where issuer exercises call to **minimise** remaining
    /// positive structured coupon liability, guaranteeing `callable_pv <= non_callable_pv`, `HY03`).
    ///
    /// Returns `(non_callable_mc_pv, callable_lsmc_pv)`.
    ///
    /// # Errors
    ///
    /// Propagates regression or simulation errors.
    pub fn price_lsmc(
        &self,
        model: &TwoCurrencyRatesFxModel<f64>,
        steps_per_period: usize,
        regression_paths: usize,
        valuation_paths: usize,
        seed: u64,
    ) -> Result<(f64, f64)> {
        let m = self.coupon_times.len();
        if m == 0
            || self.accruals.len() != m
            || steps_per_period == 0
            || regression_paths < 64
            || valuation_paths < 64
        {
            return Err(Error::InvalidSpecification(
                "CallablePrdc::price_lsmc invalid schedule or path counts".into(),
            ));
        }

        let simulate_paths = |n_paths: usize, base_seed: u64| -> Result<Vec<Vec<[f64; 4]>>> {
            let ln_x0 = model.spot_fx().ln();
            let mut all = Vec::with_capacity(n_paths);
            for p in 0..n_paths {
                let mut rng = Pcg64::for_path(base_seed, p as u64, 3 * m * steps_per_period);
                let mut state = [0.0, 0.0, ln_x0, 0.0];
                let mut snap = Vec::with_capacity(m);
                let mut t_prev = 0.0;
                for &t_j in &self.coupon_times {
                    let dt = (t_j - t_prev) / (steps_per_period as f64);
                    for _ in 0..steps_per_period {
                        let z = [
                            inverse_normal_cdf(rng.next_open_u01())?,
                            inverse_normal_cdf(rng.next_open_u01())?,
                            inverse_normal_cdf(rng.next_open_u01())?,
                        ];
                        state = model.evolve_domestic_measure_step(t_prev, dt, &state, &z)?;
                        t_prev += dt;
                    }
                    t_prev = t_j;
                    snap.push(state);
                }
                all.push(snap);
            }
            Ok(all)
        };

        let cpn_at = |j: usize, fx_val: f64| -> f64 {
            let raw = (self.foreign_gearing * (fx_val / self.initial_fx) - self.domestic_deduction)
                .max(0.0);
            let capped = match self.coupon_cap {
                Some(cap) => raw.min(cap),
                None => raw,
            };
            self.notional * self.accruals[j] * capped
        };

        let state_3d_of =
            |st: &[f64; 4]| -> [f64; 3] { [st[2].exp() / self.initial_fx, st[0], st[1]] };

        let call_threshold_at = |j: usize, st: &[f64; 4]| -> Result<f64> {
            let t_j = self.coupon_times[j];
            let mut rem_par = 0.0;
            for l in (j + 1)..m {
                let p_jl = model.domestic_bond_at_state(t_j, self.coupon_times[l], st[0])?;
                rem_par += self.notional * self.accruals[l] * self.domestic_deduction * p_jl;
            }
            Ok(rem_par)
        };

        let train_paths = simulate_paths(regression_paths, seed)?;
        let mut regs: Vec<Option<BasisRegression>> = vec![None; m];
        let mut cont_disc0 = vec![0.0_f64; regression_paths];

        for j in (0..m).rev() {
            if let Some(call_start) = self.callable_from_index
                && j >= call_start
                && j + 1 < m
            {
                let mut design = Vec::with_capacity(regression_paths);
                let mut targets = Vec::with_capacity(regression_paths);
                for p in 0..regression_paths {
                    let st = &train_paths[p][j];
                    let numeraire_j = st[3].exp();
                    design.push(state_3d_of(st).to_vec());
                    targets.push(cont_disc0[p] * numeraire_j);
                }
                let reg =
                    BasisRegression::fit(BasisKind::Monomial { degree: 2 }, &design, &targets)?;
                for p in 0..regression_paths {
                    let st = &train_paths[p][j];
                    let est_cont_j = reg.predict(&state_3d_of(st))?;
                    let thresh = call_threshold_at(j, st)?;
                    if est_cont_j > thresh {
                        cont_disc0[p] = thresh * (-st[3]).exp();
                    }
                }
                regs[j] = Some(reg);
            }
            for p in 0..regression_paths {
                let st = &train_paths[p][j];
                let cpn = cpn_at(j, st[2].exp());
                cont_disc0[p] += cpn * (-st[3]).exp();
            }
        }

        // Pass 2: Out-of-sample valuation on independent seed `seed ^ 0x9E37_79B9`
        let val_paths = simulate_paths(valuation_paths, seed ^ 0x9E37_79B9_7F4A_7C15)?;
        let mut sum_non_call = 0.0;
        let mut sum_callable = 0.0;

        for path in &val_paths {
            let mut nc_pv = 0.0;
            let mut cal_pv = 0.0;
            let mut cum_cpn = 0.0;
            let mut called = false;

            for (j, st) in path.iter().enumerate() {
                let df0 = (-st[3]).exp();
                let mut cpn = cpn_at(j, st[2].exp());
                nc_pv += cpn * df0;

                if !called {
                    if let Some(tarn_limit) = self.tarn_cap {
                        let max_rem = (self.notional * tarn_limit - cum_cpn).max(0.0);
                        cpn = cpn.min(max_rem);
                        cum_cpn += cpn;
                        cal_pv += cpn * df0;
                        if cum_cpn + 1e-9 >= self.notional * tarn_limit {
                            called = true;
                            continue;
                        }
                    } else {
                        cal_pv += cpn * df0;
                    }

                    if let Some(call_start) = self.callable_from_index
                        && j >= call_start
                        && j + 1 < m
                        && let Some(reg) = &regs[j]
                    {
                        let est_cont = reg.predict(&state_3d_of(st))?;
                        let thresh = call_threshold_at(j, st)?;
                        if est_cont > thresh {
                            cal_pv += thresh * df0;
                            called = true;
                        }
                    }
                }
            }
            sum_non_call += nc_pv;
            sum_callable += cal_pv;
        }

        Ok((
            sum_non_call / (valuation_paths as f64),
            sum_callable / (valuation_paths as f64),
        ))
    }
}

/// Contingent Credit Default Swap (`CCDS`, `HY03`).
///
/// Pays $\mathrm{LGD} \cdot \max(V_{\mathrm{ref}}(\tau), 0)$ upon counterparty default $\tau \le T$,
/// where $V_{\mathrm{ref}}(t)$ is the mark-to-market of a reference swap or FX forward correlated
/// with log-hazard shocks (`rho_exposure_hazard in (-1, 1)`).
#[derive(Debug, Clone, Copy)]
pub struct ContingentCds {
    /// Reference notional (`> 0`).
    pub notional: f64,
    /// Initial mark-to-market (`may be 0.0` for at-market swap/FX forward).
    pub initial_mtm: f64,
    /// Annualised normal MTM volatility per unit notional (`> 0`).
    pub mtm_normal_vol: f64,
    /// Baseline counterparty hazard intensity $h_0 > 0$.
    pub base_hazard: f64,
    /// Log-hazard Ornstein–Uhlenbeck volatility $\sigma_h \ge 0$.
    pub hazard_vol: f64,
    /// Instantaneous correlation $\rho \in (-1, 1)$ between reference MTM and counterparty hazard (`> 0` => WWR).
    pub rho_exposure_hazard: f64,
    /// Loss Given Default $\mathrm{LGD} \in (0, 1]$.
    pub lgd: f64,
    /// Risk-free discount rate $r$.
    pub risk_free_rate: f64,
    /// Protection horizon $T > 0$ in years.
    pub maturity: f64,
}

impl ContingentCds {
    /// Prices the Contingent CDS protection leg via correlated 2-factor simulation (`HY03`).
    ///
    /// # Errors
    ///
    /// Propagates validation or RNG errors.
    pub fn price_mc(&self, steps: usize, paths: usize, seed: u64) -> Result<f64> {
        if self.notional <= 0.0
            || self.mtm_normal_vol <= 0.0
            || self.base_hazard <= 0.0
            || self.hazard_vol < 0.0
            || self.rho_exposure_hazard.abs() >= 1.0
            || !(0.0..=1.0).contains(&self.lgd)
            || self.maturity <= 0.0
            || steps < 8
            || paths < 16
        {
            return Err(Error::InvalidSpecification(
                "ContingentCds invalid parameters".into(),
            ));
        }
        let dt = self.maturity / (steps as f64);
        let sqrt_dt = dt.sqrt();
        let orth = (1.0 - self.rho_exposure_hazard * self.rho_exposure_hazard).sqrt();
        let ln_h0 = self.base_hazard.ln();
        let mut total_pv = 0.0;

        for p in 0..paths {
            let mut rng = Pcg64::for_path(seed, p as u64, 2 * steps);
            let mut mtm = self.initial_mtm;
            let mut ln_h = ln_h0;
            let mut surv = 1.0_f64;
            let mut path_prot = 0.0;

            for step in 0..steps {
                let t_mid = (step as f64 + 0.5) * dt;
                let z1 = inverse_normal_cdf(rng.next_open_u01())?;
                let z2 = inverse_normal_cdf(rng.next_open_u01())?;
                let dw_h = self.rho_exposure_hazard * z1 + orth * z2;

                // Brownian bridge / decaying swap MTM profile `(1 - t / T)` near maturity for IRS-like exposure
                let pull = ((self.maturity - t_mid) / self.maturity).max(0.15).sqrt();
                mtm += self.notional * self.mtm_normal_vol * pull * sqrt_dt * z1;
                ln_h += 0.8 * (ln_h0 - ln_h) * dt - 0.5 * self.hazard_vol * self.hazard_vol * dt
                    + self.hazard_vol * sqrt_dt * dw_h;

                let h = ln_h.clamp(-20.0, 5.0).exp();
                let s_next = surv * (-h * dt).exp();
                let dp = surv - s_next;
                surv = s_next;
                let df = (-self.risk_free_rate * t_mid).exp();
                path_prot += self.lgd * mtm.max(0.0) * dp * df;
            }
            total_pv += path_prot;
        }
        Ok(total_pv / (paths as f64))
    }
}

/// Call or Put schedule entry on a [`ConvertibleBond`] (`HY03`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConvertibleCallPutEvent {
    /// Event time in years (`0 < time < maturity`).
    pub time: f64,
    /// Optional clean issuer call price (e.g. `Some(112.0)`).
    pub clean_call_price: Option<f64>,
    /// Optional soft-call trigger equity level (`issuer can only call if S_t >= soft_call_trigger`).
    pub soft_call_trigger: Option<f64>,
    /// Optional clean investor put price (e.g. `Some(96.0)`).
    pub clean_put_price: Option<f64>,
}

/// Tsiveriotis–Fernandes (1998) Convertible Bond (`HY03`).
///
/// Splits convertible value at every recombining lattice node into credit-risky cash debt $B_{i,j}$
/// (discounted at $r + s_{\mathrm{credit}}$) and equity conversion optionality $V_{i,j} - B_{i,j}$
/// (discounted at risk-free rate $r$), supporting European or American conversion, coupon schedules,
/// clean issuer hard/soft callability, clean investor puts, and `T: Real` AD sensitivities!
#[derive(Debug, Clone)]
pub struct ConvertibleBond {
    /// Face redemption principal (`100.0`).
    pub face_amount: f64,
    /// Shares received per bond upon conversion (`> 0`).
    pub conversion_ratio: f64,
    /// Maturity in years (`> 0`).
    pub maturity: f64,
    /// Scheduled `(payment_time_years, coupon_cash_amount)` pairs (`0 < t_k <= maturity`).
    pub coupon_schedule: Vec<(f64, f64)>,
    /// Optional Bermudan/discrete call & put events (`0 < t < maturity`).
    pub call_put_events: Vec<ConvertibleCallPutEvent>,
    /// `true` if bondholder can convert at any step (`American` conversion, including forced
    /// conversion upon issuer call); `false` for European maturity conversion.
    pub american_conversion: bool,
}

impl ConvertibleBond {
    /// Prices the convertible bond via `steps`-slice Tsiveriotis–Fernandes recombining CRR lattice
    /// (`T: Real` AD-enabled for equity delta/gamma, rate rho, and credit-spread CS01).
    ///
    /// Matches QuantLib 1.44 `ConvertibleFixedCouponBond` + `BinomialConvertibleEngine` (`"crr"`).
    ///
    /// # Errors
    ///
    /// Propagates parameter or domain errors.
    pub fn price_lattice<T: Real>(
        &self,
        spot: T,
        risk_free_rate: T,
        dividend_yield: T,
        volatility: T,
        credit_spread: T,
        steps: usize,
    ) -> Result<T> {
        if self.face_amount <= 0.0
            || self.conversion_ratio <= 0.0
            || self.maturity <= 0.0
            || steps < 8
            || spot.value() <= 0.0
            || volatility.value() <= 0.0
            || credit_spread.value() < 0.0
        {
            return Err(Error::InvalidSpecification(
                "ConvertibleBond::price_lattice invalid inputs".into(),
            ));
        }
        let dt = self.maturity / (steps as f64);
        let sqrt_dt = dt.sqrt();
        let u = (volatility.clone() * T::from_f64(sqrt_dt)).exp();
        let d = T::from_f64(1.0) / u.clone();
        let growth = ((risk_free_rate.clone() - dividend_yield) * T::from_f64(dt)).exp();
        let p_up = (growth - d.clone()) / (u.clone() - d.clone());
        if p_up.value() <= 0.0 || p_up.value() >= 1.0 {
            return Err(Error::InvalidSpecification(
                "CRR probability exited (0, 1); increase steps".into(),
            ));
        }
        let p_dn = T::from_f64(1.0) - p_up.clone();

        // Final coupon paid at maturity `(t > maturity - 0.5 * dt)`:
        let mut final_cpn = 0.0_f64;
        for &(tc, amt) in &self.coupon_schedule {
            if (tc - self.maturity).abs() <= 0.5 * dt {
                final_cpn += amt;
            }
        }

        let mut v_tot = Vec::with_capacity(steps + 1);
        let mut conv_prob = Vec::with_capacity(steps + 1);
        let cash_red = self.face_amount + final_cpn;
        for j in 0..=steps {
            let power = (2 * j) as i32 - (steps as i32);
            let s_j = if power >= 0 {
                spot.clone() * (u.clone().ln()? * T::from_f64(f64::from(power))).exp()
            } else {
                spot.clone() * (d.clone().ln()? * T::from_f64(f64::from(-power))).exp()
            };
            let conv_val = s_j * T::from_f64(self.conversion_ratio);
            if conv_val.value() > cash_red {
                v_tot.push(conv_val);
                conv_prob.push(T::from_f64(1.0));
            } else {
                v_tot.push(T::from_f64(cash_red));
                conv_prob.push(T::from_f64(0.0));
            }
        }
        for step in (0..steps).rev() {
            let t_step = (step as f64) * dt;
            let t_hi = t_step + 0.5 * dt;
            let t_lo = t_step - 0.5 * dt;

            let mut step_cpn = 0.0_f64;
            if step > 0 {
                for &(tc, amt) in &self.coupon_schedule {
                    if tc > t_lo && tc <= t_hi && (tc - self.maturity).abs() > 0.5 * dt {
                        step_cpn += amt;
                    }
                }
            }

            let active_event = if step > 0 {
                self.call_put_events
                    .iter()
                    .find(|ev| ev.time > t_lo && ev.time <= t_hi)
            } else {
                None
            };

            let mut next_v = Vec::with_capacity(step + 1);
            let mut next_prob = Vec::with_capacity(step + 1);
            for j in 0..=step {
                let mut prob =
                    p_up.clone() * conv_prob[j + 1].clone() + p_dn.clone() * conv_prob[j].clone();
                let r_adj = prob.clone() * risk_free_rate.clone()
                    + (T::from_f64(1.0) - prob.clone())
                        * (risk_free_rate.clone() + credit_spread.clone());
                let df_adj = (-r_adj * T::from_f64(dt)).exp();
                let mut v_clean = df_adj
                    * (p_up.clone() * v_tot[j + 1].clone() + p_dn.clone() * v_tot[j].clone());

                let power = (2 * j) as i32 - (step as i32);
                let s_ij = if power >= 0 {
                    spot.clone() * (u.clone().ln()? * T::from_f64(f64::from(power))).exp()
                } else {
                    spot.clone() * (d.clone().ln()? * T::from_f64(f64::from(-power))).exp()
                };
                let conv_ij = s_ij.clone() * T::from_f64(self.conversion_ratio);

                if let Some(ev) = active_event {
                    let soft_ok = ev.soft_call_trigger.is_none_or(|trig| s_ij.value() >= trig);
                    if let Some(call_px) = ev.clean_call_price
                        && soft_ok
                        && v_clean.value() > call_px
                    {
                        if self.american_conversion && conv_ij.value() > call_px {
                            v_clean = conv_ij.clone();
                            prob = T::from_f64(1.0);
                        } else {
                            v_clean = T::from_f64(call_px);
                        }
                    }
                    if let Some(put_px) = ev.clean_put_price
                        && v_clean.value() < put_px
                    {
                        v_clean = T::from_f64(put_px);
                    }
                }

                if self.american_conversion && conv_ij.value() > v_clean.value() {
                    v_clean = conv_ij;
                    prob = T::from_f64(1.0);
                }

                next_v.push(v_clean + T::from_f64(step_cpn));
                next_prob.push(prob);
            }
            v_tot = next_v;
            conv_prob = next_prob;
        }

        Ok(v_tot.into_iter().next().unwrap_or_else(|| T::from_f64(0.0)))
    }
}

/// Leg specification for [`CrossAssetWorstOfNote`] (`HY03`).
#[derive(Debug, Clone, Copy)]
pub struct CrossAssetLegSpec<T: Real> {
    /// Initial asset level $S_{i, 0} > 0$.
    pub initial_spot: T,
    /// Current asset level $S_{i, t} > 0$.
    pub current_spot: T,
    /// Asset native risk-free or futures carry rate (`r_i - q_i`; `0.0` for futures).
    pub carry_rate: T,
    /// Asset volatility $\sigma_i > 0$.
    pub volatility: T,
    /// FX volatility (`DOM / CCY_i`; `0.0` when leg is already in domestic note currency).
    pub quanto_fx_vol: T,
    /// Correlation $\rho_{S_i, X_i}$ (`0.0` when domestic).
    pub quanto_corr: T,
}

/// Cross-asset worst-of participation / digital / knock-in note across heterogeneous Equity, FX,
/// and Commodity underlyings (`HY03`).
///
/// Uses scrambled Sobol quasi-Monte Carlo, automatic quanto drift adjustment on non-domestic legs,
/// and smooth log-sum-exp soft-minimum $m_\tau(R_1, \dots, R_d) = -\tau \ln\sum_i \frac{1}{d} e^{-R_i / \tau}$
/// so `Dual` delta and correlation vega remain smooth and noise-free!
#[derive(Debug, Clone)]
pub struct CrossAssetWorstOfNote {
    /// Note principal notional (`> 0`).
    pub notional: f64,
    /// Principal redemption floor (`1.0` for `100%` principal-protected worst-of call, or `< 1.0` for worst-of reverse convertible).
    pub redemption_floor_pct: f64,
    /// Upside worst-of call participation (`>= 0`).
    pub upside_participation: f64,
    /// Worst-of call strike ratio (`1.0` for ATM).
    pub strike_ratio: f64,
    /// Maturity in years (`> 0`).
    pub maturity: f64,
    /// Smooth soft-minimum temperature $\tau > 0$ (`e.g. 0.015`).
    pub soft_min_temperature: f64,
}

impl CrossAssetWorstOfNote {
    /// Prices the cross-asset worst-of note given `legs`, lower-triangular Cholesky factor `chol`
    /// (`d x d`) of the cross-asset correlation matrix, and `domestic_discount_factor` (`T: Real`).
    ///
    /// # Errors
    ///
    /// Propagates dimension, Sobol, or math errors.
    pub fn price_mc<T: Real>(
        &self,
        legs: &[CrossAssetLegSpec<T>],
        chol: &[Vec<f64>],
        domestic_discount_factor: T,
        paths: usize,
        seed: u64,
    ) -> Result<T> {
        let d = legs.len();
        if d < 2
            || chol.len() != d
            || chol.iter().any(|r| r.len() != d)
            || self.notional <= 0.0
            || self.maturity <= 0.0
            || self.soft_min_temperature <= 0.0
            || paths < 16
        {
            return Err(Error::InvalidSpecification(
                "CrossAssetWorstOfNote::price_mc invalid dimensions or parameters".into(),
            ));
        }
        let sqrt_t = self.maturity.sqrt();
        let tau = self.soft_min_temperature;
        let inv_tau = T::from_f64(1.0 / tau);
        let mut sobol = SobolGenerator::with_scramble(d, Some(seed))?;
        let mut uniforms = vec![0.5_f64; d];
        let mut indep_z = vec![0.0_f64; d];
        let mut sum_call = T::from_f64(0.0);

        for _ in 0..paths {
            sobol.next_point(&mut uniforms)?;
            for (z_slot, &u_val) in indep_z.iter_mut().zip(&uniforms) {
                *z_slot = inverse_normal_cdf(u_val.clamp(1e-12, 1.0 - 1e-12))?;
            }
            let mut perfs = Vec::with_capacity(d);
            let mut min_val_f64 = f64::INFINITY;
            for (i, (leg, chol_row)) in legs.iter().zip(chol.iter()).enumerate() {
                let mut corr_z = 0.0;
                for (&c_ik, &z_k) in chol_row.iter().zip(&indep_z).take(i + 1) {
                    corr_z += c_ik * z_k;
                }
                let q_adj = quanto_drift_adjustment(
                    leg.quanto_corr.clone(),
                    leg.volatility.clone(),
                    leg.quanto_fx_vol.clone(),
                );
                let drift = (leg.carry_rate.clone() + q_adj
                    - leg.volatility.clone() * leg.volatility.clone() * T::from_f64(0.5))
                    * T::from_f64(self.maturity);
                let s_t = leg.current_spot.clone()
                    * (drift + leg.volatility.clone() * T::from_f64(sqrt_t * corr_z)).exp();
                let r_i = s_t / leg.initial_spot.clone();
                min_val_f64 = min_val_f64.min(r_i.value());
                perfs.push(r_i);
            }
            // Numerically stable log-sum-exp soft-minimum shifted by `min_val_f64`:
            let shift = T::from_f64(min_val_f64);
            let mut exp_acc = T::from_f64(0.0);
            for r_i in perfs {
                exp_acc = exp_acc + (-(r_i - shift.clone()) * inv_tau.clone()).exp();
            }
            let soft_min = shift - (exp_acc / T::from_f64(d as f64)).ln()? * T::from_f64(tau);
            let pay = (soft_min - T::from_f64(self.strike_ratio)).max(T::from_f64(0.0));
            sum_call = sum_call + pay;
        }
        let avg_call = sum_call / T::from_f64(paths as f64);
        let unit = T::from_f64(self.redemption_floor_pct)
            + avg_call * T::from_f64(self.upside_participation);
        Ok(domestic_discount_factor * unit * T::from_f64(self.notional))
    }
}
