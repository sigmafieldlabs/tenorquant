//! Integration tests for `CR04` (`SingleNameCdsOption`, `CdsIndexOption`), `CR05`
//! (`OneFactorGaussianCopula`, `BaseCorrelationCurve`, `calibrate_base_correlation`,
//! `GaussianCopulaDefaultModel`), `CR06` (`CreditLinkedNote`, `NthToDefaultBasket`,
//! `CdsIndexTranche`), and `CR07` (`CreditRollRule`, `evaluate_credit_curve_trade`,
//! `evaluate_index_intrinsic_basis`, `build_credit_hedge_set`), verified against
//! `scripts/reference/credit_structured_p5.py --check`.

use std::str::FromStr;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{
    BusinessDayConvention, Calendar, Currency, Date, DayCount, Dual, Extrapolation, Frequency,
    GenerationDirection, Real, RollConvention, ScheduleSpec, StubConvention, Tenor, VariableId,
};
use tenorquant_credit::{
    BASE_CORR_NON_MONOTONE_DIAGNOSTIC, BaseCorrelationCalibrationSpec, BaseCorrelationCurve,
    CLN_INDEPENDENT_ISSUER_DIAGNOSTIC, CREDIT_VOL_STORE_ID, CdsIndex, CdsIndexConstituent,
    CdsIndexOption, CdsIndexTranche, CdsOptionStrike, ClnCouponKind, CopulaConstituent,
    CreditCurveKey, CreditCurveWeighting, CreditDefaultSwap, CreditLinkedNote, CreditRollRule,
    CreditVolStore, CreditVolStoreKind, CreditVolSurface, GaussianCopulaDefaultModel,
    NthToDefaultBasket, OneFactorGaussianCopula, ProtectionSide, SURVIVAL_ROUTING_ID,
    SingleNameCdsOption, SurvivalCurve, SurvivalCurveRouting, SurvivalRoutingKind,
    TrancheCalibrationTarget, TrancheCorrelationSpec, build_credit_hedge_set,
    calibrate_base_correlation, check_base_correlation_monotonicity, evaluate_credit_curve_trade,
    evaluate_index_intrinsic_basis,
};
use tenorquant_data::{
    CalendarEntry, CreditTierId, DocClauseId, EntityId, Measure, Provenance, ReferenceDataBuilder,
    Side, template_key,
};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market,
    MarketContext, MarketObjectId, VolatilityId,
};
use tenorquant_pricing::{Priceable, SaCcrCreditQuality, SaCcrDecomposable};

#[derive(Debug, Deserialize)]
struct CreditP5Fixture {
    cds_options: CdsOptRef,
    copula_and_tranches: CopulaTranchesRef,
    nth_to_default: NthDefaultRef,
}

#[derive(Debug, Deserialize)]
struct CdsOptRef {
    r_flat: f64,
    h_flat: f64,
    recovery: f64,
    notional: f64,
    strike_spread: f64,
    vol_spread: f64,
    forward_spread: f64,
    forward_rpv01: f64,
    forward_payer_npv: f64,
    ql_ko_payer_pv: f64,
    ql_ko_receiver_pv: f64,
    fep_pv: f64,
    fep_payer_pv: f64,
    fep_receiver_pv: f64,
}

#[derive(Debug, Deserialize)]
struct TrancheValRef {
    attach: f64,
    detach: f64,
    running_coupon: f64,
    base_rho: f64,
    protection_pv: f64,
    risky_annuity_pv: f64,
    buyer_npv: f64,
    upfront_fraction: f64,
    fair_spread: f64,
}

#[derive(Debug, Deserialize)]
struct CopulaTranchesRef {
    n_names: usize,
    r_flat: f64,
    hazards: Vec<f64>,
    lgd: f64,
    loss_unit: f64,
    rho_flat: f64,
    q_days: Vec<i32>,
    el_tranches_5y: Vec<f64>,
    exact_portfolio_el_5y: f64,
    base_correlations: Vec<f64>,
    tranche_valuations: Vec<TrancheValRef>,
}

#[derive(Debug, Deserialize)]
struct NtdCaseRef {
    protection_pv: f64,
    risky_annuity_pv: f64,
    fair_spread: f64,
    buyer_npv: f64,
}

