//! Independent reference and 1-year full-revaluation verification for AN03 P3 market risk.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_analytics::{
    FactorHistorySpec, HistoricalSimConfig, Portfolio, Trade, butterfly_curve_stress,
    christoffersen_backtest, component_covariance_var, evaluate_scenarios, ewma_covariance,
    historical_full_revaluation, kupiec_pof_backtest, parallel_curve_stress, pca_history,
    project_risk_onto_pca, sample_covariance, steepener_flattener_stress,
    synthesise_factor_history,
};
use tenorquant_core::{Currency, Date, DayCount, Dual, Extrapolation, Matrix, Tenor};
use tenorquant_data::{
    AsOf, MarketSnapshot, Measure, MissingHistoryPolicy, Provenance, Quote, QuoteStatus,
    ReferenceData, ReturnTransform, Side, SnapshotBuilder, SourceId, Timestamp, template_key,
};
use tenorquant_market::{
    CalibrationInstrument, CorrelationMatrix, CurveId, CurveSpec, CurveValueKind, FactorId,
    InterpolationMethod, MarketContext, MarketObjectBuilder, SolverProgram,
};
use tenorquant_pricing::Instrument;
use tenorquant_rates::{
    InstrumentConventionCatalogue, Ois, OisTrade, RateCurveBuilder, RateCurveSpec, RatesDocument,
};

#[derive(Deserialize)]
struct PcaFixture {
    eigenvalues: Vec<f64>,
    explained_variance_ratio: Vec<f64>,
    loadings: Vec<Vec<f64>>,
    sensitivities: Vec<f64>,
    pc_exposures: Vec<f64>,
    variance_shares: Vec<f64>,
    total_std_dev: f64,
}

#[derive(Deserialize)]
struct ComponentVarFixture {
    means: Vec<f64>,
    covariance: Vec<Vec<f64>>,
    weights: Vec<f64>,
    confidence: f64,
    total_var: f64,
    marginal_var: Vec<f64>,
    component_var: Vec<f64>,
    incremental_var: Vec<f64>,
}

#[derive(Deserialize)]
struct BacktestFixture {
    confidence: f64,
    pnl: Vec<f64>,
    var_forecasts: Vec<f64>,
    exceptions: usize,
    lr_pof: f64,
    p_value_pof: f64,
    transitions: [usize; 4],
    lr_ind: f64,
    lr_cc: f64,
    p_value_cc: f64,
}

#[derive(Deserialize)]
struct MarketRiskP3Fixture {
    history_rows: Vec<Vec<f64>>,
    sample_means: Vec<f64>,
    sample_covariance: Vec<Vec<f64>>,
    ewma_lambda: f64,
    ewma_means: Vec<f64>,
    ewma_covariance: Vec<Vec<f64>>,
    pca: PcaFixture,
    component_var: ComponentVarFixture,
    backtest: BacktestFixture,
}

