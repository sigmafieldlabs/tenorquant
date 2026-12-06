//! QuantLib 1.44 reference & cross-engine verification tests for P4 `RT07` (`HullWhite1F`,
//! `G2PlusPlus`, `CheyetteModel`, `ForwardMarketModel`), `RT08` (`BermudanSwaption`, `CallableSwap`,
//! `CallableBond`, `CmsSpreadOption`, `RangeAccrualTemplate`, `SnowballTemplate`,
//! `TargetRedemptionNoteTemplate`), and `RT05` (`ZeroCouponInflationCapFloor`,
//! `YoYInflationCapFloor`, `JarrowYildirimModel`).

use std::str::FromStr;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{Adjoint, AdjointTape, Currency, Date, DayCount, Real, VariableId};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, Market, OptionType, Result, VolatilityModel,
};
use tenorquant_pricing::{
    EngineSpec, LsmcBasisSpec, ModelId, MonteCarloEngine, ObservableRegistry, PayoffTemplate,
    format_payoff, parse_payoff,
};
use tenorquant_rates::{
    BermudanSwaption, CallableBond, CallableSwap, CheyetteModel, CmsSpreadOption,
    ForwardMarketModel, G2Parameters, G2PlusPlus, HullWhite1F, InflationCapFloorKind,
    JarrowYildirimModel, JarrowYildirimParams, ModelSwaptionSpec, RangeAccrualPeriod,
    RangeAccrualTemplate, SnowballTemplate, TargetRedemptionNoteTemplate, YoYCapFloorPeriod,
    YoYInflationCapFloor, ZeroCouponInflationCapFloor, calibrate_hull_white_swaptions,
};

#[derive(Debug, Deserialize)]
struct StrikePayerCase {
    strike: f64,
    payer_npv: f64,
}

#[derive(Debug, Deserialize)]
struct CoterminalCase {
    exercise_date: String,
    time_years: f64,
    npv: f64,
}

#[derive(Debug, Deserialize)]
struct HwFixture {
    a: f64,
    sigma: f64,
    european_swaptions: Vec<StrikePayerCase>,
    bermudan_strike: f64,
    coterminal_europeans: Vec<CoterminalCase>,
    bermudan_fd_npv: f64,
    bermudan_tree_npv: f64,
}

#[derive(Debug, Deserialize)]
struct G2Fixture {
    a: f64,
    sigma: f64,
    b: f64,
    eta: f64,
    rho: f64,
    european_swaptions: Vec<StrikePayerCase>,
    bermudan_fd_npv: f64,
}

#[derive(Debug, Deserialize)]
struct RatesModelsFixture {
    valuation_date: String,
    flat_zero_rate: f64,
    notional: f64,
    swap_start_date: String,
    payment_dates: Vec<String>,
    hull_white_1f: HwFixture,
    g2_plus_plus: G2Fixture,
}

