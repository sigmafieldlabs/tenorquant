//! Phase P6 & P7 verification inside a WebAssembly runtime (`EQ01–07`, `CM01–07`, `HY01–03`,
//! `AN01/AN04/AN06`, `AP05–07`).
#![cfg(target_arch = "wasm32")]

use std::sync::Arc;

use tenorquant::analytics::{HullWhiteWwrSpec, StrategyLinkedNote, compute_hull_white_wwr_cva};
use tenorquant::commodity::{CommoditySpreadOption, SchwartzSmithModel, SchwartzSmithParams};
use tenorquant::core::{Quantity, UnitOfMeasure};
use tenorquant::hybrids::{
    AssetStochasticRatesModel, AssetStochasticRatesParams, CallablePrdc, CompositeOption,
    ConvertibleBond, ConvertibleCallPutEvent, QuantoMarketInputs, QuantoOption,
    ThreeFactorCorrelation, TwoCurrencyRatesFxModel, TwoCurrencyRatesFxParams,
};
use tenorquant::market::{ConstantCurve, OptionType};
use tenorquant::prelude::*;
use tenorquant::pricing::{
    DiscreteDividendJump, DiscreteDividendOptionInput, ModelId, price_discrete_dividend_pde1d,
    price_discrete_dividend_tree,
};
use wasm_bindgen_test::wasm_bindgen_test;

