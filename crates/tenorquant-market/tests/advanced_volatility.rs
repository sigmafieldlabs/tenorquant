//! Verification tests for `MK04` Arbitrage-Free SABR (`ArbitrageFreeSabr`), `SmileDynamics`,
//! Breeden–Litzenberger density checks, and `D1/CO03` solver-to-`Adjoint` integration.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{
    Adjoint, AdjointTape, Currency, Date, DayCount, Dual, Extrapolation, Real, VariableId,
};
use tenorquant_data::{
    AsOf, FixingStore, Measure, Quote, QuoteKey, QuoteStatus, ReferenceData, Side, SnapshotBuilder,
    SourceId, Timestamp, template_key,
};
use tenorquant_market::{
    ArbitrageFreeSabr, ArbitrageFreeSabrConfig, CalibrationInstrument, CurveId, CurveSpec,
    CurveValueKind, InterpolationMethod, Market, MarketContext, MarketObjectBuilder,
    NodeCurveBuilder, OptionType, Result, SabrParameters, SmileDynamics, SmileSection,
    SolverProgram, VolatilityModel, VolatilitySurface, black_price, build_adjoint_market,
    calibrate_arbitrage_free_sabr, check_smile_butterfly_arbitrage, evaluate_with_smile_dynamics,
    map_adjoint_gradient_to_quotes, sabr_normal_volatility, solve,
};

#[derive(Deserialize)]
struct AfSabrCase {
    forward: f64,
    alpha: f64,
    rho: f64,
    nu: f64,
    expiry: f64,
    total_mass: f64,
    expected_forward: f64,
    strikes: Vec<f64>,
    call_prices: Vec<f64>,
}

#[derive(Deserialize)]
struct AdvancedVolFixture {
    benign_1y: AfSabrCase,
    extreme_15y: AfSabrCase,
}

struct HaganNormalSection {
    params: SabrParameters<f64>,
    expiry: f64,
}

impl SmileSection<f64> for HaganNormalSection {
    fn model(&self) -> VolatilityModel {
        VolatilityModel::Normal
    }

    fn expiry(&self) -> f64 {
        self.expiry
    }

    fn volatility(&self, forward: f64, strike: f64) -> Result<f64> {
        Ok(sabr_normal_volatility(
            self.params.clone(),
            forward,
            strike,
            0.0,
            self.expiry,
        )?)
    }
}

#[test]
fn arbitrage_free_sabr_matches_reference_conserves_moments_and_eliminates_wing_arbitrage()
-> Result<()> {
    let fixture: AdvancedVolFixture =
        serde_json::from_str(include_str!("data/advanced_volatility.json"))
            .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;

    for case in [&fixture.benign_1y, &fixture.extreme_15y] {
        let model = ArbitrageFreeSabr::new(
            SabrParameters {
                alpha: case.alpha,
                beta: 0.0,
                rho: case.rho,
                nu: case.nu,
            },
            case.expiry,
            VolatilityModel::Normal,
            ArbitrageFreeSabrConfig::default(),
        )?;
        let sol = model.solve_density(case.forward)?;
        assert!((sol.total_mass() - 1.0).abs() < 1e-13);
        assert!((sol.total_mass() - case.total_mass).abs() < 1e-14);
        assert!((sol.expected_forward() - case.forward).abs() < 1e-13);
        assert!((sol.expected_forward() - case.expected_forward).abs() < 1e-14);
        assert!(sol.densities.iter().all(|q| *q >= 0.0));

        for (&k, &ref_call) in case.strikes.iter().zip(&case.call_prices) {
            let call = sol.option_price(k, 1.0, OptionType::Call)?;
            assert!((call - ref_call).abs() < 1e-14);
            // Put-call parity holds to machine precision
            let put = sol.option_price(k, 1.0, OptionType::Put)?;
            assert!(((call - put) - (case.forward - k)).abs() < 1e-14);
        }
    }

    // Extreme 15Y case: Hagan's expansion violates Breeden-Litzenberger convexity in the left wing,
    // while ArbitrageFreeSabr remains 100% arbitrage-free across [-4.5%, +4.3%]!
    let wing_strikes: Vec<f64> = (0..45).map(|i| -0.045 + (i as f64) * 0.002).collect();
    let hagan = HaganNormalSection {
        params: SabrParameters {
            alpha: fixture.extreme_15y.alpha,
            beta: 0.0,
            rho: fixture.extreme_15y.rho,
            nu: fixture.extreme_15y.nu,
        },
        expiry: fixture.extreme_15y.expiry,
    };
    let hagan_check =
        check_smile_butterfly_arbitrage(&hagan, fixture.extreme_15y.forward, &wing_strikes, 1e-6)?;
    assert!(!hagan_check.is_arbitrage_free());
    assert!(hagan_check.min_density < -1.0);

    let af_sabr = ArbitrageFreeSabr::new(
        SabrParameters {
            alpha: fixture.extreme_15y.alpha,
            beta: 0.0,
            rho: fixture.extreme_15y.rho,
            nu: fixture.extreme_15y.nu,
        },
        fixture.extreme_15y.expiry,
        VolatilityModel::Normal,
        ArbitrageFreeSabrConfig::default(),
    )?;
    let af_check = check_smile_butterfly_arbitrage(
        &af_sabr,
        fixture.extreme_15y.forward,
        &wing_strikes,
        1e-6,
    )?;
    assert!(af_check.is_arbitrage_free());
    assert!(af_check.min_density >= -1e-9);

    // Calibration recovers benign 1Y parameters from PDE implied vols
    let cfg = ArbitrageFreeSabrConfig {
        space_steps: 100,
        time_steps: 20,
        std_devs: 5.0,
        shift: 0.0,
    };
    let truth_params = SabrParameters {
        alpha: 0.0072,
        beta: 0.0,
        rho: -0.25,
        nu: 0.32,
    };
    let truth_model =
        ArbitrageFreeSabr::new(truth_params.clone(), 1.0, VolatilityModel::Normal, cfg)?;
    let truth_sol = truth_model.solve_density(0.035)?;
    let cal_strikes = [0.025, 0.030, 0.035, 0.040, 0.045];
    let target_vols: Vec<f64> = cal_strikes
        .iter()
        .map(|&k| truth_sol.implied_volatility(k, VolatilityModel::Normal))
        .collect::<tenorquant_core::Result<_>>()?;
    let fit = calibrate_arbitrage_free_sabr(
        0.035,
        &cal_strikes,
        1.0,
        &target_vols,
        VolatilityModel::Normal,
        SabrParameters {
            alpha: 0.0060,
            beta: 0.0,
            rho: 0.0,
            nu: 0.20,
        },
        cfg,
    )?;
    assert!(fit.objective < 1e-14);
    assert!((fit.parameters.alpha - truth_params.alpha).abs() < 1e-5);
    assert!((fit.parameters.rho - truth_params.rho).abs() < 1e-4);
    assert!((fit.parameters.nu - truth_params.nu).abs() < 1e-4);
    Ok(())
}

