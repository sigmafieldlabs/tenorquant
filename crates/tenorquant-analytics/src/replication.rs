//! Static and semi-static payoff/barrier replication (Carr & Madan 1998, Derman, Ergener & Kani
//! 1995), dynamic delta-hedge simulation explicitly separating `world_model` from `pricing_model`
//! (Leland 1985 discrete rebalancing + model-misspecification P&L dispersion), and Avellaneda–
//! Stoikov (2008) inventory-skewed market-making quotes (`AN07`).

use tenorquant_core::{Matrix, Pcg64, SobolGenerator, least_squares_svd, parallel};
use tenorquant_market::{Error, OptionType, Result};
use tenorquant_pricing::Model;

/// One European vanilla option leg in a Carr–Madan static replication strip (`AN07`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StaticOptionLeg {
    /// Out-of-the-money `Put` (`strike <= forward`) or `Call` (`strike > forward`).
    pub option_type: OptionType,
    /// Option strike $K > 0$.
    pub strike: f64,
    /// Quantity weight $g''(K) \Delta K$.
    pub weight: f64,
}

/// Carr & Madan (1998) static replication portfolio decomposing a smooth terminal payoff $g(S_T)$
/// expanded around `forward` $F$ (`AN07`):
/// $$g(S_T) \approx g(F) + g'(F)(S_T - F) + \sum_{j} w_j \max(\pm(S_T - K_j), 0)$$
#[derive(Debug, Clone, PartialEq)]
pub struct CarrMadanStaticPortfolio {
    /// Anchor forward price $F$.
    pub forward: f64,
    /// Zero-coupon bond notional $g(F)$ paying at maturity $T$.
    pub bond_position: f64,
    /// Forward contract units $g'(F)$ struck at `forward`.
    pub forward_units: f64,
    /// Out-of-the-money put and call option strip weights.
    pub option_strip: Vec<StaticOptionLeg>,
}

impl CarrMadanStaticPortfolio {
    /// Evaluates the replicated terminal payoff at `spot_terminal` $S_T$.
    pub fn evaluate_terminal_payoff(&self, spot_terminal: f64) -> f64 {
        let mut val = self.bond_position + self.forward_units * (spot_terminal - self.forward);
        for leg in &self.option_strip {
            let intrinsic = match leg.option_type {
                OptionType::Call => (spot_terminal - leg.strike).max(0.0),
                OptionType::Put => (leg.strike - spot_terminal).max(0.0),
            };
            val += leg.weight * intrinsic;
        }
        val
    }

    /// Evaluates total replicated present value given `discount_factor` $P(0, T)$ and discounted
    /// market option prices `option_pv(option_type, strike) -> Result<f64>`.
    ///
    /// # Errors
    ///
    /// Propagates option-pricing errors.
    pub fn price_with<F>(&self, discount_factor: f64, mut option_pv: F) -> Result<f64>
    where
        F: FnMut(OptionType, f64) -> Result<f64>,
    {
        let mut pv = discount_factor * self.bond_position;
        for leg in &self.option_strip {
            if leg.weight.abs() > 1e-16 {
                pv += leg.weight * option_pv(leg.option_type, leg.strike)?;
            }
        }
        Ok(pv)
    }
}

