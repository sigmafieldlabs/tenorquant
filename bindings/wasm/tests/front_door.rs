//! Practitioner front-door (`Quotes`, `Market`, `Trade`, `Book`, `Report`) in WebAssembly.
#![cfg(target_arch = "wasm32")]

use tenorquant::prelude::*;
use tenorquant::{MAX_TEXT_WIDTH, datasets};
use wasm_bindgen_test::wasm_bindgen_test;

fn run_front_door_wasm() -> Result<()> {
    let quotes_t0 = datasets::g10_cross_currency_quotes()?;
    let quotes_t1 = datasets::g10_cross_currency_next_quotes()?;
    let market_t0 = datasets::calibrate_g10_market(&quotes_t0)?;
    let market_t1 = datasets::calibrate_g10_market(&quotes_t1)?;

    // Provisional convention gating inside WASM.
    let prov = Quotes::from_pairs(
        Date::from_ymd(2026, 11, 20)?,
        [("NOK.NOWA.OIS:1Y", 0.041), ("NOK.NOWA.OIS:2Y", 0.040)],
    )?;
    assert!(
        Market::calibrate(&prov)
            .rate_curve("NOK.NOWA.OIS", ["1Y", "2Y"])
            .build()
            .is_err()
    );

    let book = datasets::sample_book()?;
    let usd = Currency::new("USD")?;
    let val = book.valuation(&market_t0, usd)?;
    assert!(val.total.amount().is_finite());

    let risk = book.risk(&market_t0, usd, RiskOptions::new().with_gamma(true))?;
    assert!(risk.gamma.is_some());

    let explain = book.explain(&market_t0, &market_t1, usd, true)?;
    assert!(explain.unexplained().abs() < explain.first_order.unexplained.abs());

    let report = risk.report();
    assert!(
        report
            .to_text()
            .lines()
            .all(|line| line.chars().count() <= MAX_TEXT_WIDTH)
    );
    assert!(report.to_html().contains("<svg"));
    Ok(())
}

#[wasm_bindgen_test]
fn front_door_workflows_run_in_wasm() {
    let result = run_front_door_wasm();
    assert!(result.is_ok(), "front_door wasm failed: {:?}", result.err());
}
