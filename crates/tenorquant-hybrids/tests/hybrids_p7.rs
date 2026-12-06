//! Phase P7 Hybrids & Wrong-Way-Risk (`HY01`–`HY03`, `AN01/AN04`, `P7 exit gate`) integration tests
//! verified against QuantLib 1.44 & analytical reference fixtures in `tests/data/hybrids_p7.json`.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{Date, DayCount, Dual, VariableId};
use tenorquant_hybrids::{
    AssetStochasticRatesModel, AssetStochasticRatesParams, CallablePrdc, CompositeOption,
    ContingentCds, ConvertibleBond, ConvertibleCallPutEvent, CreditEquityJumpToDefaultModel,
    CreditEquityJumpToDefaultParams, CrossAssetLegSpec, CrossAssetWorstOfNote, HullWhiteWwrSpec,
    LongDatedStochasticRatesFxOption, QuantoCds, QuantoCmsCoupon, QuantoForward,
    QuantoMarketInputs, QuantoOption, ThreeFactorCorrelation, TwoCurrencyCalibrationBase,
    TwoCurrencyRatesFxModel, TwoCurrencyRatesFxParams, compute_hull_white_wwr_cva,
    compute_three_factor_correlation_risk,
};
use tenorquant_market::{ConstantCurve, OptionType, black_price};
use tenorquant_pricing::ModelId;

#[derive(Debug, Deserialize)]
struct HybridsFixture {
    quanto_and_composite: QuantoCompositeFixture,
    two_ccy_hw_and_prdc: TwoCcyPrdcFixture,
    convertible_bond: ConvertibleFixture,
    hull_white_wwr_cva: WwrFixture,
}

#[derive(Debug, Deserialize)]
struct QuantoCompositeFixture {
    s0: f64,
    x0: f64,
    k_quanto: f64,
    k_comp: f64,
    r_d: f64,
    r_f: f64,
    q_s: f64,
    vol_s: f64,
    vol_fx: f64,
    rho_sx: f64,
    t_years: f64,
    ql_quanto_engine_npv: f64,
    quanto_call_dom_per_for: f64,
    quanto_put_dom_per_for: f64,
    composite_call: f64,
}

#[derive(Debug, Deserialize)]
struct TwoCcyPrdcFixture {
    x0: f64,
    r_d: f64,
    r_f: f64,
    a_d: f64,
    sig_d: f64,
    a_f: f64,
    sig_f: f64,
    sig_x: f64,
    rho_df: f64,
    rho_dx: f64,
    rho_fx: f64,
    int_var_10y: f64,
    eff_vol_10y: f64,
    long_dated_fx_call_10y: f64,
    prdc_non_callable_pv: f64,
}

#[derive(Debug, Deserialize)]
struct ConvertibleFixture {
    s0: f64,
    r: f64,
    q: f64,
    vol: f64,
    credit_spread: f64,
    coupon: f64,
    face: f64,
    conversion_ratio: f64,
    call_2y: f64,
    put_2y: f64,
    ql_convertible_npv: f64,
    ql_convertible_no_call_npv: f64,
}

#[derive(Debug, Deserialize)]
struct WwrFixture {
    times: Vec<f64>,
    discounts: Vec<f64>,
    mkt_survival: Vec<f64>,
    lgd: f64,
    cva_rwr_b_neg_035: f64,
    cva_indep_b_0: f64,
    cva_wwr_b_pos_035: f64,
    fitted_a_wwr: Vec<f64>,
}