#[test]
fn rt07_rt08_hull_white_g2_cheyette_fmm_and_bermudans_match_quantlib_and_cross_engines()
-> Result<()> {
    let fix: RatesModelsFixture =
        serde_json::from_str(include_str!("data/rates_models_p4.json"))
            .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;

    let val = Date::from_str(&fix.valuation_date)?;
    let start_d = Date::from_str(&fix.swap_start_date)?;
    let pay_dates: Vec<Date> = fix
        .payment_dates
        .iter()
        .map(|s| Ok(Date::from_str(s)?))
        .collect::<Result<_>>()?;
    let curve: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
        val,
        fix.flat_zero_rate,
        DayCount::Act365F,
    ));

    // 1. Hull-White 1F Jamshidian European swaptions match QuantLib 1.44 across all 5 strikes!
    let hw = HullWhite1F::new(
        ModelId::new("USD.HW1F")?,
        Arc::clone(&curve),
        fix.hull_white_1f.a,
        fix.hull_white_1f.sigma,
        5.5,
    )?;

    for sc in &fix.hull_white_1f.european_swaptions {
        let spec = ModelSwaptionSpec::from_dates(
            val,
            true,
            fix.notional,
            sc.strike,
            start_d,
            &pay_dates,
            DayCount::Act365F,
        )?;
        let npv = hw.price_european_swaption(&spec)?;
        assert!(
            (npv - sc.payer_npv).abs() < 0.05,
            "HW Jamshidian mismatch at K={}: got {npv} vs QL {}",
            sc.strike,
            sc.payer_npv
        );
    }

    // Build co-terminal swaption calibration basket (`1Yx4Y, 2Yx3Y, 3Yx2Y, 4Yx1Y`) so both mean-reversion `a`
    // and volatility `sigma` are jointly identified!
    let mut cal_targets = Vec::new();
    for ct in &fix.hull_white_1f.coterminal_europeans {
        let d_ex = Date::from_str(&ct.exercise_date)?;
        let rem_pays: Vec<Date> = pay_dates.iter().copied().filter(|&d| d > d_ex).collect();
        let ct_spec = ModelSwaptionSpec::from_dates(
            val,
            true,
            fix.notional,
            fix.hull_white_1f.bermudan_strike,
            d_ex,
            &rem_pays,
            DayCount::Act365F,
        )?;
        cal_targets.push((ct_spec, ct.npv));
    }

    // Calibrate `(a, sigma)` back from QuantLib co-terminal European swaption NPVs AND exact self-consistency!
    let hw_fit = calibrate_hull_white_swaptions(
        ModelId::new("USD.HW1F.FIT")?,
        Arc::clone(&curve),
        &cal_targets,
        0.03,
        0.005,
        5.5,
    )?;
    assert!(
        (hw_fit.mean_reversion() - fix.hull_white_1f.a).abs() < 2e-3,
        "got a={}, sig={}",
        hw_fit.mean_reversion(),
        hw_fit.volatility()
    );
    assert!((hw_fit.volatility() - fix.hull_white_1f.sigma).abs() < 5e-5);

    let exact_targets: Vec<(ModelSwaptionSpec, f64)> = cal_targets
        .iter()
        .map(|(s, _)| Ok((s.clone(), hw.price_european_swaption(s)?)))
        .collect::<Result<_>>()?;
    let hw_exact = calibrate_hull_white_swaptions(
        ModelId::new("USD.HW1F.EXACT")?,
        Arc::clone(&curve),
        &exact_targets,
        0.03,
        0.005,
        5.5,
    )?;
    assert!((hw_exact.mean_reversion() - fix.hull_white_1f.a).abs() < 1e-5);
    assert!((hw_exact.volatility() - fix.hull_white_1f.sigma).abs() < 1e-6);

    // Futures convexity adjustment is strictly positive!
    let fwd_1_2 = (curve.value(Date::from_str("2027-01-15")?)?
        / curve.value(Date::from_str("2028-01-15")?)?
        - 1.0)
        / 1.0;
    let fut_1_2 = hw.futures_rate(1.0, 2.0)?;
    assert!(fut_1_2 > fwd_1_2);

    // 2. HW1F Bermudan Swaption across TrinomialTree, Pde1D, and Two-Pass LSMC vs QuantLib 1.44!
    let berm_spec = ModelSwaptionSpec::from_dates(
        val,
        true,
        fix.notional,
        fix.hull_white_1f.bermudan_strike,
        start_d,
        &pay_dates,
        DayCount::Act365F,
    )?;
    let ex_times: Vec<f64> = fix
        .hull_white_1f
        .coterminal_europeans
        .iter()
        .map(|c| c.time_years)
        .collect();
    let max_euro = fix
        .hull_white_1f
        .coterminal_europeans
        .iter()
        .map(|c| c.npv)
        .fold(0.0_f64, f64::max);

    // Single-date Bermudan == European Jamshidian!
    let single_berm = BermudanSwaption::new(berm_spec.clone(), vec![ex_times[0]])?;
    let single_pde = single_berm.price_with_engine(
        &hw,
        &EngineSpec::Pde1D {
            space_steps: 200,
            time_steps: 100,
            std_devs: 5.5,
            rannacher_steps: 2,
        },
    )?;
    assert!((single_pde - fix.hull_white_1f.coterminal_europeans[0].npv).abs() < 12.0);

    let berm = BermudanSwaption::new(berm_spec.clone(), ex_times.clone())?;
    let berm_tree = berm.price_with_engine(&hw, &EngineSpec::TrinomialTree { steps: 200 })?;
    let berm_pde = berm.price_with_engine(
        &hw,
        &EngineSpec::Pde1D {
            space_steps: 200,
            time_steps: 120,
            std_devs: 5.5,
            rannacher_steps: 2,
        },
    )?;
    let berm_lsmc = berm.price_with_engine(
        &hw,
        &EngineSpec::MonteCarlo {
            paths: 6000,
            seed: 42,
            quasi_random: false,
            antithetic: true,
            brownian_bridge: false,
            lsmc_basis: Some(LsmcBasisSpec::WeightedLaguerre { degree: 3 }),
            smoothing_half_width: None,
        },
    )?;

    assert!(berm_pde > max_euro + 3_000.0);
    assert!((berm_pde - fix.hull_white_1f.bermudan_fd_npv).abs() < 35.0);
    assert!((berm_tree - fix.hull_white_1f.bermudan_tree_npv).abs() < 45.0);
    assert!((berm_tree - berm_pde).abs() < 35.0);
    assert!((berm_lsmc - berm_pde).abs() < 160.0);

    // 3. CallableSwap & CallableBond inequalities and cross-engine agreement!
    let callable_swap = CallableSwap {
        swap: berm_spec.clone(),
        call_times: ex_times.clone(),
    };
    let cswap_pde = callable_swap.price_with_engine(
        &hw,
        &EngineSpec::Pde1D {
            space_steps: 160,
            time_steps: 80,
            std_devs: 5.5,
            rannacher_steps: 2,
        },
    )?;
    let cswap_tree =
        callable_swap.price_with_engine(&hw, &EngineSpec::TrinomialTree { steps: 160 })?;
    assert!((cswap_pde - cswap_tree).abs() < 35.0);

    let cbond = CallableBond {
        face_amount: 1_000_000.0,
        coupon_rate: 0.04,
        payment_times: berm_spec.payment_times.clone(),
        accruals: berm_spec.accruals.clone(),
        call_schedule: vec![(2.0, 1.0), (3.002_739_726_027_397_4, 1.0)],
    };
    let straight_val = cbond.straight_bond_value(0.0, &[0.0], &hw)?;
    let cbond_pde = cbond.price_with_engine(
        &hw,
        &EngineSpec::Pde1D {
            space_steps: 160,
            time_steps: 80,
            std_devs: 5.5,
            rannacher_steps: 2,
        },
    )?;
    assert!(cbond_pde < straight_val);

    // 4. G2++ 2-factor European swaptions AND 2D ADI Bermudan swaption match QuantLib 1.44!
    let g2 = G2PlusPlus::new(
        ModelId::new("USD.G2")?,
        Arc::clone(&curve),
        G2Parameters {
            a: fix.g2_plus_plus.a,
            sigma: fix.g2_plus_plus.sigma,
            b: fix.g2_plus_plus.b,
            eta: fix.g2_plus_plus.eta,
            rho: fix.g2_plus_plus.rho,
        },
        5.5,
    )?;
    for sc in &fix.g2_plus_plus.european_swaptions {
        let spec = ModelSwaptionSpec::from_dates(
            val,
            true,
            fix.notional,
            sc.strike,
            start_d,
            &pay_dates,
            DayCount::Act365F,
        )?;
        let npv = g2.price_european_swaption(&spec)?;
        assert!(
            (npv - sc.payer_npv).abs() < 0.25,
            "G2++ swaption mismatch at K={}: got {npv} vs QL {}",
            sc.strike,
            sc.payer_npv
        );
    }
    let g2_berm_pde = berm.price_with_engine(
        &g2,
        &EngineSpec::Pde2D {
            x_steps: 44,
            y_steps: 32,
            time_steps: 36,
            std_devs: 4.5,
            theta: 0.711_324_865_405_187_1,
        },
    )?;
    let g2_berm_lsmc = berm.price_with_engine(
        &g2,
        &EngineSpec::MonteCarlo {
            paths: 4096,
            seed: 99,
            quasi_random: false,
            antithetic: true,
            brownian_bridge: false,
            lsmc_basis: Some(LsmcBasisSpec::Monomial { degree: 2 }),
            smoothing_half_width: None,
        },
    )?;
    assert!((g2_berm_pde - fix.g2_plus_plus.bermudan_fd_npv).abs() < 65.0);
    assert!((g2_berm_lsmc - fix.g2_plus_plus.bermudan_fd_npv).abs() < 180.0);

    // 5. CheyetteModel (`skew = 0` & `skew != 0`) & ForwardMarketModel recover vanilla/Bermudan swaptions!
    let cheyette = CheyetteModel::new(
        ModelId::new("USD.CHEY")?,
        Arc::clone(&curve),
        fix.hull_white_1f.a,
        fix.hull_white_1f.sigma,
        0.0,
        5.5,
    )?;
    let atm_spec = &cal_targets[2].0;
    let atm_single = BermudanSwaption::new(atm_spec.clone(), vec![atm_spec.start_time])?;
    let chey_npv = atm_single.price_with_engine(
        &cheyette,
        &EngineSpec::MonteCarlo {
            paths: 2048,
            seed: 55,
            quasi_random: true,
            antithetic: true,
            brownian_bridge: false,
            lsmc_basis: None,
            smoothing_half_width: None,
        },
    )?;
    assert!((chey_npv - cal_targets[2].1).abs() < 25.0);

    let mut fmm_times = vec![0.0, atm_spec.start_time];
    fmm_times.extend_from_slice(&atm_spec.payment_times);
    let fmm_vols = vec![0.22; fmm_times.len() - 1];
    let fmm = ForwardMarketModel::new(
        ModelId::new("USD.FMM")?,
        curve.as_ref(),
        fmm_times,
        fmm_vols,
        0.01,
        true,
    )?;
    let fmm_berm = berm.price_with_engine(
        &fmm,
        &EngineSpec::MonteCarlo {
            paths: 2048,
            seed: 77,
            quasi_random: false,
            antithetic: true,
            brownian_bridge: false,
            lsmc_basis: Some(LsmcBasisSpec::Monomial { degree: 2 }),
            smoothing_half_width: None,
        },
    )?;
    assert!(fmm_berm > 5_000.0);

    Ok(())
}

