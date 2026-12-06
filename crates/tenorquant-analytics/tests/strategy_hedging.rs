//! Verification tests for AN06 asset-neutral strategy and AN07 hedge construction.

use std::sync::Arc;

use tenorquant_analytics::{
    HedgeObjective, HedgeSet, Portfolio, PreTradeBookState, PreTradeCandidate, PreTradeRiskModel,
    ScheduledCashflow, StrategyHorizonSpec, Trade, delta, evaluate_carry_and_roll,
    evaluate_pre_trade_impact, risk_based_bid_offer_charge, solve_hedge, with_risk_adjusted_return,
};
use tenorquant_core::{Currency, Date, DayCount, Dual, Extrapolation, Matrix, Tenor};
use tenorquant_data::{
    AsOf, Measure, Quote, QuoteStatus, ReferenceData, Side, SnapshotBuilder, SourceId, Timestamp,
    template_key,
};
use tenorquant_market::{
    CalibrationInstrument, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, MarketContext,
    MarketObjectBuilder, SolverProgram, solve,
};
use tenorquant_pricing::Instrument;
use tenorquant_rates::{
    InstrumentConventionCatalogue, Ois, OisTrade, RateCurveBuilder, RateCurveSpec, RatesDocument,
};

type SofrEnv = (
    Arc<ReferenceData>,
    MarketContext,
    tenorquant_market::SolveResult<Dual>,
    tenorquant_market::Market<f64>,
    Vec<tenorquant_data::QuoteKey>,
);

