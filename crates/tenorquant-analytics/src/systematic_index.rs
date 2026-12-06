//! Fixing-driven Excess-Return (`ER`) and Volatility-Target (`VT`) strategy indices, Strategy-Linked
//! Notes, and approved cross-asset systematic strategy templates (`AN06`, `RT09`, `FX06`, `CR07`,
//! `EQ07`, `CM07`).

use serde::{Deserialize, Serialize};
use tenorquant_core::{Currency, Date, DayCount, DayCountContext, Pcg64, Real, inverse_normal_cdf};
use tenorquant_market::{Error, OptionType, Result, black_price};

use crate::{StrategySignalRule, StrategyStepInput};

/// Current schema version for [`StrategyIndexSpec`].
pub const STRATEGY_INDEX_SCHEMA_VERSION: u32 = 1;

/// Versioned rulebook specification for a fixing-driven volatility-target strategy index (`AN06`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StrategyIndexSpec {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Stable strategy index identifier (e.g. `"HKEX.HSI.VT15"`).
    pub index_id: String,
    /// Human-readable index title.
    pub name: String,
    /// Denomination currency (e.g. `"HKD"` or `"USD"`).
    pub currency: Currency,
    /// Initial index base level (`100.0` or `1000.0`).
    pub base_level: f64,
    /// Annualised target volatility $\sigma_{\mathrm{target}} > 0$ (e.g. `0.15` for `15%`).
    pub target_volatility: f64,
    /// Rolling daily return window $W \ge 2$ used for realised volatility estimation.
    pub vol_window_days: usize,
    /// Trading-days-per-year annualisation factor (`252.0`).
    pub annualisation_factor: f64,
    /// Mandatory causal execution lag in business days (`>= 1` so $e_t$ never uses contemporaneous $r_t$).
    pub execution_lag_days: usize,
    /// Maximum exposure leverage cap $L_{\max} > 0$ (e.g. `1.50` for `150%`).
    pub max_leverage: f64,
    /// Initial exposure on `dates[0]` (`1.0` default).
    pub initial_exposure: f64,
    /// Minimum weight change $|e_t^* - e_{t-1}| > \tau$ required to trigger rebalancing (`>= 0`).
    pub no_trade_band: f64,
    /// Annualised index replication / management fee rate (`Act/365F`, e.g. `0.0050` for `50` bps).
    pub annual_fee_rate: f64,
}

impl StrategyIndexSpec {
    /// Validates parameters and strict causality (`execution_lag_days >= 1`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if invariants fail.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != STRATEGY_INDEX_SCHEMA_VERSION
            || self.index_id.trim().is_empty()
            || !self.base_level.is_finite()
            || self.base_level <= 0.0
            || !self.target_volatility.is_finite()
            || self.target_volatility <= 0.0
            || self.vol_window_days < 2
            || !self.annualisation_factor.is_finite()
            || self.annualisation_factor <= 0.0
            || self.execution_lag_days < 1
            || !self.max_leverage.is_finite()
            || self.max_leverage <= 0.0
            || !self.initial_exposure.is_finite()
            || self.initial_exposure < 0.0
            || !self.no_trade_band.is_finite()
            || self.no_trade_band < 0.0
            || !self.annual_fee_rate.is_finite()
            || self.annual_fee_rate < 0.0
        {
            return Err(Error::InvalidSpecification(format!(
                "invalid StrategyIndexSpec {:?} (requires execution_lag_days >= 1 and positive vol/base)",
                self.index_id
            )));
        }
        Ok(())
    }

    /// Parses and validates a [`StrategyIndexSpec`] from JSON text.
    ///
    /// # Errors
    ///
    /// Propagates JSON or invariant errors.
    pub fn from_json(text: &str) -> Result<Self> {
        let spec: Self =
            serde_json::from_str(text).map_err(|e| Error::InvalidSpecification(e.to_string()))?;
        spec.validate()?;
        Ok(spec)
    }

    /// Encodes this validated [`StrategyIndexSpec`] to JSON text.
    ///
    /// # Errors
    ///
    /// Propagates validation or serialization errors.
    pub fn to_json(&self) -> Result<String> {
        self.validate()?;
        serde_json::to_string(self).map_err(|e| Error::InvalidSpecification(e.to_string()))
    }
}

