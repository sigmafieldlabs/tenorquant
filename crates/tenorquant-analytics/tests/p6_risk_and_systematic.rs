//! Phase P6 Analytics (`AN01/AN04/AN05/AN06` + `RT09/FX06/CR07/EQ07/CM07`) integration tests:
//! - Reproduces the HKEX HSI-futures 15%-volatility-target index (`HKEX.HSI.VT15`) and prices a
//!   principal-protected Strategy-Linked Note against `tests/data/systematic_p6.json` (`AN06`);
//! - Runs approved `RatesCarryRollSignalRule`, `FxCarryMomentumSignalRule`, `CreditRollCarrySignalRule`,
//!   `EquityVolTargetRollRule`, and `CommodityRollYieldSignalRule` templates through the common
//!   self-financing strategy engine (`RT09/FX06/CR07/EQ07/CM07`);
//! - Validates `Dual` AD dividend, borrow, and commodity-basis sensitivities against finite differences,
//!   `SA-CCR` / `CRIF` `SIMM` equity & commodity margining, and synthetic truth snapshots (`AN01/AN04/AN05`).

use std::str::FromStr;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_analytics::{
    CRIF_SCHEMA_VERSION, CommodityForwardTruthSpec, CommodityRollYieldSignalRule,
    CreditRollCarrySignalRule, CrifDocument, CrifRecord, CrifRiskType, EquityVolTargetRollRule,
    FxCarryMomentumSignalRule, RatesCarryRollSignalRule, RollingFuturesObservation,
    STRATEGY_INDEX_SCHEMA_VERSION, SaCcrNettingSetSpec, SimmParameterSet, SimmRiskClass,
    SingleStockParityTruthSpec, StrategyCostModel, StrategyIndexSpec, StrategyLinkedNote,
    StrategyPath, TruthMarket, VolControlMcConfig, compute_saccr_ead, compute_simm,
    compute_volatility_target_index, run_strategy_single_path,
    synthesise_commodity_forward_snapshot, synthesise_single_stock_parity_snapshot,
};
use tenorquant_commodity::{
    COMMODITY_BASIS_ID, COMMODITY_FORWARDS_ID, CommodityBasisCurveBuilder, CommodityDocument,
    CommodityForward, CommodityForwardCurveBuilder, MonthlySeasonalityProfile,
    commodity_future_contract,
};
use tenorquant_core::{
    ContractMonth, Currency, Date, DayCount, Dual, Extrapolation, Quantity, UnitOfMeasure,
    VariableId,
};
use tenorquant_data::{
    AsOf, CloseId, ConventionId, IndexId, Measure, QuoteKey, ReferenceData, Side, SourceId,
    Timestamp, template_key,
};
use tenorquant_equity::{
    BorrowCurveBuilder, DividendYieldCurveBuilder, EquityDocument, EquitySpotBuilder,
    SingleStockForward,
};
use tenorquant_market::{
    ConstantCurve, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, MarketBuilder,
    MarketContext, MarketObjectBuilder,
};
use tenorquant_pricing::{SaCcrAssetClass, SaCcrDecomposable, SaCcrTradeAttributes};

#[derive(Debug, Deserialize)]
struct SystematicFixture {
    hsi_vol_target: HsiVolTargetFixture,
    strategy_note: StrategyNoteFixture,
}

#[derive(Debug, Deserialize)]
struct HsiVolTargetFixture {
    dates: Vec<String>,
    front_prices: Vec<f64>,
    next_prices: Vec<f64>,
    w_next: Vec<f64>,
    target_vol: f64,
    vol_window: usize,
    execution_lag: usize,
    max_leverage: f64,
    no_trade_band: f64,
    annual_fee: f64,
    er_terminal: f64,
    er_levels: Vec<f64>,
    vt_terminal: f64,
    vt_levels: Vec<f64>,
    exposures: Vec<f64>,
}

#[derive(Debug, Deserialize)]
struct StrategyNoteFixture {
    notional: f64,
    r_hkd: f64,
    maturity: f64,
    participation: f64,
    strike_ratio: f64,
    analytical_note_pv: f64,
}

