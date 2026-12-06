//! Phase P4 verification inside a WebAssembly runtime (`D1/CO03`, `MK04`, `PR01–03`, `AN01–02`,
//! `RT05/07/08`, `FX04/05`, and `AP02/03`).
#![cfg(target_arch = "wasm32")]

use std::sync::Arc;

use tenorquant::core::{AdjointTape, SobolGenerator, VariableId, integrate_standard_normal};
use tenorquant::fx::{FxBarrierOption, GarmanKohlhagenModel, HestonModel, HestonParams};
use tenorquant::market::{
    ArbitrageFreeSabr, ArbitrageFreeSabrConfig, ConstantCurve, Curve, OptionType, SabrParameters,
    VolatilityModel,
};
use tenorquant::prelude::*;
use tenorquant::pricing::{
    BarrierDirection, BarrierKnock, BarrierMonitoring, BarrierSpec, EngineSpec, ModelId,
    PricingSetup, VanillaOptionSpec, price_vanilla_with_engine,
};
use tenorquant::rates::{BermudanSwaption, HullWhite1F, ModelSwaptionSpec};
use tenorquant::{
    ModelTemplate, ModelTemplateSpec, StructuredTemplate, StructuredTemplateSpec,
    price_structured_template_json, validate_payoff_dsl_to_json,
};
use wasm_bindgen_test::wasm_bindgen_test;