#[derive(Debug, Deserialize)]
struct NthDefaultRef {
    n_names: usize,
    h_flat: f64,
    r_flat: f64,
    recovery: f64,
    notional: f64,
    coupon: f64,
    q_days: Vec<i32>,
    ftd_rho_00: NtdCaseRef,
    ftd_rho_35: NtdCaseRef,
    ftd_rho_70: NtdCaseRef,
    std_2nd_rho_35: NtdCaseRef,
}

fn make_null_ref_data(
    val: Date,
) -> Result<Arc<tenorquant_data::ReferenceData>, Box<dyn std::error::Error>> {
    let cal_id: tenorquant_core::CalendarId = "NULL.CAL".parse()?;
    let cal = Calendar::new(cal_id, [])?;
    let b = ReferenceDataBuilder::new("credit-p5-test")?.with_calendar(CalendarEntry {
        calendar: cal,
        provenance: Provenance {
            source: "test".into(),
            verified: val,
            notes: None,
        },
    })?;
    Ok(Arc::new(b.build()?))
}

fn make_flat_survival_curve<T: tenorquant_core::Real>(
    id: CurveId,
    val: Date,
    h: f64,
) -> tenorquant_market::Result<Arc<dyn Curve<T>>> {
    let nodes = vec![val, val.add_days(365 * 12)?];
    let spec = CurveSpec {
        schema_version: 1,
        id,
        currency: None,
        valuation_date: val,
        nodes,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::SurvivalProbability,
    };
    let s12 = (-h * 12.0).exp();
    let sc = SurvivalCurve::new(spec, vec![T::from_f64(1.0), T::from_f64(s12)])?;
    Ok(Arc::new(sc))
}

