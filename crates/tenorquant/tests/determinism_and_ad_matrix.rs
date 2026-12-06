//! Cross-cutting AD, cross-engine parity, and ordered serial/parallel determinism verification
//! (`Gates 6 & 7` in `tracker.md`).

use std::sync::Arc;

use tenorquant::analytics::{QuoteShock, Scenario, ShockType};
use tenorquant::core::parallel;
use tenorquant::equity::EquityBlackScholesModel;
use tenorquant::market::{ConstantCurve, OptionType};
use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, VanillaOptionSpec, price_vanilla_with_engine};
use tenorquant::{Quotes, datasets, parse_shorthand_key};

#[test]
fn cross_engine_parity_across_closed_form_cos_carr_madan_pde_and_mc()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let val = Date::from_ymd(2026, 11, 20)?;
    let disc = Arc::new(ConstantCurve::new(val, 0.045, DayCount::Act365F));
    let carry = Arc::new(ConstantCurve::new(val, 0.015, DayCount::Act365F));
    let bsm = EquityBlackScholesModel::new(
        ModelId::new("XENG.BSM")?,
        100.0,
        disc,
        carry,
        0.22,
        Vec::new(),
    )?;
    let spec = VanillaOptionSpec::european(OptionType::Call, 100.0, 1.0);

    let cf = price_vanilla_with_engine(&bsm, &spec, &EngineSpec::ClosedForm)?;
    let cos = price_vanilla_with_engine(
        &bsm,
        &spec,
        &EngineSpec::Cos {
            expansion_terms: 128,
            truncation_std_devs: 10.0,
        },
    )?;
    let cm = price_vanilla_with_engine(
        &bsm,
        &spec,
        &EngineSpec::CarrMadan {
            grid_points: 512,
            damping_alpha: 1.25,
            frequency_step: 0.15,
        },
    )?;
    let pde = price_vanilla_with_engine(
        &bsm,
        &spec,
        &EngineSpec::Pde1D {
            space_steps: 200,
            time_steps: 150,
            std_devs: 5.5,
            rannacher_steps: 4,
        },
    )?;
    let mc = price_vanilla_with_engine(
        &bsm,
        &spec,
        &EngineSpec::MonteCarlo {
            paths: 4_096,
            seed: 42,
            quasi_random: true,
            antithetic: true,
            brownian_bridge: false,
            lsmc_basis: None,
            smoothing_half_width: None,
        },
    )?;

    assert!((cf - cos).abs() < 1e-6, "COS vs CF: {cos} vs {cf}");
    assert!((cf - cm).abs() < 5e-3, "Carr-Madan vs CF: {cm} vs {cf}");
    assert!((cf - pde).abs() < 2e-2, "PDE vs CF: {pde} vs {cf}");
    assert!((cf - mc).abs() < 5e-2, "QMC vs CF: {mc} vs {cf}");

    Ok(())
}