fn run_p6_p7_wasm() -> Result<()> {
    let val = Date::from_ymd(2026, 11, 20)?;
    let map_mkt = |e: tenorquant::market::Error| -> Error { e.into() };

    // 1. P6 Discrete-dividend American option PDE vs Tree agreement inside WASM
    let am_input = DiscreteDividendOptionInput {
        spot: 100.0,
        strike: 100.0,
        risk_free_rate: 0.045,
        dividend_plus_borrow_rate: 0.005,
        volatility: 0.25,
        maturity: 1.0,
        option_type: OptionType::Put,
        is_american: true,
        dividends: vec![
            DiscreteDividendJump {
                time: 0.25,
                cash_amount: 1.20,
                proportional_yield: 0.0,
            },
            DiscreteDividendJump {
                time: 0.75,
                cash_amount: 1.20,
                proportional_yield: 0.0,
            },
        ],
    };
    let pde_am = price_discrete_dividend_pde1d(&am_input, 120, 120).map_err(map_mkt)?;
    let tree_am = price_discrete_dividend_tree(&am_input, 160).map_err(map_mkt)?;
    assert!((pde_am - tree_am).abs() < 0.08 && pde_am > 8.0);

    // 2. P6 Commodity Kirk spread option & Schwartz-Smith 2F model inside WASM
    let spread = CommoditySpreadOption {
        option_type: OptionType::Call,
        strike: 4.0,
        maturity: 0.5,
        correlation: 0.85,
        quantity: Quantity::new(1_000.0, UnitOfMeasure::Barrel)?,
        long: true,
    };
    let kirk_pv = spread
        .price_kirk(76.0, 71.0, 0.28, 0.30, 0.978)
        .map_err(map_mkt)?;
    assert!(kirk_pv > 1_000.0);

    let ss_model = SchwartzSmithModel::new(
        ModelId::new("WASM.WTI.SS")?,
        SchwartzSmithParams {
            chi0: 0.05,
            xi0: 4.25,
            kappa: 1.5,
            sigma_chi: 0.28,
            sigma_xi: 0.14,
            rho: 0.30,
            lambda_chi: 0.02,
            mu_xi_rn: 0.01,
        },
    )
    .map_err(map_mkt)?;
    let ss_opt = ss_model
        .price_futures_option(OptionType::Call, 0.5, 1.0, 75.0, 0.978)
        .map_err(map_mkt)?;
    assert!(ss_opt > 0.5);

    // 3. P6 Strategy-Linked Note (`AN06`) inside WASM
    let sln = StrategyLinkedNote {
        notional: 1_000_000.0,
        redemption_floor_pct: 1.0,
        participation: 1.15,
        strike_ratio: 1.0,
        maturity: 1.0,
        target_volatility: 0.15,
        annual_fee_rate: 0.005,
    };
    let sln_pv = sln.price_analytical(0.956).map_err(map_mkt)?;
    assert!(sln_pv > 980_000.0 && sln_pv < 1_080_000.0);

    // 4. P7 Joint Models, Quanto/Composite, Callable PRDC, Convertible Bond, & WWR CVA inside WASM
    let q_in = QuantoMarketInputs {
        spot_asset: 100.0,
        spot_fx_dom_per_for: 1.08,
        domestic_rate: 0.045,
        foreign_rate: 0.015,
        dividend_yield: 0.02,
        sigma_asset: 0.24,
        sigma_fx: 0.12,
        rho_asset_fx: -0.35,
    };
    let q_opt = QuantoOption {
        option_type: OptionType::Call,
        strike_foreign: 102.0,
        quanto_multiplier: 1.0,
        maturity: 1.0,
        long: true,
    };
    let q_pv = q_opt.price(&q_in).map_err(map_mkt)?;
    assert!((q_pv - 8.550_704_960_209_124).abs() < 1e-11);

    let comp_opt = CompositeOption {
        option_type: OptionType::Call,
        strike_domestic: 110.0,
        notional_units: 1.0,
        maturity: 1.0,
        long: true,
    };
    let comp_pv = comp_opt.price(&q_in).map_err(map_mkt)?;
    assert!((comp_pv - 9.918_087_329_769_513).abs() < 1e-11);

    let dom_c = Arc::new(ConstantCurve::new(val, 0.01, DayCount::Act365F));
    let for_c = Arc::new(ConstantCurve::new(val, 0.045, DayCount::Act365F));
    let hyb_fx = TwoCurrencyRatesFxModel::new(
        ModelId::new("WASM.USDJPY.2CHW")?,
        150.0,
        dom_c.clone(),
        for_c,
        TwoCurrencyRatesFxParams {
            a_dom: 0.03,
            sigma_dom: 0.007,
            a_for: 0.05,
            sigma_for: 0.010,
            sigma_fx: 0.11,
            correlation: ThreeFactorCorrelation::new(0.25, -0.30, -0.20).map_err(map_mkt)?,
        },
    )
    .map_err(map_mkt)?;
    let prdc = CallablePrdc {
        notional: 10_000_000.0,
        initial_fx: 150.0,
        foreign_gearing: 0.08,
        domestic_deduction: 0.04,
        coupon_cap: Some(0.10),
        coupon_times: vec![1.0, 2.0, 3.0],
        accruals: vec![1.0, 1.0, 1.0],
        callable_from_index: Some(1),
        tarn_cap: None,
    };
    let (nc_pv, call_pv) = prdc.price_lsmc(&hyb_fx, 4, 256, 256, 42).map_err(map_mkt)?;
    assert!(nc_pv > call_pv && call_pv > 0.0);

    let asr = AssetStochasticRatesModel::new(
        ModelId::new("WASM.ASR")?,
        100.0,
        dom_c,
        AssetStochasticRatesParams {
            dividend_or_convenience_yield: 0.01,
            sigma_asset: 0.20,
            a_rate: 0.03,
            sigma_rate: 0.0,
            rho_asset_rate: 0.25,
        },
    )
    .map_err(map_mkt)?;
    assert!(
        asr.price_european_option(OptionType::Call, 1.0, 100.0)
            .map_err(map_mkt)?
            > 7.5
    );

    let cb = ConvertibleBond {
        face_amount: 100.0,
        conversion_ratio: 1.0,
        maturity: 3.0,
        coupon_schedule: vec![(1.0, 3.0), (2.0, 3.0), (3.0, 3.0)],
        call_put_events: vec![ConvertibleCallPutEvent {
            time: 2.0,
            clean_call_price: Some(112.0),
            soft_call_trigger: None,
            clean_put_price: Some(96.0),
        }],
        american_conversion: false,
    };
    let cb_pv = cb
        .price_lattice(100.0, 0.04, 0.01, 0.25, 0.015, 200)
        .map_err(map_mkt)?;
    assert!((cb_pv - 102.087).abs() < 0.15);

    let wwr = compute_hull_white_wwr_cva(&HullWhiteWwrSpec {
        times: vec![1.0, 2.0],
        exposures: vec![vec![1.5, 2.2], vec![0.3, 0.4]],
        discount_factors: vec![0.96, 0.92],
        market_survival_probabilities: vec![0.98, 0.96],
        lgd: 0.60,
        wwr_slope_b: 0.35,
    })
    .map_err(map_mkt)?;
    assert!(wwr.cva > 0.0 && (wwr.model_survival_probabilities[1] - 0.96).abs() < 1e-8);

    Ok(())
}

#[wasm_bindgen_test]
fn p6_and_p7_computational_crates_execute_in_wasm() {
    let outcome = run_p6_p7_wasm();
    assert!(outcome.is_ok(), "P6/P7 WASM test failed: {outcome:?}");
}
