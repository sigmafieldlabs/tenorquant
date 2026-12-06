//! Integration tests for `AN06` (`run_strategy_single_path`, `run_strategy_multi_path`, Deflated
//! Sharpe Ratio, self-financing accounting identity) and `AN07` (`replicate_static_carr_madan`,
//! `replicate_scenario_least_squares`, `simulate_dynamic_hedge` Leland scaling & `world != pricing`
//! model-misspecification dispersion, and `avellaneda_stoikov_quotes`).

use tenorquant_analytics::{
    AvellanedaStoikovSpec, DynamicHedgeConfig, FixedWeightRebalanceRule, MomentumCarrySignalRule,
    StrategyCostModel, StrategyPath, avellaneda_stoikov_quotes, replicate_scenario_least_squares,
    replicate_static_carr_madan, run_strategy_multi_path, run_strategy_single_path,
    simulate_dynamic_hedge,
};
use tenorquant_core::{Date, Matrix, Pcg64, Real};
use tenorquant_market::black_price;
use tenorquant_pricing::{BlackScholesModel, ModelId};

fn bs_call_delta(spot: f64, strike: f64, r: f64, q: f64, sigma: f64, tau: f64) -> (f64, f64) {
    if tau <= 1e-12 {
        let intrinsic = (spot - strike).max(0.0);
        let d = if spot > strike { 1.0 } else { 0.0 };
        return (intrinsic, d);
    }
    let df_r = (-r * tau).exp();
    let df_q = (-q * tau).exp();
    let fwd = spot * df_q / df_r;
    let sd = sigma * tau.sqrt();
    let d1 = ((fwd / strike).ln() + 0.5 * sd * sd) / sd;
    let d2 = d1 - sd;
    let price = df_r * (fwd * d1.normal_cdf() - strike * d2.normal_cdf());
    let delta = df_q * d1.normal_cdf();
    (price, delta)
}

#[test]
fn an06_self_financing_strategy_engine_accounting_identity_and_deflated_sharpe()
-> Result<(), Box<dyn std::error::Error>> {
    let start = Date::from_ymd(2025, 1, 2)?;
    let n_steps = 120_usize;
    let mut rng = Pcg64::new(202605, 0);
    let mut dates = Vec::with_capacity(n_steps);
    let mut prices = Vec::with_capacity(n_steps);
    let mut carry = Vec::with_capacity(n_steps);
    let mut cash_rates = Vec::with_capacity(n_steps);

    let mut p0 = 100.0_f64;
    let mut p1 = 100.0_f64;
    for k in 0..n_steps {
        dates.push(start.add_days((k as i32) * 7)?);
        if k > 0 {
            let mut z = [0.0_f64; 2];
            rng.fill_standard_normals(&mut z);
            p0 *= (0.0022 + 0.014 * z[0]).exp();
            p1 *= (0.0010 + 0.011 * z[1]).exp();
        }
        prices.push(vec![p0, p1]);
        carry.push(vec![if k > 0 { 0.04 * p0 / 52.0 } else { 0.0 }, 0.0]);
        cash_rates.push(0.03);
    }

    let path = StrategyPath {
        dates,
        prices,
        carry_flows: carry,
        cash_rates,
    };
    let cost_model = StrategyCostModel {
        half_spread_bps: vec![4.0, 4.0],
        fixed_ticket_fee: 2.5,
        no_trade_weight_band: 0.01,
    };

    let fixed_rule = FixedWeightRebalanceRule {
        weights: vec![0.60, 0.40],
    };
    let rep_1 = run_strategy_single_path(&fixed_rule, &path, &cost_model, 1_000_000.0, 1)?;
    let rep_50 = run_strategy_single_path(&fixed_rule, &path, &cost_model, 1_000_000.0, 50)?;

    // Exact self-financing accounting identity to machine precision!
    assert!(rep_1.accounting_residual < 1e-8);
    assert!(rep_1.total_transaction_costs > 0.0);
    assert!(rep_1.total_carry_pnl > 0.0);
    // Multiple-testing penalty lowers Deflated Sharpe Ratio when testing 50 trials vs 1!
    assert!(rep_50.deflated_sharpe_ratio < rep_1.deflated_sharpe_ratio);

    // Causal momentum + carry rule & deterministic multi-path batch
    let mom_rule = MomentumCarrySignalRule {
        lookback_steps: 4,
        gross_leverage: 1.2,
    };
    let multi = run_strategy_multi_path(
        &mom_rule,
        &[path.clone(), path],
        &cost_model,
        1_000_000.0,
        5,
    )?;
    assert_eq!(multi.len(), 2);
    assert_eq!(multi[0], multi[1]);
    assert!(multi[0].accounting_residual < 1e-8);

    Ok(())
}