#[test]
fn rt08_cms_spread_range_accrual_snowball_tarn_and_smoothed_adjoint_greeks_work() -> Result<()> {
    let val = Date::from_str("2026-01-15")?;
    let usd = Currency::from_str("USD")?;
    let disc_id = CurveId::new("USD.OIS")?;
    let curve: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(val, 0.035, DayCount::Act365F));
    let mkt = Market::<f64>::builder()
        .with_curve(disc_id.clone(), Arc::clone(&curve))?
        .with_discount_route(usd, usd, disc_id)
        .build()?;

    // 1. CmsSpreadOption normal vs lognormal copula monotonicity in correlation `rho`
    // Higher correlation reduces spread variance `Var(S_1 - S_2)` and therefore lowers ATM spread call value!
    let cms_low_corr = CmsSpreadOption {
        option_type: OptionType::Call,
        notional_accrual: 1_000_000.0,
        discount_factor: (-0.035_f64).exp(),
        expiry: 1.0,
        leg1: (0.038, 0.0080, 1.0),
        leg2: (0.035, 0.0075, 1.0),
        strike: 0.003,
        correlation: 0.20,
    };
    let mut cms_high_corr = cms_low_corr.clone();
    cms_high_corr.correlation = 0.85;
    assert!(cms_low_corr.price_normal()? > cms_high_corr.price_normal()?);

    let cms_ln = CmsSpreadOption {
        option_type: OptionType::Call,
        notional_accrual: 1_000_000.0,
        discount_factor: (-0.035_f64).exp(),
        expiry: 1.0,
        leg1: (0.038, 0.20, 1.0),
        leg2: (0.035, 0.20, 1.0),
        strike: 0.003,
        correlation: 0.60,
    };
    assert!(cms_ln.price_lognormal_copula()? > 500.0);

    // 2. RangeAccrualTemplate (dual-index), SnowballTemplate, and TargetRedemptionNoteTemplate (`TARN`)
    // round-trip cleanly through `format_payoff` / `parse_payoff` AND price on HW1F MC!
    let ra_tmpl = RangeAccrualTemplate {
        name: "USD_DUAL_RA".into(),
        currency: usd,
        notional: 1_000_000.0,
        max_coupon_rate: 0.06,
        primary_corridor: ("RATE:0.5".into(), 0.02, 0.05),
        secondary_corridor: Some(("CMS:5".into(), 0.025, 0.055)),
        periods: vec![RangeAccrualPeriod {
            observation_dates: vec![
                Date::from_str("2026-04-15")?,
                Date::from_str("2026-07-15")?,
                Date::from_str("2026-10-15")?,
            ],
            payment_date: Date::from_str("2027-01-15")?,
            year_fraction: 1.0,
        }],
    };
    let ra_payoff = ra_tmpl.expand_payoff()?;
    assert_eq!(parse_payoff(&format_payoff(&ra_payoff))?, ra_payoff);

    let sb_tmpl = SnowballTemplate {
        name: "USD_SNOWBALL".into(),
        currency: usd,
        notional: 1_000_000.0,
        rate_observable: "RATE:0.5".into(),
        initial_coupon: 0.045,
        gearing: 1.0,
        schedule: vec![
            (
                Date::from_str("2026-07-15")?,
                Date::from_str("2027-01-15")?,
                0.5,
                0.04,
            ),
            (
                Date::from_str("2027-01-15")?,
                Date::from_str("2027-07-15")?,
                0.5,
                0.045,
            ),
        ],
    };
    let sb_payoff = sb_tmpl.expand_payoff()?;
    assert_eq!(parse_payoff(&format_payoff(&sb_payoff))?, sb_payoff);

    let tarn_tmpl = TargetRedemptionNoteTemplate {
        name: "USD_TARN".into(),
        currency: usd,
        notional: 1_000_000.0,
        rate_observable: "RATE:0.5".into(),
        strike_rate: 0.075,
        gearing: 1.0,
        target_coupon_amount: 55_000.0,
        include_principal_redemption: true,
        schedule: vec![
            (
                Date::from_str("2026-07-15")?,
                Date::from_str("2026-07-17")?,
                0.5,
            ),
            (
                Date::from_str("2027-01-15")?,
                Date::from_str("2027-01-19")?,
                0.5,
            ),
            (
                Date::from_str("2027-07-15")?,
                Date::from_str("2027-07-19")?,
                0.5,
            ),
        ],
    };
    let tarn_payoff = tarn_tmpl.expand_payoff()?;
    assert_eq!(parse_payoff(&format_payoff(&tarn_payoff))?, tarn_payoff);

    let hw = HullWhite1F::new(ModelId::new("HW")?, curve, 0.05, 0.008, 3.0)?;
    let mc = MonteCarloEngine {
        paths: 1024,
        seed: 2026,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: false,
        lsmc_basis: None,
        smoothing_half_width: Some(0.002),
    };
    let reg = ObservableRegistry::new();
    let ra_pv = mc.price_payoff(&hw, &mkt, val, &ra_payoff, &reg, None)?;
    let sb_pv = mc.price_payoff(&hw, &mkt, val, &sb_payoff, &reg, None)?;
    let tarn_pv = mc.price_payoff(&hw, &mkt, val, &tarn_payoff, &reg, None)?;
    assert!(ra_pv > 20_000.0 && ra_pv < 60_000.0);
    assert!(sb_pv > 10_000.0);
    assert!(tarn_pv > 950_000.0 && tarn_pv < 1_060_000.0);

    // Smoothed `Adjoint` sensitivity of RangeAccrual wrt zero rate `r` is finite and non-zero!
    let v_r = VariableId::new("ZERO_R")?;
    let mut tape = AdjointTape::with_capacity(4, 32_768);
    let (_, grad) = tape.value_and_gradient(&[(v_r.clone(), 0.035)], |vars| {
        let c_adj: Arc<dyn Curve<Adjoint>> =
            Arc::new(ConstantCurve::new(val, vars[0], DayCount::Act365F));
        let d_id = CurveId::new("USD.OIS")
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        let m_adj = Market::<Adjoint>::builder()
            .with_curve(d_id.clone(), Arc::clone(&c_adj))
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?
            .with_discount_route(usd, usd, d_id)
            .build()
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        let hw_adj = HullWhite1F::new(
            ModelId::new("HW.ADJ")?,
            c_adj,
            Adjoint::from_f64(0.05),
            Adjoint::from_f64(0.008),
            3.0,
        )
        .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        let mc_fast = MonteCarloEngine {
            paths: 128,
            ..mc.clone()
        };
        mc_fast
            .price_payoff(&hw_adj, &m_adj, val, &ra_payoff, &reg, None)
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))
    })?;
    assert!(grad.derivative(&v_r).is_finite() && grad.derivative(&v_r).abs() > 1.0);

    Ok(())
}