/// Daily settlement observation of front and deferred futures contracts used to construct a rolling
/// Excess-Return (`ER`) sub-index (`AN06`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RollingFuturesObservation {
    /// Trading date.
    pub date: Date,
    /// Official closing settlement of the front contract.
    pub front_price: f64,
    /// Official closing settlement of the next / deferred contract.
    pub next_price: f64,
    /// Post-close weight in `[0, 1]` allocated to `next_price` over `[date, next_date]`.
    pub next_weight_after_close: f64,
}

/// Fixing-driven output series of [`compute_volatility_target_index`] (`AN06`).
#[derive(Debug, Clone, PartialEq)]
pub struct VolatilityTargetIndexSeries {
    /// Chronological trading dates.
    pub dates: Vec<Date>,
    /// Underlying rolling Excess-Return (`ER`) sub-index levels (`len == dates.len()`).
    pub er_levels: Vec<f64>,
    /// Volatility-Target (`VT`) index levels (`len == dates.len()`).
    pub index_levels: Vec<f64>,
    /// Target exposure $e_t \in [0, L_{\max}]$ set at close of `dates[t]` (`len == dates.len()`).
    pub exposures: Vec<f64>,
    /// Lagged annualised realised volatility observed at `dates[t]` (`len == dates.len()`).
    pub realised_vols: Vec<f64>,
}

/// Computes the rolling Excess-Return (`ER`) futures sub-index from official settlement fixings (`AN06`).
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] if fewer than 2 observations are supplied, dates are
/// non-increasing, prices are non-positive, or roll weights exit `[0, 1]`.
pub fn compute_rolling_futures_er_index(
    observations: &[RollingFuturesObservation],
    base_level: f64,
) -> Result<(Vec<f64>, Vec<f64>)> {
    if observations.len() < 2 || !base_level.is_finite() || base_level <= 0.0 {
        return Err(Error::InvalidSpecification(
            "compute_rolling_futures_er_index requires >= 2 observations and base_level > 0".into(),
        ));
    }
    for (i, obs) in observations.iter().enumerate() {
        if !obs.front_price.is_finite()
            || obs.front_price <= 0.0
            || !obs.next_price.is_finite()
            || obs.next_price <= 0.0
            || !(0.0..=1.0).contains(&obs.next_weight_after_close)
            || (i > 0 && obs.date <= observations[i - 1].date)
        {
            return Err(Error::InvalidSpecification(
                "invalid date, price, or roll weight in RollingFuturesObservation".into(),
            ));
        }
    }
    let n = observations.len();
    let mut er_levels = Vec::with_capacity(n);
    let mut er_returns = Vec::with_capacity(n);
    er_levels.push(base_level);
    er_returns.push(0.0);
    for t in 1..n {
        let prev = &observations[t - 1];
        let curr = &observations[t];
        let w2 = prev.next_weight_after_close;
        let w1 = 1.0 - w2;
        let r1 = (curr.front_price - prev.front_price) / prev.front_price;
        let r2 = (curr.next_price - prev.next_price) / prev.next_price;
        let r_er = w1 * r1 + w2 * r2;
        er_returns.push(r_er);
        er_levels.push(er_levels[t - 1] * (1.0 + r_er));
    }
    Ok((er_levels, er_returns))
}

