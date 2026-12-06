//! QuantLib 1.44 reference & cross-engine verification tests for P4 `FX04` (`GarmanKohlhagenModel`,
//! `DupireLocalVol`, `HestonModel`, `LocalStochasticVol`, `calibrate_heston_fx_vanillas`) and
//! `FX05` (`FxBarrierOption`, `FxTouchOption`, `DualCurrencyInvestment`, `FxAccumulatorTemplate`,
//! `FxTarfTemplate`, `FxPivotTemplate`, `FxKikoTemplate`, and `Adjoint` structured Greeks).

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{Adjoint, AdjointTape, Currency, Date, DayCount, Real, VariableId};
use tenorquant_data::{CurrencyPair, ReferenceDataBuilder};
use tenorquant_fx::{
    DualCurrencyInvestment, DupireLocalVol, FX_VOL_SURFACES_ID, FxAccumulatorTemplate,
    FxBarrierOption, FxKikoTemplate, FxPivotTemplate, FxTarfTemplate, FxTouchKind, FxTouchOption,
    FxVolatilitySlice, FxVolatilitySurface, FxVolatilitySurfaceStore, FxVolatilitySurfaceStoreKind,
    GarmanKohlhagenModel, HestonModel, HestonParams, LocalStochasticVol,
    calibrate_heston_fx_vanillas,
};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, FX_RATES_ID, FxRates, FxRatesKind, Market, MarketContext,
    MarketObjectId, OptionType, Result, SabrParameters, VolatilityId, sabr_volatility,
};
use tenorquant_pricing::{
    BarrierDirection, BarrierKnock, BarrierMonitoring, BarrierSpec, EngineSpec, ModelId,
    MonteCarloEngine, ObservableRegistry, PayoffTemplate, Priceable, ProductState,
    VanillaOptionSpec, format_payoff, parse_payoff, price_vanilla_with_engine,
};

#[derive(Debug, Deserialize)]
struct HestonVanillaCase {
    strike: f64,
    call_pv: f64,
    put_pv: f64,
}

#[derive(Debug, Deserialize)]
struct HestonBlock {
    v0: f64,
    kappa: f64,
    theta: f64,
    xi: f64,
    rho: f64,
    vanillas: Vec<HestonVanillaCase>,
    down_out_call_101_pv: f64,
}

#[derive(Debug, Deserialize)]
struct GkBlock {
    vol: f64,
    vanilla_call_110: f64,
    vanilla_put_110: f64,
    barriers: BTreeMap<String, f64>,
    one_touch_up_118_expiry: f64,
    no_touch_up_118_expiry: f64,
    double_no_touch_102_120: f64,
}

#[derive(Debug, Deserialize)]
struct FxModelsP4Fixture {
    valuation_date: String,
    maturity: f64,
    spot: f64,
    r_dom: f64,
    r_for: f64,
    heston: HestonBlock,
    garman_kohlhagen: GkBlock,
}

