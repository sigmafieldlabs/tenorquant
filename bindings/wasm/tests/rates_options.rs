//! Rates options (`RT06` — SABR cubes, swaptions, caplet stripping, CMS, and front-door `Book`) in WASM.
#![cfg(target_arch = "wasm32")]

use tenorquant::market::{
    NormalSabrSlice, SabrParameters, calibrate_normal_sabr, sabr_normal_volatility,
};
use tenorquant::prelude::*;
use wasm_bindgen_test::wasm_bindgen_test;

fn run_rates_options_wasm() -> Result<()> {
    // 1. Normal SABR calibration in WASM.
    let target = SabrParameters {
        alpha: 0.030,
        beta: 0.5,
        rho: -0.25,
        nu: 0.40,
    };
    let strikes = [0.025, 0.032, 0.038, 0.045, 0.052];
    let vols: Vec<f64> = strikes
        .iter()
        .map(|k| sabr_normal_volatility(target.clone(), 0.038, *k, 0.02, 2.0))
        .collect::<tenorquant::core::Result<_>>()?;
    let fit = calibrate_normal_sabr(
        NormalSabrSlice {
            beta: 0.5,
            shift: 0.02,
            forward: 0.038,
            strikes: &strikes,
            time: 2.0,
            volatilities: &vols,
        },
        SabrParameters {
            alpha: 0.024,
            beta: 0.5,
            rho: 0.0,
            nu: 0.25,
        },
    )?;
    assert!(fit.objective < 1e-18);

    // 2. End-to-end Market::calibrate with swaption ATM cube + caplet surface + CMS & swaption risk in WASM.
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0400),
            ("USD.SOFR.OIS:3Y", 0.0392),
            ("USD.SOFR.OIS:5Y", 0.0385),
            ("USD.SOFR.OIS:10Y", 0.0378),
            ("USD.SOFR.OIS:15Y", 0.0375),
            ("SWAPTION:USD.SOFR.OIS:1Yx5Y", 0.0085),
            ("SWAPTION:USD.SOFR.OIS:1Yx10Y", 0.0082),
            ("SWAPTION:USD.SOFR.OIS:2Yx5Y", 0.0088),
            ("SWAPTION:USD.SOFR.OIS:2Yx10Y", 0.0086),
            ("CAP:USD.SOFR.OIS:1Y:0.04", 0.0075),
            ("CAP:USD.SOFR.OIS:2Y:0.04", 0.0080),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "3Y", "5Y", "10Y", "15Y"])
        .swaption_atm_cube(
            "USD.SOFR.OIS",
            ["1Y", "2Y"],
            ["5Y", "10Y"],
            VolatilityModel::Normal,
        )
        .caplet_surface("USD.SOFR.OIS", ["1Y", "2Y"], 0.04, VolatilityModel::Normal)
        .build()?;

    let swaption = Trade::swaption("WASM-SWPT", "USD.SOFR.OIS", "1Y", "5Y")
        .notional(2_000_000.0)
        .strike(0.0390)
        .settlement(SwaptionSettlement::ParYieldCurve {
            settlement_lag_days: 2,
        })
        .build()?;
    let cap = Trade::cap("WASM-CAP", "USD.SOFR.OIS", "2Y", 0.04)
        .notional(2_000_000.0)
        .build()?;
    let cms = Trade::cms_swap("WASM-CMS", "USD.SOFR.OIS", "2Y", "10Y")
        .notional(2_000_000.0)
        .build()?;

    let book = Book::builder().trades([swaption, cap, cms]).build()?;
    let usd = Currency::new("USD")?;
    let risk = book.risk(&market, usd, RiskOptions::new().with_gamma(true))?;
    assert!(risk.total_pv.amount().is_finite());
    assert!(risk.gamma.is_some());
    Ok(())
}

#[wasm_bindgen_test]
fn rates_options_run_in_wasm() {
    let res = run_rates_options_wasm();
    assert!(res.is_ok(), "rates_options wasm failed: {:?}", res.err());
}