/// Reproduces a fixing-driven Volatility-Target (`VT`) index (such as an HKEX HSI-futures 15%
/// volatility-target index) from [`RollingFuturesObservation`]s and [`StrategyIndexSpec`] (`AN06`).
///
/// # Errors
///
/// Propagates validation or observation errors.
pub fn compute_volatility_target_index(
    spec: &StrategyIndexSpec,
    observations: &[RollingFuturesObservation],
) -> Result<VolatilityTargetIndexSeries> {
    spec.validate()?;
    let (er_levels, er_returns) = compute_rolling_futures_er_index(observations, spec.base_level)?;
    let n = observations.len();
    let mut index_levels = Vec::with_capacity(n);
    let mut exposures = Vec::with_capacity(n);
    let mut realised_vols = Vec::with_capacity(n);

    index_levels.push(spec.base_level);
    exposures.push(spec.initial_exposure.min(spec.max_leverage));
    realised_vols.push(spec.target_volatility);

    let w = spec.vol_window_days;
    for t in 1..n {
        let dt_yr = DayCount::Act365F.year_fraction(
            observations[t - 1].date,
            observations[t].date,
            DayCountContext::default(),
        )?;
        let exp_prev = exposures[t - 1];
        let next_lvl =
            index_levels[t - 1] * (1.0 + exp_prev * er_returns[t] - spec.annual_fee_rate * dt_yr);
        index_levels.push(next_lvl);

        // Causal observation cutoff `obs_end = t - execution_lag_days`
        let rv = if t >= spec.execution_lag_days && (t - spec.execution_lag_days) >= w {
            let obs_end = t - spec.execution_lag_days;
            let slice = &er_returns[(obs_end + 1 - w)..=obs_end];
            let mean = slice.iter().sum::<f64>() / (w as f64);
            let var = slice.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / ((w - 1) as f64);
            (spec.annualisation_factor * var).sqrt()
        } else {
            spec.target_volatility
        };
        realised_vols.push(rv);
        let raw_exp = (spec.target_volatility / rv.max(1e-4)).min(spec.max_leverage);
        let next_exp = if (raw_exp - exp_prev).abs() <= spec.no_trade_band {
            exp_prev
        } else {
            raw_exp
        };
        exposures.push(next_exp);
    }

    Ok(VolatilityTargetIndexSeries {
        dates: observations.iter().map(|o| o.date).collect(),
        er_levels,
        index_levels,
        exposures,
        realised_vols,
    })
}

/// Principal-protected or participation note linked to a [`StrategyIndexSpec`] (`AN06`).
#[derive(Debug, Clone)]
pub struct StrategyLinkedNote {
    /// Note face notional (`> 0`).
    pub notional: f64,
    /// Principal protection floor (`1.0` for `100%` principal protection).
    pub redemption_floor_pct: f64,
    /// Upside call participation (`> 0`, e.g. `1.10` for `110%`).
    pub participation: f64,
    /// Call strike ratio $K / I_0 > 0$ (`1.0` for ATM).
    pub strike_ratio: f64,
    /// Maturity in years (`> 0`).
    pub maturity: f64,
    /// Target volatility $\sigma_{\mathrm{target}} > 0$ of the referenced strategy index.
    pub target_volatility: f64,
    /// Annualised index fee rate $c_{\mathrm{fee}} \ge 0$ (`Act/365F`).
    pub annual_fee_rate: f64,
}

impl StrategyLinkedNote {
    /// Closed-form Black-76 valuation of the Strategy-Linked Note (`T: Real` AD-enabled).
    ///
    /// Because the underlying Excess-Return futures index is zero-cost under $\mathbb{Q}$, the
    /// index fee rate $c_{\mathrm{fee}}$ acts as a deterministic forward drag
    /// $F_I(T) / I_0 = e^{-c_{\mathrm{fee}} T}$ while the dynamic vol-target overlay anchors
    /// implied volatility at $\sigma_{\mathrm{target}}$.
    ///
    /// # Errors
    ///
    /// Propagates validation or Black-76 errors.
    pub fn price_analytical<T: Real>(&self, discount_factor: T) -> Result<T> {
        if self.notional <= 0.0
            || self.redemption_floor_pct < 0.0
            || self.participation < 0.0
            || self.strike_ratio <= 0.0
            || self.maturity <= 0.0
            || self.target_volatility <= 0.0
            || self.annual_fee_rate < 0.0
        {
            return Err(Error::InvalidSpecification(
                "StrategyLinkedNote invalid parameters".into(),
            ));
        }
        let fwd_ratio = T::from_f64((-self.annual_fee_rate * self.maturity).exp());
        let call_unit = black_price(
            fwd_ratio,
            T::from_f64(self.strike_ratio),
            discount_factor.clone(),
            T::from_f64(self.target_volatility),
            T::from_f64(self.maturity),
            OptionType::Call,
        )?;
        let bond = discount_factor * T::from_f64(self.notional * self.redemption_floor_pct);
        Ok(bond + call_unit * T::from_f64(self.notional * self.participation))
    }