#[test]
fn smile_dynamics_sticky_strike_vs_moneyness_and_adjoint_solver_mapping_agree() -> Result<()> {
    let val_date = Date::from_ymd(2026, 11, 20)?;
    // Downward-skewed equity/FX smile: `d(sigma)/dK < 0`
    let surface = VolatilitySurface::new(
        val_date,
        vec![0.5, 1.0],
        vec![80.0, 100.0, 120.0],
        vec![
            vec![
                Dual::constant(0.26),
                Dual::constant(0.20),
                Dual::constant(0.16),
            ],
            vec![
                Dual::constant(0.25),
                Dual::constant(0.20),
                Dual::constant(0.16),
            ],
        ],
    )?;

    let f_id = VariableId::new("FWD")?;
    let f_dual = Dual::variable(f_id.clone(), 100.0);
    let k_dual = Dual::constant(110.0);

    let v_sticky_k = evaluate_with_smile_dynamics(
        &surface,
        SmileDynamics::StickyStrike,
        1.0,
        100.0,
        f_dual.clone(),
        k_dual.clone(),
    )?;
    let v_sticky_m = evaluate_with_smile_dynamics(
        &surface,
        SmileDynamics::StickyMoneyness,
        1.0,
        100.0,
        f_dual.clone(),
        k_dual.clone(),
    )?;
    let v_sticky_d = evaluate_with_smile_dynamics(
        &surface,
        SmileDynamics::StickyDelta,
        1.0,
        100.0,
        f_dual.clone(),
        k_dual.clone(),
    )?;

    assert_eq!(v_sticky_k.derivative(&f_id), 0.0);
    // Slope above 100 is `(0.16 - 0.20)/20 = -0.002`, below 100 is `(0.20 - 0.25)/20 = -0.0025`;
    // As F increases, `K_eff = 100 * 100 / F < 100`, so `d(sigma)/dF = -1.0 * (-0.0025) = +0.0025 > 0`!
    assert!(v_sticky_m.derivative(&f_id) > 0.001);
    assert!(v_sticky_d.derivative(&f_id) > v_sticky_m.derivative(&f_id));

    let call_sk = black_price(
        f_dual.clone(),
        k_dual.clone(),
        Dual::constant(1.0),
        v_sticky_k,
        Dual::constant(1.0),
        OptionType::Call,
    )?;
    let call_sm = black_price(
        f_dual,
        k_dual,
        Dual::constant(1.0),
        v_sticky_m,
        Dual::constant(1.0),
        OptionType::Call,
    )?;
    // Positive `d(sigma)/dF` under downward skew increases call delta relative to sticky-strike!
    assert!(call_sm.derivative(&f_id) > call_sk.derivative(&f_id));

    // Solver -> Market<Adjoint> -> map_adjoint_gradient_to_quotes exact match against Dual!
    let usd = Currency::new("USD")?;
    let d1 = Date::from_ymd(2027, 11, 20)?;
    let d2 = Date::from_ymd(2028, 11, 20)?;
    let spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.DISC")?,
        currency: Some(usd),
        valuation_date: val_date,
        nodes: vec![val_date, d1, d2],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    };

    #[derive(Clone)]
    struct ZeroRateObs {
        date: Date,
        currency: Currency,
        key: QuoteKey,
    }
    impl<T: Real> CalibrationInstrument<T> for ZeroRateObs {
        fn key(&self) -> &QuoteKey {
            &self.key
        }
        fn value(&self, market: &Market<T>, _ctx: &MarketContext) -> Result<T> {
            market
                .discount(self.currency, self.currency)?
                .zero_rate(self.date, DayCount::Act365F)
        }
    }

    let q1 = template_key("USD.ZERO", "1Y", Measure::ZeroRate, Side::Mid)?;
    let q2 = template_key("USD.ZERO", "2Y", Measure::ZeroRate, Side::Mid)?;
    let ref_data = Arc::new(ReferenceData::from_json(include_str!(
        "../../../data/reference/initial.json"
    ))?);
    let ctx = MarketContext::new(val_date, Arc::clone(&ref_data));
    let snap = SnapshotBuilder::new(AsOf {
        date: val_date,
        close: "EOD".parse()?,
    })
    .with_canonical_quote(
        q1.clone(),
        Quote {
            value: 0.04,
            observed: Timestamp::new("2026-11-20T17:00:00Z")?,
            source: SourceId::new("TEST")?,
            status: QuoteStatus::Live,
        },
    )?
    .with_canonical_quote(
        q2.clone(),
        Quote {
            value: 0.045,
            observed: Timestamp::new("2026-11-20T17:00:00Z")?,
            source: SourceId::new("TEST")?,
            status: QuoteStatus::Live,
        },
    )?
    .build(ref_data.version())?;

    let prog_dual = SolverProgram::<Dual>::new(
        vec![Arc::new(NodeCurveBuilder::new(
            spec.clone(),
            vec![0.96, 0.91],
        )?)],
        vec![
            Arc::new(ZeroRateObs {
                date: d1,
                currency: usd,
                key: q1,
            }),
            Arc::new(ZeroRateObs {
                date: d2,
                currency: usd,
                key: q2,
            }),
        ],
    )?;
    let solved = solve(prog_dual, &snap, &ctx)?;
    let mid_date = Date::from_ymd(2028, 5, 20)?;
    let pv_dual = solved.market.discount(usd, usd)?.value(mid_date)? * Dual::constant(1_000_000.0);
    let p_grad_dual: Vec<f64> = solved
        .variables
        .iter()
        .map(|v| pv_dual.derivative(v))
        .collect();
    let q_grad_dual = [
        p_grad_dual[0] * solved.parameter_sensitivity.get(0, 0)?
            + p_grad_dual[1] * solved.parameter_sensitivity.get(1, 0)?,
        p_grad_dual[0] * solved.parameter_sensitivity.get(0, 1)?
            + p_grad_dual[1] * solved.parameter_sensitivity.get(1, 1)?,
    ];

    let adj_builders: Vec<Arc<dyn MarketObjectBuilder<Adjoint>>> =
        vec![Arc::new(NodeCurveBuilder::new(spec, vec![0.96, 0.91])?)];
    let mut tape = AdjointTape::new();
    let out = tape.record(|scope| {
        let mkt = build_adjoint_market(
            &adj_builders,
            &solved.parameters,
            FixingStore::new(),
            scope,
            &ctx,
        )
        .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        let df = mkt
            .discount(usd, usd)
            .and_then(|c| c.value(mid_date))
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        Ok(df * Adjoint::constant(1_000_000.0))
    })?;
    let adj_grad = tape.gradient(out)?;
    let q_grad_adj = map_adjoint_gradient_to_quotes(
        &adj_grad,
        &solved.variables,
        &solved.parameter_sensitivity,
    )?;
    assert!((out.value() - pv_dual.value()).abs() < 1e-10);
    assert!((q_grad_adj[0] - q_grad_dual[0]).abs() < 1e-9);
    assert!((q_grad_adj[1] - q_grad_dual[1]).abs() < 1e-9);
    Ok(())
}