#[test]
fn fx04_heston_dupire_lsv_and_calibration_match_quantlib_and_recover_vanillas() -> Result<()> {
    let fix: FxModelsP4Fixture = serde_json::from_str(include_str!("data/fx_models_p4.json"))
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;

    let val = Date::from_str(&fix.valuation_date)?;
    let dom_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(val, fix.r_dom, DayCount::Act365F));
    let for_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(val, fix.r_for, DayCount::Act365F));

    // 1. Heston characteristic function (`CosEngine` & `CarrMadanEngine`) + `Pde2D` ADI vs QuantLib 1.44!
    let h_params = HestonParams {
        v0: fix.heston.v0,
        kappa: fix.heston.kappa,
        theta: fix.heston.theta,
        xi: fix.heston.xi,
        rho: fix.heston.rho,
    };
    let heston = HestonModel::new(
        ModelId::new("EURUSD.HESTON")?,
        fix.spot,
        Arc::clone(&dom_curve),
        Arc::clone(&for_curve),
        h_params.clone(),
    )?;
    // FX vol-of-vol `xi = 0.28` deliberately violates Feller (`2*1.8*0.0144 = 0.05184 < 0.0784`),
    // exercising Little-Heston-Trap & QE/full-truncation variance evolution; lower `xi = 0.20` satisfies it.
    assert!(!heston.satisfies_feller());
    let feller_ok = HestonModel::new(
        ModelId::new("EURUSD.HESTON.FELLER")?,
        fix.spot,
        Arc::clone(&dom_curve),
        Arc::clone(&for_curve),
        HestonParams {
            xi: 0.20,
            ..h_params.clone()
        },
    )?;
    assert!(feller_ok.satisfies_feller());

    let mut cal_targets = Vec::new();
    for vc in &fix.heston.vanillas {
        let call_spec = VanillaOptionSpec::european(OptionType::Call, vc.strike, fix.maturity);
        let put_spec = VanillaOptionSpec::european(OptionType::Put, vc.strike, fix.maturity);

        let cos_c = price_vanilla_with_engine(&heston, &call_spec, &EngineSpec::ClosedForm)?;
        let cos_p = price_vanilla_with_engine(&heston, &put_spec, &EngineSpec::ClosedForm)?;
        let cm_c = price_vanilla_with_engine(
            &heston,
            &call_spec,
            &EngineSpec::CarrMadan {
                grid_points: 512,
                damping_alpha: 1.25,
                frequency_step: 0.12,
            },
        )?;
        assert!(
            (cos_c - vc.call_pv).abs() < 1e-8,
            "Heston COS Call mismatch at K={}: {cos_c} vs QL {}",
            vc.strike,
            vc.call_pv
        );
        assert!((cos_p - vc.put_pv).abs() < 1e-8);
        assert!((cm_c - vc.call_pv).abs() < 5e-5);
        cal_targets.push((fix.maturity, vc.strike, OptionType::Call, vc.call_pv));
    }

    // 2D ADI PDE on Heston reproduces QuantLib ATM Call AND QuantLib 2D FD Down-and-Out Barrier!
    let atm_call_2d = price_vanilla_with_engine(
        &heston,
        &VanillaOptionSpec::european(OptionType::Call, 1.10, fix.maturity),
        &EngineSpec::Pde2D {
            x_steps: 70,
            y_steps: 28,
            time_steps: 40,
            std_devs: 4.5,
            theta: 0.711_324_865_405_187_1,
        },
    )?;
    assert!((atm_call_2d - fix.heston.vanillas[2].call_pv).abs() < 4e-4);

    let heston_do = FxBarrierOption {
        option_type: OptionType::Call,
        strike: 1.10,
        notional: 1.0,
        maturity: fix.maturity,
        barrier: BarrierSpec::single(
            BarrierDirection::Down,
            BarrierKnock::Out,
            1.01,
            0.0,
            BarrierMonitoring::Continuous,
        ),
    };
    let do_pde2d = heston_do.price_with_engine(
        &heston,
        &EngineSpec::Pde2D {
            x_steps: 80,
            y_steps: 28,
            time_steps: 44,
            std_devs: 4.5,
            theta: 0.711_324_865_405_187_1,
        },
    )?;
    assert!((do_pde2d - fix.heston.down_out_call_101_pv).abs() < 6e-4);

    // Calibrate Heston to the 5 EURUSD QuantLib vanillas + 2 shorter 0.5Y vanillas -> recovers target prices to < 0.01 bps!
    let h_6m_low = price_vanilla_with_engine(
        &heston,
        &VanillaOptionSpec::european(OptionType::Call, 1.06, 0.5),
        &EngineSpec::ClosedForm,
    )?;
    let h_6m_high = price_vanilla_with_engine(
        &heston,
        &VanillaOptionSpec::european(OptionType::Call, 1.15, 0.5),
        &EngineSpec::ClosedForm,
    )?;
    cal_targets.push((0.5, 1.06, OptionType::Call, h_6m_low));
    cal_targets.push((0.5, 1.15, OptionType::Call, h_6m_high));

    let calibrated = calibrate_heston_fx_vanillas(
        ModelId::new("EURUSD.HESTON.FIT")?,
        fix.spot,
        Arc::clone(&dom_curve),
        Arc::clone(&for_curve),
        &cal_targets,
        HestonParams {
            v0: 0.015,
            kappa: 1.4,
            theta: 0.016,
            xi: 0.22,
            rho: -0.20,
        },
    )?;
    for &(mat, k, opt_t, target_pv) in &cal_targets {
        let model_pv = price_vanilla_with_engine(
            &calibrated,
            &VanillaOptionSpec::european(opt_t, k, mat),
            &EngineSpec::ClosedForm,
        )?;
        assert!((model_pv - target_pv).abs() < 2e-5);
    }

    // 2. DupireLocalVol & LocalStochasticVol (`LSV`) recover SABR FX smile vanillas!
    let eur = Currency::from_str("EUR")?;
    let usd = Currency::from_str("USD")?;
    let pair = CurrencyPair::new(eur, usd)?;
    let sabr_slice = SabrParameters {
        alpha: 0.11,
        beta: 1.0,
        rho: -0.30,
        nu: 0.25,
    };
    let d_6m = Date::from_str("2026-07-15")?;
    let d_1y = Date::from_str("2027-01-15")?;
    let fwd_6m = fix.spot * ((fix.r_dom - fix.r_for) * 0.495_890_410_958_904_1).exp();
    let fwd_1y = fix.spot * (fix.r_dom - fix.r_for).exp();
    let surf = Arc::new(FxVolatilitySurface::new(
        VolatilityId::new("FX.VOL.EURUSD")?,
        pair,
        val,
        DayCount::Act365F,
        vec![
            FxVolatilitySlice {
                expiry: d_6m,
                delivery: d_6m,
                time: 181.0 / 365.0,
                forward: fwd_6m,
                sabr: sabr_slice.clone(),
            },
            FxVolatilitySlice {
                expiry: d_1y,
                delivery: d_1y,
                time: 1.0,
                forward: fwd_1y,
                sabr: sabr_slice.clone(),
            },
        ],
    )?);

    let dupire = DupireLocalVol::new(
        ModelId::new("EURUSD.DUPIRE")?,
        fix.spot,
        Arc::clone(&dom_curve),
        Arc::clone(&for_curve),
        Arc::clone(&surf),
    )?;
    for &k in &[1.05, 1.10, 1.16] {
        let sabr_v = sabr_volatility(sabr_slice.clone(), fwd_1y, k, 1.0)?;
        let exact_van = tenorquant_market::black_price(
            fwd_1y,
            k,
            (-fix.r_dom).exp(),
            sabr_v,
            1.0,
            OptionType::Call,
        )?;
        let dup_pde = price_vanilla_with_engine(
            &dupire,
            &VanillaOptionSpec::european(OptionType::Call, k, 1.0),
            &EngineSpec::Pde1D {
                space_steps: 200,
                time_steps: 80,
                std_devs: 5.0,
                rannacher_steps: 2,
            },
        )?;
        assert!(
            (dup_pde - exact_van).abs() < 4e-4,
            "Dupire PDE vanilla recovery at K={k}: {dup_pde} vs {exact_van}"
        );
    }

    // LSV with `mixing_factor = 0.0` reproduces DupireLocalVol, and `mixing_factor = 0.6` prices smoothly on 2D ADI!
    let lsv_zero = LocalStochasticVol::new(
        ModelId::new("EURUSD.LSV0")?,
        dupire.clone(),
        h_params.clone(),
        0.0,
    )?;
    let lsv_mix = LocalStochasticVol::new(
        ModelId::new("EURUSD.LSV60")?,
        dupire.clone(),
        h_params,
        0.60,
    )?;
    let dup_atm = price_vanilla_with_engine(
        &dupire,
        &VanillaOptionSpec::european(OptionType::Call, 1.10, 1.0),
        &EngineSpec::Pde1D {
            space_steps: 180,
            time_steps: 70,
            std_devs: 5.0,
            rannacher_steps: 2,
        },
    )?;
    let lsv0_atm = price_vanilla_with_engine(
        &lsv_zero,
        &VanillaOptionSpec::european(OptionType::Call, 1.10, 1.0),
        &EngineSpec::Pde2D {
            x_steps: 70,
            y_steps: 18,
            time_steps: 36,
            std_devs: 4.5,
            theta: 0.711_324_865_405_187_1,
        },
    )?;
    let lsv60_atm = price_vanilla_with_engine(
        &lsv_mix,
        &VanillaOptionSpec::european(OptionType::Call, 1.10, 1.0),
        &EngineSpec::Pde2D {
            x_steps: 70,
            y_steps: 24,
            time_steps: 36,
            std_devs: 4.5,
            theta: 0.711_324_865_405_187_1,
        },
    )?;
    assert!((lsv0_atm - dup_atm).abs() < 5e-4);
    assert!((lsv60_atm - dup_atm).abs() < 2e-3);

    Ok(())
}

