//! Integration tests for `AN04` (`ExposureCube`, `CVA`/`DVA`/`FVA`/`ColVA`/`MVA`/`KVA`, `Adjoint` CVA
//! sensitivities, pre-trade XVA, `BCBS 279 SA-CCR`, `ISDA SIMM`) and `AN03` (`estimate_history_correlation`
//! & `BCBS d457 FRTB SBM`), verified against `scripts/reference/xva_simm_saccr_p5.py --check`.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_analytics::{
    CrifDocument, CrifRecord, CrifRiskType, FrtbCorrelationScenario, FrtbCorrelationSpec,
    FrtbRiskClass, FrtbWeightedSensitivity, PreTradeXvaInputs, SaCcrNettingSetSpec, ShockType,
    SimmParameterSet, SimmRiskClass, XVA_INDEPENDENT_CREDIT_DIAGNOSTIC, XvaCreditSpec,
    XvaFundingAndCapitalSpec, adjoint_cva_survival_node_sensitivities, compute_frtb_sbm,
    compute_saccr_ead, compute_simm, compute_xva, estimate_history_correlation,
    evaluate_pre_trade_margin_and_saccr, evaluate_pre_trade_xva,
};
use tenorquant_core::{Currency, Date, DayCount, Extrapolation, Pcg64, Real};
use tenorquant_data::{
    AsOf, CloseId, CurrencyPair, InputUnit, MarketHistory, Measure, Provenance, QuoteStatus,
    ReferenceDataBuilder, Side, SnapshotBuilder, SourceId, Timestamp, template_key,
};
use tenorquant_market::{
    ConstantCurve, CorrelationMatrix, CsaId, CsaSpec, Curve, CurveId, CurveSpec, CurveValueKind,
    FX_RATES_ID, FactorId, FxRates, FxRatesKind, InterpolationMethod, Market, MarketContext,
    MarketObjectId, NodeCurve,
};
use tenorquant_pricing::{
    CompositeModel, CurveForwardCoupon, ExposureMarketBinding, ExposurePosition,
    ExposureSimulationConfig, GenericLeg, Instrument, LegPeriod, ModelId, Priceable, PricingResult,
    SaCcrAssetClass, SaCcrCreditQuality, SaCcrTradeAttributes, simulate_exposure_cube,
};
use tenorquant_rates::HullWhite1F;

#[derive(Debug, Deserialize)]
struct P5RefFixture {
    saccr_ir_unmargined: SaccrIrRef,
    saccr_margined_fx_credit: SaccrMarginedRef,
    simm_reference: SimmRef,
    frtb_sbm_reference: FrtbRef,
    ore_hw_irs_xva: OreHwXvaRef,
}

#[derive(Debug, Deserialize)]
struct SaccrIrRef {
    rc: f64,
    addon: f64,
    multiplier: f64,
    pfe: f64,
    ead: f64,
}

#[derive(Debug, Deserialize)]
struct SaccrMarginedRef {
    rc: f64,
    addon_fx: f64,
    addon_credit: f64,
    addon_total: f64,
    multiplier: f64,
    ead: f64,
}

#[derive(Debug, Deserialize)]
struct SimmRef {
    im_ir: f64,
    im_fx: f64,
    im_total: f64,
}

#[derive(Debug, Deserialize)]
struct FrtbRef {
    low: f64,
    medium: f64,
    high: f64,
    binding: f64,
}

#[derive(Debug, Deserialize)]
struct OreHwXvaRef {
    r_flat: f64,
    a: f64,
    sigma: f64,
    notional: f64,
    fixed_rate: f64,
    initial_mtm: f64,
    obs_times: Vec<f64>,
    discounted_epe: Vec<f64>,
    discounted_ene: Vec<f64>,
    ee: Vec<f64>,
    ene: Vec<f64>,
    h_cpty: f64,
    h_own: f64,
    spread_borrow: f64,
    spread_lend: f64,
    unilateral_cva: f64,
    bilateral_cva: f64,
    bilateral_dva: f64,
    fca: f64,
    fba: f64,
    fva_asymmetric: f64,
}