/// Builds a Carr & Madan (1998) static option-strip replication for any smooth payoff $g(S_T)$ on
/// an ascending strike grid `strikes` spanning `forward` (`AN07`).
///
/// Uses central finite-difference curvature $g''(K_i)$ (or exact analytical derivatives via `payoff_fn`)
/// weighted by trapezoidal strike spacing $\Delta K_i$.
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] if `forward <= 0`, `strikes.len() < 3`, or `strikes` is
/// not strictly ascending with positive values.
pub fn replicate_static_carr_madan<G>(
    forward: f64,
    strikes: &[f64],
    payoff_fn: G,
) -> Result<CarrMadanStaticPortfolio>
where
    G: Fn(f64) -> f64,
{
    if !forward.is_finite()
        || forward <= 0.0
        || strikes.len() < 3
        || strikes.iter().any(|&k| !k.is_finite() || k <= 0.0)
        || strikes.windows(2).any(|w| w[0] >= w[1])
    {
        return Err(Error::InvalidSpecification(
            "replicate_static_carr_madan requires forward > 0 and >= 3 strictly ascending positive strikes"
                .into(),
        ));
    }
    let mut knots: Vec<f64> = strikes.to_vec();
    if knots.iter().all(|&k| (k - forward).abs() > 1e-9) {
        knots.push(forward);
        knots.sort_by(f64::total_cmp);
    }
    let m = knots.len();
    let f_idx = knots
        .iter()
        .position(|&k| (k - forward).abs() <= 1e-9)
        .unwrap_or(0);

    let vals: Vec<f64> = knots.iter().map(|&k| payoff_fn(k)).collect();
    let slopes: Vec<f64> = (0..(m - 1))
        .map(|j| (vals[j + 1] - vals[j]) / (knots[j + 1] - knots[j]))
        .collect();

    let bond_position = vals[f_idx];
    let forward_units = if f_idx == 0 {
        slopes[0]
    } else if f_idx == m - 1 {
        slopes[m - 2]
    } else {
        0.5 * (slopes[f_idx] + slopes[f_idx - 1])
    };

    // Demeterfi, Derman, Kamal & Zou (1999) exact piecewise-linear OTM option-strip weights:
    // Matches `payoff_fn(knots[j])` identically at EVERY knot `j = 0..m`!
    let mut option_strip = Vec::with_capacity(m);
    for j in 1..f_idx {
        option_strip.push(StaticOptionLeg {
            option_type: OptionType::Put,
            strike: knots[j],
            weight: slopes[j] - slopes[j - 1],
        });
    }
    if f_idx > 0 && f_idx + 1 < m {
        let straddle_half = 0.5 * (slopes[f_idx] - slopes[f_idx - 1]);
        option_strip.push(StaticOptionLeg {
            option_type: OptionType::Put,
            strike: forward,
            weight: straddle_half,
        });
        option_strip.push(StaticOptionLeg {
            option_type: OptionType::Call,
            strike: forward,
            weight: straddle_half,
        });
    }
    for j in (f_idx + 1)..(m - 1) {
        option_strip.push(StaticOptionLeg {
            option_type: OptionType::Call,
            strike: knots[j],
            weight: slopes[j] - slopes[j - 1],
        });
    }

    Ok(CarrMadanStaticPortfolio {
        forward,
        bond_position,
        forward_units,
        option_strip,
    })
}

/// Fitted scenario least-squares static or semi-static replication report (`AN07`,
/// Derman, Ergener & Kani 1995 boundary/terminal regression replication).
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioReplicationResult {
    /// Fitted hedge instrument weights (`len == n_instruments`).
    pub weights: Vec<f64>,
    /// In-sample Root Mean Squared Error (`RMSE`).
    pub in_sample_rmse: f64,
    /// In-sample maximum absolute residual.
    pub in_sample_max_abs_error: f64,
    /// Out-of-sample `RMSE` on held-out test scenarios (`0.0` if no test scenarios supplied).
    pub out_of_sample_rmse: f64,
    /// Out-of-sample maximum absolute residual on held-out test scenarios.
    pub out_of_sample_max_abs_error: f64,
    /// Condition number of the regularised SVD design matrix.
    pub condition_number: f64,
}