fn run_p4_wasm() -> Result<()> {
    // 1. D1/CO03 AdjointTape + Sobol + Gauss-Hermite in WASM
    let x_id = VariableId::new("X")?;
    let y_id = VariableId::new("Y")?;
    let mut tape = AdjointTape::with_capacity(2, 64);
    let (val, grad) = tape
        .value_and_gradient(&[(x_id.clone(), 2.0), (y_id.clone(), 3.0)], |v| {
            Ok((v[0] * v[1]).exp() + v[0].sin())
        })?;
    assert!((val - ((6.0_f64).exp() + 2.0_f64.sin())).abs() < 1e-12);
    assert!((grad.derivative(&x_id) - (3.0 * (6.0_f64).exp() + 2.0_f64.cos())).abs() < 1e-11);
    assert!((grad.derivative(&y_id) - (2.0 * (6.0_f64).exp())).abs() < 1e-11);

    let mut sobol = SobolGenerator::with_scramble(2, Some(123))?;
    let mut pt = [0.0_f64; 2];
    sobol.next_point(&mut pt)?;
    assert!(pt[0] > 0.0 && pt[0] < 1.0 && pt[1] > 0.0 && pt[1] < 1.0);

    let gh_mgf: f64 = integrate_standard_normal(16, |z| Ok((0.25 * z).exp()))?;
    assert!((gh_mgf - (0.5 * 0.0625_f64).exp()).abs() < 1e-14);

    // 2. MK04 Arbitrage-Free SABR PDE in WASM
    let af_sabr = ArbitrageFreeSabr::new(
        SabrParameters {
            alpha: 0.04,
            beta: 0.5,
            rho: -0.25,
            nu: 0.55,
        },
        1.0,
        VolatilityModel::Black76,
        ArbitrageFreeSabrConfig::default(),
    )?;
    let sol = af_sabr.solve_density(0.04)?;
    assert!(sol.densities.iter().all(|&q| q >= -1e-12));
    assert!((sol.total_mass() - 1.0).abs() < 1e-10);

    // 3. RT07/RT08 Hull-White Bermudan Swaption Tree vs PDE1D in WASM
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let disc: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(as_of, 0.04, DayCount::Act365F));
    let hw = HullWhite1F::new(ModelId::new("HW.WASM")?, disc.clone(), 0.03, 0.009, 5.0)?;
    let berm = BermudanSwaption::new(
        ModelSwaptionSpec {
            is_payer: true,
            notional: 1_000_000.0,
            fixed_rate: 0.04,
            start_time: 1.0,
            payment_times: vec![2.0, 3.0, 4.0],
            accruals: vec![1.0, 1.0, 1.0],
        },
        vec![1.0, 2.0, 3.0],
    )?;
    let pv_tree = berm.price_with_engine(&hw, &EngineSpec::TrinomialTree { steps: 80 })?;
    let pv_pde = berm.price_with_engine(
        &hw,
        &EngineSpec::Pde1D {
            space_steps: 120,
            time_steps: 80,
            std_devs: 5.5,
            rannacher_steps: 2,
        },
    )?;
    assert!(pv_tree > 10_000.0 && (pv_tree - pv_pde).abs() / pv_tree < 0.015);

    // 4. FX04/FX05 Heston COS & Garman-Kohlhagen Reiner-Rubinstein Barrier in WASM
    let for_disc: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(as_of, 0.025, DayCount::Act365F));
    let heston = HestonModel::new(
        ModelId::new("HESTON.WASM")?,
        1.10,
        disc.clone(),
        for_disc.clone(),
        HestonParams {
            v0: 0.0121,
            kappa: 1.8,
            theta: 0.0144,
            xi: 0.25,
            rho: -0.35,
        },
    )?;
    let h_call = price_vanilla_with_engine(
        &heston,
        &VanillaOptionSpec::european(OptionType::Call, 1.10, 1.0),
        &EngineSpec::ClosedForm,
    )?;
    assert!(h_call > 0.04 && h_call < 0.08);

    let gk = GarmanKohlhagenModel::new(ModelId::new("GK.WASM")?, 1.10, disc, for_disc, 0.11)?;
    let bar = FxBarrierOption {
        option_type: OptionType::Call,
        strike: 1.10,
        notional: 1.0,
        maturity: 1.0,
        barrier: BarrierSpec::single(
            BarrierDirection::Down,
            BarrierKnock::Out,
            1.02,
            0.0,
            BarrierMonitoring::Continuous,
        ),
    };
    assert!(bar.price_reiner_rubinstein(&gk)? > 0.04);

    // 5. AP02/AP03 StructuredTemplate + Payoff DSL in WASM
    let dsl = r#"payoff "WASM_NOTE" currency USD collateral USD {
  event 2027-05-20 {
    let s = observe("SPOT", 2027-05-20);
    if s > 1.05 {
      pay 10000.0 USD on 2027-05-24;
    }
  }
}"#;
    let dsl_json = validate_payoff_dsl_to_json(dsl)?;
    assert!(dsl_json.contains("WASM_NOTE"));

    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0435),
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("EUR.ESTR.OIS:6M", 0.0240),
            ("EUR.ESTR.OIS:1Y", 0.0230),
            ("FX.SPOT:EURUSD", 1.0850),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y"])
        .rate_curve("EUR.ESTR.OIS", ["6M", "1Y"])
        .fx_spot("EURUSD")
        .build()?;

    let gk_id = ModelId::new("GK.TPL")?;
    let models = [ModelTemplate::new(
        gk_id.clone(),
        ModelTemplateSpec::GarmanKohlhagen {
            pair: "EURUSD".into(),
            volatility: 0.09,
        },
    )];
    let setup = PricingSetup::new("wasm-setup").with_category(
        "fx_dsl",
        gk_id,
        EngineSpec::MonteCarlo {
            paths: 256,
            seed: 99,
            quasi_random: true,
            antithetic: true,
            brownian_bridge: true,
            lsmc_basis: None,
            smoothing_half_width: Some(0.005),
        },
    );
    let tpl = StructuredTemplate::new(
        "WASM_FX_DSL",
        "fx_dsl",
        setup,
        StructuredTemplateSpec::PayoffDsl {
            script: dsl.to_owned(),
        },
    );
    let models_json = format!("[{}]", models[0].to_json()?);
    let pv = price_structured_template_json(&tpl.to_json()?, &models_json, &market)?;
    assert!(pv > 1_000.0 && pv < 10_000.0);

    Ok(())
}

#[wasm_bindgen_test]
fn p4_models_engines_and_structured_templates_work_in_wasm() {
    assert!(run_p4_wasm().is_ok());
}