/// Asset-neutral payer IRS (`FloatingLeg - FixedLeg`) used to verify `AN04` against QuantLib's
/// analytical Jamshidian swaption strip (`ore_hw_irs_xva`).
#[derive(Clone)]
struct SimplePayerSwap {
    fixed_leg: GenericLeg,
    floating_leg: GenericLeg,
}

impl Priceable for SimplePayerSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let flt = self.floating_leg.price(market, context)?.pv().clone();
        let fix = self.fixed_leg.price(market, context)?.pv().clone();
        Ok(PricingResult::new(flt - fix))
    }
}

#[test]
fn saccr_bcbs279_simm_frtb_sbm_and_correlation_estimation_match_references()
-> Result<(), Box<dyn std::error::Error>> {
    let fix: P5RefFixture = serde_json::from_str(include_str!("data/xva_simm_saccr_p5.json"))?;

    // 1. BCBS 279 Annex 4 Unmargined IR Netting Set
    let ir_ns = SaCcrNettingSetSpec {
        netting_set_id: "BCBS279_IR_EX1".into(),
        trades: vec![
            SaCcrTradeAttributes {
                trade_id: "IRS_USD_10Y".into(),
                asset_class: SaCcrAssetClass::InterestRate,
                hedging_set: "USD".into(),
                entity_or_subtype: String::new(),
                credit_quality: None,
                notional: 10_000_000.0,
                supervisory_delta: 1.0,
                start_years: 0.0,
                end_years: 10.0,
                maturity_years: 10.0,
                current_mtm: 30_000.0,
            },
            SaCcrTradeAttributes {
                trade_id: "IRS_USD_4Y".into(),
                asset_class: SaCcrAssetClass::InterestRate,
                hedging_set: "USD".into(),
                entity_or_subtype: String::new(),
                credit_quality: None,
                notional: 10_000_000.0,
                supervisory_delta: -1.0,
                start_years: 0.0,
                end_years: 4.0,
                maturity_years: 4.0,
                current_mtm: -20_000.0,
            },
            SaCcrTradeAttributes {
                trade_id: "IRS_EUR_11Y".into(),
                asset_class: SaCcrAssetClass::InterestRate,
                hedging_set: "EUR".into(),
                entity_or_subtype: String::new(),
                credit_quality: None,
                notional: 5_000_000.0,
                supervisory_delta: -1.0,
                start_years: 0.0,
                end_years: 11.0,
                maturity_years: 11.0,
                current_mtm: 50_000.0,
            },
        ],
        csa: None,
        current_collateral_held: 0.0,
    };
    let ir_res = compute_saccr_ead(&ir_ns)?;
    assert!((ir_res.replacement_cost - fix.saccr_ir_unmargined.rc).abs() < 1e-9);
    assert!((ir_res.aggregate_addon - fix.saccr_ir_unmargined.addon).abs() < 1e-9);
    assert!((ir_res.multiplier - fix.saccr_ir_unmargined.multiplier).abs() < 1e-12);
    assert!((ir_res.pfe - fix.saccr_ir_unmargined.pfe).abs() < 1e-9);
    assert!((ir_res.ead - fix.saccr_ir_unmargined.ead).abs() < 1e-9);

    // 2. BCBS 279 Margined FX + Credit Netting Set (with negative V - C multiplier < 1)
    let usd = Currency::from_str("USD")?;
    let mut csa = CsaSpec::zero_threshold(CsaId::new("CSA.MARGINED")?, usd, vec![usd]);
    csa.threshold_cpty = 100_000.0;
    csa.mta_cpty = 10_000.0;
    csa.mpor_days = 10;

    let marg_ns = SaCcrNettingSetSpec {
        netting_set_id: "BCBS279_MARGINED".into(),
        trades: vec![
            SaCcrTradeAttributes {
                trade_id: "FX_EURUSD".into(),
                asset_class: SaCcrAssetClass::ForeignExchange,
                hedging_set: "EURUSD".into(),
                entity_or_subtype: String::new(),
                credit_quality: None,
                notional: 20_000_000.0,
                supervisory_delta: 1.0,
                start_years: 0.0,
                end_years: 1.0,
                maturity_years: 1.0,
                current_mtm: -80_000.0,
            },
            SaCcrTradeAttributes {
                trade_id: "CDS_A".into(),
                asset_class: SaCcrAssetClass::CreditSingleName,
                hedging_set: "CREDIT".into(),
                entity_or_subtype: "ENTITY_A".into(),
                credit_quality: Some(SaCcrCreditQuality::Bbb),
                notional: 10_000_000.0,
                supervisory_delta: 1.0,
                start_years: 0.0,
                end_years: 5.0,
                maturity_years: 5.0,
                current_mtm: -20_000.0,
            },
            SaCcrTradeAttributes {
                trade_id: "CDS_B".into(),
                asset_class: SaCcrAssetClass::CreditSingleName,
                hedging_set: "CREDIT".into(),
                entity_or_subtype: "ENTITY_B".into(),
                credit_quality: Some(SaCcrCreditQuality::AaOrBetter),
                notional: 8_000_000.0,
                supervisory_delta: -1.0,
                start_years: 0.0,
                end_years: 5.0,
                maturity_years: 5.0,
                current_mtm: -20_000.0,
            },
        ],
        csa: Some(csa),
        current_collateral_held: 50_000.0,
    };
    let m_res = compute_saccr_ead(&marg_ns)?;
    assert!((m_res.replacement_cost - fix.saccr_margined_fx_credit.rc).abs() < 1e-9);
    assert!(
        (m_res.addon_by_class[&SaCcrAssetClass::ForeignExchange]
            - fix.saccr_margined_fx_credit.addon_fx)
            .abs()
            < 1e-9
    );
    assert!(
        (m_res.addon_by_class[&SaCcrAssetClass::CreditSingleName]
            - fix.saccr_margined_fx_credit.addon_credit)
            .abs()
            < 1e-9
    );
    assert!((m_res.aggregate_addon - fix.saccr_margined_fx_credit.addon_total).abs() < 1e-9);
    assert!((m_res.multiplier - fix.saccr_margined_fx_credit.multiplier).abs() < 1e-12);
    assert!((m_res.ead - fix.saccr_margined_fx_credit.ead).abs() < 1e-9);

    // 3. ISDA SIMM CRIF reference + risk-reducing pre-trade check
    let simm_params = SimmParameterSet::public_illustrative();
    let crif = CrifDocument::new(
        "NS_SIMM_1",
        "USD",
        vec![
            CrifRecord {
                trade_id: Some("T1".into()),
                risk_type: CrifRiskType::RiskIrCurve,
                qualifier: "USD".into(),
                bucket: "USD".into(),
                label1: "2Y".into(),
                label2: "OIS".into(),
                amount_usd: 12_000.0,
            },
            CrifRecord {
                trade_id: Some("T1".into()),
                risk_type: CrifRiskType::RiskIrCurve,
                qualifier: "USD".into(),
                bucket: "USD".into(),
                label1: "5Y".into(),
                label2: "OIS".into(),
                amount_usd: -8_000.0,
            },
            CrifRecord {
                trade_id: Some("T2".into()),
                risk_type: CrifRiskType::RiskIrCurve,
                qualifier: "EUR".into(),
                bucket: "EUR".into(),
                label1: "5Y".into(),
                label2: "OIS".into(),
                amount_usd: 6_000.0,
            },
            CrifRecord {
                trade_id: Some("T3".into()),
                risk_type: CrifRiskType::RiskFx,
                qualifier: "EUR".into(),
                bucket: "EUR".into(),
                label1: String::new(),
                label2: String::new(),
                amount_usd: 150_000.0,
            },
        ],
    );
    let simm_res = compute_simm(&crif, &simm_params)?;
    assert_eq!(simm_res.version_label, "illustrative-public-v1");
    assert!(
        (simm_res.margin_by_class[&SimmRiskClass::Rates] - fix.simm_reference.im_ir).abs() < 1e-9
    );
    assert!((simm_res.margin_by_class[&SimmRiskClass::Fx] - fix.simm_reference.im_fx).abs() < 1e-9);
    assert!((simm_res.total_initial_margin - fix.simm_reference.im_total).abs() < 1e-9);

    // Offsetting USD 2Y hedge reduces SIMM Initial Margin (`incremental_simm < 0`)!
    let pre_margin = evaluate_pre_trade_margin_and_saccr(
        &crif,
        &[CrifRecord {
            trade_id: Some("HEDGE".into()),
            risk_type: CrifRiskType::RiskIrCurve,
            qualifier: "USD".into(),
            bucket: "USD".into(),
            label1: "2Y".into(),
            label2: "OIS".into(),
            amount_usd: -10_000.0,
        }],
        &simm_params,
        &ir_ns,
        SaCcrTradeAttributes {
            trade_id: "IRS_HEDGE".into(),
            asset_class: SaCcrAssetClass::InterestRate,
            hedging_set: "USD".into(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: 5_000_000.0,
            supervisory_delta: -1.0,
            start_years: 0.0,
            end_years: 10.0,
            maturity_years: 10.0,
            current_mtm: 0.0,
        },
    )?;
    assert!(pre_margin.incremental_simm < 0.0);
    assert!(pre_margin.incremental_saccr_ead < 0.0);

    // 4. FRTB SBM Low / Medium / High correlation scenarios
    let frtb_res = compute_frtb_sbm(
        &[
            FrtbWeightedSensitivity {
                risk_class: FrtbRiskClass::Girr,
                bucket: "USD".into(),
                factor: "2Y".into(),
                weighted_sensitivity: 100_000.0,
            },
            FrtbWeightedSensitivity {
                risk_class: FrtbRiskClass::Girr,
                bucket: "USD".into(),
                factor: "10Y".into(),
                weighted_sensitivity: -60_000.0,
            },
            FrtbWeightedSensitivity {
                risk_class: FrtbRiskClass::Girr,
                bucket: "EUR".into(),
                factor: "5Y".into(),
                weighted_sensitivity: 80_000.0,
            },
        ],
        &[],
        &FrtbCorrelationSpec::default(),
    )?;
    assert!((frtb_res.charge_low - fix.frtb_sbm_reference.low).abs() < 1e-9);
    assert!((frtb_res.charge_medium - fix.frtb_sbm_reference.medium).abs() < 1e-9);
    assert!((frtb_res.charge_high - fix.frtb_sbm_reference.high).abs() < 1e-9);
    assert!((frtb_res.binding_capital_charge - fix.frtb_sbm_reference.binding).abs() < 1e-9);
    assert_eq!(frtb_res.binding_scenario, FrtbCorrelationScenario::Low);

    // 5. AN03 Historical Correlation Matrix Estimation (`estimate_history_correlation`)
    let q0 = template_key("USD.SOFR.OIS", "2Y", Measure::ParRate, Side::Mid)?;
    let q1 = template_key("USD.SOFR.OIS", "10Y", Measure::ParRate, Side::Mid)?;
    let close = CloseId::new("NYC.1600")?;
    let src = SourceId::new("SYNTH")?;
    let mut rng = Pcg64::new(2026, 0);
    let rho_true = 0.75_f64;
    let rho_comp = (1.0 - rho_true * rho_true).sqrt();
    let mut r2 = 0.04_f64;
    let mut r10 = 0.042_f64;
    let start_d = Date::from_ymd(2025, 1, 2)?;
    let mut snaps = Vec::with_capacity(251);
    for step in 0..=250_i32 {
        if step > 0 {
            let mut z = [0.0_f64; 2];
            rng.fill_standard_normals(&mut z);
            r2 += 0.0006 * z[0];
            r10 += 0.0005 * (rho_true * z[0] + rho_comp * z[1]);
        }
        let d = start_d.add_days(step)?;
        let ts = Timestamp::new(format!("{d}T21:00:00Z"))?;
        let snap = SnapshotBuilder::new(AsOf {
            date: d,
            close: close.clone(),
        })
        .with_quote(
            q0.clone(),
            r2,
            InputUnit::Decimal,
            ts.clone(),
            src.clone(),
            QuoteStatus::Synthetic,
        )?
        .with_quote(
            q1.clone(),
            r10,
            InputUnit::Decimal,
            ts,
            src.clone(),
            QuoteStatus::Synthetic,
        )?
        .build("ref-v1")?;
        snaps.push(snap);
    }
    let hist = MarketHistory::new(
        "SYNTH.CORR.TEST",
        Provenance {
            source: "synthetic".into(),
            verified: start_d,
            notes: None,
        },
        snaps,
    )?;
    let f0 = FactorId::new("USD.2Y")?;
    let f1 = FactorId::new("USD.10Y")?;
    let est_corr = estimate_history_correlation(
        &hist,
        &[
            (q0, f0.clone(), ShockType::Absolute),
            (q1, f1.clone(), ShockType::Absolute),
        ],
        None,
    )?;
    let r01 = *est_corr.entry(est_corr.index_of(&f0)?, est_corr.index_of(&f1)?)?;
    assert!((r01 - rho_true).abs() < 0.08);
    assert!(est_corr.cholesky_lower().is_ok());

    Ok(())
}

#[test]
fn exposure_engine_and_xva_match_quantlib_ore_swaption_strip_and_composite_multi_ccy()
-> Result<(), Box<dyn std::error::Error>> {
    let fix: P5RefFixture = serde_json::from_str(include_str!("data/xva_simm_saccr_p5.json"))?;
    let ore = &fix.ore_hw_irs_xva;

    let val = Date::from_ymd(2026, 1, 15)?;
    let usd = Currency::from_str("USD")?;
    let eur = Currency::from_str("EUR")?;
    let usd_id = CurveId::new("USD.OIS")?;
    let cpty_id = CurveId::new("CPTY.SURV")?;
    let own_id = CurveId::new("OWN.SURV")?;

    let disc_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(val, ore.r_flat, DayCount::Act365F));
    let cpty_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(val, ore.h_cpty, DayCount::Act365F));
    let own_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(val, ore.h_own, DayCount::Act365F));

    let base_mkt = Market::<f64>::builder()
        .with_curve(usd_id.clone(), Arc::clone(&disc_curve))?
        .with_curve(cpty_id.clone(), Arc::clone(&cpty_curve))?
        .with_curve(own_id.clone(), Arc::clone(&own_curve))?
        .with_discount_route(usd, usd, usd_id.clone())
        .build()?;
    let ctx = MarketContext::new(
        val,
        Arc::new(ReferenceDataBuilder::new("xva-test")?.build()?),
    );

    // Build exact 4Y annual payer IRS (`N = 10,000,000`, `K = 0.04`)
    let mut fixed_periods = Vec::new();
    let mut float_periods = Vec::new();
    for yr in 1..=4_i32 {
        let d0 = val.add_days(365 * (yr - 1))?;
        let d1 = val.add_days(365 * yr)?;
        fixed_periods.push(LegPeriod::FixedCoupon {
            accrual_start: d0,
            accrual_end: d1,
            payment_date: d1,
            notional: ore.notional,
            fixed_rate: ore.fixed_rate,
            year_fraction: 1.0,
        });
        float_periods.push(LegPeriod::Projected {
            accrual_start: d0,
            accrual_end: d1,
            payment_date: d1,
            notional: ore.notional,
            year_fraction: 1.0,
            gearing: 1.0,
            spread: 0.0,
            coupon: Arc::new(CurveForwardCoupon {
                projection_curve: usd_id.clone(),
                fixing_date: d0,
                start_date: d0,
                end_date: d1,
                year_fraction: 1.0,
            }),
        });
    }
    let swap = SimplePayerSwap {
        fixed_leg: GenericLeg::new(usd, usd, fixed_periods),
        floating_leg: GenericLeg::new(usd, usd, float_periods),
    };

    let hw = Arc::new(HullWhite1F::new(
        ModelId::new("USD.HW1F")?,
        Arc::clone(&disc_curve),
        ore.a,
        ore.sigma,
        5.0,
    )?);
    let bindings = vec![ExposureMarketBinding::DiscountCurve {
        state_offset: 0,
        component: hw.clone(),
        curve_id: usd_id.clone(),
        cashflow_currency: usd,
        collateral_currency: usd,
    }];
    let positions = vec![ExposurePosition {
        trade_id: "IRS_4Y".into(),
        instrument: Instrument::new(swap.clone()),
        currency: usd,
        quantity: 1.0,
    }];

    // Observation dates at 1Y, 2Y, 3Y, 4Y (`obs_times = [1, 2, 3]` plus terminal `4Y` where exposure -> 0)
    let obs_dates = vec![
        val.add_days(365)?,
        val.add_days(730)?,
        val.add_days(1095)?,
        val.add_days(1460)?,
    ];
    let reset_schedules = (1..=4_i32)
        .map(|yr| {
            Ok((
                usd_id.clone(),
                val.add_days(365 * (yr - 1))?,
                val.add_days(365 * yr)?,
                1.0,
            ))
        })
        .collect::<Result<Vec<_>, tenorquant_core::Error>>()?;
    let sim_cfg = ExposureSimulationConfig {
        dates: obs_dates.clone(),
        reporting_currency: usd,
        paths: 2048,
        seed: 2026,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: true,
        csa: None,
        reset_schedules,
    };

    let cube = simulate_exposure_cube(
        hw.as_ref(),
        &base_mkt,
        &ctx,
        &bindings,
        &positions,
        &sim_cfg,
    )?;
    assert!((cube.initial_mtm - ore.initial_mtm).abs() < 1e-6);
    for j in 0..ore.obs_times.len() {
        assert!(
            (cube.discounted_epe[j] - ore.discounted_epe[j]).abs() < 350.0,
            "step {j} DiscEPE {} vs QL {}",
            cube.discounted_epe[j],
            ore.discounted_epe[j]
        );
        assert!((cube.discounted_ene[j] - ore.discounted_ene[j]).abs() < 350.0);
        assert!((cube.ee[j] - ore.ee[j]).abs() < 400.0);
        assert!((cube.ene[j] - ore.ene[j]).abs() < 400.0);
    }

    let credit_spec = XvaCreditSpec {
        cpty_survival_curve: cpty_id.clone(),
        cpty_recovery_rate: 1.0 - 0.60,
        own_survival_curve: Some(own_id),
        own_recovery_rate: 1.0 - 0.60,
    };
    let funding_spec = XvaFundingAndCapitalSpec {
        borrowing_spread: ore.spread_borrow,
        lending_spread: ore.spread_lend,
        collateral_spread: 0.0,
        im_funding_spread: 0.0045,
        projected_im_profile: vec![150_000.0, 120_000.0, 80_000.0, 0.0],
        projected_capital_profile: vec![90_000.0, 70_000.0, 45_000.0, 0.0],
        capital_hurdle_rate: 0.10,
    };
    let xva = compute_xva(&cube, &base_mkt, &usd_id, &credit_spec, &funding_spec)?;
    assert!(
        xva.diagnostics
            .entries()
            .iter()
            .any(|d| d.code.as_str() == XVA_INDEPENDENT_CREDIT_DIAGNOSTIC)
    );
    assert!((xva.unilateral_cva - ore.unilateral_cva).abs() < 25.0);
    assert!((xva.bilateral_cva - ore.bilateral_cva).abs() < 25.0);
    assert!((xva.bilateral_dva - ore.bilateral_dva).abs() < 25.0);
    assert!((xva.fca - ore.fca).abs() < 15.0);
    assert!((xva.fba - ore.fba).abs() < 15.0);
    assert!((xva.fva_asymmetric - ore.fva_asymmetric).abs() < 15.0);
    assert!(xva.mva > 0.0 && xva.kva > 0.0);

    // 2. MPOR-collateralised zero-threshold CSA slashes CVA by > 75% on mid-coupon dates while preserving
    //    both non-zero 10-day MPOR gap CVA and Andersen–Pykhtin–Sokol coupon-straddle spikes on payment dates!
    let csa_vm = CsaSpec::zero_threshold(CsaId::new("CSA.ZERO.10D")?, usd, vec![usd]);
    let mid_dates = vec![
        val.add_days(182)?,
        val.add_days(547)?,
        val.add_days(912)?,
        val.add_days(1277)?,
    ];
    let cube_mid_uncoll = simulate_exposure_cube(
        hw.as_ref(),
        &base_mkt,
        &ctx,
        &bindings,
        &positions,
        &ExposureSimulationConfig {
            dates: mid_dates.clone(),
            paths: 512,
            ..sim_cfg.clone()
        },
    )?;
    let cube_mid_csa = simulate_exposure_cube(
        hw.as_ref(),
        &base_mkt,
        &ctx,
        &bindings,
        &positions,
        &ExposureSimulationConfig {
            dates: mid_dates,
            csa: Some(csa_vm.clone()),
            paths: 512,
            ..sim_cfg.clone()
        },
    )?;
    let xva_mid_uncoll = compute_xva(
        &cube_mid_uncoll,
        &base_mkt,
        &usd_id,
        &credit_spec,
        &funding_spec,
    )?;
    let xva_mid_csa = compute_xva(
        &cube_mid_csa,
        &base_mkt,
        &usd_id,
        &credit_spec,
        &funding_spec,
    )?;
    assert!(
        xva_mid_csa.unilateral_cva > 0.0
            && xva_mid_csa.unilateral_cva < 0.25 * xva_mid_uncoll.unilateral_cva
    );

    // And on exact coupon payment dates, `[t - 10d, t]` straddles the annual coupon flow (cashflow spike > mid-period gap, yet < uncollateralised)
    let cube_straddle_csa = simulate_exposure_cube(
        hw.as_ref(),
        &base_mkt,
        &ctx,
        &bindings,
        &positions,
        &ExposureSimulationConfig {
            csa: Some(csa_vm),
            paths: 512,
            ..sim_cfg.clone()
        },
    )?;
    // On `1Y` (`val + 365`), the net positive `+8.11k` floating-minus-fixed coupon is received inside
    // `[t - MPOR, t]`, so `V(t)` drops relative to `C(t) = V(t - MPOR)` (`ENE` spikes above mid-period gap)
    assert!(cube_straddle_csa.ene[0] > cube_mid_csa.ene[0]);
    assert!(cube_straddle_csa.ee[0] < cube.ee[0]);

    // 3. Reverse-mode `Adjoint` CVA sensitivities wrt counterparty survival nodes match finite differences!
    let surv_nodes_dates = vec![val, val.add_days(730)?, val.add_days(1460)?];
    let surv_spec = CurveSpec {
        schema_version: 1,
        id: cpty_id.clone(),
        currency: None,
        valuation_date: val,
        nodes: surv_nodes_dates.clone(),
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::SurvivalProbability,
    };
    let surv_vals = vec![1.0, (-0.03_f64).exp(), (-0.06_f64).exp()];
    let adj_sens = adjoint_cva_survival_node_sensitivities(
        &cube,
        Arc::clone(&disc_curve),
        &surv_spec,
        &surv_vals,
        0.40,
    )?;
    let h = 1e-6;
    let mut bumped_up = surv_vals.clone();
    bumped_up[1] += h;
    let mut bumped_dn = surv_vals;
    bumped_dn[1] -= h;
    let mkt_up = Market::<f64>::builder()
        .with_curve(usd_id.clone(), Arc::clone(&disc_curve))?
        .with_curve(
            cpty_id.clone(),
            Arc::new(NodeCurve::new(surv_spec.clone(), bumped_up)?),
        )?
        .build()?;
    let mkt_dn = Market::<f64>::builder()
        .with_curve(usd_id.clone(), Arc::clone(&disc_curve))?
        .with_curve(
            cpty_id.clone(),
            Arc::new(NodeCurve::new(surv_spec, bumped_dn)?),
        )?
        .build()?;
    let cva_dn = compute_xva(
        &cube,
        &mkt_dn,
        &usd_id,
        &XvaCreditSpec {
            cpty_survival_curve: cpty_id.clone(),
            cpty_recovery_rate: 0.40,
            own_survival_curve: None,
            own_recovery_rate: 0.40,
        },
        &XvaFundingAndCapitalSpec::default(),
    )?
    .unilateral_cva;
    let cva_up = compute_xva(
        &cube,
        &mkt_up,
        &usd_id,
        &XvaCreditSpec {
            cpty_survival_curve: cpty_id,
            cpty_recovery_rate: 0.40,
            own_survival_curve: None,
            own_recovery_rate: 0.40,
        },
        &XvaFundingAndCapitalSpec::default(),
    )?
    .unilateral_cva;
    let fd_node1 = (cva_up - cva_dn) / (2.0 * h);
    assert!((adj_sens[&surv_nodes_dates[1]] - fd_node1).abs() < 1e-4);

    // 4. Pre-trade incremental XVA: adding an exact mirror (-1.0) offsetting swap collapses netting-set CVA to 0!
    let mirror = ExposurePosition {
        trade_id: "IRS_4Y_OFFSET".into(),
        instrument: Instrument::new(swap),
        currency: usd,
        quantity: -1.0,
    };
    let pre_xva = evaluate_pre_trade_xva(
        &PreTradeXvaInputs {
            model: hw.as_ref(),
            base_market: &base_mkt,
            base_context: &ctx,
            bindings: &bindings,
            discount_curve_id: &usd_id,
            credit: &credit_spec,
            funding: &XvaFundingAndCapitalSpec::default(),
        },
        &positions,
        mirror,
        &ExposureSimulationConfig {
            paths: 256,
            ..sim_cfg
        },
    )?;
    assert!(pre_xva.post_trade.bilateral_cva < 1e-9);
    assert!((pre_xva.incremental_cva + pre_xva.base.bilateral_cva).abs() < 1e-9);

    // 5. Correlated multi-currency CompositeModel (`USD HW1F` + `EUR HW1F` + `EURUSD BlackScholes`) exposure check
    let eur_id = CurveId::new("EUR.OIS")?;
    let eur_disc: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(val, 0.025, DayCount::Act365F));
    let hw_eur = Arc::new(HullWhite1F::new(
        ModelId::new("EUR.HW1F")?,
        Arc::clone(&eur_disc),
        0.03,
        0.007,
        5.0,
    )?);
    let fx_bs = Arc::new(tenorquant_pricing::BlackScholesModel::new(
        ModelId::new("EURUSD.BS")?,
        1.10,
        0.04,
        0.025,
        0.10,
    )?);
    let corr3 = CorrelationMatrix::new(
        vec![
            FactorId::new("F_USD")?,
            FactorId::new("F_EUR")?,
            FactorId::new("F_FX")?,
        ],
        vec![1.0, 0.45, -0.25, 0.45, 1.0, 0.30, -0.25, 0.30, 1.0],
    )?;
    let comp_model = CompositeModel::new(
        ModelId::new("COMP.USDEUR")?,
        vec![hw.clone(), hw_eur.clone(), fx_bs.clone()],
        &corr3,
    )?;
    let pair = CurrencyPair::new(eur, usd)?;
    let mkt_mc = Market::<f64>::builder()
        .with_curve(usd_id.clone(), Arc::clone(&disc_curve))?
        .with_curve(eur_id.clone(), Arc::clone(&eur_disc))?
        .with_discount_route(usd, usd, usd_id.clone())
        .with_discount_route(eur, eur, eur_id.clone())
        .with_object(
            MarketObjectId::<FxRatesKind>::new(FX_RATES_ID)?,
            FxRates::new(BTreeMap::from([(pair, 1.10)]), BTreeMap::new()),
        )
        .build()?;
    let eur_leg = GenericLeg::new(
        eur,
        eur,
        vec![LegPeriod::FixedCoupon {
            accrual_start: val,
            accrual_end: val.add_days(730)?,
            payment_date: val.add_days(730)?,
            notional: 1_000_000.0,
            fixed_rate: 0.03,
            year_fraction: 2.0,
        }],
    );
    let comp_cube = simulate_exposure_cube(
        &comp_model,
        &mkt_mc,
        &ctx,
        &[
            ExposureMarketBinding::DiscountCurve {
                state_offset: 0,
                component: hw,
                curve_id: usd_id,
                cashflow_currency: usd,
                collateral_currency: usd,
            },
            ExposureMarketBinding::DiscountCurve {
                state_offset: 1,
                component: hw_eur,
                curve_id: eur_id,
                cashflow_currency: eur,
                collateral_currency: eur,
            },
            ExposureMarketBinding::FxSpot {
                state_offset: 2,
                component: fx_bs,
                pair,
            },
        ],
        &[ExposurePosition {
            trade_id: "EUR_COUPON".into(),
            instrument: Instrument::new(eur_leg),
            currency: eur,
            quantity: 1.0,
        }],
        &ExposureSimulationConfig {
            dates: vec![val.add_days(365)?],
            reporting_currency: usd,
            paths: 256,
            seed: 99,
            quasi_random: true,
            antithetic: true,
            brownian_bridge: false,
            csa: None,
            reset_schedules: Vec::new(),
        },
    )?;
    assert!(comp_cube.ee[0] > 50_000.0 && comp_cube.pfe_99[0] > comp_cube.ee[0]);

    Ok(())
}