fn build_sofr_env(rates: [f64; 3]) -> tenorquant_market::Result<SofrEnv> {
    let base_ref = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut ref_builder = base_ref.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?
        .register(&mut ref_builder);
    let reference = Arc::new(ref_builder.build()?);
    let valuation = Date::from_ymd(2026, 11, 20)?;
    let context = MarketContext::new(valuation, Arc::clone(&reference));
    let usd = Currency::new("USD")?;
    let sofr = reference.get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;

    let tenors = [Tenor::Years(2), Tenor::Years(5), Tenor::Years(10)];
    let mut keys = Vec::new();
    let mut nodes = vec![valuation];
    let mut init_dfs = Vec::new();
    let mut insts: Vec<Arc<dyn CalibrationInstrument<Dual>>> = Vec::new();
    let mut snap = SnapshotBuilder::new(AsOf {
        date: valuation,
        close: "EOD".parse()?,
    });
    for (&tenor, &rate) in tenors.iter().zip(&rates) {
        let key = template_key(
            "USD.SOFR.OIS",
            &tenor.to_string(),
            Measure::ParRate,
            Side::Mid,
        )?;
        snap = snap.with_canonical_quote(
            key.clone(),
            Quote {
                value: rate,
                observed: Timestamp::new("2026-11-20T17:00:00Z")?,
                source: SourceId::new("SYNTHETIC")?,
                status: QuoteStatus::Synthetic,
            },
        )?;
        let ois = Ois::from_convention(
            &sofr,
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
        let mat = sched
            .periods()
            .last()
            .map(|p| p.payment)
            .ok_or_else(|| tenorquant_market::Error::InvalidSpecification("empty".into()))?;
        nodes.push(mat);
        init_dfs.push((-rate * (valuation.days_until(mat) as f64 / 365.0)).exp());
        insts.push(Arc::new(ois));
        keys.push(key);
    }
    let snapshot = snap.build(reference.version())?;
    let spec = RateCurveSpec::new(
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
    let dual_builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![Arc::new(
        RateCurveBuilder::new(spec.clone(), init_dfs.clone())?,
    )];
    let solved = solve(
        SolverProgram::new(dual_builders, insts)?,
        &snapshot,
        &context,
    )?;

    let mut scalar_mb = tenorquant_market::MarketBuilder::<f64>::new();
    RateCurveBuilder::new(spec, init_dfs)?.build(&solved.parameters, &mut scalar_mb, &context)?;
    let scalar_market = scalar_mb.build()?;
    Ok((reference, context, solved, scalar_market, keys))
}

#[test]
fn carry_and_roll_flat_vs_steep_curve_and_risk_adjusted_metrics() -> tenorquant_market::Result<()> {
    let usd = Currency::new("USD")?;
    let horizon = Date::from_ymd(2027, 2, 20)?;

    // 1. Flat curve -> pure roll-down vanishes
    let (reference, context, solved_flat, market_flat, keys_flat) =
        build_sofr_env([0.04, 0.04, 0.04])?;
    let sofr = reference.get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    let rec_5y_flat = Ois::from_convention(
        &sofr,
        OisTrade {
            date: context.valuation,
            tenor: Tenor::Years(5),
            fixed_rate: 0.04,
            notional: 10_000_000.0,
            currency: usd,
            pay_fixed: false,
        },
        &reference,
    )?;
    let port_flat = Portfolio::new(vec![
        Trade::new("REC-5Y", Instrument::new(rec_5y_flat), 1.0, usd)?.with_cashflows(vec![
            ScheduledCashflow {
                payment: Date::from_ymd(2027, 1, 15)?,
                currency: usd,
                amount: 2_500.0,
            },
        ]),
    ])?;
    let spec_horizon = StrategyHorizonSpec::new(horizon, usd).with_overnight_indices(vec![(
        "USD.SOFR".parse()?,
        "US.SETTLEMENT".parse()?,
        DayCount::Act360,
    )]);
    let rep_flat = evaluate_carry_and_roll(&port_flat, &market_flat, &context, &spec_horizon)?;
    assert!((rep_flat.roll_down).abs() < 5.0);
    assert!((rep_flat.interim_cashflows - 2_500.0).abs() < 1e-10);
    assert!((rep_flat.carry + rep_flat.roll_down - rep_flat.total_expected_pnl).abs() < 1e-10);

    // 2. Steep upward-sloping curve (3% -> 4% -> 5%) -> receive-fixed 5Y swap earns positive roll-down!
    let (reference2, context2, solved_steep, market_steep, keys_steep) =
        build_sofr_env([0.030, 0.040, 0.050])?;
    let sofr2 = reference2.get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    let probe_5y = Ois::from_convention(
        &sofr2,
        OisTrade {
            date: context2.valuation,
            tenor: Tenor::Years(5),
            fixed_rate: 0.0,
            notional: 10_000_000.0,
            currency: usd,
            pay_fixed: false,
        },
        &reference2,
    )?;
    let par_5y = probe_5y.par_rate(&market_steep, &context2)?;
    let rec_5y_steep = Ois::from_convention(
        &sofr2,
        OisTrade {
            date: context2.valuation,
            tenor: Tenor::Years(5),
            fixed_rate: par_5y,
            notional: 10_000_000.0,
            currency: usd,
            pay_fixed: false,
        },
        &reference2,
    )?;
    let d_steep = delta(&rec_5y_steep, &solved_steep, &context2)?;
    let port_steep = Portfolio::new(vec![Trade::new(
        "REC-5Y-STEEP",
        Instrument::new(rec_5y_steep),
        1.0,
        usd,
    )?])?;
    let rep_steep = evaluate_carry_and_roll(&port_steep, &market_steep, &context2, &spec_horizon)?;
    assert!(rep_steep.roll_down > 5_000.0);
    assert!((rep_steep.carry + rep_steep.roll_down - rep_steep.total_expected_pnl).abs() < 1e-10);

    let annual_cov = Matrix::new(
        3,
        3,
        vec![
            6.4e-5, 5.2e-5, 4.5e-5, //
            5.2e-5, 5.8e-5, 5.1e-5, //
            4.5e-5, 5.1e-5, 5.5e-5,
        ],
    )?;
    let enriched = with_risk_adjusted_return(rep_steep, &d_steep, &keys_steep, &annual_cov)?;
    assert!(enriched.parallel_dv01.unwrap_or(0.0) < -4_000.0);
    assert!(enriched.breakeven_parallel_bp.unwrap_or(0.0) > 0.0);
    assert!(enriched.horizon_pnl_std_dev.unwrap_or(0.0) > 1_000.0);
    assert!(enriched.information_ratio.is_some());
    let _ = (solved_flat, keys_flat);
    Ok(())
}

#[test]
fn hedge_solver_bid_offer_netting_and_pre_trade_impact() -> tenorquant_market::Result<()> {
    let usd = Currency::new("USD")?;
    let (reference, context, solved, _market, keys) = build_sofr_env([0.041, 0.0395, 0.0385])?;
    let sofr = reference.get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;

    // Unhedged book: receive-fixed 5Y ($20M) + pay-fixed 7Y ($12M, sits between 5Y and 10Y pillars!)
    let rec_5y = Ois::from_convention(
        &sofr,
        OisTrade {
            date: context.valuation,
            tenor: Tenor::Years(5),
            fixed_rate: 0.0395,
            notional: 20_000_000.0,
            currency: usd,
            pay_fixed: false,
        },
        &reference,
    )?;
    let pay_7y = Ois::from_convention(
        &sofr,
        OisTrade {
            date: context.valuation,
            tenor: Tenor::Years(7),
            fixed_rate: 0.0390,
            notional: 12_000_000.0,
            currency: usd,
            pay_fixed: true,
        },
        &reference,
    )?;
    let d_rec_5y = delta(&rec_5y, &solved, &context)?;
    let d_pay_7y = delta(&pay_7y, &solved, &context)?;
    let mut combined_map = d_rec_5y.values.clone();
    for (k, v) in &d_pay_7y.values {
        *combined_map.entry(k.clone()).or_insert(0.0) += v;
    }
    let target_delta = tenorquant_analytics::RiskVector {
        unit: d_rec_5y.unit,
        values: combined_map,
    };

    // Build 3-pillar OIS hedge set ($1M per unit, half-spread $125 per $1M)
    let mut hedge_trades = Vec::new();
    for (id, tenor) in [
        ("H-2Y", Tenor::Years(2)),
        ("H-5Y", Tenor::Years(5)),
        ("H-10Y", Tenor::Years(10)),
    ] {
        let h_ois = Ois::from_convention(
            &sofr,
            OisTrade {
                date: context.valuation,
                tenor,
                fixed_rate: 0.0395,
                notional: 1_000_000.0,
                currency: usd,
                pay_fixed: true,
            },
            &reference,
        )?;
        hedge_trades.push((Trade::new(id, Instrument::new(h_ois), 1.0, usd)?, 125.0));
    }
    let hedge_set = HedgeSet::from_solved_trades(&hedge_trades, &solved, &context, usd)?;

    // Exact unconstrained square hedge cancels all 3 quote deltas to < 1e-8!
    let exact = solve_hedge(
        &target_delta,
        &hedge_set,
        &HedgeObjective::MinimumResidualNorm { damping: 0.0 },
    )?;
    assert!(exact.unhedged_l2_norm > 2_000.0);
    assert!(exact.residual_l2_norm < 1e-8);
    assert!(exact.total_bid_offer_cost > 0.0);

    // Minimum-variance hedge using only 2Y and 10Y wings to hedge the unhedged 5Y belly swap!
    let wing_set = HedgeSet::new(vec![
        hedge_set.instruments[0].clone().with_lot_size(0.1),
        hedge_set.instruments[2].clone().with_lot_size(0.1),
    ])?;
    let daily_cov = Matrix::new(
        3,
        3,
        vec![
            3.6e-7, 3.0e-7, 2.5e-7, //
            3.0e-7, 3.2e-7, 2.9e-7, //
            2.5e-7, 2.9e-7, 3.1e-7,
        ],
    )?;
    let min_var = solve_hedge(
        &d_rec_5y,
        &wing_set,
        &HedgeObjective::MinimumVariance {
            quote_keys: keys.clone(),
            covariance: daily_cov.clone(),
            cost_penalty: 0.0,
        },
    )?;
    assert!(min_var.variance_reduction_ratio.unwrap_or(0.0) > 0.90);

    // Risk-based bid-offer charge on offsetting 5Y/7Y book is strictly less than sum of standalone charges
    let bo_rec = risk_based_bid_offer_charge(&d_rec_5y, &keys, &daily_cov, 0.5)?;
    let bo_pay = risk_based_bid_offer_charge(&d_pay_7y, &keys, &daily_cov, 0.5)?;
    let bo_net = risk_based_bid_offer_charge(&target_delta, &keys, &daily_cov, 0.5)?;
    assert!(bo_net < bo_rec + bo_pay);

    // Pre-trade impact: adding pay_7y to rec_5y reduces VaR and reduces risk-based bid-offer charge!
    let impact = evaluate_pre_trade_impact(
        &PreTradeBookState {
            pv: 0.0,
            delta: d_rec_5y,
            gamma: None,
        },
        &PreTradeCandidate {
            pv: 0.0,
            delta: d_pay_7y,
            gamma: None,
        },
        Some(&PreTradeRiskModel {
            quote_keys: keys,
            covariance: daily_cov,
            confidence: 0.99,
            bid_offer_risk_multiplier: 0.5,
        }),
    )?;
    assert!(impact.incremental_var.unwrap_or(0.0) < 0.0);
    assert!(impact.incremental_bid_offer_charge.unwrap_or(0.0) < 0.0);
    Ok(())
}
