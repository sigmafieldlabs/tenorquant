//! Self-financing strategy backtest and multi-path simulation engine with causal signal gating,
//! transaction-cost / no-trade-band accounting, and Bailey–López de Prado (2014) Deflated Sharpe
//! Ratio diagnostics (`AN06`).

use tenorquant_core::{Date, DayCount, DayCountContext, Real, inverse_normal_cdf, parallel};
use tenorquant_market::{Error, Result};

/// Strictly causal state view presented to a [`StrategySignalRule`] on rebalance date `date` (`AN06`).
pub struct StrategyStepInput<'a> {
    /// Current observation / rebalance date.
    pub date: Date,
    /// Step index along the path (`0..dates.len()`).
    pub step_index: usize,
    /// Clean mark-to-market unit prices of the tradable instruments at `date`.
    pub asset_prices: &'a [f64],
    /// Historical prices observed up through `step_index` (`len == step_index + 1`), guaranteeing
    /// strict causality (no future steps are accessible).
    pub price_history_to_date: &'a [Vec<f64>],
    /// Cash / coupon / carry distributions paid per unit holding on `date`.
    pub asset_carry_flows: &'a [f64],
    /// Pre-rebalance portfolio weights $w_i = q_{i, t^-} P_{i, t} / \mathrm{NAV}_t$.
    pub current_weights: &'a [f64],
    /// Current Net Asset Value (`NAV_t`) before rebalancing costs.
    pub current_nav: f64,
    /// Annualised cash funding / deposit rate over the upcoming period.
    pub cash_rate: f64,
}