#[test]
fn hy02_quanto_composite_cms_and_cds_match_quantlib() -> Result<(), Box<dyn std::error::Error>> {
    let fx: HybridsFixture = serde_json::from_str(include_str!("data/hybrids_p7.json"))?;
    let qc = &fx.quanto_and_composite;

    let mkt = QuantoMarketInputs {
        spot_asset: qc.s0,
        spot_fx_dom_per_for: qc.x0,
        domestic_rate: qc.r_d,
        foreign_rate: qc.r_f,
        dividend_yield: qc.q_s,
        sigma_asset: qc.vol_s,
        sigma_fx: qc.vol_fx,
        rho_asset_fx: qc.rho_sx,
    };

    let q_call = QuantoOption {
        option_type: OptionType::Call,
        strike_foreign: qc.k_quanto,
        quanto_multiplier: 1.0,
        maturity: qc.t_years,
        long: true,
    };
    let q_put = QuantoOption {
        option_type: OptionType::Put,
        ..q_call.clone()
    };
    assert!((q_call.price(&mkt)? - qc.ql_quanto_engine_npv).abs() < 1e-12);
    assert!((q_call.price(&mkt)? - qc.quanto_call_dom_per_for).abs() < 1e-12);
    assert!((q_put.price(&mkt)? - qc.quanto_put_dom_per_for).abs() < 1e-12);

    // Put-call parity on QuantoForward!
    let q_fwd = QuantoForward {
        strike: qc.k_quanto,
        quanto_multiplier: 1.0,
        maturity: qc.t_years,
        long: true,
    };
    let f_q = q_fwd.fair_quanto_forward(qc.s0, qc.r_f, qc.q_s, qc.vol_s, qc.vol_fx, qc.rho_sx);
    let fwd_pv = q_fwd.price(f_q, (-qc.r_d * qc.t_years).exp())?;
    assert!(((q_call.price(&mkt)? - q_put.price(&mkt)?) - fwd_pv).abs() < 1e-12);

    // Composite option
    let comp_call = CompositeOption {
        option_type: OptionType::Call,
        strike_domestic: qc.k_comp,
        notional_units: 1.0,
        maturity: qc.t_years,
        long: true,
    };
    assert!((comp_call.price(&mkt)? - qc.composite_call).abs() < 1e-12);

    // Quanto CMS coupon: negative correlation increases domestic coupon PV; positive decreases it
    let q_cms = QuantoCmsCoupon {
        domestic_notional: 10_000_000.0,
        accrual_fraction: 0.5,
        fixing_time: 2.0,
        gearing: 1.0,
        spread: 0.0,
    };
    let pv_neg_corr = q_cms.price(0.032, 0.22, 0.11, -0.40, 0.92)?;
    let pv_pos_corr = q_cms.price(0.032, 0.22, 0.11, 0.40, 0.92)?;
    assert!(pv_neg_corr > pv_pos_corr);

    // Quanto CDS: currency depreciation upon default (`fx_jump_on_default = -0.25`) lowers fair spread by 25%!
    let q_cds_flat = QuantoCds {
        notional_settle_ccy: 10_000_000.0,
        running_coupon: 0.01,
        lgd: 0.60,
        fx_jump_on_default: 0.0,
        payment_times: vec![0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5, 5.0],
        is_protection_buyer: true,
    };
    let q_cds_deval = QuantoCds {
        fx_jump_on_default: -0.25,
        ..q_cds_flat.clone()
    };
    let (spd_0, _) = q_cds_flat.price_and_par_spread(0.02, 0.035)?;
    let (spd_deval, _) = q_cds_deval.price_and_par_spread(0.02, 0.035)?;
    assert!(spd_deval < 0.80 * spd_0 && spd_deval > 0.70 * spd_0);
    Ok(())
}