/// Solves Tikhonov-regularised SVD least-squares static or semi-static replication (`AN07`):
/// $$\min_{w} \| A_{\mathrm{train}} w - y_{\mathrm{train}} \|_2^2 + \lambda \| w \|_2^2$$
///
/// Works for both terminal static replication (`A[s, j]` = payoff of hedge `j` in scenario `s`) and
/// Derman–Ergener–Kani (1995) semi-static barrier replication (`A[s, j]` = continuation value of
/// calendar-spread vanilla `j` at barrier hit state `(t_s, B)` with `y_train[s] = rebate` plus
/// terminal interior states `(T, S_s)` with `y_train[s] = payoff(S_s)`), and reports explicit
/// out-of-sample error on `(test_design, test_targets)`.
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] on dimension mismatches or invalid `ridge_lambda`.
pub fn replicate_scenario_least_squares(
    train_design: &Matrix,
    train_targets: &[f64],
    ridge_lambda: f64,
    test_design_and_targets: Option<(&Matrix, &[f64])>,
) -> Result<ScenarioReplicationResult> {
    let n_train = train_design.rows();
    let n_inst = train_design.columns();
    if n_train == 0
        || n_inst == 0
        || train_targets.len() != n_train
        || !ridge_lambda.is_finite()
        || ridge_lambda < 0.0
    {
        return Err(Error::InvalidSpecification(
            "replicate_scenario_least_squares requires non-empty matching train_design/train_targets and ridge_lambda >= 0"
                .into(),
        ));
    }

    let (aug_design, aug_obs) = if ridge_lambda > 0.0 {
        let reg_rows = n_train + n_inst;
        let sqrt_lam = ridge_lambda.sqrt();
        let mut mat = Matrix::zeros(reg_rows, n_inst);
        for r in 0..n_train {
            for c in 0..n_inst {
                mat.set(r, c, train_design.get(r, c)?)?;
            }
        }
        for c in 0..n_inst {
            mat.set(n_train + c, c, sqrt_lam)?;
        }
        let mut obs = Vec::with_capacity(reg_rows);
        obs.extend_from_slice(train_targets);
        obs.resize(reg_rows, 0.0);
        (mat, obs)
    } else {
        (train_design.clone(), train_targets.to_vec())
    };

    let sol = least_squares_svd(&aug_design, &aug_obs)?;
    let weights = sol.coefficients;

    let eval_errors = |mat: &Matrix, targets: &[f64]| -> Result<(f64, f64)> {
        if mat.rows() != targets.len() || mat.columns() != n_inst {
            return Err(Error::InvalidSpecification(
                "test_design dimensions do not match fitted weights".into(),
            ));
        }
        if targets.is_empty() {
            return Ok((0.0, 0.0));
        }
        let mut sq = 0.0_f64;
        let mut mx = 0.0_f64;
        for (r, &target) in targets.iter().enumerate() {
            let mut pred = 0.0_f64;
            for (c, &w_c) in weights.iter().enumerate() {
                pred += mat.get(r, c)? * w_c;
            }
            let err = (pred - target).abs();
            sq += err * err;
            if err > mx {
                mx = err;
            }
        }
        Ok(((sq / (targets.len() as f64)).sqrt(), mx))
    };

    let (in_rmse, in_max) = eval_errors(train_design, train_targets)?;
    let (oos_rmse, oos_max) = match test_design_and_targets {
        Some((t_mat, t_obs)) => eval_errors(t_mat, t_obs)?,
        None => (0.0, 0.0),
    };

    Ok(ScenarioReplicationResult {
        weights,
        in_sample_rmse: in_rmse,
        in_sample_max_abs_error: in_max,
        out_of_sample_rmse: oos_rmse,
        out_of_sample_max_abs_error: oos_max,
        condition_number: sol.condition_number,
    })
}

/// Configuration for [`simulate_dynamic_hedge`] (`AN07`).
#[derive(Debug, Clone)]
pub struct DynamicHedgeConfig {
    /// Strictly ascending hedge rebalancing times in years `[t_1, ..., t_N = T]` (`t_1 > 0`).
    pub step_times: Vec<f64>,
    /// Continuous risk-free cash accrual rate $r$ on the self-financing hedge cash account.
    pub cash_rate: f64,
    /// Continuous dividend / foreign yield $q$ received on the spot hedge instrument.
    pub spot_carry_yield: f64,
    /// Proportional half-spread cost in decimal units per dollar of traded spot (`0.0` = frictionless).
    pub proportional_half_spread: f64,
    /// Number of Monte Carlo paths (`>= 32`).
    pub paths: usize,
    /// Deterministic 64-bit seed.
    pub seed: u64,
    /// Whether to use scrambled `SobolGenerator` (`true` when `total_draws <= 64`).
    pub quasi_random: bool,
    /// Whether to pair paths with antithetic shocks `-Z`.
    pub antithetic: bool,
}