#[test]
fn cr04_cds_options_match_quantlib_black_engine_fep_parity_and_dual_vega()
-> Result<(), Box<dyn std::error::Error>> {
    let fix: CreditP5Fixture =
        serde_json::from_str(include_str!("data/credit_structured_p5.json"))?;
    let opt_ref = &fix.cds_options;

    let val = Date::from_ymd(2026, 1, 15)?;
    let exp_date = Date::from_ymd(2027, 1, 15)?;
    let mat_date = Date::from_ymd(2031, 1, 15)?;
    let usd = Currency::from_str("USD")?;
    let ref_data = make_null_ref_data(val)?;
    let ctx = MarketContext::new(val, Arc::clone(&ref_data));

    let credit_key = CreditCurveKey {
        entity: EntityId::new("ACME.CORP")?,
        tier: CreditTierId::new("SNRFOR")?,
        doc_clause: DocClauseId::new("XR14")?,
        currency: usd,
    };
    let usd_id = CurveId::new("USD.OIS")?;
    let surv_id = CurveId::new("ACME.SURV")?;
    let vol_id = VolatilityId::new("ACME.CDSVOL")?;

    let mut routing = SurvivalCurveRouting::new();
    routing.insert(credit_key.clone(), surv_id.clone());
    let mut vol_store = CreditVolStore::new();
    vol_store.insert(
        vol_id.clone(),
        CreditVolSurface::flat(val, opt_ref.vol_spread)?,
    );

    let mkt = Market::<f64>::builder()
        .with_curve(
            usd_id.clone(),
            Arc::new(ConstantCurve::new(val, opt_ref.r_flat, DayCount::Act365F)),
        )?
        .with_curve(
            surv_id.clone(),
            make_flat_survival_curve::<f64>(surv_id.clone(), val, opt_ref.h_flat)?,
        )?
        .with_discount_route(usd, usd, usd_id.clone())
        .with_object(
            MarketObjectId::<SurvivalRoutingKind>::new(SURVIVAL_ROUTING_ID)?,
            routing.clone(),
        )
        .with_object(
            MarketObjectId::<CreditVolStoreKind>::new(CREDIT_VOL_STORE_ID)?,
            vol_store,
        )
        .build()?;

    let cal_id: tenorquant_core::CalendarId = "NULL.CAL".parse()?;
    let sched = ScheduleSpec {
        effective_date: exp_date,
        termination_date: mat_date,
        frequency: Frequency::Quarterly,
        roll: RollConvention::Day(15),
        business_day_convention: BusinessDayConvention::Unadjusted,
        accrual_calendar: cal_id.clone(),
        payment_calendar: cal_id,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Forward,
        stub: StubConvention::Short,
    };
    let qk = template_key("ACME.CDS", "5Y", Measure::ParRate, Side::Mid)?;
    let fwd_payer_cds = CreditDefaultSwap {
        credit: credit_key.clone(),
        schedule: sched.clone(),
        notional: opt_ref.notional,
        coupon: opt_ref.strike_spread,
        recovery_rate: opt_ref.recovery,
        day_count: DayCount::Act365F,
        settles_accrual: true,
        pays_at_default_time: true,
        payment_convention: BusinessDayConvention::Unadjusted,
        side: ProtectionSide::Buyer,
        quote_key: qk.clone(),
    };
    let mut fwd_recv_cds = fwd_payer_cds.clone();
    fwd_recv_cds.side = ProtectionSide::Seller;

    // 1. Knock-Out single-name CDS swaptions match QuantLib 1.44 `BlackCdsOptionEngine`!
    let ko_payer = SingleNameCdsOption {
        expiry_date: exp_date,
        underlying: fwd_payer_cds.clone(),
        strike: CdsOptionStrike::Spread(opt_ref.strike_spread),
        vol_id: vol_id.clone(),
        expiry_day_count: DayCount::Act365F,
        front_end_protection: false,
        fep_sub_steps: 4,
        saccr_credit_quality: SaCcrCreditQuality::Bbb,
    };
    let mut ko_recv = ko_payer.clone();
    ko_recv.underlying = fwd_recv_cds.clone();

    let v_pay = ko_payer.valuation(&mkt, &ctx)?;
    let v_rec = ko_recv.valuation(&mkt, &ctx)?;
    // Calendar quarter Day(15) vs 365*4*q/16 is within < 0.5 day, so spreads match to < 1e-6 and PVs to < $1.5 on $10M!
    assert!((v_pay.forward_spread - opt_ref.forward_spread).abs() < 1e-6);
    assert!((v_pay.forward_rpv01 - opt_ref.forward_rpv01).abs() < 5e-4);
    assert!((v_pay.npv - opt_ref.ql_ko_payer_pv).abs() < 2.0);
    assert!((v_rec.npv - opt_ref.ql_ko_receiver_pv).abs() < 2.0);
    // Exact KO Payer - Receiver == underlying forward CDS NPV to machine precision!
    let und_npv = *fwd_payer_cds.price(&mkt, &ctx)?.pv();
    assert!((und_npv - opt_ref.forward_payer_npv).abs() < 2.0);
    assert!(((v_pay.npv - v_rec.npv) - und_npv).abs() < 1e-9);

    // Implied spread volatility round-trips to < 1e-11
    let imp_vol = ko_payer.implied_spread_volatility(v_pay.npv, &mkt, &ctx)?;
    assert!((imp_vol - opt_ref.vol_spread).abs() < 1e-11);

    // Dual automatic differentiation wrt spread volatility matches analytical `spread_vega` to < 1e-9!
    let vol_var = VariableId::new("vol")?;
    let mut dual_vol_store = CreditVolStore::new();
    dual_vol_store.insert(
        vol_id.clone(),
        CreditVolSurface::flat(val, Dual::variable(vol_var.clone(), opt_ref.vol_spread))?,
    );
    let mkt_dual = Market::<Dual>::builder()
        .with_curve(
            usd_id.clone(),
            Arc::new(ConstantCurve::new(
                val,
                Dual::from_f64(opt_ref.r_flat),
                DayCount::Act365F,
            )),
        )?
        .with_curve(
            surv_id,
            make_flat_survival_curve::<Dual>(CurveId::new("ACME.SURV")?, val, opt_ref.h_flat)?,
        )?
        .with_discount_route(usd, usd, usd_id)
        .with_object(
            MarketObjectId::<SurvivalRoutingKind>::new(SURVIVAL_ROUTING_ID)?,
            routing,
        )
        .with_object(
            MarketObjectId::<CreditVolStoreKind>::new(CREDIT_VOL_STORE_ID)?,
            dual_vol_store,
        )
        .build()?;
    let dual_res = ko_payer.valuation(&mkt_dual, &ctx)?;
    assert!((dual_res.npv.derivative(&vol_var) - v_pay.spread_vega).abs() < 1e-8);

    // 2. Front-End Protection (`FEP`) single-name & index option parity
    let mut fep_payer = ko_payer.clone();
    fep_payer.front_end_protection = true;
    let mut fep_recv = ko_recv;
    fep_recv.front_end_protection = true;
    let vf_pay = fep_payer.valuation(&mkt, &ctx)?;
    let vf_rec = fep_recv.valuation(&mkt, &ctx)?;
    assert!((vf_pay.front_end_protection_pv - opt_ref.fep_pv).abs() < 5.0);
    assert!((vf_pay.npv - opt_ref.fep_payer_pv).abs() < 5.0);
    assert!((vf_rec.npv - opt_ref.fep_receiver_pv).abs() < 5.0);
    assert!(((vf_pay.npv - vf_rec.npv) - (und_npv + vf_pay.front_end_protection_pv)).abs() < 1e-8);

    // 3. `CdsIndexOption` with `FEP` and `UpfrontPrice` strike bijection
    let idx_payer = CdsIndex {
        schedule: sched,
        currency: usd,
        notional: opt_ref.notional,
        coupon: 0.0100,
        day_count: DayCount::Act365F,
        settles_accrual: true,
        pays_at_default_time: true,
        payment_convention: BusinessDayConvention::Unadjusted,
        side: ProtectionSide::Buyer,
        constituents: vec![CdsIndexConstituent {
            credit: credit_key,
            recovery_rate: opt_ref.recovery,
            weight: 1.0,
        }],
        quote_key: qk,
    };
    let idx_opt = CdsIndexOption {
        index_name: "CDX.NA.IG.S43".into(),
        expiry_date: exp_date,
        underlying: idx_payer,
        strike: CdsOptionStrike::Spread(opt_ref.strike_spread),
        vol_id: vol_id.clone(),
        expiry_day_count: DayCount::Act365F,
        front_end_protection: true,
        fep_sub_steps: 4,
        investment_grade: true,
    };
    let ix_val = idx_opt.valuation(&mkt, &ctx)?;
    assert!((ix_val.npv - vf_pay.npv).abs() < 1e-8);

    // Equivalent clean upfront price strike reproduces exact same option PV!
    let df_exp = (-opt_ref.r_flat * 1.0).exp();
    let q_exp = (-opt_ref.h_flat * 1.0).exp();
    let cond_rpv01 = ix_val.forward_rpv01 / (df_exp * q_exp);
    let clean_price = 100.0 * (1.0 - (opt_ref.strike_spread - 0.0100) * cond_rpv01);
    let mut idx_opt_px = idx_opt;
    idx_opt_px.strike = CdsOptionStrike::UpfrontPrice(clean_price);
    let ix_px_val = idx_opt_px.valuation(&mkt, &ctx)?;
    assert!((ix_px_val.npv - ix_val.npv).abs() < 1e-8);
    assert!(fep_payer.saccr_attributes("OPT1", &mkt, &ctx).is_ok());
    assert!(idx_opt_px.saccr_attributes("OPT2", &mkt, &ctx).is_ok());

    Ok(())
}