#[test]
fn an06_hsi_vol_target_index_and_strategy_note_match_reference()
-> Result<(), Box<dyn std::error::Error>> {
    let fx: SystematicFixture = serde_json::from_str(include_str!("data/systematic_p6.json"))?;
    let vt = &fx.hsi_vol_target;

    let spec = StrategyIndexSpec {
        schema_version: STRATEGY_INDEX_SCHEMA_VERSION,
        index_id: "HKEX.HSI.VT15".into(),
        name: "HSI Futures 15% Volatility Target Excess Return Index".into(),
        currency: Currency::new("HKD")?,
        base_level: 100.0,
        target_volatility: vt.target_vol,
        vol_window_days: vt.vol_window,
        annualisation_factor: 252.0,
        execution_lag_days: vt.execution_lag,
        max_leverage: vt.max_leverage,
        initial_exposure: 1.0,
        no_trade_band: vt.no_trade_band,
        annual_fee_rate: vt.annual_fee,
    };
    let json = spec.to_json()?;
    assert_eq!(StrategyIndexSpec::from_json(&json)?, spec);

    // Zero execution lag must be rejected (prevents look-ahead bias!)
    let mut non_causal = spec.clone();
    non_causal.execution_lag_days = 0;
    assert!(non_causal.validate().is_err());

    let mut obs = Vec::with_capacity(vt.dates.len());
    for i in 0..vt.dates.len() {
        obs.push(RollingFuturesObservation {
            date: Date::from_str(&vt.dates[i])?,
            front_price: vt.front_prices[i],
            next_price: vt.next_prices[i],
            next_weight_after_close: vt.w_next[i],
        });
    }
    let series = compute_volatility_target_index(&spec, &obs)?;
    assert!((series.er_levels[series.er_levels.len() - 1] - vt.er_terminal).abs() < 1e-12);
    assert!((series.index_levels[series.index_levels.len() - 1] - vt.vt_terminal).abs() < 1e-12);
    for (((&er_a, &er_b), (&a, &b)), (&ea, &eb)) in series
        .er_levels
        .iter()
        .zip(&vt.er_levels)
        .zip(series.index_levels.iter().zip(&vt.vt_levels))
        .zip(series.exposures.iter().zip(&vt.exposures))
    {
        assert!((er_a - er_b).abs() < 1e-12);
        assert!((a - b).abs() < 1e-12);
        assert!((ea - eb).abs() < 1e-12);
    }

    // Strategy-Linked Note analytical valuation + Dual AD + stochastic-vol MC vol-control check
    let sn = &fx.strategy_note;
    let note = StrategyLinkedNote {
        notional: sn.notional,
        redemption_floor_pct: 1.0,
        participation: sn.participation,
        strike_ratio: sn.strike_ratio,
        maturity: sn.maturity,
        target_volatility: vt.target_vol,
        annual_fee_rate: vt.annual_fee,
    };
    let df_hkd = (-sn.r_hkd * sn.maturity).exp();
    let pv_analytical = note.price_analytical(df_hkd)?;
    assert!((pv_analytical - sn.analytical_note_pv).abs() < 1e-9);

    let v_df = VariableId::new("HKD.DF1Y")?;
    let pv_dual = note.price_analytical(Dual::variable(v_df.clone(), df_hkd))?;
    assert!(pv_dual.derivative(&v_df) > sn.notional);

    // Even when underlying HSI futures volatility is 24% with vol-of-vol 30%, dynamic 15% vol control
    // keeps the note PV anchored near the 15% target-vol analytical value!
    let pv_mc = note.price_mc_vol_control(
        &VolControlMcConfig {
            initial_underlying_vol: 0.24,
            vol_of_vol: 0.30,
            steps: 252,
            max_leverage: vt.max_leverage,
            paths: 4_096,
            seed: 77,
        },
        df_hkd,
    )?;
    assert!((pv_mc - pv_analytical).abs() / pv_analytical < 0.012);
    Ok(())
}