#[test]
fn hy01_hy03_joint_models_vanilla_recovery_prdc_and_correlation_risk()
-> Result<(), Box<dyn std::error::Error>> {
    let fx: HybridsFixture = serde_json::from_str(include_str!("data/hybrids_p7.json"))?;
    let tc = &fx.two_ccy_hw_and_prdc;
    let val = Date::from_ymd(2026, 11, 20)?;

    let dom_curve = Arc::new(ConstantCurve::new(val, tc.r_d, DayCount::Act365F));
    let for_curve = Arc::new(ConstantCurve::new(val, tc.r_f, DayCount::Act365F));
    let corr = ThreeFactorCorrelation::new(tc.rho_df, tc.rho_dx, tc.rho_fx)?;

    // Reject non-PSD correlation matrices (`rho_12 = 0.9, rho_13 = 0.9, rho_23 = -0.9` => det < 0)
    assert!(ThreeFactorCorrelation::new(0.9, 0.9, -0.9).is_err());

    let model = TwoCurrencyRatesFxModel::new(
        ModelId::new("EURUSD.2CCY.HW")?,
        tc.x0,
        Arc::clone(&dom_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
        Arc::clone(&for_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
        TwoCurrencyRatesFxParams {
            a_dom: tc.a_d,
            sigma_dom: tc.sig_d,
            a_for: tc.a_f,
            sigma_for: tc.sig_f,
            sigma_fx: tc.sig_x,
            correlation: corr,
        },
    )?;

    // 1. Exact 10Y integrated FX variance & long-dated FX option analytical + MC cross-check
    let iv_10y = model.integrated_fx_variance(10.0)?;
    assert!((iv_10y - tc.int_var_10y).abs() < 1e-12);
    assert!(((iv_10y / 10.0).sqrt() - tc.eff_vol_10y).abs() < 1e-12);

    let ld_opt = LongDatedStochasticRatesFxOption {
        option_type: OptionType::Call,
        strike: 1.25,
        foreign_notional: 1.0,
        maturity: 10.0,
    };
    let ld_analytical = ld_opt.price_analytical(&model)?;
    assert!((ld_analytical - tc.long_dated_fx_call_10y).abs() < 1e-12);
    let ld_mc = ld_opt.price_mc(&model, 80, 4_096, 101)?;
    assert!((ld_mc - ld_analytical).abs() < 6e-3);

    // 2. P7 Exit Gate: Each joint-model component reprices its vanillas!
    // (a) Setting `sigma_dom = sigma_for = 0` recovers exact Garman-Kohlhagen FX vanilla:
    let gk_equiv = TwoCurrencyRatesFxModel::new(
        ModelId::new("GK.EQUIV")?,
        tc.x0,
        Arc::clone(&dom_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
        Arc::clone(&for_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
        TwoCurrencyRatesFxParams {
            a_dom: tc.a_d,
            sigma_dom: 0.0,
            a_for: tc.a_f,
            sigma_for: 0.0,
            sigma_fx: tc.sig_x,
            correlation: corr,
        },
    )?;
    let f_2y = tc.x0 * ((tc.r_d - tc.r_f) * 2.0).exp();
    let df_2y = (-tc.r_d * 2.0).exp();
    let gk_ref = black_price(f_2y, 1.12, df_2y, tc.sig_x, 2.0, OptionType::Call)?;
    assert!((gk_equiv.price_fx_vanilla_option(OptionType::Call, 2.0, 1.12)? - gk_ref).abs() < 1e-9);

    // (b) Domestic & foreign zero-coupon bond options are invariant to FX vol and FX correlations:
    let zb_dom_1 = model.price_domestic_zero_bond_option(OptionType::Call, 1.0, 5.0, 0.82)?;
    let model_diff_fx = TwoCurrencyRatesFxModel::new(
        ModelId::new("DIFF.FX")?,
        tc.x0,
        Arc::clone(&dom_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
        Arc::clone(&for_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
        TwoCurrencyRatesFxParams {
            a_dom: tc.a_d,
            sigma_dom: tc.sig_d,
            a_for: tc.a_f,
            sigma_for: tc.sig_f,
            sigma_fx: 0.35,
            correlation: ThreeFactorCorrelation::new(0.0, 0.0, 0.0)?,
        },
    )?;
    let zb_dom_2 =
        model_diff_fx.price_domestic_zero_bond_option(OptionType::Call, 1.0, 5.0, 0.82)?;
    assert!((zb_dom_1 - zb_dom_2).abs() < 1e-15);
    assert!(model.price_foreign_zero_bond_option(OptionType::Put, 1.0, 5.0, 0.94)? > 0.0);

    // (c) Calibration of `(sigma_fx, rho_dx)` recovers target long-dated FX vol term structure:
    let v_1y = (model.integrated_fx_variance(1.0)? / 1.0).sqrt();
    let v_5y = (model.integrated_fx_variance(5.0)? / 5.0).sqrt();
    let v_10y = (model.integrated_fx_variance(10.0)? / 10.0).sqrt();
    let cal_mod = TwoCurrencyRatesFxModel::calibrate_to_fx_vol_term_structure(
        ModelId::new("CAL.2CCY")?,
        tc.x0,
        Arc::clone(&dom_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
        Arc::clone(&for_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
        TwoCurrencyCalibrationBase {
            a_dom: tc.a_d,
            sigma_dom: tc.sig_d,
            a_for: tc.a_f,
            sigma_for: tc.sig_f,
            rho_df: tc.rho_df,
            rho_fx: tc.rho_fx,
        },
        &[(1.0, v_1y), (5.0, v_5y), (10.0, v_10y)],
    )?;
    assert!((cal_mod.params().sigma_fx - tc.sig_x).abs() < 1e-4);
    assert!((cal_mod.params().correlation.rho_13 - tc.rho_dx).abs() < 5e-3);

    // (d) AssetStochasticRatesModel (`sigma_rate = 0` recovers BSM; `rho > 0` raises long-dated vol):
    let eq_sr_0 = AssetStochasticRatesModel::new(
        ModelId::new("SPX.SR0")?,
        100.0,
        Arc::clone(&dom_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
        AssetStochasticRatesParams {
            dividend_or_convenience_yield: 0.015,
            sigma_asset: 0.20,
            a_rate: 0.04,
            sigma_rate: 0.0,
            rho_asset_rate: 0.30,
        },
    )?;
    let bsm_5y = black_price(
        100.0 * ((tc.r_d - 0.015) * 5.0).exp(),
        110.0,
        (-tc.r_d * 5.0).exp(),
        0.20,
        5.0,
        OptionType::Call,
    )?;
    assert!((eq_sr_0.price_european_option(OptionType::Call, 5.0, 110.0)? - bsm_5y).abs() < 1e-8);

    // (e) CreditEquityJumpToDefaultModel (`p = 0` MC matches closed-form default-jump option & survival):
    let jtd_0 = CreditEquityJumpToDefaultModel::new(
        ModelId::new("ACME.JDCEV0")?,
        CreditEquityJumpToDefaultParams {
            spot0: 100.0,
            risk_free_rate: 0.04,
            dividend_yield: 0.01,
            sigma_equity: 0.25,
            base_hazard: 0.03,
            hazard_elasticity: 0.0,
        },
    )?;
    let put_cf = jtd_0.price_constant_hazard_option(OptionType::Put, 1.0, 95.0)?;
    let (surv_mc, put_mc) = jtd_0.price_mc(OptionType::Put, 1.0, 95.0, 64, 4_096, 55)?;
    assert!((surv_mc - (-0.03_f64).exp()).abs() < 1e-12);
    assert!((put_mc - put_cf).abs() < 0.25);
    // Positive elasticity `p = 2.5` increases deep OTM put value (`K = 40.0` default wing) and hazard!
    let jtd_skew = CreditEquityJumpToDefaultModel::new(
        ModelId::new("ACME.JDCEV.SKEW")?,
        CreditEquityJumpToDefaultParams {
            spot0: 100.0,
            risk_free_rate: 0.04,
            dividend_yield: 0.01,
            sigma_equity: 0.25,
            base_hazard: 0.03,
            hazard_elasticity: 2.5,
        },
    )?;
    let (surv_skew, put_skew) = jtd_skew.price_mc(OptionType::Put, 1.0, 40.0, 64, 4_096, 55)?;
    let put_flat_40 = jtd_0.price_constant_hazard_option(OptionType::Put, 1.0, 40.0)?;
    assert!(surv_skew < surv_mc);
    assert!(put_skew > put_flat_40);

    // 3. HY03 Callable PRDC analytical strip + two-pass LSMC Bermudan callability + Correlation Risk!
    let prdc = CallablePrdc {
        notional: 1_000_000.0,
        initial_fx: tc.x0,
        foreign_gearing: 0.08,
        domestic_deduction: 0.05,
        coupon_cap: Some(0.10),
        coupon_times: vec![1.0, 2.0, 3.0, 4.0, 5.0],
        accruals: vec![1.0; 5],
        callable_from_index: Some(1),
        tarn_cap: None,
    };
    let prdc_nc_analytical = prdc.price_non_callable_coupon_strip_analytical(&model)?;
    assert!((prdc_nc_analytical - tc.prdc_non_callable_pv).abs() < 1e-6);

    let (prdc_nc_mc, prdc_cal_lsmc) = prdc.price_lsmc(&model, 12, 1_024, 2_048, 2026)?;
    assert!((prdc_nc_mc - prdc_nc_analytical).abs() / prdc_nc_analytical < 0.03);
    // Issuer call option strictly reduces investor PV (`callable < non-callable`)!
    assert!(prdc_cal_lsmc < prdc_nc_mc);

    // PSD-safe correlation sensitivity:
    // (i) Uncapped PRDC is purely long FX vega -> `dPV / d rho_dx > 0` and `dPV / d rho_fx < 0`!
    // (ii) Deep-ITM capped PRDC (`cap = 0.10`, upper call closer to forward ATM than lower strike)
    //      flips to short FX vega -> `dPV / d rho_dx < 0`!
    let uncapped_prdc = CallablePrdc {
        coupon_cap: None,
        ..prdc.clone()
    };
    let corr_uncapped = compute_three_factor_correlation_risk(corr, 0.05, |c_try| {
        let m = TwoCurrencyRatesFxModel::new(
            ModelId::new("TMP.UNCAP")?,
            tc.x0,
            Arc::clone(&dom_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
            Arc::clone(&for_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
            TwoCurrencyRatesFxParams {
                a_dom: tc.a_d,
                sigma_dom: tc.sig_d,
                a_for: tc.a_f,
                sigma_for: tc.sig_f,
                sigma_fx: tc.sig_x,
                correlation: c_try,
            },
        )?;
        uncapped_prdc.price_non_callable_coupon_strip_analytical(&m)
    })?;
    assert!(corr_uncapped.d_pv_per_pct_rho_13 > 0.0);
    assert!(corr_uncapped.d_pv_per_pct_rho_23 < 0.0);

    let corr_capped = compute_three_factor_correlation_risk(corr, 0.05, |c_try| {
        let m = TwoCurrencyRatesFxModel::new(
            ModelId::new("TMP.CAP")?,
            tc.x0,
            Arc::clone(&dom_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
            Arc::clone(&for_curve) as Arc<dyn tenorquant_market::Curve<f64>>,
            TwoCurrencyRatesFxParams {
                a_dom: tc.a_d,
                sigma_dom: tc.sig_d,
                a_for: tc.a_f,
                sigma_for: tc.sig_f,
                sigma_fx: tc.sig_x,
                correlation: c_try,
            },
        )?;
        prdc.price_non_callable_coupon_strip_analytical(&m)
    })?;
    assert!(corr_capped.d_pv_per_pct_rho_13 < 0.0);
    assert!(corr_capped.d_pv_per_pct_rho_23 > 0.0);
    Ok(())
}

#[test]
fn hy03_an04_convertible_bond_ccds_worst_of_and_wwr_cva_match_quantlib()
-> Result<(), Box<dyn std::error::Error>> {
    let fx: HybridsFixture = serde_json::from_str(include_str!("data/hybrids_p7.json"))?;
    let cb_ref = &fx.convertible_bond;

    // 1. ConvertibleBond vs QuantLib 1.44 `ConvertibleFixedCouponBond` + `BinomialConvertibleEngine`
    let cpn_cash = cb_ref.face * cb_ref.coupon;
    let cb_no_call = ConvertibleBond {
        face_amount: cb_ref.face,
        conversion_ratio: cb_ref.conversion_ratio,
        maturity: 3.0,
        coupon_schedule: vec![(1.0, cpn_cash), (2.0, cpn_cash), (3.0, cpn_cash)],
        call_put_events: Vec::new(),
        american_conversion: false,
    };
    let pv_no_call = cb_no_call.price_lattice(
        cb_ref.s0,
        cb_ref.r,
        cb_ref.q,
        cb_ref.vol,
        cb_ref.credit_spread,
        400,
    )?;
    assert!((pv_no_call - cb_ref.ql_convertible_no_call_npv).abs() < 0.01);

    // Convertible Bond Dual AD Greeks (positive equity delta, negative credit-spread CS01 + FD parity!)
    let v_spot = VariableId::new("CB.SPOT")?;
    let v_cs = VariableId::new("CB.CS")?;
    let cb_no_call_dual = cb_no_call.price_lattice(
        Dual::variable(v_spot.clone(), cb_ref.s0),
        Dual::constant(cb_ref.r),
        Dual::constant(cb_ref.q),
        Dual::constant(cb_ref.vol),
        Dual::variable(v_cs.clone(), cb_ref.credit_spread),
        200,
    )?;
    let ds = 1e-4;
    let fd_spot = (cb_no_call.price_lattice(
        cb_ref.s0 + ds,
        cb_ref.r,
        cb_ref.q,
        cb_ref.vol,
        cb_ref.credit_spread,
        200,
    )? - cb_no_call.price_lattice(
        cb_ref.s0 - ds,
        cb_ref.r,
        cb_ref.q,
        cb_ref.vol,
        cb_ref.credit_spread,
        200,
    )?) / (2.0 * ds);
    assert!(
        cb_no_call_dual.derivative(&v_spot) > 0.15 && cb_no_call_dual.derivative(&v_spot) < 1.0
    );
    assert!((cb_no_call_dual.derivative(&v_spot) - fd_spot).abs() < 1e-5);
    assert!(cb_no_call_dual.derivative(&v_cs) < -50.0);

    let cb_with_call_put = ConvertibleBond {
        call_put_events: vec![ConvertibleCallPutEvent {
            time: 2.0,
            clean_call_price: Some(cb_ref.call_2y),
            soft_call_trigger: None,
            clean_put_price: Some(cb_ref.put_2y),
        }],
        ..cb_no_call
    };
    let pv_call_put = cb_with_call_put.price_lattice(
        cb_ref.s0,
        cb_ref.r,
        cb_ref.q,
        cb_ref.vol,
        cb_ref.credit_spread,
        400,
    )?;
    assert!((pv_call_put - cb_ref.ql_convertible_npv).abs() < 0.01);

    let cb_am_call_put = ConvertibleBond {
        american_conversion: true,
        ..cb_with_call_put
    };
    let cb_dual = cb_am_call_put.price_lattice(
        Dual::variable(v_spot.clone(), cb_ref.s0),
        Dual::constant(cb_ref.r),
        Dual::constant(cb_ref.q),
        Dual::constant(cb_ref.vol),
        Dual::variable(v_cs.clone(), cb_ref.credit_spread),
        200,
    )?;
    assert!(cb_dual.derivative(&v_spot) > 0.15 && cb_dual.derivative(&v_spot) < 1.0);
    assert!(cb_dual.derivative(&v_cs) < -20.0);

    // 2. ContingentCds (`rho > 0` WWR strictly exceeds `rho < 0` RWR!)
    let ccds_wwr = ContingentCds {
        notional: 10_000_000.0,
        initial_mtm: 50_000.0,
        mtm_normal_vol: 0.04,
        base_hazard: 0.02,
        hazard_vol: 0.45,
        rho_exposure_hazard: 0.65,
        lgd: 0.60,
        risk_free_rate: 0.04,
        maturity: 5.0,
    };
    let ccds_rwr = ContingentCds {
        rho_exposure_hazard: -0.65,
        ..ccds_wwr
    };
    assert!(ccds_wwr.price_mc(40, 2_048, 88)? > ccds_rwr.price_mc(40, 2_048, 88)?);

    // 3. CrossAssetWorstOfNote (`SPX` + quanto `Nikkei` + `WTI` crude): higher correlation increases worst-of call value!
    let wo_note = CrossAssetWorstOfNote {
        notional: 1_000_000.0,
        redemption_floor_pct: 1.0,
        upside_participation: 1.20,
        strike_ratio: 1.0,
        maturity: 1.0,
        soft_min_temperature: 0.015,
    };
    let legs = [
        CrossAssetLegSpec {
            initial_spot: 100.0,
            current_spot: 100.0,
            carry_rate: 0.03,
            volatility: 0.18,
            quanto_fx_vol: 0.0,
            quanto_corr: 0.0,
        },
        CrossAssetLegSpec {
            initial_spot: 100.0,
            current_spot: 100.0,
            carry_rate: 0.005,
            volatility: 0.22,
            quanto_fx_vol: 0.11,
            quanto_corr: -0.35,
        },
        CrossAssetLegSpec {
            initial_spot: 72.0,
            current_spot: 72.0,
            carry_rate: 0.0,
            volatility: 0.28,
            quanto_fx_vol: 0.0,
            quanto_corr: 0.0,
        },
    ];
    let chol_lo = ThreeFactorCorrelation::new(0.10, 0.10, 0.10)?.cholesky();
    let chol_hi = ThreeFactorCorrelation::new(0.75, 0.75, 0.75)?.cholesky();
    let pv_wo_lo = wo_note.price_mc(
        &legs,
        &chol_lo.iter().map(|r| r.to_vec()).collect::<Vec<_>>(),
        (-0.045_f64).exp(),
        1_024,
        12,
    )?;
    let pv_wo_hi = wo_note.price_mc(
        &legs,
        &chol_hi.iter().map(|r| r.to_vec()).collect::<Vec<_>>(),
        (-0.045_f64).exp(),
        1_024,
        12,
    )?;
    assert!(pv_wo_hi > pv_wo_lo);

    // 4. AN04 Hull-White (2012) Wrong-Way-Risk CVA vs `hybrids_p7.json`!
    let wwr = &fx.hull_white_wwr_cva;
    // Reconstruct exact 64 deterministic inverse-normal exposure paths from `hybrids_p7.py`
    let mut exposures = Vec::with_capacity(64);
    for p in 0..64 {
        let u = (p as f64 + 0.5) / 64.0;
        let z = tenorquant_core::inverse_normal_cdf(u)?;
        let row: Vec<f64> = wwr
            .times
            .iter()
            .map(|&t| (1.2 + 0.8 * t.sqrt() * z).max(0.0))
            .collect();
        exposures.push(row);
    }

    let res_rwr = compute_hull_white_wwr_cva(&HullWhiteWwrSpec {
        times: wwr.times.clone(),
        exposures: exposures.clone(),
        discount_factors: wwr.discounts.clone(),
        market_survival_probabilities: wwr.mkt_survival.clone(),
        lgd: wwr.lgd,
        wwr_slope_b: -0.35,
    })?;
    let res_indep = compute_hull_white_wwr_cva(&HullWhiteWwrSpec {
        times: wwr.times.clone(),
        exposures: exposures.clone(),
        discount_factors: wwr.discounts.clone(),
        market_survival_probabilities: wwr.mkt_survival.clone(),
        lgd: wwr.lgd,
        wwr_slope_b: 0.0,
    })?;
    let res_wwr = compute_hull_white_wwr_cva(&HullWhiteWwrSpec {
        times: wwr.times.clone(),
        exposures,
        discount_factors: wwr.discounts.clone(),
        market_survival_probabilities: wwr.mkt_survival.clone(),
        lgd: wwr.lgd,
        wwr_slope_b: 0.35,
    })?;

    assert!((res_rwr.cva - wwr.cva_rwr_b_neg_035).abs() < 1e-7);
    assert!((res_indep.cva - wwr.cva_indep_b_0).abs() < 1e-7);
    assert!((res_wwr.cva - wwr.cva_wwr_b_pos_035).abs() < 1e-7);
    assert!(res_rwr.cva < res_indep.cva && res_indep.cva < res_wwr.cva);

    // Marginal market survival probabilities are preserved to `< 1e-10` even under strong WWR!
    for ((&s_mod, &s_mkt), (&a_mod, &a_ref)) in res_wwr
        .model_survival_probabilities
        .iter()
        .zip(&wwr.mkt_survival)
        .zip(
            res_wwr
                .fitted_log_hazard_intercepts
                .iter()
                .zip(&wwr.fitted_a_wwr),
        )
    {
        assert!((s_mod - s_mkt).abs() < 1e-10);
        assert!((a_mod - a_ref).abs() < 1e-6);
    }
    Ok(())
}