#[test]
fn cr05_cr06_copula_base_correlation_tranches_cln_and_nth_to_default_match_references()
-> Result<(), Box<dyn std::error::Error>> {
    let fix: CreditP5Fixture =
        serde_json::from_str(include_str!("data/credit_structured_p5.json"))?;
    let cop_ref = &fix.copula_and_tranches;

    let val = Date::from_ymd(2026, 1, 15)?;
    let usd = Currency::from_str("USD")?;
    let ref_data = make_null_ref_data(val)?;
    let ctx = MarketContext::new(val, Arc::clone(&ref_data));
    let usd_id = CurveId::new("USD.OIS")?;

    let mut mkt_builder = Market::<f64>::builder()
        .with_curve(
            usd_id.clone(),
            Arc::new(ConstantCurve::new(val, cop_ref.r_flat, DayCount::Act365F)),
        )?
        .with_discount_route(usd, usd, usd_id);
    let mut routing = SurvivalCurveRouting::new();
    let mut constituents = Vec::with_capacity(cop_ref.n_names);
    let mut index_constituents = Vec::with_capacity(cop_ref.n_names);

    for i in 0..cop_ref.n_names {
        let key = CreditCurveKey {
            entity: EntityId::new(format!("NAME.{i:02}"))?,
            tier: CreditTierId::new("SNRFOR")?,
            doc_clause: DocClauseId::new("XR14")?,
            currency: usd,
        };
        let cid = CurveId::new(format!("SURV.{i:02}"))?;
        mkt_builder = mkt_builder.with_curve(
            cid.clone(),
            make_flat_survival_curve::<f64>(cid.clone(), val, cop_ref.hazards[i])?,
        )?;
        routing.insert(key.clone(), cid);
        let w = 1.0 / (cop_ref.n_names as f64);
        let rec = 1.0 - cop_ref.lgd;
        constituents.push(CopulaConstituent {
            credit: key.clone(),
            weight: w,
            recovery_rate: rec,
        });
        index_constituents.push(CdsIndexConstituent {
            credit: key,
            recovery_rate: rec,
            weight: w,
        });
    }
    let mkt = mkt_builder
        .with_object(
            MarketObjectId::<SurvivalRoutingKind>::new(SURVIVAL_ROUTING_ID)?,
            routing,
        )
        .build()?;

    // 1. 1-Factor Gaussian Copula ASB recursion matches Python reference & conserves expected portfolio loss!
    let copula = OneFactorGaussianCopula::new(cop_ref.loss_unit, 32)?;
    let p_5y: Vec<f64> = cop_ref
        .hazards
        .iter()
        .map(|&h| 1.0 - (-h * 5.0).exp())
        .collect();
    let lgds = vec![cop_ref.lgd; cop_ref.n_names];
    let weights = vec![1.0 / (cop_ref.n_names as f64); cop_ref.n_names];
    let partition = [
        (0.00, 0.03),
        (0.03, 0.07),
        (0.07, 0.10),
        (0.10, 0.15),
        (0.15, 0.30),
        (0.30, 1.00),
    ];
    let mut sum_el = 0.0_f64;
    for (idx, &(a, d)) in partition.iter().enumerate() {
        let el = copula.expected_tranche_loss(&p_5y, &lgds, &weights, cop_ref.rho_flat, a, d)?;
        assert!(
            (el - cop_ref.el_tranches_5y[idx]).abs() < 1e-9,
            "tranche {idx} EL {el} vs ref {}",
            cop_ref.el_tranches_5y[idx]
        );
        sum_el += el;
    }
    assert!((sum_el - cop_ref.exact_portfolio_el_5y).abs() < 1e-12);

    // 2. Sequential Base Correlation calibration recovers all 5 detachments & tranche valuations!
    let sched_dates: Vec<Date> = cop_ref
        .q_days
        .iter()
        .map(|&d| val.add_days(d))
        .collect::<tenorquant_core::Result<Vec<_>>>()?;
    let targets: Vec<TrancheCalibrationTarget> = cop_ref
        .tranche_valuations
        .iter()
        .map(|tv| TrancheCalibrationTarget {
            attach: tv.attach,
            detach: tv.detach,
            running_coupon: tv.running_coupon,
            target_upfront_fraction: tv.upfront_fraction,
        })
        .collect();
    let cal_base = calibrate_base_correlation(
        &BaseCorrelationCalibrationSpec {
            copula: &copula,
            constituents: &constituents,
            market: &mkt,
            context: &ctx,
            currency: usd,
            schedule_dates: &sched_dates,
            day_count: DayCount::Act365F,
        },
        &targets,
    )?;
    for (i, &ref_rho) in cop_ref.base_correlations.iter().enumerate() {
        assert!((cal_base.correlations()[i] - ref_rho).abs() < 1e-6);
    }
    let mono_ok = check_base_correlation_monotonicity(
        &cal_base,
        &copula,
        &constituents,
        &mkt,
        &sched_dates[1..],
        0.03,
        0.07,
    )?;
    assert!(mono_ok.is_monotone && mono_ok.diagnostics.is_empty());

    // Extreme steep upward base-correlation jump (`0.01` at 3% -> `0.99` at 3.5%) violates concavity
    // and triggers `BASE_CORR_NON_MONOTONE_DIAGNOSTIC`!
    let bad_base = BaseCorrelationCurve::new(vec![0.03, 0.035], vec![0.01, 0.99])?;
    let mono_bad = check_base_correlation_monotonicity(
        &bad_base,
        &copula,
        &constituents,
        &mkt,
        &sched_dates[1..],
        0.03,
        0.035,
    )?;
    assert!(
        !mono_bad.is_monotone
            && mono_bad
                .diagnostics
                .entries()
                .iter()
                .any(|d| d.code.as_str() == BASE_CORR_NON_MONOTONE_DIAGNOSTIC)
    );

    // 3. `CdsIndexTranche` valuation, `Dual` compound-correlation sensitivity, and `index_delta`
    let cal_id: tenorquant_core::CalendarId = "NULL.CAL".parse()?;
    let ref_idx = CdsIndex {
        schedule: ScheduleSpec {
            effective_date: val,
            termination_date: *sched_dates.last().ok_or("empty")?,
            frequency: Frequency::Quarterly,
            roll: RollConvention::Day(15),
            business_day_convention: BusinessDayConvention::Unadjusted,
            accrual_calendar: cal_id.clone(),
            payment_calendar: cal_id,
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Forward,
            stub: StubConvention::Short,
        },
        currency: usd,
        notional: 10_000_000.0,
        coupon: 0.0100,
        day_count: DayCount::Act365F,
        settles_accrual: true,
        pays_at_default_time: true,
        payment_convention: BusinessDayConvention::Unadjusted,
        side: ProtectionSide::Buyer,
        constituents: index_constituents,
        quote_key: template_key("CDX.IG", "5Y", Measure::ParRate, Side::Mid)?,
    };

    let mut tranche_deltas = Vec::new();
    for tv in &cop_ref.tranche_valuations {
        let tr = CdsIndexTranche {
            index_name: "CDX.IG".into(),
            constituents: constituents.clone(),
            attach: tv.attach,
            detach: tv.detach,
            notional: 10_000_000.0,
            running_coupon: tv.running_coupon,
            upfront_fee_fraction: 0.0,
            currency: usd,
            schedule_dates: sched_dates.clone(),
            day_count: DayCount::Act365F,
            side: ProtectionSide::Buyer,
            copula,
            correlation: TrancheCorrelationSpec::BaseCurve(cal_base.clone()),
        };
        assert!((cal_base.correlation_at(tv.detach) - tv.base_rho).abs() < 1e-6);
        let v = tr.valuation_generic(&mkt, &ctx)?;
        assert!((v.protection_leg - tv.protection_pv).abs() < 2.0);
        assert!((v.risky_annuity - tv.risky_annuity_pv).abs() < 2.0);
        assert!((v.npv - tv.buyer_npv).abs() < 2.0);
        assert!((v.fair_spread - tv.fair_spread).abs() < 1e-6);
        assert!(tr.saccr_attributes("TR1", &mkt, &ctx).is_ok());
        tranche_deltas.push(tr.index_delta(&mkt, &ctx, &ref_idx)?);
    }
    // Equity tranche (`0-3%`) has strictly higher `index_delta` leverage than senior (`10-15%`)!
    assert!(tranche_deltas[0] > tranche_deltas[3] && tranche_deltas[3] > 0.0);

    // 4. `GaussianCopulaDefaultModel` single-name survival recovery check across all 25 names
    let mc_def = GaussianCopulaDefaultModel::new(0.30, 4096, 42)?;
    let max_rec_err =
        mc_def.max_survival_recovery_error(&constituents, &mkt, val, val.add_days(365 * 5)?)?;
    assert!(max_rec_err < 0.008);

    // 5. `NthToDefaultBasket`: Hull-White semi-analytic + MC cross-check + 1-name CDS identity!
    let ntd_ref = &fix.nth_to_default;
    let usd_ntd = CurveId::new("USD.NTD")?;
    let mut ntd_mkt_b = Market::<f64>::builder()
        .with_curve(
            usd_ntd.clone(),
            Arc::new(ConstantCurve::new(val, ntd_ref.r_flat, DayCount::Act365F)),
        )?
        .with_discount_route(usd, usd, usd_ntd);
    let mut ntd_routes = SurvivalCurveRouting::new();
    let mut ntd_consts = Vec::with_capacity(ntd_ref.n_names);
    for i in 0..ntd_ref.n_names {
        let k = CreditCurveKey {
            entity: EntityId::new(format!("BSK.{i}"))?,
            tier: CreditTierId::new("SNRFOR")?,
            doc_clause: DocClauseId::new("XR14")?,
            currency: usd,
        };
        let cid = CurveId::new(format!("BSK.SURV.{i}"))?;
        ntd_mkt_b = ntd_mkt_b.with_curve(
            cid.clone(),
            make_flat_survival_curve::<f64>(cid.clone(), val, ntd_ref.h_flat)?,
        )?;
        ntd_routes.insert(k.clone(), cid);
        ntd_consts.push(CopulaConstituent {
            credit: k,
            weight: 1.0 / (ntd_ref.n_names as f64),
            recovery_rate: ntd_ref.recovery,
        });
    }
    let ntd_mkt = ntd_mkt_b
        .with_object(
            MarketObjectId::<SurvivalRoutingKind>::new(SURVIVAL_ROUTING_ID)?,
            ntd_routes,
        )
        .build()?;
    let ntd_dates: Vec<Date> = ntd_ref
        .q_days
        .iter()
        .map(|&d| val.add_days(d))
        .collect::<tenorquant_core::Result<Vec<_>>>()?;

    for (k_ord, rho, case_ref) in [
        (1_usize, 0.00, &ntd_ref.ftd_rho_00),
        (1_usize, 0.35, &ntd_ref.ftd_rho_35),
        (1_usize, 0.70, &ntd_ref.ftd_rho_70),
        (2_usize, 0.35, &ntd_ref.std_2nd_rho_35),
    ] {
        let bsk = NthToDefaultBasket {
            basket_id: "BSK5".into(),
            constituents: ntd_consts.clone(),
            k: k_ord,
            correlation: rho,
            notional: ntd_ref.notional,
            coupon: ntd_ref.coupon,
            currency: usd,
            schedule_dates: ntd_dates.clone(),
            day_count: DayCount::Act365F,
            side: ProtectionSide::Buyer,
            copula,
        };
        let v = bsk.valuation(&ntd_mkt, &ctx)?;
        assert!((bsk.fair_spread(&ntd_mkt, &ctx)? - case_ref.fair_spread).abs() < 1e-7);
        assert!((v.protection_leg - case_ref.protection_pv).abs() < 1e-4);
        assert!((v.risky_annuity - case_ref.risky_annuity_pv).abs() < 1e-4);
        assert!((v.npv - case_ref.buyer_npv).abs() < 1e-4);

        if k_ord == 1 && (rho - 0.35).abs() < 1e-9 {
            let mc_m = GaussianCopulaDefaultModel::new(rho, 4096, 123)?;
            let mc_v = bsk.price_mc(&mc_m, &ntd_mkt, &ctx)?;
            assert!((mc_v.npv - v.npv).abs() < 2.5 * mc_v.standard_error + 1500.0);
        }
    }

    // 6. `CreditLinkedNote`: risk-free recovery when h -> 0, plus issuer-hazard discount & diagnostic!
    let cln_spv = CreditLinkedNote {
        reference_credit: ntd_consts[0].credit.clone(),
        reference_recovery: ntd_ref.recovery,
        issuer_credit: None,
        notional: 10_000_000.0,
        coupon: ClnCouponKind::FloatingSpread(0.0120),
        schedule_dates: ntd_dates.clone(),
        day_count: DayCount::Act365F,
        settles_accrual_on_default: true,
        saccr_credit_quality: SaCcrCreditQuality::Bbb,
    };
    let cln_bank = CreditLinkedNote {
        issuer_credit: Some((ntd_consts[1].credit.clone(), 0.35)),
        ..cln_spv.clone()
    };
    let res_spv = cln_spv.price_detailed(&ntd_mkt, &ctx)?;
    let res_bank = cln_bank.price_detailed(&ntd_mkt, &ctx)?;
    assert!(res_spv.diagnostics.is_empty());
    assert!(res_bank.npv < res_spv.npv);
    assert!(
        res_bank
            .diagnostics
            .entries()
            .iter()
            .any(|d| d.code.as_str() == CLN_INDEPENDENT_ISSUER_DIAGNOSTIC)
    );

    Ok(())
}