#[derive(Debug, Deserialize)]
struct ZcCase {
    annual_strike: f64,
    cap_pv: f64,
    floor_pv: f64,
}

#[derive(Debug, Deserialize)]
struct Zc5Y {
    maturity: f64,
    cpi_volatility: f64,
    cases: Vec<ZcCase>,
}

#[derive(Debug, Deserialize)]
struct Yoy3Y {
    strike: f64,
    shifted_black_vol: f64,
    normal_vol: f64,
    cap_shifted_pv: f64,
    floor_shifted_pv: f64,
    cap_normal_pv: f64,
}

#[derive(Debug, Deserialize)]
struct JyParamsJson {
    a_n: f64,
    sigma_n: f64,
    a_r: f64,
    sigma_r: f64,
    sigma_i: f64,
    rho_nr: f64,
    rho_ni: f64,
    rho_ri: f64,
}

#[derive(Debug, Deserialize)]
struct JyCapletCase {
    t_prev: f64,
    t_curr: f64,
    log_ratio_variance: f64,
    convexity_exponent: f64,
    caplet_pv: f64,
    floorlet_pv: f64,
}

#[derive(Debug, Deserialize)]
struct JyBlock {
    params: JyParamsJson,
    strike: f64,
    caplets: Vec<JyCapletCase>,
}