/// Causal target-weight rule mapping [`StrategyStepInput`] to target portfolio weights (`AN06`).
pub trait StrategySignalRule: Send + Sync {
    /// Computes target notional weights $w_i^*$ (`q_i^* = w_i^* * NAV / P_i`) for each tradable asset.
    ///
    /// # Errors
    ///
    /// Returns an error if signal computation fails.
    fn target_weights(&self, step: &StrategyStepInput<'_>) -> Result<Vec<f64>>;
}

/// Constant-weight rebalancing strategy (`AN06`).
#[derive(Debug, Clone)]
pub struct FixedWeightRebalanceRule {
    /// Target portfolio weights per asset.
    pub weights: Vec<f64>,
}

impl StrategySignalRule for FixedWeightRebalanceRule {
    fn target_weights(&self, step: &StrategyStepInput<'_>) -> Result<Vec<f64>> {
        if self.weights.len() != step.asset_prices.len() {
            return Err(Error::InvalidSpecification(
                "FixedWeightRebalanceRule weight dimension mismatch".into(),
            ));
        }
        Ok(self.weights.clone())
    }
}

/// Cross-sectional time-series momentum + carry signal rule (`AN06`).
#[derive(Debug, Clone, Copy)]
pub struct MomentumCarrySignalRule {
    /// Lookback window in steps (`>= 1`).
    pub lookback_steps: usize,
    /// Gross leverage cap $\sum_i |w_i| \le L$.
    pub gross_leverage: f64,
}

impl StrategySignalRule for MomentumCarrySignalRule {
    fn target_weights(&self, step: &StrategyStepInput<'_>) -> Result<Vec<f64>> {
        let n_assets = step.asset_prices.len();
        if step.step_index < self.lookback_steps || n_assets == 0 {
            return Ok(vec![0.0; n_assets]);
        }
        let past = &step.price_history_to_date[step.step_index - self.lookback_steps];
        let mut raw = Vec::with_capacity(n_assets);
        let mut abs_sum = 0.0_f64;
        for (i, &past_p) in past.iter().enumerate().take(n_assets) {
            let p0 = past_p.max(1e-12);
            let mom = (step.asset_prices[i] - p0) / p0;
            let carry_sig = step.asset_carry_flows[i] / step.asset_prices[i].max(1e-12);
            let score = mom + carry_sig;
            abs_sum += score.abs();
            raw.push(score);
        }
        if abs_sum <= 1e-14 {
            return Ok(vec![0.0; n_assets]);
        }
        let scale = self.gross_leverage / abs_sum;
        Ok(raw.into_iter().map(|s| s * scale).collect())
    }
}

/// Transaction-cost, ticket-fee, and no-trade-band execution model (`AN06`).
#[derive(Debug, Clone)]
pub struct StrategyCostModel {
    /// Proportional half-spread execution cost in basis points of traded notional per asset (`len == n_assets`).
    pub half_spread_bps: Vec<f64>,
    /// Fixed ticket fee charged per asset whose traded quantity is non-zero (`>= 0`).
    pub fixed_ticket_fee: f64,
    /// Minimum weight deviation $|w_i^* - w_i| > \tau$ required to trigger rebalancing (`0.0` = always rebalance).
    pub no_trade_weight_band: f64,
}

/// One historical or Monte-Carlo-simulated multi-asset price/carry/funding path (`AN06`).
#[derive(Debug, Clone)]
pub struct StrategyPath {
    /// Strictly ascending observation dates (`len == T >= 2`).
    pub dates: Vec<Date>,
    /// Asset prices `[step][asset]` (`T x N`, strictly positive).
    pub prices: Vec<Vec<f64>>,
    /// Per-unit carry/coupon distributions paid on `dates[step]` `[step][asset]` (`T x N`).
    pub carry_flows: Vec<Vec<f64>>,
    /// Annualised cash interest rate on `dates[step]` (`len == T`).
    pub cash_rates: Vec<f64>,
}

/// Complete performance, drawdown, attribution, and Bailey–López de Prado Deflated Sharpe report (`AN06`).
#[derive(Debug, Clone, PartialEq)]
pub struct StrategyPerformanceReport {
    /// Initial capital (`NAV_0`).
    pub initial_nav: f64,
    /// Terminal Net Asset Value (`NAV_T`).
    pub terminal_nav: f64,
    /// Time series of Net Asset Value along `dates`.
    pub nav_series: Vec<f64>,
    /// Cumulative total return `(terminal_nav / initial_nav) - 1`.
    pub total_return: f64,
    /// Annualised geometric excess return.
    pub annualised_return: f64,
    /// Annualised return volatility.
    pub annualised_volatility: f64,
    /// Annualised Sharpe ratio (excess over `cash_rates`).
    pub sharpe_ratio: f64,
    /// Probabilistic / Deflated Sharpe Ratio (`DSR` in `[0, 1]`, Bailey & López de Prado 2014)
    /// adjusting for sample skewness, kurtosis, track-record length, and `num_independent_trials`.
    pub deflated_sharpe_ratio: f64,
    /// Maximum peak-to-trough fractional drawdown in `[0, 1]`.
    pub max_drawdown: f64,
    /// Sample skewness of step excess returns.
    pub skewness: f64,
    /// Sample excess kurtosis ($\hat{\kappa} - 3$) of step excess returns.
    pub excess_kurtosis: f64,
    /// Cumulative two-way traded notional divided by average NAV.
    pub total_turnover: f64,
    /// Cumulative proportional + ticket execution costs paid.
    pub total_transaction_costs: f64,
    /// Cumulative interest earned (or paid when leveraged) on the cash account.
    pub total_funding_interest: f64,
    /// Cumulative carry/coupon distributions collected.
    pub total_carry_pnl: f64,
    /// Cumulative clean price-change MTM P&L.
    pub total_price_mtm_pnl: f64,
    /// Maximum absolute self-financing accounting residual `|NAV_T - NAV_0 - PricePnL - CarryPnL - Funding + Costs|`.
    pub accounting_residual: f64,
}

/// Runs a self-financing [`StrategySignalRule`] along one [`StrategyPath`] (`AN06`).
///
/// Enforces strict causality (`price_history_to_date` slices `0..=t`), exact cash-account funding,
/// transaction-cost deduction, and zero P&L leakage (`accounting_residual < 1e-9`).
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] on dimension mismatches, non-ascending dates, non-positive
/// prices, or negative `initial_nav`.
pub fn run_strategy_single_path(
    rule: &dyn StrategySignalRule,
    path: &StrategyPath,
    cost_model: &StrategyCostModel,
    initial_nav: f64,
    num_independent_trials: usize,
) -> Result<StrategyPerformanceReport> {
    let n_steps = path.dates.len();
    if n_steps < 2
        || path.prices.len() != n_steps
        || path.carry_flows.len() != n_steps
        || path.cash_rates.len() != n_steps
        || !initial_nav.is_finite()
        || initial_nav <= 0.0
        || path.dates.windows(2).any(|w| w[0] >= w[1])
    {
        return Err(Error::InvalidSpecification(
            "run_strategy_single_path requires >= 2 ascending dates, matching slices, and initial_nav > 0"
                .into(),
        ));
    }
    let n_assets = path.prices[0].len();
    if n_assets == 0
        || cost_model.half_spread_bps.len() != n_assets
        || path
            .prices
            .iter()
            .any(|r| r.len() != n_assets || r.iter().any(|&p| !p.is_finite() || p <= 0.0))
        || path.carry_flows.iter().any(|r| r.len() != n_assets)
    {
        return Err(Error::InvalidSpecification(
            "StrategyPath asset dimensions must match cost_model and prices must be positive"
                .into(),
        ));
    }

    let dc = DayCount::Act365F;
    let mut holdings = vec![0.0_f64; n_assets];
    let mut cash = initial_nav;
    let mut nav_series = Vec::with_capacity(n_steps);
    let mut step_excess_returns = Vec::with_capacity(n_steps - 1);
    let mut step_dts = Vec::with_capacity(n_steps - 1);

    let mut total_costs = 0.0_f64;
    let mut total_funding = 0.0_f64;
    let mut total_carry = 0.0_f64;
    let mut total_price_mtm = 0.0_f64;
    let mut total_traded_notional = 0.0_f64;
    let mut nav_sum = 0.0_f64;

    for t in 0..n_steps {
        let prices_t = &path.prices[t];
        let carry_t = if t == 0 {
            vec![0.0; n_assets]
        } else {
            path.carry_flows[t].clone()
        };

        let nav_prev = if t > 0 {
            nav_series[t - 1]
        } else {
            initial_nav
        };
        let mut rf_return = 0.0_f64;

        if t > 0 {
            let dt =
                dc.year_fraction(path.dates[t - 1], path.dates[t], DayCountContext::default())?;
            step_dts.push(dt);
            rf_return = path.cash_rates[t - 1] * dt;
            let interest = cash * rf_return;
            cash += interest;
            total_funding += interest;

            let mut step_carry = 0.0_f64;
            let mut step_mtm = 0.0_f64;
            for i in 0..n_assets {
                step_carry += holdings[i] * carry_t[i];
                step_mtm += holdings[i] * (prices_t[i] - path.prices[t - 1][i]);
            }
            cash += step_carry;
            total_carry += step_carry;
            total_price_mtm += step_mtm;
        }

        let pos_val: f64 = holdings.iter().zip(prices_t).map(|(q, p)| q * p).sum();
        let nav_pre_cost = cash + pos_val;
        if nav_pre_cost <= 0.0 {
            return Err(Error::InvalidSpecification(
                "strategy NAV became non-positive".into(),
            ));
        }

        let cur_weights: Vec<f64> = holdings
            .iter()
            .zip(prices_t)
            .map(|(q, p)| (q * p) / nav_pre_cost)
            .collect();

        // Rebalance on all non-terminal steps (t < n_steps - 1) using strictly causal slice `0..=t`
        let mut step_cost = 0.0_f64;
        if t + 1 < n_steps {
            let input = StrategyStepInput {
                date: path.dates[t],
                step_index: t,
                asset_prices: prices_t,
                price_history_to_date: &path.prices[..=t],
                asset_carry_flows: &carry_t,
                current_weights: &cur_weights,
                current_nav: nav_pre_cost,
                cash_rate: path.cash_rates[t],
            };
            let target_w = rule.target_weights(&input)?;
            if target_w.len() != n_assets {
                return Err(Error::InvalidSpecification(
                    "StrategySignalRule returned mismatched target_weights length".into(),
                ));
            }

            for i in 0..n_assets {
                if (target_w[i] - cur_weights[i]).abs() > cost_model.no_trade_weight_band {
                    let target_q = (target_w[i] * nav_pre_cost) / prices_t[i];
                    let dq = target_q - holdings[i];
                    let traded_ntl = dq.abs() * prices_t[i];
                    if traded_ntl > 1e-12 {
                        let c_i = traded_ntl * (cost_model.half_spread_bps[i] * 1e-4)
                            + cost_model.fixed_ticket_fee;
                        cash -= dq * prices_t[i] + c_i;
                        holdings[i] = target_q;
                        step_cost += c_i;
                        total_traded_notional += traded_ntl;
                    }
                }
            }
            total_costs += step_cost;
        }

        let nav_post = cash
            + holdings
                .iter()
                .zip(prices_t)
                .map(|(q, p)| q * p)
                .sum::<f64>();
        nav_series.push(nav_post);
        nav_sum += nav_post;

        if t > 0 {
            let raw_ret = (nav_post - nav_prev) / nav_prev;
            step_excess_returns.push(raw_ret - rf_return);
        }
    }

    let terminal_nav = *nav_series.last().unwrap_or(&initial_nav);
    let total_return = terminal_nav / initial_nav - 1.0;
    let total_years: f64 = step_dts.iter().sum::<f64>().max(1e-8);
    let annualised_return = (terminal_nav / initial_nav).powf(1.0 / total_years) - 1.0;

    let m = step_excess_returns.len() as f64;
    let mean_ex = step_excess_returns.iter().sum::<f64>() / m;
    let steps_per_year = m / total_years;
    let var_ex = if step_excess_returns.len() > 1 {
        step_excess_returns
            .iter()
            .map(|r| (r - mean_ex) * (r - mean_ex))
            .sum::<f64>()
            / (m - 1.0)
    } else {
        0.0
    };
    let std_ex = var_ex.sqrt();
    let annualised_vol = std_ex * steps_per_year.sqrt();
    let sharpe_non_ann = if std_ex > 1e-14 {
        mean_ex / std_ex
    } else {
        0.0
    };
    let sharpe_ratio = sharpe_non_ann * steps_per_year.sqrt();

    let (skewness, excess_kurtosis) = if std_ex > 1e-14 && step_excess_returns.len() > 3 {
        let m3 = step_excess_returns
            .iter()
            .map(|r| ((r - mean_ex) / std_ex).powi(3))
            .sum::<f64>()
            / m;
        let m4 = step_excess_returns
            .iter()
            .map(|r| ((r - mean_ex) / std_ex).powi(4))
            .sum::<f64>()
            / m;
        (m3, m4 - 3.0)
    } else {
        (0.0, 0.0)
    };

    // Bailey & López de Prado (2014) Deflated Sharpe Ratio:
    // Expected max non-annualised Sharpe under N independent trials ~ sqrt(1/(m-1)) * ((1-gamma)*Phi^{-1}(1-1/N) + gamma*Phi^{-1}(1-1/(N*e)))
    let sr_star = if num_independent_trials <= 1 {
        0.0
    } else {
        let euler_gamma = 0.577_215_664_901_532_9_f64;
        let nf = num_independent_trials as f64;
        let q1 = inverse_normal_cdf((1.0 - 1.0 / nf).clamp(0.5, 1.0 - 1e-12)).unwrap_or(0.0);
        let q2 =
            inverse_normal_cdf((1.0 - 1.0 / (nf * std::f64::consts::E)).clamp(0.5, 1.0 - 1e-12))
                .unwrap_or(0.0);
        ((1.0 - euler_gamma) * q1 + euler_gamma * q2) / (m - 1.0).max(1.0).sqrt()
    };
    let dsr_denom = (1.0 - skewness * sharpe_non_ann
        + 0.25 * (excess_kurtosis + 2.0) * sharpe_non_ann * sharpe_non_ann)
        .max(1e-12)
        .sqrt();
    let dsr_z = ((sharpe_non_ann - sr_star) * (m - 1.0).max(1.0).sqrt()) / dsr_denom;
    let deflated_sharpe_ratio = dsr_z.normal_cdf();

    let mut peak = initial_nav;
    let mut max_dd = 0.0_f64;
    for &nav in &nav_series {
        if nav > peak {
            peak = nav;
        }
        let dd = (peak - nav) / peak;
        if dd > max_dd {
            max_dd = dd;
        }
    }

    let avg_nav = (nav_sum / (n_steps as f64)).max(1e-12);
    let total_turnover = total_traded_notional / avg_nav;
    let reconstructed_nav =
        initial_nav + total_price_mtm + total_carry + total_funding - total_costs;
    let accounting_residual = (terminal_nav - reconstructed_nav).abs();

    Ok(StrategyPerformanceReport {
        initial_nav,
        terminal_nav,
        nav_series,
        total_return,
        annualised_return,
        annualised_volatility: annualised_vol,
        sharpe_ratio,
        deflated_sharpe_ratio,
        max_drawdown: max_dd,
        skewness,
        excess_kurtosis,
        total_turnover,
        total_transaction_costs: total_costs,
        total_funding_interest: total_funding,
        total_carry_pnl: total_carry,
        total_price_mtm_pnl: total_price_mtm,
        accounting_residual,
    })
}

/// Evaluates a [`StrategySignalRule`] deterministically across multiple simulated [`StrategyPath`]s
/// (`AN06`), producing identical results under parallel native execution and single-threaded WASM.
///
/// # Errors
///
/// Propagates single-path validation or rule errors.
pub fn run_strategy_multi_path(
    rule: &dyn StrategySignalRule,
    paths: &[StrategyPath],
    cost_model: &StrategyCostModel,
    initial_nav: f64,
    num_independent_trials: usize,
) -> Result<Vec<StrategyPerformanceReport>> {
    if paths.is_empty() {
        return Err(Error::InvalidSpecification(
            "run_strategy_multi_path requires at least one StrategyPath".into(),
        ));
    }
    parallel::try_map(paths, |p| {
        run_strategy_single_path(rule, p, cost_model, initial_nav, num_independent_trials)
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))
    })
    .map_err(Error::from)
}