#[test]
fn multi_stage_chained_delta_and_gamma_match_full_recalibration_finite_differences()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let mkt = datasets::calibrate_g10_market(&quotes)?;
    let book = datasets::sample_book()?;
    let usd = Currency::new("USD")?;

    let risk = book.risk(&mkt, usd, RiskOptions::new().with_gamma(true))?;
    let gamma = risk
        .gamma
        .as_ref()
        .ok_or("expected Dual2 gamma matrix to be populated")?;

    let k_sofr_5y = parse_shorthand_key("USD.SOFR.OIS:5Y")?;
    let base_pv = *risk.total_pv.amount();
    let ad_delta = risk
        .delta
        .values
        .get(&k_sofr_5y)
        .copied()
        .ok_or("missing USD.SOFR.OIS:5Y delta")?;
    let ad_gamma = gamma
        .values
        .get(&(k_sofr_5y.clone(), k_sofr_5y.clone()))
        .copied()
        .unwrap_or(0.0);

    let bump = 1e-4; // 1bp
    let base_5y = quotes.get("USD.SOFR.OIS:5Y")?.unwrap_or(0.0395);
    let mut pairs_up: Vec<(String, f64)> = Vec::new();
    let mut pairs_dn: Vec<(String, f64)> = Vec::new();
    for (qk, qv) in quotes.snapshot().quotes() {
        let sh = tenorquant::format_shorthand_key(qk);
        if qk == &k_sofr_5y {
            pairs_up.push((sh.clone(), base_5y + bump));
            pairs_dn.push((sh, base_5y - bump));
        } else {
            pairs_up.push((sh.clone(), qv.value));
            pairs_dn.push((sh, qv.value));
        }
    }
    let q_up = Quotes::from_pairs(quotes.as_of_date(), pairs_up)?;
    let q_dn = Quotes::from_pairs(quotes.as_of_date(), pairs_dn)?;
    let m_up = datasets::calibrate_g10_market(&q_up)?;
    let m_dn = datasets::calibrate_g10_market(&q_dn)?;
    let pv_up = *book.valuation(&m_up, usd)?.total.amount();
    let pv_dn = *book.valuation(&m_dn, usd)?.total.amount();

    let fd_delta_1bp = (pv_up - pv_dn) * 0.5;
    let fd_gamma_1bp2 = pv_up - 2.0 * base_pv + pv_dn;

    assert!(
        (ad_delta - fd_delta_1bp).abs() < 1e-1,
        "chained Dual delta {ad_delta} vs FD {fd_delta_1bp}"
    );
    assert!(
        (ad_gamma - fd_gamma_1bp2).abs() < 1e-1,
        "chained Dual2 gamma {ad_gamma} vs FD {fd_gamma_1bp2}"
    );

    Ok(())
}

#[test]
fn parallel_batch_engines_produce_ordered_results_identical_to_sequential_evaluation()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let mkt = datasets::calibrate_g10_market(&quotes)?;
    let book = datasets::sample_book()?;
    let usd = Currency::new("USD")?;

    let k_sofr_5y = parse_shorthand_key("USD.SOFR.OIS:5Y")?;
    let shifts: Vec<(usize, f64)> = (-12..=12)
        .enumerate()
        .map(|(idx, i)| (idx, f64::from(i) * 0.0005))
        .collect();

    let par_pvs = parallel::map(&shifts, |&(idx, sh)| -> f64 {
        let sc = Scenario {
            name: format!("SC_{idx}"),
            shocks: vec![QuoteShock {
                key: k_sofr_5y.clone(),
                shock_type: ShockType::Absolute,
                amount: sh,
            }],
        };
        let batch = book.scenarios(&mkt, usd, &[sc]).ok();
        batch
            .and_then(|b| b.outcomes.into_iter().next())
            .and_then(|o| match o {
                tenorquant::analytics::ScenarioOutcome::Success(r) => Some(r.pnl),
                tenorquant::analytics::ScenarioOutcome::Rejected(_) => None,
            })
            .unwrap_or(f64::NAN)
    });

    let mut seq_pvs = Vec::with_capacity(shifts.len());
    for &(idx, sh) in &shifts {
        let sc = Scenario {
            name: format!("SC_{idx}"),
            shocks: vec![QuoteShock {
                key: k_sofr_5y.clone(),
                shock_type: ShockType::Absolute,
                amount: sh,
            }],
        };
        let batch = book.scenarios(&mkt, usd, &[sc])?;
        let pnl = match &batch.outcomes[0] {
            tenorquant::analytics::ScenarioOutcome::Success(r) => r.pnl,
            tenorquant::analytics::ScenarioOutcome::Rejected(_) => f64::NAN,
        };
        seq_pvs.push(pnl);
    }

    assert_eq!(par_pvs.len(), seq_pvs.len());
    for (p, s) in par_pvs.iter().zip(&seq_pvs) {
        assert_eq!(p.to_bits(), s.to_bits());
    }

    Ok(())
}