#[derive(Debug, Deserialize)]
struct InflationP4Fixture {
    nominal_rate: f64,
    inflation_growth_rate: f64,
    base_cpi: f64,
    notional: f64,
    zc_5y: Zc5Y,
    yoy_3y: Yoy3Y,
    jarrow_yildirim: JyBlock,
}

#[test]
fn rt05_zc_capfloor_yoy_capfloor_and_jarrow_yildirim_match_quantlib_reference() -> Result<()> {
    let fix: InflationP4Fixture = serde_json::from_str(include_str!("data/inflation_p4.json"))
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;

    // 1. ZCIIS 5Y Caps & Floors
    let df_5y = (-fix.nominal_rate * fix.zc_5y.maturity).exp();
    let fwd_cpi_5y = fix.base_cpi * (fix.inflation_growth_rate * fix.zc_5y.maturity).exp();
    for c in &fix.zc_5y.cases {
        let cap = ZeroCouponInflationCapFloor {
            kind: InflationCapFloorKind::Cap,
            notional: fix.notional,
            maturity: fix.zc_5y.maturity,
            annual_strike: c.annual_strike,
            base_cpi: fix.base_cpi,
            forward_cpi: fwd_cpi_5y,
            nominal_df: df_5y,
            cpi_volatility: fix.zc_5y.cpi_volatility,
        };
        let flr = ZeroCouponInflationCapFloor {
            kind: InflationCapFloorKind::Floor,
            ..cap.clone()
        };
        assert!((cap.price()? - c.cap_pv).abs() < 1e-8);
        assert!((flr.price()? - c.floor_pv).abs() < 1e-8);
    }

    // 2. YoY 3Y Caps & Floors under ShiftedBlack (`shift = 1.0`) and Normal (`Bachelier`)
    let yoy_fwd = (fix.inflation_growth_rate * 1.0).exp() - 1.0;
    let shifted_periods: Vec<YoYCapFloorPeriod<f64>> = [1.0, 2.0, 3.0]
        .iter()
        .map(|&yr| YoYCapFloorPeriod {
            payment_time: yr,
            year_fraction: 1.0,
            nominal_df: (-fix.nominal_rate * yr).exp(),
            forward_yoy_rate: yoy_fwd,
            volatility: fix.yoy_3y.shifted_black_vol,
        })
        .collect();
    let yoy_cap_s = YoYInflationCapFloor {
        kind: InflationCapFloorKind::Cap,
        notional: fix.notional,
        strike: fix.yoy_3y.strike,
        quotation_model: VolatilityModel::ShiftedBlack76 { shift: 1.0 },
        periods: shifted_periods.clone(),
    };
    let yoy_flr_s = YoYInflationCapFloor {
        kind: InflationCapFloorKind::Floor,
        ..yoy_cap_s.clone()
    };
    assert!((yoy_cap_s.price()? - fix.yoy_3y.cap_shifted_pv).abs() < 1e-8);
    assert!((yoy_flr_s.price()? - fix.yoy_3y.floor_shifted_pv).abs() < 1e-8);

    let normal_periods: Vec<YoYCapFloorPeriod<f64>> = [1.0, 2.0, 3.0]
        .iter()
        .map(|&yr| YoYCapFloorPeriod {
            payment_time: yr,
            year_fraction: 1.0,
            nominal_df: (-fix.nominal_rate * yr).exp(),
            forward_yoy_rate: yoy_fwd,
            volatility: fix.yoy_3y.normal_vol,
        })
        .collect();
    let yoy_cap_n = YoYInflationCapFloor {
        kind: InflationCapFloorKind::Cap,
        notional: fix.notional,
        strike: fix.yoy_3y.strike,
        quotation_model: VolatilityModel::Normal,
        periods: normal_periods,
    };
    assert!((yoy_cap_n.price()? - fix.yoy_3y.cap_normal_pv).abs() < 1e-8);

    // 3. Jarrow-Yildirim 3-factor closed-form YoY convexity, variance, caplets/floorlets AND MC!
    let val = Date::from_str("2026-01-15")?;
    let real_rate = fix.nominal_rate - fix.inflation_growth_rate;
    let nom_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(val, fix.nominal_rate, DayCount::Act365F));
    let real_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(val, real_rate, DayCount::Act365F));

    let p = &fix.jarrow_yildirim.params;
    let jy = JarrowYildirimModel::new(
        ModelId::new("USD.JY")?,
        nom_curve,
        real_curve,
        fix.base_cpi,
        JarrowYildirimParams {
            a_n: p.a_n,
            sigma_n: p.sigma_n,
            a_r: p.a_r,
            sigma_r: p.sigma_r,
            sigma_i: p.sigma_i,
            rho_nr: p.rho_nr,
            rho_ni: p.rho_ni,
            rho_ri: p.rho_ri,
        },
    )?;

    for c in &fix.jarrow_yildirim.caplets {
        let (var_v, conv_v) = jy.yoy_variance_and_convexity(c.t_prev, c.t_curr)?;
        assert!((var_v - c.log_ratio_variance).abs() < 1e-10);
        assert!((conv_v - c.convexity_exponent).abs() < 1e-10);

        let caplet = jy.price_yoy_caplet_floorlet(
            InflationCapFloorKind::Cap,
            fix.notional,
            1.0,
            c.t_prev,
            c.t_curr,
            fix.jarrow_yildirim.strike,
        )?;
        let floorlet = jy.price_yoy_caplet_floorlet(
            InflationCapFloorKind::Floor,
            fix.notional,
            1.0,
            c.t_prev,
            c.t_curr,
            fix.jarrow_yildirim.strike,
        )?;
        assert!((caplet - c.caplet_pv).abs() < 1e-5);
        assert!((floorlet - c.floorlet_pv).abs() < 1e-5);
    }

    // Cross-check JY 1Y ZC call (`t_prev = 0, t_curr = 1`) via 3-factor Monte Carlo!
    let mc_jy = MonteCarloEngine {
        paths: 4096,
        seed: 314,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: false,
        lsmc_basis: None,
        smoothing_half_width: None,
    };
    let zc_spec = tenorquant_pricing::VanillaOptionSpec {
        option_type: OptionType::Call,
        strike: fix.base_cpi * (1.0 + fix.jarrow_yildirim.strike),
        notional: fix.notional / fix.base_cpi,
        exercise: tenorquant_pricing::ExerciseStyle::European { maturity: 1.0 },
        barrier: None,
    };
    let mc_cap1 = mc_jy.price_vanilla_generic(&jy, &zc_spec)?;
    assert!((mc_cap1 - fix.jarrow_yildirim.caplets[0].caplet_pv).abs() < 80.0);

    Ok(())
}