    /// Independent path-by-path Monte Carlo simulation of the dynamic vol-targeting rule on a
    /// regime-switching / stochastic-volatility underlying futures process (`AN06` cross-check).
    ///
    /// # Errors
    ///
    /// Propagates validation or RNG errors.
    pub fn price_mc_vol_control(
        &self,
        config: &VolControlMcConfig,
        discount_factor: f64,
    ) -> Result<f64> {
        if config.initial_underlying_vol <= 0.0
            || config.vol_of_vol < 0.0
            || config.steps < 20
            || config.max_leverage <= 0.0
            || config.paths < 16
        {
            return Err(Error::InvalidSpecification(
                "StrategyLinkedNote::price_mc_vol_control invalid simulation inputs".into(),
            ));
        }
        let dt = self.maturity / (config.steps as f64);
        let sqrt_dt = dt.sqrt();
        let window = 10usize;
        let ann = 1.0 / dt;
        let mut payoff_sum = 0.0;

        for p in 0..config.paths {
            let mut rng = Pcg64::for_path(config.seed, p as u64, 2 * config.steps);
            let mut log_vol = config.initial_underlying_vol.ln();
            let log_vol_mean = config.initial_underlying_vol.ln();
            let mut vt_ratio = 1.0_f64;
            let mut exp_cur =
                (self.target_volatility / config.initial_underlying_vol).min(config.max_leverage);
            let mut er_rets = Vec::with_capacity(config.steps);

            for step in 0..config.steps {
                let z_s = inverse_normal_cdf(rng.next_open_u01())?;
                let z_v = inverse_normal_cdf(rng.next_open_u01())?;
                let sigma_t = log_vol.exp();
                let r_er = sigma_t * sqrt_dt * z_s;
                er_rets.push(r_er);

                vt_ratio *= 1.0 + exp_cur * r_er - self.annual_fee_rate * dt;

                // Ornstein-Uhlenbeck log-vol evolution for next step
                log_vol += 2.0 * (log_vol_mean - log_vol) * dt + config.vol_of_vol * sqrt_dt * z_v;

                // 1-step lagged realised volatility (`step >= window`)
                if step >= window {
                    let slice = &er_rets[(step - window)..step];
                    let mean = slice.iter().sum::<f64>() / (window as f64);
                    let var = slice.iter().map(|x| (x - mean).powi(2)).sum::<f64>()
                        / ((window - 1) as f64);
                    let rv = (ann * var).sqrt();
                    exp_cur = (self.target_volatility / rv.max(1e-4)).min(config.max_leverage);
                }
            }
            let call_pay = (vt_ratio - self.strike_ratio).max(0.0);
            payoff_sum +=
                self.notional * (self.redemption_floor_pct + self.participation * call_pay);
        }
        Ok(discount_factor * (payoff_sum / (config.paths as f64)))
    }
}

/// Monte Carlo configuration for [`StrategyLinkedNote::price_mc_vol_control`] (`AN06`).
#[derive(Debug, Clone, Copy)]
pub struct VolControlMcConfig {
    /// Initial underlying annualised volatility (`> 0`).
    pub initial_underlying_vol: f64,
    /// Log-volatility Ornstein–Uhlenbeck vol-of-vol (`>= 0`).
    pub vol_of_vol: f64,
    /// Number of monitoring steps (`>= 20`).
    pub steps: usize,
    /// Exposure leverage cap (`> 0`).
    pub max_leverage: f64,
    /// Number of Monte Carlo paths (`>= 16`).
    pub paths: usize,
    /// Deterministic RNG seed.
    pub seed: u64,
}

// ---------------------------------------------------------------------------
// Approved Cross-Asset Systematic Strategy Signal Templates (`RT09/FX06/CR07/EQ07/CM07`)
// ---------------------------------------------------------------------------

/// `RT09` systematic rates duration-normalised carry + roll-down template (`StrategySignalRule`).
#[derive(Debug, Clone)]
pub struct RatesCarryRollSignalRule {
    /// Modified duration per tradable rate/bond instrument (`len == n_assets`, `> 0`).
    pub durations: Vec<f64>,
    /// Maximum portfolio duration-weighted gross leverage.
    pub target_gross_leverage: f64,
}