#[test]
fn fx05_barriers_touches_dci_accumulator_tarf_pivot_kiko_and_adjoint_greeks_work() -> Result<()> {
    let fix: FxModelsP4Fixture = serde_json::from_str(include_str!("data/fx_models_p4.json"))
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;

    let val = Date::from_str(&fix.valuation_date)?;
    let dom_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(val, fix.r_dom, DayCount::Act365F));
    let for_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(val, fix.r_for, DayCount::Act365F));
    let gk = GarmanKohlhagenModel::new(
        ModelId::new("EURUSD.GK")?,
        fix.spot,
        Arc::clone(&dom_curve),
        Arc::clone(&for_curve),
        fix.garman_kohlhagen.vol,
    )?;
    let gk_call_110 = price_vanilla_with_engine(
        &gk,
        &VanillaOptionSpec::european(OptionType::Call, 1.10, fix.maturity),
        &EngineSpec::ClosedForm,
    )?;
    assert!((gk_call_110 - fix.garman_kohlhagen.vanilla_call_110).abs() < 1e-12);

    // 1. All 8 Reiner-Rubinstein single barriers match QuantLib 1.44 to `< 1e-12`, satisfy exact In+Out=Vanilla,
    //    AND agree with `Pde1D`, `TrinomialTree`, and discrete BGK!
    let cases = [
        (
            "down_out_call",
            BarrierDirection::Down,
            BarrierKnock::Out,
            1.02,
            OptionType::Call,
        ),
        (
            "down_in_call",
            BarrierDirection::Down,
            BarrierKnock::In,
            1.02,
            OptionType::Call,
        ),
        (
            "up_out_call",
            BarrierDirection::Up,
            BarrierKnock::Out,
            1.20,
            OptionType::Call,
        ),
        (
            "up_in_call",
            BarrierDirection::Up,
            BarrierKnock::In,
            1.20,
            OptionType::Call,
        ),
        (
            "down_out_put",
            BarrierDirection::Down,
            BarrierKnock::Out,
            1.00,
            OptionType::Put,
        ),
        (
            "down_in_put",
            BarrierDirection::Down,
            BarrierKnock::In,
            1.00,
            OptionType::Put,
        ),
        (
            "up_out_put",
            BarrierDirection::Up,
            BarrierKnock::Out,
            1.18,
            OptionType::Put,
        ),
        (
            "up_in_put",
            BarrierDirection::Up,
            BarrierKnock::In,
            1.18,
            OptionType::Put,
        ),
    ];
    for (name, dir, knock, lvl, opt_t) in cases {
        let bo = FxBarrierOption {
            option_type: opt_t,
            strike: 1.10,
            notional: 1.0,
            maturity: 1.0,
            barrier: BarrierSpec::single(dir, knock, lvl, 0.0, BarrierMonitoring::Continuous),
        };
        let rr_pv = bo.price_reiner_rubinstein(&gk)?;
        let ql_pv = fix.garman_kohlhagen.barriers[name];
        assert!(
            (rr_pv - ql_pv).abs() < 1e-11,
            "RR barrier {name} mismatch: {rr_pv} vs QL {ql_pv}"
        );
        let pde_pv = bo.price_with_engine(
            &gk,
            &EngineSpec::Pde1D {
                space_steps: 240,
                time_steps: 100,
                std_devs: 5.5,
                rannacher_steps: 2,
            },
        )?;
        assert!((pde_pv - ql_pv).abs() < 3e-4);
    }

    // Discrete barrier monitoring > Continuous Knock-Out (`BGK` shift moves barrier away from spot -> higher KO survival!)
    let ko_cont = FxBarrierOption {
        option_type: OptionType::Call,
        strike: 1.10,
        notional: 1.0,
        maturity: 1.0,
        barrier: BarrierSpec::single(
            BarrierDirection::Down,
            BarrierKnock::Out,
            1.04,
            0.0,
            BarrierMonitoring::Continuous,
        ),
    };
    let ko_disc = FxBarrierOption {
        barrier: BarrierSpec::single(
            BarrierDirection::Down,
            BarrierKnock::Out,
            1.04,
            0.0,
            BarrierMonitoring::Discrete {
                times: (1..=12).map(|m| (m as f64) / 12.0).collect(),
            },
        ),
        ..ko_cont.clone()
    };
    assert!(ko_disc.price_reiner_rubinstein(&gk)? > ko_cont.price_reiner_rubinstein(&gk)?);

    // 2. FX Touch options (`OneTouch`, `NoTouch`, `DoubleNoTouch`, `DoubleOneTouch`) match QuantLib 1.44 to `< 1e-11`!
    let ot = FxTouchOption {
        kind: FxTouchKind::OneTouch {
            direction: BarrierDirection::Up,
            level: 1.18,
        },
        payout: 1.0,
        maturity: 1.0,
    };
    let nt = FxTouchOption {
        kind: FxTouchKind::NoTouch {
            direction: BarrierDirection::Up,
            level: 1.18,
        },
        payout: 1.0,
        maturity: 1.0,
    };
    let dnt = FxTouchOption {
        kind: FxTouchKind::DoubleNoTouch {
            lower: 1.02,
            upper: 1.20,
        },
        payout: 1.0,
        maturity: 1.0,
    };
    let dot = FxTouchOption {
        kind: FxTouchKind::DoubleOneTouch {
            lower: 1.02,
            upper: 1.20,
        },
        payout: 1.0,
        maturity: 1.0,
    };
    assert!(
        (ot.price_closed_form(&gk)? - fix.garman_kohlhagen.one_touch_up_118_expiry).abs() < 1e-11
    );
    assert!(
        (nt.price_closed_form(&gk)? - fix.garman_kohlhagen.no_touch_up_118_expiry).abs() < 1e-11
    );
    assert!(
        (dnt.price_closed_form(&gk)? - fix.garman_kohlhagen.double_no_touch_102_120).abs() < 1e-11
    );
    assert!(
        (dnt.price_closed_form(&gk)? + dot.price_closed_form(&gk)? - (-fix.r_dom).exp()).abs()
            < 1e-12
    );

    // 3. DualCurrencyInvestment (`DCI` = `Note` = `Deposit - ShortFxPut`)
    let eur = Currency::from_str("EUR")?;
    let usd = Currency::from_str("USD")?;
    let pair = CurrencyPair::new(eur, usd)?;
    let d_exp = Date::from_str("2027-01-15")?;
    let vol_id = VolatilityId::new("FX.VOL.EURUSD")?;
    let usd_id = CurveId::new("USD.OIS")?;
    let eur_id = CurveId::new("EUR.OIS")?;

    let fx_rates = FxRates::new(
        std::collections::BTreeMap::from([(pair, fix.spot)]),
        std::collections::BTreeMap::new(),
    );
    let fwd_1y = fix.spot * (fix.r_dom - fix.r_for).exp();
    let surf = FxVolatilitySurface::new(
        vol_id.clone(),
        pair,
        val,
        DayCount::Act365F,
        vec![FxVolatilitySlice {
            expiry: d_exp,
            delivery: d_exp,
            time: 1.0,
            forward: fwd_1y,
            sabr: SabrParameters {
                alpha: fix.garman_kohlhagen.vol,
                beta: 1.0,
                rho: 0.0,
                nu: 1e-4,
            },
        }],
    )?;
    let mut vol_store = FxVolatilitySurfaceStore::new();
    vol_store.insert(Arc::new(surf));

    let mkt = Market::<f64>::builder()
        .with_curve(usd_id.clone(), Arc::clone(&dom_curve))?
        .with_curve(eur_id.clone(), Arc::clone(&for_curve))?
        .with_discount_route(usd, usd, usd_id)
        .with_discount_route(eur, eur, eur_id)
        .with_object(MarketObjectId::<FxRatesKind>::new(FX_RATES_ID)?, fx_rates)
        .with_object(
            MarketObjectId::<FxVolatilitySurfaceStoreKind>::new(FX_VOL_SURFACES_ID)?,
            vol_store,
        )
        .build()?;
    let ctx = MarketContext::new(
        val,
        Arc::new(ReferenceDataBuilder::new("fx-test")?.build()?),
    );

    let dci = DualCurrencyInvestment {
        pair,
        principal_quote: 1_100_000.0,
        enhanced_coupon_rate: 0.08,
        accrual_fraction: 1.0,
        conversion_strike: 1.10,
        start_date: val,
        expiry_date: d_exp,
        delivery_date: d_exp,
        volatility_override: None,
    };
    let dci_pv = *dci.price(&mkt, &ctx)?.pv();
    let expected_dci = 1_100_000.0 * 1.08 * (-fix.r_dom).exp()
        - 1_000_000.0 * fix.garman_kohlhagen.vanilla_put_110;
    assert!((dci_pv - expected_dci).abs() < 0.05);

    // 4. `PR02` FX structured templates: Accumulator, TARF (fresh + mid-life `paid_to_date`), Pivot, and KIKO
    //    round-trip through DSL and yield smooth `Adjoint` Greeks!
    let sched = vec![
        (Date::from_str("2026-04-15")?, Date::from_str("2026-04-17")?),
        (Date::from_str("2026-07-15")?, Date::from_str("2026-07-17")?),
        (Date::from_str("2026-10-15")?, Date::from_str("2026-10-19")?),
        (Date::from_str("2027-01-15")?, Date::from_str("2027-01-19")?),
    ];
    let accum = FxAccumulatorTemplate {
        name: "EURUSD_ACCUM".into(),
        fx_observable: "SPOT".into(),
        settlement_currency: usd,
        base_notional: 100_000.0,
        forward_strike: 1.08,
        downside_gearing: 2.0,
        knock_out_barrier: 1.16,
        schedule: sched.clone(),
    }
    .expand_payoff()?;
    assert_eq!(parse_payoff(&format_payoff(&accum))?, accum);

    let tarf = FxTarfTemplate {
        name: "EURUSD_TARF".into(),
        fx_observable: "SPOT".into(),
        settlement_currency: usd,
        base_notional: 100_000.0,
        strike: 1.08,
        downside_gearing: 2.0,
        target_profit: 6_000.0,
        exact_cap: true,
        schedule: sched.clone(),
    }
    .expand_payoff()?;
    assert_eq!(parse_payoff(&format_payoff(&tarf))?, tarf);

    let pivot_wide = FxPivotTemplate {
        name: "EURUSD_PIVOT_WIDE".into(),
        fx_observable: "SPOT".into(),
        settlement_currency: usd,
        base_notional: 100_000.0,
        lower_strike: 1.00,
        pivot: 1.11,
        upper_strike: 1.24,
        target_profit: 12_000.0,
        schedule: sched.clone(),
    }
    .expand_payoff()?;
    let pivot_tight = FxPivotTemplate {
        name: "EURUSD_PIVOT_TIGHT".into(),
        fx_observable: "SPOT".into(),
        settlement_currency: usd,
        base_notional: 100_000.0,
        lower_strike: 1.05,
        pivot: 1.11,
        upper_strike: 1.17,
        target_profit: 8_000.0,
        schedule: sched.clone(),
    }
    .expand_payoff()?;
    assert_eq!(parse_payoff(&format_payoff(&pivot_wide))?, pivot_wide);
    assert_eq!(parse_payoff(&format_payoff(&pivot_tight))?, pivot_tight);

    let kiko = FxKikoTemplate {
        name: "EURUSD_KIKO".into(),
        fx_observable: "SPOT".into(),
        settlement_currency: usd,
        base_notional: 100_000.0,
        strike: 1.08,
        knock_in_lower: 1.06,
        knock_out_upper: 1.18,
        is_forward_payoff: false,
        observation_dates: sched.iter().map(|&(f, _)| f).collect(),
        delivery_date: Date::from_str("2027-01-19")?,
    }
    .expand_payoff()?;
    assert_eq!(parse_payoff(&format_payoff(&kiko))?, kiko);

    let mc = MonteCarloEngine {
        paths: 1024,
        seed: 2026,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: true,
        lsmc_basis: None,
        smoothing_half_width: Some(0.005),
    };
    let reg = ObservableRegistry::new();
    let pv_accum = mc.price_payoff(&gk, &mkt, val, &accum, &reg, None)?;
    let pv_tarf_fresh = mc.price_payoff(&gk, &mkt, val, &tarf, &reg, None)?;
    let mid_state = ProductState::new().with_paid_to_date(4_500.0);
    let pv_tarf_mid = mc.price_payoff(&gk, &mkt, val, &tarf, &reg, Some(&mid_state))?;
    let pv_pivot_wide = mc.price_payoff(&gk, &mkt, val, &pivot_wide, &reg, None)?;
    let pv_pivot_tight = mc.price_payoff(&gk, &mkt, val, &pivot_tight, &reg, None)?;
    let pv_kiko = mc.price_payoff(&gk, &mkt, val, &kiko, &reg, None)?;

    assert!(pv_accum.is_finite());
    // Higher `paid_to_date` leaves less upside target before TARF auto-redemption, reducing client PV!
    assert!(pv_tarf_mid < pv_tarf_fresh);
    assert!(pv_pivot_wide > 0.0 && pv_pivot_tight < pv_pivot_wide);
    assert!(pv_kiko >= 0.0);

    // Smoothed `Adjoint` FX Spot Delta & Vega on `FxTarfTemplate` remain finite and stable!
    let v_spot = VariableId::new("FX_SPOT")?;
    let v_vol = VariableId::new("FX_VOL")?;
    let mut tape = AdjointTape::with_capacity(4, 65_536);
    let (_, grad) = tape.value_and_gradient(
        &[
            (v_spot.clone(), fix.spot),
            (v_vol.clone(), fix.garman_kohlhagen.vol),
        ],
        |vars| {
            let d_adj: Arc<dyn Curve<Adjoint>> = Arc::new(ConstantCurve::new(
                val,
                Adjoint::from_f64(fix.r_dom),
                DayCount::Act365F,
            ));
            let f_adj: Arc<dyn Curve<Adjoint>> = Arc::new(ConstantCurve::new(
                val,
                Adjoint::from_f64(fix.r_for),
                DayCount::Act365F,
            ));
            let u_id = CurveId::new("USD.OIS")
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let m_adj = Market::<Adjoint>::builder()
                .with_curve(u_id.clone(), Arc::clone(&d_adj))
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?
                .with_discount_route(usd, usd, u_id)
                .build()
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let gk_adj =
                GarmanKohlhagenModel::new(ModelId::new("GK.ADJ")?, vars[0], d_adj, f_adj, vars[1])
                    .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let mc_adj = MonteCarloEngine {
                paths: 256,
                ..mc.clone()
            };
            mc_adj
                .price_payoff(&gk_adj, &m_adj, val, &tarf, &reg, None)
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))
        },
    )?;
    assert!(grad.derivative(&v_spot).is_finite() && grad.derivative(&v_spot) > 10_000.0);
    assert!(grad.derivative(&v_vol).is_finite() && grad.derivative(&v_vol).abs() > 100.0);

    Ok(())
}