#[test]
fn ewma_pca_component_var_and_backtests_match_independent_python_reference()
-> tenorquant_market::Result<()> {
    let fixture: MarketRiskP3Fixture =
        serde_json::from_str(include_str!("data/market_risk_p3.json"))
            .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;

    let (s_means, s_cov) = sample_covariance(&fixture.history_rows)?;
    for (i, (&s_m, &ref_m)) in s_means.iter().zip(&fixture.sample_means).enumerate() {
        assert!((s_m - ref_m).abs() < 1e-16);
        for (j, &ref_c) in fixture.sample_covariance[i].iter().enumerate() {
            assert!((s_cov.get(i, j)? - ref_c).abs() < 1e-16);
        }
    }

    let (e_means, e_cov) = ewma_covariance(&fixture.history_rows, fixture.ewma_lambda)?;
    for (i, (&e_m, &ref_m)) in e_means.iter().zip(&fixture.ewma_means).enumerate() {
        assert!((e_m - ref_m).abs() < 1e-16);
        for (j, &ref_c) in fixture.ewma_covariance[i].iter().enumerate() {
            assert!((e_cov.get(i, j)? - ref_c).abs() < 1e-16);
        }
    }

    let pca = pca_history(&fixture.history_rows)?;
    for k in 0..3 {
        assert!((pca.eigenvalues[k] - fixture.pca.eigenvalues[k]).abs() < 1e-15);
        assert!(
            (pca.explained_variance_ratio[k] - fixture.pca.explained_variance_ratio[k]).abs()
                < 1e-13
        );
        for r in 0..3 {
            assert!((pca.loadings.get(r, k)? - fixture.pca.loadings[r][k]).abs() < 1e-12);
        }
    }
    assert!((pca.cumulative_variance_ratio[2] - 1.0).abs() < 1e-12);

    let proj = project_risk_onto_pca(&fixture.pca.sensitivities, &pca)?;
    for k in 0..3 {
        assert!((proj.pc_exposures[k] - fixture.pca.pc_exposures[k]).abs() < 1e-8);
        assert!((proj.variance_shares[k] - fixture.pca.variance_shares[k]).abs() < 1e-12);
    }
    assert!((proj.total_std_dev - fixture.pca.total_std_dev).abs() < 1e-8);

    let flat_cov: Vec<f64> = fixture
        .component_var
        .covariance
        .iter()
        .flatten()
        .copied()
        .collect();
    let cov_mat = Matrix::new(3, 3, flat_cov)?;
    let comp = component_covariance_var(
        &fixture.component_var.means,
        &cov_mat,
        &fixture.component_var.weights,
        fixture.component_var.confidence,
    )?;
    assert!((comp.total.value_at_risk - fixture.component_var.total_var).abs() < 1e-9);
    let comp_sum: f64 = comp.component_var.iter().sum();
    assert!((comp_sum - comp.total.value_at_risk).abs() < 1e-10);
    for i in 0..3 {
        assert!((comp.marginal_var[i] - fixture.component_var.marginal_var[i]).abs() < 1e-9);
        assert!((comp.component_var[i] - fixture.component_var.component_var[i]).abs() < 1e-9);
        assert!((comp.incremental_var[i] - fixture.component_var.incremental_var[i]).abs() < 1e-9);
    }

    let kup = kupiec_pof_backtest(
        &fixture.backtest.pnl,
        &fixture.backtest.var_forecasts,
        fixture.backtest.confidence,
    )?;
    assert_eq!(kup.exceptions, fixture.backtest.exceptions);
    assert!((kup.lr_pof - fixture.backtest.lr_pof).abs() < 1e-12);
    assert!((kup.p_value - fixture.backtest.p_value_pof).abs() < 1e-12);

    let chr = christoffersen_backtest(
        &fixture.backtest.pnl,
        &fixture.backtest.var_forecasts,
        fixture.backtest.confidence,
    )?;
    assert_eq!(
        chr.transitions,
        (
            fixture.backtest.transitions[0],
            fixture.backtest.transitions[1],
            fixture.backtest.transitions[2],
            fixture.backtest.transitions[3],
        )
    );
    assert!((chr.lr_ind - fixture.backtest.lr_ind).abs() < 1e-12);
    assert!((chr.lr_cc - fixture.backtest.lr_cc).abs() < 1e-12);
    assert!((chr.p_value_cc - fixture.backtest.p_value_cc).abs() < 1e-12);
    Ok(())
}