impl StrategySignalRule for RatesCarryRollSignalRule {
    fn target_weights(&self, step: &StrategyStepInput<'_>) -> Result<Vec<f64>> {
        let n = step.asset_prices.len();
        if self.durations.len() != n || self.durations.iter().any(|&d| d <= 0.0) {
            return Err(Error::InvalidSpecification(
                "RatesCarryRollSignalRule durations must be positive and match asset count".into(),
            ));
        }
        let mut scores = Vec::with_capacity(n);
        let mut abs_sum = 0.0;
        for i in 0..n {
            let carry_yield = step.asset_carry_flows[i] / step.asset_prices[i].max(1e-12);
            let s = carry_yield / self.durations[i];
            abs_sum += s.abs();
            scores.push(s);
        }
        if abs_sum <= 1e-14 {
            return Ok(vec![0.0; n]);
        }
        let scale = self.target_gross_leverage / abs_sum;
        Ok(scores.into_iter().map(|s| s * scale).collect())
    }
}

/// `FX06` systematic G10/EM FX carry + time-series momentum basket template (`StrategySignalRule`).
#[derive(Debug, Clone, Copy)]
pub struct FxCarryMomentumSignalRule {
    /// Momentum lookback in rebalance steps (`>= 1`).
    pub lookback_steps: usize,
    /// Weight in `[0, 1]` placed on interest-rate carry vs spot momentum (`1 - carry_blend`).
    pub carry_blend: f64,
    /// Target gross leverage (`sum |w_i|`).
    pub gross_leverage: f64,
    /// If `true`, demeans cross-sectional scores so weights sum to `0.0` (USD-neutral basket).
    pub dollar_neutral: bool,
}

impl StrategySignalRule for FxCarryMomentumSignalRule {
    fn target_weights(&self, step: &StrategyStepInput<'_>) -> Result<Vec<f64>> {
        let n = step.asset_prices.len();
        if !(0.0..=1.0).contains(&self.carry_blend) || self.gross_leverage <= 0.0 {
            return Err(Error::InvalidSpecification(
                "FxCarryMomentumSignalRule requires carry_blend in [0, 1] and gross_leverage > 0"
                    .into(),
            ));
        }
        if n == 0 || step.step_index < self.lookback_steps {
            return Ok(vec![0.0; n]);
        }
        let past = &step.price_history_to_date[step.step_index - self.lookback_steps];
        let mut scores = Vec::with_capacity(n);
        for (i, &p0) in past.iter().enumerate().take(n) {
            let mom = (step.asset_prices[i] - p0.max(1e-12)) / p0.max(1e-12);
            let carry = step.asset_carry_flows[i] / step.asset_prices[i].max(1e-12);
            scores.push(self.carry_blend * carry + (1.0 - self.carry_blend) * mom);
        }
        if self.dollar_neutral && n > 1 {
            let mean = scores.iter().sum::<f64>() / (n as f64);
            for s in &mut scores {
                *s -= mean;
            }
        }
        let abs_sum: f64 = scores.iter().map(|s| s.abs()).sum();
        if abs_sum <= 1e-14 {
            return Ok(vec![0.0; n]);
        }
        let scale = self.gross_leverage / abs_sum;
        Ok(scores.into_iter().map(|s| s * scale).collect())
    }
}

/// `CR07` systematic credit index carry/roll template with drawdown/volatility risk-off filter (`StrategySignalRule`).
#[derive(Debug, Clone, Copy)]
pub struct CreditRollCarrySignalRule {
    /// Lookback window in steps for credit return drawdown check (`>= 1`).
    pub risk_window_steps: usize,
    /// Maximum tolerated lookback loss (`> 0`, e.g. `0.025`); halves credit exposure when breached.
    pub drawdown_filter_threshold: f64,
    /// Base notional weight per credit index leg when risk-on.
    pub base_leverage: f64,
}

impl StrategySignalRule for CreditRollCarrySignalRule {
    fn target_weights(&self, step: &StrategyStepInput<'_>) -> Result<Vec<f64>> {
        let n = step.asset_prices.len();
        if n == 0 || self.base_leverage <= 0.0 || self.drawdown_filter_threshold <= 0.0 {
            return Err(Error::InvalidSpecification(
                "CreditRollCarrySignalRule invalid parameters".into(),
            ));
        }
        let per_leg = self.base_leverage / (n as f64);
        let mut weights = vec![per_leg; n];
        if step.step_index >= self.risk_window_steps && self.risk_window_steps > 0 {
            let past = &step.price_history_to_date[step.step_index - self.risk_window_steps];
            for (i, &p0) in past.iter().enumerate().take(n) {
                let ret = (step.asset_prices[i] - p0.max(1e-12)) / p0.max(1e-12);
                if ret < -self.drawdown_filter_threshold {
                    weights[i] *= 0.5;
                }
            }
        }
        Ok(weights)
    }
}