#[test]
fn rt09_fx06_cr07_eq07_cm07_systematic_templates_conserve_self_financing_nav()
-> Result<(), Box<dyn std::error::Error>> {
    let mut dates = Vec::with_capacity(20);
    let mut prices = Vec::with_capacity(20);
    let mut carry_flows = Vec::with_capacity(20);
    let cash_rates = vec![0.03; 20];
    let base_date = Date::from_ymd(2026, 1, 5)?;
    for step in 0..20 {
        dates.push(base_date.add_days(step * 7)?);
        let s = step as f64;
        prices.push(vec![
            100.0 * (1.0 + 0.002 * s + 0.004 * (0.7 * s).sin()),
            100.0 * (1.0 - 0.003 * s + 0.005 * (0.5 * s).cos()),
            100.0 * (1.0 + 0.001 * s),
        ]);
        carry_flows.push(vec![0.12, -0.08, 0.05]);
    }
    let path = StrategyPath {
        dates,
        prices,
        carry_flows,
        cash_rates,
    };
    let costs = StrategyCostModel {
        half_spread_bps: vec![2.0, 2.0, 2.0],
        fixed_ticket_fee: 5.0,
        no_trade_weight_band: 0.01,
    };

    let rules: Vec<Box<dyn tenorquant_analytics::StrategySignalRule>> = vec![
        Box::new(RatesCarryRollSignalRule {
            durations: vec![2.0, 5.0, 10.0],
            target_gross_leverage: 2.0,
        }),
        Box::new(FxCarryMomentumSignalRule {
            lookback_steps: 3,
            carry_blend: 0.6,
            gross_leverage: 1.5,
            dollar_neutral: true,
        }),
        Box::new(CreditRollCarrySignalRule {
            risk_window_steps: 4,
            drawdown_filter_threshold: 0.01,
            base_leverage: 1.2,
        }),
        Box::new(EquityVolTargetRollRule {
            vol_window_steps: 5,
            annualisation_factor: 52.0,
            target_volatility: 0.12,
            max_leverage: 1.5,
        }),
        Box::new(CommodityRollYieldSignalRule {
            gross_leverage: 1.0,
        }),
    ];

    for rule in &rules {
        let rep = run_strategy_single_path(rule.as_ref(), &path, &costs, 100_000.0, 5)?;
        let accounting_nav = rep.initial_nav
            + rep.total_price_mtm_pnl
            + rep.total_carry_pnl
            + rep.total_funding_interest
            - rep.total_transaction_costs;
        assert!((accounting_nav - rep.terminal_nav).abs() < 1e-7);
        assert!(rep.deflated_sharpe_ratio >= 0.0 && rep.deflated_sharpe_ratio <= 1.0);
    }
    Ok(())
}