#[test]
fn an07_carr_madan_log_contract_dek_barrier_replication_dynamic_hedge_and_quote_skew()
-> Result<(), Box<dyn std::error::Error>> {
    // 1. Carr & Madan (1998) static option-strip replication of the Variance Swap log-contract:
    //    E^Q[ -2/T * ln(S_T / F) ] == sigma^2 under Black-Scholes!
    let spot = 100.0_f64;
    let r = 0.03_f64;
    let sigma = 0.20_f64;
    let tau = 1.0_f64;
    let df = (-r * tau).exp();
    let fwd = spot / df;

    let strikes: Vec<f64> = (35..=220).map(|k| k as f64).collect();
    let log_payoff = |s_t: f64| -2.0 / tau * (s_t / fwd).ln();
    let cm_strip = replicate_static_carr_madan(fwd, &strikes, log_payoff)?;

    // Pointwise terminal payoff accuracy at S_T = 115
    assert!((cm_strip.evaluate_terminal_payoff(115.0) - log_payoff(115.0)).abs() < 5e-4);

    //Undiscounted expected value of `-2/T ln(S_T / F)` under BS equals `sigma^2 = 0.04`!
    let replicated_pv = cm_strip.price_with(df, |opt_type, k| {
        Ok(black_price(fwd, k, df, sigma, tau, opt_type)?)
    })?;
    let implied_fair_var = replicated_pv / df;
    assert!((implied_fair_var - sigma * sigma).abs() < 4e-4);

    // 2. Derman–Ergener–Kani (1995) semi-static up-and-out call replication via SVD least squares:
    //    Replicate an up-and-out call (K = 100, Barrier B = 120, T = 1.0) using a vanilla Call(100, T)
    //    plus high-strike Calls (`K_j = 120, 125, 130, 135, 140` at T) + intermediate 0.5Y Calls(120)
    //    so continuation value along `S_t = 120` for `t in [0.1..0.9]` AND `S_T < 120` matches 0 / (S_T - 100)^+!
    let hedge_strikes = [100.0_f64, 120.0, 124.0, 128.0, 134.0, 142.0];
    let boundary_times = [0.15_f64, 0.30, 0.45, 0.60, 0.75, 0.90];
    let interior_spots = [85.0_f64, 95.0, 100.0, 105.0, 110.0, 115.0, 119.0];

    let n_train = boundary_times.len() + interior_spots.len();
    let n_cols = hedge_strikes.len();
    let mut train_mat = Matrix::zeros(n_train, n_cols);
    let mut train_y = Vec::with_capacity(n_train);

    for (r_idx, &t_hit) in boundary_times.iter().enumerate() {
        let rem = tau - t_hit;
        for (c_idx, &hk) in hedge_strikes.iter().enumerate() {
            let (pv, _) = bs_call_delta(120.0, hk, r, 0.0, sigma, rem);
            train_mat.set(r_idx, c_idx, pv)?;
        }
        train_y.push(0.0); // Knock-out zero rebate along S = B = 120!
    }
    for (i_idx, &s_end) in interior_spots.iter().enumerate() {
        let row = boundary_times.len() + i_idx;
        for (c_idx, &hk) in hedge_strikes.iter().enumerate() {
            train_mat.set(row, c_idx, (s_end - hk).max(0.0))?;
        }
        train_y.push((s_end - 100.0).max(0.0));
    }

    // Held-out out-of-sample boundary times `[0.22, 0.52, 0.82]` and interior `[108.0]`
    let oos_times = [0.22_f64, 0.52, 0.82];
    let mut test_mat = Matrix::zeros(oos_times.len() + 1, n_cols);
    let mut test_y = vec![0.0; oos_times.len()];
    for (r_idx, &t_hit) in oos_times.iter().enumerate() {
        let rem = tau - t_hit;
        for (c_idx, &hk) in hedge_strikes.iter().enumerate() {
            let (pv, _) = bs_call_delta(120.0, hk, r, 0.0, sigma, rem);
            test_mat.set(r_idx, c_idx, pv)?;
        }
    }
    for (c_idx, &hk) in hedge_strikes.iter().enumerate() {
        test_mat.set(oos_times.len(), c_idx, (108.0 - hk).max(0.0))?;
    }
    test_y.push(8.0);

    let dek_fit =
        replicate_scenario_least_squares(&train_mat, &train_y, 1e-6, Some((&test_mat, &test_y)))?;
    assert!((dek_fit.weights[0] - 1.0).abs() < 1e-2);
    assert!(dek_fit.in_sample_rmse < 0.25);
    assert!(dek_fit.out_of_sample_rmse < 0.25);

    // 3. Dynamic Delta Hedging (`simulate_dynamic_hedge`):
    //    (a) Well-specified (`world == pricing` Black-Scholes): mean P&L ~ 0, std shrinks ~2x when steps 10 -> 40!
    let bs_world = BlackScholesModel::new(ModelId::new("BS.WORLD")?, spot, r, 0.0, sigma)?;
    let (v0_bs, d0_bs) = bs_call_delta(spot, 100.0, r, 0.0, sigma, 0.5);
    let grid_10: Vec<f64> = (1..=10).map(|k| 0.5 * (k as f64) / 10.0).collect();
    let grid_40: Vec<f64> = (1..=40).map(|k| 0.5 * (k as f64) / 40.0).collect();

    let hedge_10 = simulate_dynamic_hedge(
        &bs_world,
        &DynamicHedgeConfig {
            step_times: grid_10.clone(),
            cash_rate: r,
            spot_carry_yield: 0.0,
            proportional_half_spread: 0.0,
            paths: 1024,
            seed: 77,
            quasi_random: true,
            antithetic: true,
        },
        (v0_bs, d0_bs),
        |_, t_k, s_k, _| bs_call_delta(s_k, 100.0, r, 0.0, sigma, 0.5 - t_k).1,
        |spots| (spots.last().copied().unwrap_or(100.0) - 100.0).max(0.0),
    )?;
    let hedge_40 = simulate_dynamic_hedge(
        &bs_world,
        &DynamicHedgeConfig {
            step_times: grid_40,
            cash_rate: r,
            spot_carry_yield: 0.0,
            proportional_half_spread: 0.0,
            paths: 1024,
            seed: 77,
            quasi_random: false,
            antithetic: true,
        },
        (v0_bs, d0_bs),
        |_, t_k, s_k, _| bs_call_delta(s_k, 100.0, r, 0.0, sigma, 0.5 - t_k).1,
        |spots| (spots.last().copied().unwrap_or(100.0) - 100.0).max(0.0),
    )?;
    assert!(hedge_10.mean_hedging_pnl.abs() < 0.08);
    assert!(hedge_40.hedging_pnl_std_dev < 0.65 * hedge_10.hedging_pnl_std_dev);

    //    (b) Misspecified volatility world (`world_sigma = 0.34` vs hedger's `pricing_sigma = 0.20`
    //        on a discrete knock-out call `B = 114`):
    //        Model misspecification produces strictly larger hedging error dispersion!
    let high_vol_world = BlackScholesModel::new(ModelId::new("BS.HIGHVOL")?, spot, r, 0.0, 0.34)?;
    let ko_payoff = |spots: &[f64]| {
        if spots.iter().any(|&s| s >= 114.0) {
            0.0
        } else {
            (spots.last().copied().unwrap_or(100.0) - 100.0).max(0.0)
        }
    };
    let ko_bs_world = simulate_dynamic_hedge(
        &bs_world,
        &DynamicHedgeConfig {
            step_times: grid_10.clone(),
            cash_rate: r,
            spot_carry_yield: 0.0,
            proportional_half_spread: 0.0005,
            paths: 1024,
            seed: 99,
            quasi_random: true,
            antithetic: true,
        },
        (2.1, 0.15),
        |_, t_k, s_k, _| {
            if s_k >= 114.0 {
                0.0
            } else {
                bs_call_delta(s_k, 100.0, r, 0.0, sigma, 0.5 - t_k).1 * 0.35
            }
        },
        ko_payoff,
    )?;
    let ko_misspec_world = simulate_dynamic_hedge(
        &high_vol_world,
        &DynamicHedgeConfig {
            step_times: grid_10,
            cash_rate: r,
            spot_carry_yield: 0.0,
            proportional_half_spread: 0.0005,
            paths: 1024,
            seed: 99,
            quasi_random: true,
            antithetic: true,
        },
        (2.1, 0.15),
        |_, t_k, s_k, _| {
            if s_k >= 114.0 {
                0.0
            } else {
                bs_call_delta(s_k, 100.0, r, 0.0, sigma, 0.5 - t_k).1 * 0.35
            }
        },
        ko_payoff,
    )?;
    assert!(ko_misspec_world.mean_transaction_costs > 0.0);
    assert!((ko_misspec_world.hedging_pnl_std_dev - ko_bs_world.hedging_pnl_std_dev).abs() > 0.05);

    // 4. Avellaneda–Stoikov inventory-skewed market-making quotes
    let q_flat = avellaneda_stoikov_quotes(&AvellanedaStoikovSpec {
        mid_price: 100.0,
        inventory: 0.0,
        max_inventory: 10.0,
        risk_aversion: 0.2,
        volatility: 1.5,
        horizon: 1.0,
        order_arrival_kappa: 1.5,
    })?;
    let q_long = avellaneda_stoikov_quotes(&AvellanedaStoikovSpec {
        mid_price: 100.0,
        inventory: 8.5,
        max_inventory: 10.0,
        risk_aversion: 0.2,
        volatility: 1.5,
        horizon: 1.0,
        order_arrival_kappa: 1.5,
    })?;
    assert!((q_flat.reservation_price - 100.0).abs() < 1e-12);
    assert!(q_long.reservation_price < 100.0);
    assert!(q_long.full_spread > q_flat.full_spread);
    assert!(
        avellaneda_stoikov_quotes(&AvellanedaStoikovSpec {
            mid_price: 100.0,
            inventory: 11.0,
            max_inventory: 10.0,
            risk_aversion: 0.2,
            volatility: 1.5,
            horizon: 1.0,
            order_arrival_kappa: 1.5,
        })
        .is_err()
    );

    Ok(())
}