/// `EQ07` inverse-realised-volatility equity futures allocation template (`StrategySignalRule`).
#[derive(Debug, Clone, Copy)]
pub struct EquityVolTargetRollRule {
    /// Lookback window in rebalance steps (`>= 2`).
    pub vol_window_steps: usize,
    /// Annualisation factor (`252.0` for daily steps, `52.0` for weekly).
    pub annualisation_factor: f64,
    /// Target portfolio volatility (`> 0`).
    pub target_volatility: f64,
    /// Gross leverage cap (`> 0`).
    pub max_leverage: f64,
}

impl StrategySignalRule for EquityVolTargetRollRule {
    fn target_weights(&self, step: &StrategyStepInput<'_>) -> Result<Vec<f64>> {
        let n = step.asset_prices.len();
        if self.vol_window_steps < 2
            || self.annualisation_factor <= 0.0
            || self.target_volatility <= 0.0
            || self.max_leverage <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "EquityVolTargetRollRule invalid parameters".into(),
            ));
        }
        if n == 0 {
            return Ok(Vec::new());
        }
        if step.step_index < self.vol_window_steps {
            let eq = (1.0 / (n as f64)).min(self.max_leverage / (n as f64));
            return Ok(vec![eq; n]);
        }
        let w = self.vol_window_steps;
        let start = step.step_index - w;
        let mut inv_vols = Vec::with_capacity(n);
        for asset in 0..n {
            let mut rets = Vec::with_capacity(w);
            for k in (start + 1)..=step.step_index {
                let p_prev = step.price_history_to_date[k - 1][asset].max(1e-12);
                let p_cur = step.price_history_to_date[k][asset];
                rets.push((p_cur - p_prev) / p_prev);
            }
            let mean = rets.iter().sum::<f64>() / (w as f64);
            let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / ((w - 1) as f64);
            let rv = (self.annualisation_factor * var).sqrt().max(1e-3);
            inv_vols.push(self.target_volatility / rv);
        }
        let per_asset_scale = 1.0 / (n as f64);
        let mut weights: Vec<f64> = inv_vols.into_iter().map(|v| v * per_asset_scale).collect();
        let gross: f64 = weights.iter().sum();
        if gross > self.max_leverage {
            let cap_scale = self.max_leverage / gross;
            for wt in &mut weights {
                *wt *= cap_scale;
            }
        }
        Ok(weights)
    }
}

/// `CM07` cross-sectional commodity backwardation / roll-yield signal template (`StrategySignalRule`).
///
/// Goes long backwardated commodities (`asset_carry_flows[i] > 0`) and short contango commodities
/// (`asset_carry_flows[i] < 0`), normalized to `gross_leverage`.
#[derive(Debug, Clone, Copy)]
pub struct CommodityRollYieldSignalRule {
    /// Target gross leverage $\sum_i |w_i|$ (`> 0`).
    pub gross_leverage: f64,
}

impl StrategySignalRule for CommodityRollYieldSignalRule {
    fn target_weights(&self, step: &StrategyStepInput<'_>) -> Result<Vec<f64>> {
        let n = step.asset_prices.len();
        if self.gross_leverage <= 0.0 {
            return Err(Error::InvalidSpecification(
                "CommodityRollYieldSignalRule requires gross_leverage > 0".into(),
            ));
        }
        if n == 0 {
            return Ok(Vec::new());
        }
        let mut signals = Vec::with_capacity(n);
        let mut abs_sum = 0.0;
        for i in 0..n {
            let ry = step.asset_carry_flows[i] / step.asset_prices[i].max(1e-12);
            abs_sum += ry.abs();
            signals.push(ry);
        }
        if abs_sum <= 1e-14 {
            return Ok(vec![0.0; n]);
        }
        let scale = self.gross_leverage / abs_sum;
        Ok(signals.into_iter().map(|s| s * scale).collect())
    }
}