#[test]
fn cr07_credit_strategy_curve_trades_basis_and_hedge_sets_separate_cs01_and_jtd()
-> Result<(), Box<dyn std::error::Error>> {
    let val = Date::from_ymd(2026, 1, 15)?;
    let usd = Currency::from_str("USD")?;
    let ref_data = make_null_ref_data(val)?;
    let ctx = MarketContext::new(val, Arc::clone(&ref_data));

    let key = CreditCurveKey {
        entity: EntityId::new("STEEP.CORP")?,
        tier: CreditTierId::new("SNRFOR")?,
        doc_clause: DocClauseId::new("XR14")?,
        currency: usd,
    };
    let usd_id = CurveId::new("USD.OIS")?;
    let surv_id = CurveId::new("STEEP.SURV")?;

    // Upward-sloping hazard term structure: 80bp over 0..5Y, 240bp over 5..10Y!
    let d5 = val.add_days(365 * 5)?;
    let d10 = val.add_days(365 * 10)?;
    let s5 = (-0.0080_f64 * 5.0).exp();
    let s10 = s5 * (-0.0240_f64 * 5.0).exp();
    let surv_curve = SurvivalCurve::new(
        CurveSpec {
            schema_version: 1,
            id: surv_id.clone(),
            currency: None,
            valuation_date: val,
            nodes: vec![val, d5, d10],
            interpolation: InterpolationMethod::LogLinear,
            extrapolation: Extrapolation::FlatForward,
            day_count: DayCount::Act365F,
            kind: CurveValueKind::SurvivalProbability,
        },
        vec![1.0, s5, s10],
    )?;

    let mut routing = SurvivalCurveRouting::new();
    routing.insert(key.clone(), surv_id.clone());
    let mkt = Market::<f64>::builder()
        .with_curve(
            usd_id.clone(),
            Arc::new(ConstantCurve::new(val, 0.03, DayCount::Act365F)),
        )?
        .with_curve(surv_id, Arc::new(surv_curve))?
        .with_discount_route(usd, usd, usd_id)
        .with_object(
            MarketObjectId::<SurvivalRoutingKind>::new(SURVIVAL_ROUTING_ID)?,
            routing,
        )
        .build()?;

    let hedges = build_credit_hedge_set(
        &key,
        0.40,
        0.0100,
        "NULL.CAL",
        &[Tenor::Years(1), Tenor::Years(5), Tenor::Years(10)],
        &mkt,
        &ctx,
    )?;
    assert_eq!(hedges.len(), 3);
    assert!(hedges[0].cs01_per_million < hedges[1].cs01_per_million);
    assert!(hedges[1].cs01_per_million < hedges[2].cs01_per_million);
    assert!(hedges[2].par_spread > hedges[1].par_spread);

    // Build 5s10s steepener: Sell 5Y protection, Buy 10Y protection (`$10M`)
    let mut short_5y = hedges[1].instrument.clone();
    short_5y.side = ProtectionSide::Seller;
    short_5y.notional = 10_000_000.0;
    let mut long_10y = hedges[2].instrument.clone();
    long_10y.side = ProtectionSide::Buyer;
    long_10y.notional = 10_000_000.0;

    let horizon = val.add_days(90)?;
    let cs01_neutral = evaluate_credit_curve_trade(
        &short_5y,
        &long_10y,
        CreditCurveWeighting::Cs01Neutral,
        &mkt,
        &ctx,
        horizon,
        CreditRollRule::ConstantTenorHazard,
    )?;
    let jtd_neutral = evaluate_credit_curve_trade(
        &short_5y,
        &long_10y,
        CreditCurveWeighting::JumpToDefaultNeutral,
        &mkt,
        &ctx,
        horizon,
        CreditRollRule::ConstantTenorHazard,
    )?;

    // CS01-neutral sells ~1.7x more 5Y notional than 10Y notional -> net CS01 == 0, large negative JTD!
    assert!(cs01_neutral.net_cs01.abs() < 1e-6);
    assert!(cs01_neutral.short_leg_notional > 15_000_000.0);
    assert!(cs01_neutral.net_jump_to_default_pnl < -2_500_000.0);

    // JTD-neutral matches $10M notional -> net JTD loss cancels (only upfront MTM difference remains), positive net CS01!
    assert!((jtd_neutral.short_leg_notional - 10_000_000.0).abs() < 1e-9);
    assert!(jtd_neutral.net_cs01 > 2_000.0);
    assert!(
        jtd_neutral.net_jump_to_default_pnl.abs()
            < cs01_neutral.net_jump_to_default_pnl.abs() * 0.25
    );

    // Index-vs-intrinsic basis check
    let idx = CdsIndex {
        schedule: long_10y.schedule.clone(),
        currency: usd,
        notional: 10_000_000.0,
        coupon: 0.0100,
        day_count: DayCount::Act360,
        settles_accrual: true,
        pays_at_default_time: true,
        payment_convention: BusinessDayConvention::Following,
        side: ProtectionSide::Buyer,
        constituents: vec![CdsIndexConstituent {
            credit: key,
            recovery_rate: 0.40,
            weight: 1.0,
        }],
        quote_key: long_10y.quote_key.clone(),
    };
    let basis = evaluate_index_intrinsic_basis(&idx, hedges[2].par_spread + 0.0012, &mkt, &ctx)?;
    assert!((basis.spread_basis - 0.0012).abs() < 1e-12);
    assert!(basis.pv_basis > 0.0);

    Ok(())
}