#[test]
fn an01_an04_an05_dividend_borrow_basis_ad_risk_saccr_simm_and_synthetic_truths()
-> Result<(), Box<dyn std::error::Error>> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    EquityDocument::from_json(include_str!("../../../data/reference/equity.json"))?
        .register(&mut builder);
    CommodityDocument::from_json(include_str!("../../../data/reference/commodity.json"))?
        .install(&mut builder)?;
    let ref_data = Arc::new(builder.build()?);

    let val = Date::from_ymd(2026, 11, 20)?;
    let exp = Date::from_ymd(2027, 11, 20)?;
    let usd = Currency::new("USD")?;
    let usd_disc = CurveId::new("USD.OIS")?;

    // 1. AN01: SingleStockForward Dual AD sensitivities wrt Dividend Yield & Borrow Rate vs Bump-and-Revalue
    let aapl = IndexId::new("AAPL")?;
    let df_q0 = (-0.006_f64).exp();
    let df_b0 = (-0.004_f64).exp();
    let div_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("EQ.DIV.AAPL")?,
        currency: Some(usd),
        valuation_date: val,
        nodes: vec![val, exp],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::Flat,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    };
    let bor_spec = CurveSpec {
        id: CurveId::new("EQ.BOR.AAPL")?,
        ..div_spec.clone()
    };
    let spot_b = EquitySpotBuilder::new(aapl.clone(), 220.0)?;
    let div_b = DividendYieldCurveBuilder::new(aapl.clone(), div_spec, vec![df_q0], Vec::new())?;
    let bor_b = BorrowCurveBuilder::new(aapl.clone(), bor_spec, vec![df_b0])?;

    let v_spot = <EquitySpotBuilder as MarketObjectBuilder<f64>>::variables(&spot_b)[0].clone();
    let v_div =
        <DividendYieldCurveBuilder as MarketObjectBuilder<f64>>::variables(&div_b)[0].clone();
    let v_bor = <BorrowCurveBuilder as MarketObjectBuilder<f64>>::variables(&bor_b)[0].clone();

    let ctx = MarketContext::new(val, Arc::clone(&ref_data));
    let build_eq_mkt = |s: Dual,
                        q_rate: Dual,
                        b_rate: Dual|
     -> Result<tenorquant_market::Market<Dual>, Box<dyn std::error::Error>> {
        let mut mb = MarketBuilder::new()
            .with_curve(
                usd_disc.clone(),
                Arc::new(ConstantCurve::new(
                    val,
                    Dual::constant(0.045),
                    DayCount::Act365F,
                )),
            )?
            .with_discount_route(usd, usd, usd_disc.clone());
        let df_q = (-q_rate).exp();
        let df_b = (-b_rate).exp();
        <EquitySpotBuilder as MarketObjectBuilder<Dual>>::build(&spot_b, &[s], &mut mb, &ctx)?;
        <DividendYieldCurveBuilder as MarketObjectBuilder<Dual>>::build(
            &div_b,
            &[df_q],
            &mut mb,
            &ctx,
        )?;
        <BorrowCurveBuilder as MarketObjectBuilder<Dual>>::build(&bor_b, &[df_b], &mut mb, &ctx)?;
        Ok(mb.build()?)
    };

    let ssf = SingleStockForward {
        stock: aapl,
        shares: 1_000.0,
        strike: 225.0,
        expiry: exp,
        settlement: exp,
        long: true,
        quote_key: template_key("EQ.FWD|AAPL", "1Y", Measure::Price, Side::Mid)?,
    };
    let mkt_ad = build_eq_mkt(
        Dual::variable(v_spot.clone(), 220.0),
        Dual::variable(v_div.clone(), 0.006),
        Dual::variable(v_bor.clone(), 0.004),
    )?;
    let pv_ad = ssf.price(&mkt_ad, &ctx)?.pv().clone();
    let h = 1e-6;
    let pv_q_up = ssf
        .price(
            &build_eq_mkt(
                Dual::constant(220.0),
                Dual::constant(0.006 + h),
                Dual::constant(0.004),
            )?,
            &ctx,
        )?
        .pv()
        .value();
    let pv_q_dn = ssf
        .price(
            &build_eq_mkt(
                Dual::constant(220.0),
                Dual::constant(0.006 - h),
                Dual::constant(0.004),
            )?,
            &ctx,
        )?
        .pv()
        .value();
    let pv_b_up = ssf
        .price(
            &build_eq_mkt(
                Dual::constant(220.0),
                Dual::constant(0.006),
                Dual::constant(0.004 + h),
            )?,
            &ctx,
        )?
        .pv()
        .value();
    let pv_b_dn = ssf
        .price(
            &build_eq_mkt(
                Dual::constant(220.0),
                Dual::constant(0.006),
                Dual::constant(0.004 - h),
            )?,
            &ctx,
        )?
        .pv()
        .value();
    assert!((pv_ad.derivative(&v_div) - (pv_q_up - pv_q_dn) / (2.0 * h)).abs() < 1e-5);
    assert!((pv_ad.derivative(&v_bor) - (pv_b_up - pv_b_dn) / (2.0 * h)).abs() < 1e-5);
    assert!(pv_ad.derivative(&v_div) < 0.0 && pv_ad.derivative(&v_bor) < 0.0);

    // Commodity basis Dual AD sensitivity vs central finite difference
    let cl_fut = commodity_future_contract(&ref_data, &ConventionId::new("NYMEX.CL.FUT")?)?;
    let m27 = ContractMonth::from_str("M27")?;
    let m27_exp = cl_fut.expiry_date(m27, &ref_data)?;
    let wti_b = CommodityForwardCurveBuilder::new(
        IndexId::new("WTI")?,
        vec![(m27, m27_exp, 72.0)],
        MonthlySeasonalityProfile::default(),
    )?;
    let midland_b = CommodityBasisCurveBuilder::new(
        IndexId::new("MIDLAND_WTI")?,
        IndexId::new("WTI")?,
        vec![(m27, m27_exp, 1.15)],
    )?;
    let v_basis =
        <CommodityBasisCurveBuilder as MarketObjectBuilder<f64>>::variables(&midland_b)[0].clone();
    let build_cm_mkt =
        |basis_val: Dual| -> Result<tenorquant_market::Market<Dual>, Box<dyn std::error::Error>> {
            let mut mb = MarketBuilder::new()
                .with_curve(
                    usd_disc.clone(),
                    Arc::new(ConstantCurve::new(
                        val,
                        Dual::constant(0.045),
                        DayCount::Act365F,
                    )),
                )?
                .with_discount_route(usd, usd, usd_disc.clone());
            <CommodityForwardCurveBuilder as MarketObjectBuilder<Dual>>::build(
                &wti_b,
                &[Dual::constant(72.0)],
                &mut mb,
                &ctx,
            )?;
            <CommodityBasisCurveBuilder as MarketObjectBuilder<Dual>>::build(
                &midland_b,
                &[basis_val],
                &mut mb,
                &ctx,
            )?;
            Ok(mb.build()?)
        };
    let cm_fwd = CommodityForward {
        index: IndexId::new("WTI")?,
        basis_id: Some(IndexId::new("MIDLAND_WTI")?),
        contract_month: m27,
        expiry_date: m27_exp,
        payment_date: Date::from_ymd(2027, 6, 25)?,
        quantity: Quantity::new(10_000.0, UnitOfMeasure::Barrel)?,
        strike: 73.0,
        long: true,
    };
    let cm_pv_ad = cm_fwd
        .price(&build_cm_mkt(Dual::variable(v_basis.clone(), 1.15))?, &ctx)?
        .pv()
        .clone();
    let h_cm = 1e-4;
    let cm_up = cm_fwd
        .price(&build_cm_mkt(Dual::constant(1.15 + h_cm))?, &ctx)?
        .pv()
        .value();
    let cm_dn = cm_fwd
        .price(&build_cm_mkt(Dual::constant(1.15 - h_cm))?, &ctx)?
        .pv()
        .value();
    let ad_basis = cm_pv_ad.derivative(&v_basis);
    let fd_basis = (cm_up - cm_dn) / (2.0 * h_cm);
    if (ad_basis - fd_basis).abs() > 1e-6 {
        return Err(format!("basis mismatch: ad={ad_basis}, fd={fd_basis}").into());
    }
    assert!(cm_pv_ad.derivative(&v_basis) > 9_500.0);

    // Ensure market extension IDs match public constants
    assert_eq!(COMMODITY_FORWARDS_ID, "COMMODITY.FORWARDS");
    assert_eq!(COMMODITY_BASIS_ID, "COMMODITY.BASIS");

    // 2. AN04: Mixed Equity + Commodity (WTI 18% + Electricity 40%) SA-CCR & SIMM
    let mut mb_f64 = MarketBuilder::new()
        .with_curve(
            usd_disc.clone(),
            Arc::new(ConstantCurve::new(val, 0.045, DayCount::Act365F)),
        )?
        .with_discount_route(usd, usd, usd_disc);
    <EquitySpotBuilder as MarketObjectBuilder<f64>>::build(&spot_b, &[220.0], &mut mb_f64, &ctx)?;
    <DividendYieldCurveBuilder as MarketObjectBuilder<f64>>::build(
        &div_b,
        &[df_q0],
        &mut mb_f64,
        &ctx,
    )?;
    <BorrowCurveBuilder as MarketObjectBuilder<f64>>::build(&bor_b, &[df_b0], &mut mb_f64, &ctx)?;
    <CommodityForwardCurveBuilder as MarketObjectBuilder<f64>>::build(
        &wti_b,
        &[72.0],
        &mut mb_f64,
        &ctx,
    )?;
    <CommodityBasisCurveBuilder as MarketObjectBuilder<f64>>::build(
        &midland_b,
        &[1.15],
        &mut mb_f64,
        &ctx,
    )?;
    let mkt_f64 = mb_f64.build()?;

    let eq_attr = ssf.saccr_attributes("TRD.AAPL", &mkt_f64, &ctx)?;
    let cm_attr = cm_fwd.saccr_attributes("TRD.WTI", &mkt_f64, &ctx)?;
    let power_attr = SaCcrTradeAttributes {
        trade_id: "TRD.PJM.POWER".into(),
        asset_class: SaCcrAssetClass::Commodity,
        hedging_set: "ENERGY".into(),
        entity_or_subtype: "ELECTRICITY:PJM_PEAK".into(),
        credit_quality: None,
        notional: 500_000.0,
        supervisory_delta: 1.0,
        start_years: 0.0,
        end_years: 1.0,
        maturity_years: 1.0,
        current_mtm: 12_000.0,
    };
    let saccr = compute_saccr_ead(&SaCcrNettingSetSpec {
        netting_set_id: "NS.EQ.CM".into(),
        trades: vec![eq_attr, cm_attr, power_attr],
        csa: None,
        current_collateral_held: 0.0,
    })?;
    assert!(saccr.addon_by_class[&SaCcrAssetClass::EquitySingleName] > 50_000.0);
    assert!(saccr.addon_by_class[&SaCcrAssetClass::Commodity] > 200_000.0);
    assert!(saccr.ead > 350_000.0);

    let crif = CrifDocument {
        schema_version: CRIF_SCHEMA_VERSION,
        portfolio_id: "PF.EQ.CM".into(),
        calculation_currency: usd.to_string(),
        records: vec![
            CrifRecord {
                trade_id: Some("TRD.AAPL".into()),
                risk_type: CrifRiskType::RiskEquity,
                bucket: "1".into(),
                qualifier: "AAPL".into(),
                label1: String::new(),
                label2: String::new(),
                amount_usd: 220_000.0,
            },
            CrifRecord {
                trade_id: Some("TRD.WTI".into()),
                risk_type: CrifRiskType::RiskCommodity,
                bucket: "2".into(),
                qualifier: "WTI".into(),
                label1: String::new(),
                label2: String::new(),
                amount_usd: 731_500.0,
            },
        ],
    };
    let simm = compute_simm(&crif, &SimmParameterSet::public_illustrative())?;
    assert!(simm.margin_by_class[&SimmRiskClass::Equity] > 0.0);
    assert!(simm.margin_by_class[&SimmRiskClass::Commodity] > 0.0);
    assert!(simm.total_initial_margin > simm.margin_by_class[&SimmRiskClass::Commodity]);

    // 3. AN05: Synthetic Single-Stock Parity & Commodity Forward Truth Snapshots
    let truth = TruthMarket {
        as_of: AsOf {
            date: val,
            close: CloseId::new("NY_EOD")?,
        },
        observed: Timestamp::new("2026-11-20T21:00:00Z")?,
        source: SourceId::new("SYNTHETIC_TRUTH")?,
        reference_data_version: "1".into(),
    };
    let eq_snap = synthesise_single_stock_parity_snapshot(
        &truth,
        &SingleStockParityTruthSpec {
            underlying: "AAPL".into(),
            spot: 220.0,
            risk_free_rate: 0.045,
            dividend_yield: 0.006,
            borrow_rate: 0.004,
            forward_tenors: vec![("6M".into(), 0.5), ("1Y".into(), 1.0)],
        },
    )?;
    let k_fwd_1y: QuoteKey = template_key("EQ.FWD|AAPL", "1Y", Measure::Price, Side::Mid)?;
    let expected_f1y = 220.0 * ((0.045_f64 - 0.006 - 0.004) * 1.0).exp();
    assert!(
        (eq_snap
            .quote(&k_fwd_1y)
            .ok_or("missing eq fwd quote")?
            .value
            - expected_f1y)
            .abs()
            < 1e-12
    );

    let cm_snap = synthesise_commodity_forward_snapshot(
        &truth,
        &CommodityForwardTruthSpec {
            future_convention: "NYMEX.CL.FUT".into(),
            basis_convention: Some("COMMOD.BASIS|MIDLAND_WTI".into()),
            pillars: vec![
                ("J27".into(), 0.33, 73.20, 1.10),
                ("M27".into(), 0.50, 72.00, 1.15),
            ],
        },
    )?;
    let k_cl_j27 = template_key("NYMEX.CL.FUT", "J27", Measure::Price, Side::Mid)?;
    assert!((cm_snap.quote(&k_cl_j27).ok_or("missing wti quote")?.value - 73.20).abs() < 1e-12);
    Ok(())
}