#[test]
fn one_year_252_day_full_revaluation_history_and_stress_templates() -> tenorquant_market::Result<()>
{
    let base_ref = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut ref_builder = base_ref.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?
        .register(&mut ref_builder);
    let reference = Arc::new(ref_builder.build()?);
    let valuation = Date::from_ymd(2026, 11, 20)?;
    let context = MarketContext::new(valuation, Arc::clone(&reference));
    let usd = Currency::new("USD")?;

    let sofr_conv = reference.get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    let tenors = [Tenor::Years(2), Tenor::Years(5), Tenor::Years(10)];
    let base_rates = [0.0410, 0.0395, 0.0385];
    let mut keys = Vec::new();
    let mut nodes = vec![valuation];
    let mut init_dfs = Vec::new();
    let mut cal_insts: Vec<Arc<dyn CalibrationInstrument<Dual>>> = Vec::new();

    let mut snap_builder = SnapshotBuilder::new(AsOf {
        date: valuation,
        close: "EOD".parse()?,
    });
    for (&tenor, &rate) in tenors.iter().zip(&base_rates) {
        let key = template_key(
            "USD.SOFR.OIS",
            &tenor.to_string(),
            Measure::ParRate,
            Side::Mid,
        )?;
        snap_builder = snap_builder.with_canonical_quote(
            key.clone(),
            Quote {
                value: rate,
                observed: Timestamp::new("2026-11-20T17:00:00Z")?,
                source: SourceId::new("SYNTHETIC")?,
                status: QuoteStatus::Synthetic,
            },
        )?;
        let ois = Ois::from_convention(
            &sofr_conv,
            OisTrade {
                date: valuation,
                tenor,
                fixed_rate: 0.0,
                notional: 1_000_000.0,
                currency: usd,
                pay_fixed: true,
            },
            &reference,
        )?
        .with_quote_key(key.clone());
        let sched = reference.make_schedule(&ois.fixed.schedule)?;
        let mat =
            sched.periods().last().map(|p| p.payment).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification("empty sched".into())
            })?;
        nodes.push(mat);
        init_dfs.push((-rate * (valuation.days_until(mat) as f64 / 365.0)).exp());
        cal_insts.push(Arc::new(ois));
        keys.push(key);
    }
    let base_snapshot: MarketSnapshot = snap_builder.build(reference.version())?;

    let curve_spec = RateCurveSpec::new(
        CurveSpec {
            schema_version: 1,
            id: CurveId::new("USD.SOFR")?,
            currency: Some(usd),
            valuation_date: valuation,
            nodes,
            interpolation: InterpolationMethod::LogLinear,
            extrapolation: Extrapolation::FlatForward,
            day_count: DayCount::Act365F,
            kind: CurveValueKind::DiscountFactor,
        },
        "USD.SOFR".parse()?,
    );
    let builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![Arc::new(RateCurveBuilder::new(
        curve_spec,
        init_dfs.clone(),
    )?)];
    let program = SolverProgram::new(builders, cal_insts)?;

    // Synthesize 253 daily snapshots -> 252 daily transitions (1 trading year)
    let corr = CorrelationMatrix::new(
        vec![FactorId::new("PC1.LEVEL")?, FactorId::new("PC2.SLOPE")?],
        vec![1.0, -0.15, -0.15, 1.0],
    )?;
    let start_hist = Date::from_ymd(2025, 11, 20)?;
    let mut hist_dates = Vec::with_capacity(253);
    for step in 0..253_i32 {
        hist_dates.push(start_hist.add_days(step)?);
    }
    let syn = synthesise_factor_history(
        &FactorHistorySpec {
            history_id: "USD.SOFR.1Y.SYNTH".into(),
            close: "EOD".parse()?,
            source: SourceId::new("SYNTHETIC")?,
            reference_data_version: reference.version().to_owned(),
            provenance: Provenance {
                source: "AN05-SYNTHETIC".into(),
                verified: Date::from_ymd(2026, 11, 20)?,
                notes: Some("Synthetic 1-year 252-transition SOFR history".into()),
            },
            dates: hist_dates,
            initial_parameters: init_dfs.clone(),
            loadings: vec![
                -2.0, 1.2, //
                -5.0, 0.0, //
                -9.5, -5.5,
            ],
            factor_std_devs: vec![4.5e-4, 2.0e-4],
            parameter_bounds: Some((0.20, 0.9999)),
            observation_noise_std_dev: 0.2e-4,
            seed: 20261120,
        },
        Some(&corr),
        &context,
        |dt| {
            let mut d_nodes = vec![dt];
            for &tenor in &tenors {
                let swap = Ois::from_convention(
                    &sofr_conv,
                    OisTrade {
                        date: dt,
                        tenor,
                        fixed_rate: 0.0,
                        notional: 1_000_000.0,
                        currency: usd,
                        pay_fixed: true,
                    },
                    &reference,
                )?;
                let sch = reference.make_schedule(&swap.fixed.schedule)?;
                let mat = sch.periods().last().map(|p| p.payment).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification("empty".into())
                })?;
                d_nodes.push(mat);
            }
            let d_spec = RateCurveSpec::new(
                CurveSpec {
                    schema_version: 1,
                    id: CurveId::new("USD.SOFR")?,
                    currency: Some(usd),
                    valuation_date: dt,
                    nodes: d_nodes,
                    interpolation: InterpolationMethod::LogLinear,
                    extrapolation: Extrapolation::FlatForward,
                    day_count: DayCount::Act365F,
                    kind: CurveValueKind::DiscountFactor,
                },
                "USD.SOFR".parse()?,
            );
            Ok(vec![Arc::new(RateCurveBuilder::new(
                d_spec,
                init_dfs.clone(),
            )?)])
        },
        |dt| {
            let mut d_insts: Vec<Arc<dyn CalibrationInstrument<f64>>> = Vec::new();
            for (&tenor, key) in tenors.iter().zip(&keys) {
                let swap = Ois::from_convention(
                    &sofr_conv,
                    OisTrade {
                        date: dt,
                        tenor,
                        fixed_rate: 0.0,
                        notional: 1_000_000.0,
                        currency: usd,
                        pay_fixed: true,
                    },
                    &reference,
                )?
                .with_quote_key(key.clone());
                d_insts.push(Arc::new(swap));
            }
            Ok(d_insts)
        },
    )?;

    let receive_5y = Ois::from_convention(
        &sofr_conv,
        OisTrade {
            date: valuation,
            tenor: Tenor::Years(5),
            fixed_rate: 0.0395,
            notional: 10_000_000.0,
            currency: usd,
            pay_fixed: false,
        },
        &reference,
    )?;
    let pay_10y = Ois::from_convention(
        &sofr_conv,
        OisTrade {
            date: valuation,
            tenor: Tenor::Years(10),
            fixed_rate: 0.0385,
            notional: 5_000_000.0,
            currency: usd,
            pay_fixed: true,
        },
        &reference,
    )?;
    let portfolio = Portfolio::new(vec![
        Trade::new("REC-5Y", Instrument::new(receive_5y.clone()), 1.0, usd)?,
        Trade::new("PAY-10Y", Instrument::new(pay_10y), 1.0, usd)?,
    ])?;

    let report = historical_full_revaluation(
        &portfolio,
        &program,
        &base_snapshot,
        &syn.history,
        &HistoricalSimConfig {
            keys: keys.clone(),
            transform: ReturnTransform::Absolute,
            missing_policy: MissingHistoryPolicy::Strict,
            confidence: 0.99,
            reporting_currency: usd,
            require_complete: true,
        },
        &context,
    )?;
    assert_eq!(report.dates.len(), 252);
    assert!(report.batch.is_complete());
    assert_eq!(report.var.observations, Some(252));
    assert!(report.var.value_at_risk > 0.0);
    assert!(report.var.expected_shortfall >= report.var.value_at_risk);

    // Stress templates check
    let parallel_up = parallel_curve_stress("PARALLEL+50BP", &keys, 50.0);
    let steepener = steepener_flattener_stress(
        "2s10s_STEEPENER+25BP",
        &[
            (keys[0].clone(), 2.0),
            (keys[1].clone(), 5.0),
            (keys[2].clone(), 10.0),
        ],
        5.0,
        25.0,
    )?;
    let fly = butterfly_curve_stress(
        "2s5s10s_FLY",
        keys[0].clone(),
        keys[1].clone(),
        keys[2].clone(),
        -10.0,
        20.0,
    );
    let stress_batch = evaluate_scenarios(
        &receive_5y,
        &program,
        &base_snapshot,
        &[parallel_up, steepener, fly],
        &context,
    );
    assert!(stress_batch.is_complete());
    let pnls = stress_batch.pnl();
    // Receive-fixed 5Y swap loses under +50bp parallel and +20bp 5Y belly cheapening!
    assert!(pnls[0].unwrap_or(0.0) < -100_000.0);
    assert!(pnls[2].unwrap_or(0.0) < -50_000.0);
    Ok(())
}