/// Summary distribution of discrete dynamic hedging P&L (`HedgePortfolio_T - ClaimPayoff_T`) (`AN07`).
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicHedgeReport {
    /// Initial claim price charged by the hedger's pricing model at $t = 0$.
    pub initial_claim_price: f64,
    /// Mean terminal hedging P&L (`~0` when `world_model == pricing_model` and costs == `0`).
    pub mean_hedging_pnl: f64,
    /// Standard deviation of terminal hedging P&L (rebalancing + model-misspecification tracking error).
    pub hedging_pnl_std_dev: f64,
    /// 5th-percentile worst-case hedging P&L.
    pub p05_hedging_pnl: f64,
    /// 95th-percentile hedging P&L.
    pub p95_hedging_pnl: f64,
    /// Average cumulative transaction costs paid per path.
    pub mean_transaction_costs: f64,
    /// Average cumulative two-way spot notional traded per path.
    pub mean_traded_notional: f64,
}

/// Simulates a discrete-time self-financing delta-hedging strategy where paths evolve under
/// `world_model` while initial pricing and rebalancing deltas $(\text{price}, \Delta)$ are computed
/// under a potentially distinct `pricing_pricer(time, spot, world_state)` (`AN07`).
///
/// Explicitly separates `world_model` from `pricing_model`:
/// - Setting `world_model == pricing_model` isolates discrete-rebalancing gamma slippage ($O(1/\sqrt{N})$)
///   and proportional transaction-cost drag (Leland 1985);
/// - Setting `world_model != pricing_model` (e.g. `world_model = HestonModel` or `LocalStochasticVol`
///   while `pricing_pricer` uses flat Garman–Kohlhagen / Black–Scholes) directly measures **hedged
///   P&L leakage and model-risk dispersion** on exotic claims such as barrier knock-out options!
///
/// `terminal_payoff(path_spots)` evaluates the true path-dependent or European claim payoff along
/// `[S_0, S_{t_1}, ..., S_{t_N}]` (for example checking discrete knock-out barriers!).
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] on invalid `config` or propagates model evolution errors.
pub fn simulate_dynamic_hedge<P, G>(
    world_model: &dyn Model<f64>,
    config: &DynamicHedgeConfig,
    pricing_pricer_0: (f64, f64),
    pricing_delta_at: P,
    terminal_payoff: G,
) -> Result<DynamicHedgeReport>
where
    P: Fn(usize, f64, f64, &[f64]) -> f64 + Send + Sync,
    G: Fn(&[f64]) -> f64 + Send + Sync,
{
    let n_steps = config.step_times.len();
    if n_steps == 0
        || config.paths < 32
        || config.step_times[0] <= 0.0
        || config.step_times.windows(2).any(|w| w[0] >= w[1])
        || config.proportional_half_spread < 0.0
    {
        return Err(Error::InvalidSpecification(
            "DynamicHedgeConfig requires ascending positive step_times, paths >= 32, and non-negative half-spread"
                .into(),
        ));
    }

    let init_state = world_model.initial_state();
    let s0 = world_model.spot_at_state(0.0, &init_state)?;
    let (v0, delta0) = pricing_pricer_0;

    let f_dim = world_model.factor_dim();
    let total_draws = n_steps * f_dim;
    let sobol_opt = if config.quasi_random && total_draws <= 64 {
        Some(SobolGenerator::with_scramble(
            total_draws,
            Some(config.seed),
        )?)
    } else {
        None
    };

    let indices: Vec<usize> = (0..config.paths).collect();
    let path_stats = parallel::try_map(
        &indices,
        |&p_idx| -> tenorquant_core::Result<(f64, f64, f64)> {
            let base_idx = if config.antithetic { p_idx / 2 } else { p_idx };
            let sign = if config.antithetic && p_idx % 2 == 1 {
                -1.0
            } else {
                1.0
            };
            let mut z = vec![0.0_f64; total_draws];
            if let Some(sob) = &sobol_opt {
                sob.normal_point_at(base_idx as u64, &mut z)?;
            } else {
                let mut rng = Pcg64::for_path(config.seed, base_idx as u64, total_draws);
                for slot in &mut z {
                    *slot = rng.next_standard_normal();
                }
            }
            if sign < 0.0 {
                for slot in &mut z {
                    *slot = -*slot;
                }
            }

            let mut st = init_state.clone();
            let mut next = st.clone();
            let mut spots = Vec::with_capacity(n_steps + 1);
            spots.push(s0);

            let mut delta = delta0;
            let init_cost = delta.abs() * s0 * config.proportional_half_spread;
            let mut cash = v0 - delta * s0 - init_cost;
            let mut costs = init_cost;
            let mut traded = delta.abs() * s0;
            let mut t_prev = 0.0_f64;

            for k in 0..n_steps {
                let t_k = config.step_times[k];
                let dt = t_k - t_prev;
                world_model
                    .evolve_step(t_prev, dt, &st, &z[k * f_dim..(k + 1) * f_dim], &mut next)
                    .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                st.clone_from_slice(&next);
                let s_k = world_model
                    .spot_at_state(t_k, &st)
                    .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                spots.push(s_k);

                // Accrue cash interest and spot carry/dividend yield over dt
                cash *= (config.cash_rate * dt).exp();
                if config.spot_carry_yield.abs() > 0.0 {
                    cash += delta
                        * 0.5
                        * (spots[k] + s_k)
                        * ((config.spot_carry_yield * dt).exp() - 1.0);
                }

                if k + 1 < n_steps {
                    let new_delta = pricing_delta_at(k, t_k, s_k, &st);
                    let d_delta = new_delta - delta;
                    let ntl = d_delta.abs() * s_k;
                    let step_c = ntl * config.proportional_half_spread;
                    cash -= d_delta * s_k + step_c;
                    delta = new_delta;
                    costs += step_c;
                    traded += ntl;
                }
                t_prev = t_k;
            }

            let s_t = *spots.last().unwrap_or(&s0);
            // Unwind terminal spot hedge
            let unwind_c = delta.abs() * s_t * config.proportional_half_spread;
            let hedge_port_t = cash + delta * s_t - unwind_c;
            costs += unwind_c;
            traded += delta.abs() * s_t;

            let payoff_t = terminal_payoff(&spots);
            Ok((hedge_port_t - payoff_t, costs, traded))
        },
    )?;

    let n_f = config.paths as f64;
    let mut pnls: Vec<f64> = path_stats.iter().map(|r| r.0).collect();
    let mean_pnl = pnls.iter().sum::<f64>() / n_f;
    let var_pnl = pnls
        .iter()
        .map(|p| (p - mean_pnl) * (p - mean_pnl))
        .sum::<f64>()
        / (n_f - 1.0);
    pnls.sort_by(f64::total_cmp);
    let idx_05 = ((n_f * 0.05).floor() as usize).min(pnls.len() - 1);
    let idx_95 = ((n_f * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(pnls.len() - 1);

    let mean_costs = path_stats.iter().map(|r| r.1).sum::<f64>() / n_f;
    let mean_traded = path_stats.iter().map(|r| r.2).sum::<f64>() / n_f;

    Ok(DynamicHedgeReport {
        initial_claim_price: v0,
        mean_hedging_pnl: mean_pnl,
        hedging_pnl_std_dev: var_pnl.max(0.0).sqrt(),
        p05_hedging_pnl: pnls[idx_05],
        p95_hedging_pnl: pnls[idx_95],
        mean_transaction_costs: mean_costs,
        mean_traded_notional: mean_traded,
    })
}

/// Asset-neutral Avellaneda–Stoikov (2008) inventory- and limit-skewed two-way market-making quote (`AN07`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AvellanedaStoikovQuote {
    /// Unskewed fair mid price.
    pub mid_price: f64,
    /// Inventory-adjusted reservation indifference price $r = S - q \gamma \sigma^2 \tau$.
    pub reservation_price: f64,
    /// Skewed bid price (`reservation - half_spread`).
    pub bid_price: f64,
    /// Skewed ask/offer price (`reservation + half_spread`).
    pub ask_price: f64,
    /// Reservation price skew `reservation_price - mid_price` (`< 0` when long inventory `q > 0`).
    pub inventory_skew: f64,
    /// Full bid-ask width `ask_price - bid_price`.
    pub full_spread: f64,
}

/// Parameters for [`avellaneda_stoikov_quotes`] (`AN07`).
#[derive(Debug, Clone, Copy)]
pub struct AvellanedaStoikovSpec {
    /// Fair mid price.
    pub mid_price: f64,
    /// Signed current inventory $q$ (`> 0` long, `< 0` short).
    pub inventory: f64,
    /// Hard inventory limit $Q_{\max} > 0$.
    pub max_inventory: f64,
    /// Absolute risk-aversion $\gamma > 0$.
    pub risk_aversion: f64,
    /// Price volatility $\sigma > 0$ per unit root-time.
    pub volatility: f64,
    /// Holding horizon $\tau > 0$.
    pub horizon: f64,
    /// Order-book arrival intensity $\kappa > 0$ (`(2/gamma)*ln(1 + gamma/kappa)` optimal spread term).
    pub order_arrival_kappa: f64,
}

/// Computes Avellaneda–Stoikov (2008) reservation price and inventory-limit-widened `(bid, ask)` quotes (`AN07`).
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] if parameters are non-positive or `|inventory| > max_inventory`.
pub fn avellaneda_stoikov_quotes(spec: &AvellanedaStoikovSpec) -> Result<AvellanedaStoikovQuote> {
    if !spec.mid_price.is_finite()
        || !spec.inventory.is_finite()
        || spec.max_inventory <= 0.0
        || spec.risk_aversion <= 0.0
        || spec.volatility <= 0.0
        || spec.horizon <= 0.0
        || spec.order_arrival_kappa <= 0.0
    {
        return Err(Error::InvalidSpecification(
            "AvellanedaStoikovSpec requires positive max_inventory, risk_aversion, volatility, horizon, and kappa"
                .into(),
        ));
    }
    if spec.inventory.abs() > spec.max_inventory {
        return Err(Error::InvalidSpecification(format!(
            "inventory {} exceeds hard max_inventory {}",
            spec.inventory, spec.max_inventory
        )));
    }
    let var_tau = spec.volatility * spec.volatility * spec.horizon;
    let skew = -spec.inventory * spec.risk_aversion * var_tau;
    let reservation = spec.mid_price + skew;

    let base_full_spread = spec.risk_aversion * var_tau
        + (2.0 / spec.risk_aversion) * (1.0 + spec.risk_aversion / spec.order_arrival_kappa).ln();
    // Non-linear penalty as inventory approaches hard limit Q_max
    let util = (spec.inventory.abs() / spec.max_inventory).clamp(0.0, 0.999);
    let limit_mult = 1.0 + 0.5 * util * util / (1.0 - util * util).max(0.05);
    let full_spread = base_full_spread * limit_mult;
    let half = 0.5 * full_spread;

    Ok(AvellanedaStoikovQuote {
        mid_price: spec.mid_price,
        reservation_price: reservation,
        bid_price: reservation - half,
        ask_price: reservation + half,
        inventory_skew: skew,
        full_spread,
    })
}
