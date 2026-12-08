//! Integration tests for `Phase D0` 42-product `TradeEnvelope` coverage, commodity/CPI calibration
//! stages, and the 7 workstation JSON façade endpoints.

use serde_json::{Value, json};
use tenorquant_api::{
    Book, Market, MarketSpec, Quotes, Trade, analyze_book_risk_json,
    analyze_book_xva_and_capital_json, evaluate_pre_trade_json, explain_book_json,
    inspect_market_json, price_trade_detailed_json, reference_catalogue_json,
};
use tenorquant_core::Date;

fn build_multi_asset_test_quotes(as_of: Date, bump_bp: f64) -> Quotes {
    let b = bump_bp * 1e-4;
    let pairs: Vec<(&str, f64)> = vec![
        // USD & EUR OIS
        ("USD.SOFR.OIS:3M", 0.0365 + b),
        ("USD.SOFR.OIS:6M", 0.0370 + b),
        ("USD.SOFR.OIS:1Y", 0.0378 + b),
        ("USD.SOFR.OIS:2Y", 0.0385 + b),
        ("USD.SOFR.OIS:5Y", 0.0398 + b),
        ("USD.SOFR.OIS:10Y", 0.0415 + b),
        ("EUR.ESTR.OIS:1Y", 0.0240 + b),
        ("EUR.ESTR.OIS:2Y", 0.0248 + b),
        ("EUR.ESTR.OIS:5Y", 0.0262 + b),
        // FX + XCS
        ("FX.SPOT:EURUSD", 1.0750 + bump_bp * 0.0005),
        ("EURUSD.XCS:1Y", -0.0014),
        ("EURUSD.XCS:2Y", -0.0016),
        ("EURUSD.XCS:5Y", -0.0019),
        // Credit
        ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0075 + b * 0.5),
        ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0095 + b * 0.5),
        ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0115 + b * 0.5),
        // Rates Vol (Swaption + Cap)
        ("SWAPTION:USD.SOFR.OIS:1Yx5Y", 0.0092),
        ("SWAPTION:USD.SOFR.OIS:2Yx5Y", 0.0090),
        ("SWAPTION:USD.SOFR.OIS:1Yx10Y", 0.0088),
        ("SWAPTION:USD.SOFR.OIS:2Yx10Y", 0.0086),
        ("CAP:USD.SOFR.OIS:1Y:0.04", 0.0095),
        ("CAP:USD.SOFR.OIS:2Y:0.04", 0.0093),
        // FX Vol
        ("FXOPT:EURUSD:3M:ATM", 0.082),
        ("FXOPT:EURUSD:3M:25RR", -0.008),
        ("FXOPT:EURUSD:3M:25BF", 0.0028),
        ("FXOPT:EURUSD:1Y:ATM", 0.086),
        ("FXOPT:EURUSD:1Y:25RR", -0.010),
        ("FXOPT:EURUSD:1Y:25BF", 0.0032),
        // Equities
        ("EQ.SPOT:SPX", 5850.0 + bump_bp * 4.0),
        ("EQ.SPOT:AAPL", 228.50 + bump_bp * 0.2),
        ("EQ.FWD:SPX:6M", 5940.0 + bump_bp * 4.0),
        ("EQOPT:CBOE.SPX.OPT:M27:5600", 0.185),
        ("EQOPT:CBOE.SPX.OPT:M27:5850", 0.165),
        ("EQOPT:CBOE.SPX.OPT:M27:6100", 0.152),
        // Commodities (`WTI` & `BRENT`)
        ("CM.FWD:WTI:H27", 71.80 + bump_bp * 0.10),
        ("CM.FWD:WTI:M27", 70.90 + bump_bp * 0.10),
        ("CM.FWD:WTI:Z27", 69.50 + bump_bp * 0.10),
        ("CM.FWD:BRENT:H27", 75.90 + bump_bp * 0.10),
        ("CM.FWD:BRENT:M27", 75.10 + bump_bp * 0.10),
        ("CM.FWD:BRENT:Z27", 73.80 + bump_bp * 0.10),
        // Inflation (`US.CPI.U`)
        ("ZCINF:US.CPI.U:1Y", 0.0235),
        ("ZCINF:US.CPI.U:2Y", 0.0240),
        ("ZCINF:US.CPI.U:5Y", 0.0245),
        // Historical fixings for seasoned/RFR/CPI/CMA
        ("FIXING:USD.SOFR:2026-11-20", 0.0365),
        ("FIXING:USD.SOFR:2026-11-23", 0.0368),
        ("FIXING:US.CPI.U:2026-08-01", 315.0),
        ("FIXING:US.CPI.U:2026-09-01", 315.6),
    ];
    Quotes::from_pairs(as_of, pairs).unwrap_or_else(|e| unreachable!("valid test quotes: {e}"))
}

fn multi_asset_spec_json() -> String {
    json!({
        "schema_version": 1,
        "allow_provisional": true,
        "stages": [
            { "type": "rate_curve", "convention": "USD.SOFR.OIS", "tenors": ["3M", "6M", "1Y", "2Y", "5Y", "10Y"] },
            { "type": "rate_curve", "convention": "EUR.ESTR.OIS", "tenors": ["1Y", "2Y", "5Y"] },
            { "type": "fx_spot", "pair": "EURUSD" },
            { "type": "xcs_curve", "base_ois_convention": "EUR.ESTR.OIS", "quote_ois_convention": "USD.SOFR.OIS", "tenors": ["1Y", "2Y", "5Y"] },
            { "type": "cds_curve", "credit_id": "ACME.SNRFOR.USD.XR14", "terms": ["1Y", "3Y", "5Y"], "running_coupon": 0.01, "recovery_rate": 0.40 },
            { "type": "swaption_atm_cube", "convention": "USD.SOFR.OIS", "expiries": ["1Y", "2Y"], "swap_tenors": ["5Y", "10Y"], "model": { "type": "normal" } },
            { "type": "caplet_surface", "convention": "USD.SOFR.OIS", "tenors": ["1Y", "2Y"], "strike": 0.04, "model": { "type": "normal" } },
            { "type": "fx_vol_surface", "pair": "EURUSD", "expiries": ["3M", "1Y"] },
            { "type": "equity_spot", "index": "SPX" },
            { "type": "equity_spot", "index": "AAPL" },
            { "type": "equity_dividend_curve", "index": "SPX", "tenors": ["6M"] },
            {
                "type": "equity_ssvi_surface",
                "contract_id": "CBOE.SPX.OPT",
                "expiries": ["M27"],
                "strikes": [5600.0, 5850.0, 6100.0]
            },
            { "type": "commodity_forward_curve", "index": "WTI", "contract_months": ["H27", "M27", "Z27"] },
            { "type": "commodity_forward_curve", "index": "BRENT", "contract_months": ["H27", "M27", "Z27"] },
            { "type": "cpi_curve", "index": "US.CPI.U", "currency": "USD", "base_cpi": 315.0, "observation_lag_months": 3, "tenors": ["1Y", "2Y", "5Y"] }
        ]
    })
    .to_string()
}

#[test]
fn specialized_envelopes_roundtrip_and_price_across_all_six_asset_classes() {
    let as_of = Date::from_ymd(2026, 11, 20).unwrap_or_else(|e| unreachable!("{e}"));
    let q0 = build_multi_asset_test_quotes(as_of, 0.0);
    let spec = MarketSpec::from_json(&multi_asset_spec_json())
        .unwrap_or_else(|e| unreachable!("valid MarketSpec: {e}"));
    let market = Market::calibrate_spec(&q0, &spec)
        .unwrap_or_else(|e| unreachable!("market calibrates: {e}"));

    let payloads = vec![
        (
            "DEP-1",
            json!({ "type": "deposit", "convention": "USD.SOFR.OIS", "tenor": "3M", "notional": 5_000_000.0, "rate": 0.036 }),
        ),
        (
            "BILL-1",
            json!({ "type": "bill", "currency": "USD", "settlement_date": "2026-11-20", "maturity_date": "2027-05-20", "notional": 1_000_000.0, "day_count": "act_360" }),
        ),
        (
            "FRN-1",
            json!({ "type": "frn", "convention": "USD.SOFR.OIS", "issue_date": "2026-11-20", "maturity_date": "2028-11-20", "quoted_margin": 0.0045, "notional": 5_000_000.0, "frequency": "quarterly" }),
        ),
        (
            "IBOR-1",
            json!({ "type": "ibor_swap", "convention": "EUR.EURIBOR.6M.IRS", "tenor": "3Y", "notional": 5_000_000.0, "fixed_or_spread": 0.025, "pay_first": true }),
        ),
        (
            "STIR-1",
            json!({ "type": "stir_future", "convention": "USD.SOFR.OIS", "start_tenor": "3M", "length_tenor": "3M", "quoted_price": 96.20, "contracts": 10.0, "contract_notional": 1_000_000.0, "convexity_adjustment": 0.015, "long": true }),
        ),
        (
            "BFUT-1",
            json!({ "type": "bond_future", "currency": "USD", "delivery_date": "2027-03-22", "futures_price": 108.50, "contracts": 10.0, "contract_notional": 100_000.0, "bond_issue_date": "2024-02-15", "bond_maturity_date": "2034-02-15", "bond_coupon_rate": 0.04, "conversion_factor": 0.9125, "long": true }),
        ),
        (
            "ASW-1",
            json!({ "type": "bond_asset_swap", "currency": "USD", "issue_date": "2026-11-20", "maturity_date": "2031-11-20", "coupon_rate": 0.042, "notional": 5_000_000.0, "bond_clean_price": 99.5, "spread": 0.0035, "float_convention": "USD.SOFR.OIS", "market_value_mode": false }),
        ),
        (
            "ZCINF-1",
            json!({ "type": "zc_inflation_swap", "cpi_index": "US.CPI.U", "currency": "USD", "tenor": "5Y", "notional": 5_000_000.0, "fixed_rate": 0.024, "base_cpi": 315.0, "observation_lag_months": 3, "pay_fixed": true }),
        ),
        (
            "YOYINF-1",
            json!({ "type": "yoy_inflation_swap", "cpi_index": "US.CPI.U", "currency": "USD", "tenor": "3Y", "notional": 5_000_000.0, "fixed_rate": 0.024, "observation_lag_months": 3, "pay_fixed": true }),
        ),
        (
            "ILB-1",
            json!({ "type": "inflation_linked_bond", "cpi_index": "US.CPI.U", "currency": "USD", "issue_date": "2026-11-20", "maturity_date": "2031-11-20", "real_coupon_rate": 0.0175, "notional": 5_000_000.0, "base_cpi": 315.0, "observation_lag_months": 3, "deflation_floor": true }),
        ),
        (
            "INFCAP-1",
            json!({ "type": "inflation_cap_floor", "cpi_index": "US.CPI.U", "currency": "USD", "tenor": "2Y", "notional": 5_000_000.0, "strike": 0.03, "is_cap": true, "is_yoy": false, "cpi_volatility": 0.012, "base_cpi": 315.0, "observation_lag_months": 3, "long": true }),
        ),
        (
            "CAP-1",
            json!({ "type": "cap_floor", "convention": "USD.SOFR.OIS", "tenor": "2Y", "notional": 5_000_000.0, "cap_strike": 0.04, "long": true }),
        ),
        (
            "CMS-1",
            json!({ "type": "cms_swap", "convention": "USD.SOFR.OIS", "swap_tenor": "2Y", "cms_swap_tenor": "5Y", "notional": 5_000_000.0, "pay_cms": false }),
        ),
        (
            "FXDIG-1",
            json!({ "type": "fx_digital", "pair": "EURUSD", "expiry_or_tenor": "3M", "strike": 1.08, "payout": 250_000.0, "call": true, "cash_or_nothing": true }),
        ),
        (
            "NDF-1",
            json!({ "type": "fx_ndf", "pair": "EURUSD", "settlement_or_tenor": "3M", "base_notional": 2_000_000.0, "fixed_forward": 1.078, "long_base": true }),
        ),
        (
            "MTMXCS-1",
            json!({ "type": "mtm_cross_currency_swap", "base_ois_convention": "EUR.ESTR.OIS", "quote_ois_convention": "USD.SOFR.OIS", "tenor": "2Y", "base_notional": 5_000_000.0, "base_spread": -0.0015, "pay_base": true, "clearing_profile": "INTERDEALER.RFR.XCS.2D" }),
        ),
        (
            "RBOND-1",
            json!({ "type": "risky_bond", "credit_id": "ACME.SNRFOR.USD.XR14", "issue_date": "2026-11-20", "maturity_date": "2031-11-20", "coupon_rate": 0.052, "notional": 2_000_000.0, "recovery_rate": 0.40 }),
        ),
        (
            "CDSOPT-1",
            json!({ "type": "cds_option", "credit_id": "ACME.SNRFOR.USD.XR14", "expiry_or_tenor": "6M", "cds_maturity_or_tenor": "5Y", "notional": 5_000_000.0, "strike_spread": 0.012, "running_coupon": 0.01, "recovery_rate": 0.40, "spread_volatility": 0.35, "payer": true, "front_end_protection": false, "long": true }),
        ),
        (
            "TRS-1",
            json!({ "type": "equity_trs", "underlying": "SPX", "funding_convention": "USD.SOFR.OIS", "tenor": "1Y", "shares": 500.0, "initial_price": 5850.0, "funding_spread": 0.0045, "dividend_pass_through": 1.0, "receive_equity": true }),
        ),
        (
            "DIVSWP-1",
            json!({ "type": "dividend_swap", "underlying": "SPX", "start_date": "2026-11-20", "maturity_date": "2027-05-20", "multiplier": 1000.0, "dividend_strike": 45.0, "long_dividends": true }),
        ),
        (
            "AMER-1",
            json!({ "type": "american_stock_option", "underlying": "AAPL", "expiry_or_tenor": "6M", "strike": 230.0, "call": false, "contracts": 50.0, "multiplier": 100.0, "flat_volatility": 0.28, "use_tree": true, "long": true }),
        ),
        (
            "VAR-1",
            json!({ "type": "variance_swap", "underlying": "SPX", "surface_contract_id": "CBOE.SPX.OPT", "expiry_or_month": "M27", "strike_vol": 0.175, "vega_notional": 50_000.0, "total_days": 252, "long_variance": true }),
        ),
        (
            "DISP-1",
            json!({ "type": "dispersion_swap", "index_underlying": "SPX", "index_surface_id": "CBOE.SPX.OPT", "expiry_or_month": "M27", "index_strike_vol": 0.17, "constituents": [["AAPL", 0.5, 0.28, 0.26], ["MSFT", 0.5, 0.25, 0.24]], "vega_notional": 50_000.0, "long_dispersion": true }),
        ),
        (
            "CMFWD-1",
            json!({ "type": "commodity_forward", "index": "WTI", "contract_month": "M27", "quantity": 10_000.0, "strike": 70.0, "long": true }),
        ),
        (
            "APS-1",
            json!({ "type": "average_price_swap", "index": "WTI", "start_date": "2027-05-01", "end_date": "2027-05-31", "payment_date": "2027-06-04", "quantity": 10_000.0, "fixed_price": 70.5, "pay_fixed": true }),
        ),
        (
            "APO-1",
            json!({ "type": "average_price_option", "index": "WTI", "start_date": "2027-05-01", "end_date": "2027-05-31", "payment_date": "2027-06-04", "quantity": 10_000.0, "strike": 71.0, "call": true, "volatility": 0.32, "long": true }),
        ),
        (
            "SPRD-1",
            json!({ "type": "commodity_spread_option", "leg1_index": "BRENT", "leg1_month": "M27", "leg1_vol": 0.30, "leg2_index": "WTI", "leg2_month": "M27", "leg2_vol": 0.32, "expiry_date": "2027-04-26", "quantity": 10_000.0, "strike": 4.0, "correlation": 0.88, "call": true, "use_exact_quadrature": false, "long": true }),
        ),
        (
            "SWING-1",
            json!({ "type": "commodity_swing", "index": "WTI", "contract_month": "M27", "maturity_date": "2027-05-25", "strike": 70.5, "volatility": 0.30, "min_daily_quantity": 0.0, "max_daily_quantity": 1_000.0, "min_cumulative_quantity": 0.0, "max_cumulative_quantity": 3_000.0, "exercise_dates_count": 3, "long": true }),
        ),
        (
            "QCDS-1",
            json!({ "type": "quanto_cds", "credit_id": "ACME.SNRFOR.USD.XR14", "settlement_currency": "EUR", "maturity_or_tenor": "5Y", "notional_settle_ccy": 5_000_000.0, "running_coupon": 0.01, "recovery_rate": 0.40, "fx_jump_on_default": -0.15, "protection_buyer": true }),
        ),
        (
            "WOF-1",
            json!({ "type": "cross_asset_worst_of", "currency": "USD", "notional": 1_000_000.0, "maturity_date": "2027-11-20", "redemption_floor_pct": 1.0, "upside_participation": 1.0, "strike_ratio": 1.0, "legs": [["SPX", 5850.0, 0.17, 0.0, 0.0], ["FX:EURUSD", 1.075, 0.085, 0.0, 0.0]], "correlation": 0.35 }),
        ),
    ];

    let mut trades = Vec::with_capacity(payloads.len());
    for (id, payload) in payloads {
        let env_json = json!({
            "schema_version": 1,
            "trade_id": id,
            "quantity": 1.0,
            "metadata": { "desk": "MultiAsset", "counterparty": "CPTY_A", "csa": "CSA_USD" },
            "payload": payload,
        })
        .to_string();
        let t1 = Trade::from_json(&env_json)
            .unwrap_or_else(|e| unreachable!("parse failed for {id}: {e}"));
        let re_exported = t1
            .to_json()
            .unwrap_or_else(|e| unreachable!("export failed for {id}: {e}"));
        let t2 = Trade::from_json(&re_exported)
            .unwrap_or_else(|e| unreachable!("roundtrip failed for {id}: {e}"));
        let val = t2
            .valuation(&market)
            .unwrap_or_else(|e| unreachable!("valuation failed for {id}: {e}"));
        assert!(val.pv.amount().is_finite(), "non-finite PV for {id}");
        trades.push(t2);
    }

    // Verify all 7 workstation JSON endpoints run cleanly over the heterogeneous book!
    let cat: Value = serde_json::from_str(
        &reference_catalogue_json().unwrap_or_else(|e| unreachable!("catalogue: {e}")),
    )
    .unwrap_or(Value::Null);
    assert!(cat["observables"].as_array().is_some_and(|a| a.len() > 20));

    let insp: Value = serde_json::from_str(
        &inspect_market_json(&market).unwrap_or_else(|e| unreachable!("inspect: {e}")),
    )
    .unwrap_or(Value::Null);
    assert!(insp["rate_curves"].as_array().is_some_and(|a| a.len() >= 2));
    assert!(
        insp["commodity_curves"]
            .as_array()
            .is_some_and(|a| a.len() == 2)
    );
    assert!(insp["cpi_curves"].as_array().is_some_and(|a| a.len() == 1));

    let first_trade_json = trades[11].to_json().unwrap_or_else(|e| unreachable!("{e}"));
    let detailed: Value = serde_json::from_str(
        &price_trade_detailed_json(&market, &first_trade_json, "{}")
            .unwrap_or_else(|e| unreachable!("detailed price: {e}")),
    )
    .unwrap_or(Value::Null);
    assert!(detailed["pv"].as_f64().is_some_and(f64::is_finite));
    assert!(detailed["scenario_ladder"].is_object());

    // Build a USD/EUR book subset for book-level analytics
    let sub_book = Book::from_trades(vec![
        trades[0].clone(),
        trades[11].clone(),
        trades[13].clone(),
        trades[16].clone(),
        trades[23].clone(),
    ])
    .unwrap_or_else(|e| unreachable!("sub_book: {e}"));
    let book_json = sub_book.to_json().unwrap_or_else(|e| unreachable!("{e}"));
    let spec_str = multi_asset_spec_json();

    let pre: Value = serde_json::from_str(
        &evaluate_pre_trade_json(&q0, &spec_str, &book_json, &first_trade_json, "{}")
            .unwrap_or_else(|e| unreachable!("pre-trade: {e}")),
    )
    .unwrap_or(Value::Null);
    assert!(pre["hedge_ticket"]["orders"].is_array());

    let q1 = build_multi_asset_test_quotes(
        Date::from_ymd(2026, 11, 23).unwrap_or_else(|e| unreachable!("{e}")),
        5.0,
    );
    let exp: Value = serde_json::from_str(
        &explain_book_json(&q0, &q1, &spec_str, &book_json, "{}")
            .unwrap_or_else(|e| unreachable!("explain: {e}")),
    )
    .unwrap_or(Value::Null);
    assert!(exp["total_pnl"].as_f64().is_some_and(f64::is_finite));
    assert!(exp["waterfall"].as_array().is_some_and(|a| a.len() >= 4));

    let rsk: Value = serde_json::from_str(
        &analyze_book_risk_json(&q0, &spec_str, &book_json, "{}")
            .unwrap_or_else(|e| unreachable!("risk: {e}")),
    )
    .unwrap_or(Value::Null);
    assert!(
        rsk["var"]["historical_99"]["var"]
            .as_f64()
            .is_some_and(|v| v >= 0.0)
    );
    assert!(rsk["scenarios"].as_array().is_some_and(|a| a.len() >= 6));

    let xva: Value = serde_json::from_str(
        &analyze_book_xva_and_capital_json(&q0, &spec_str, &book_json, "{}")
            .unwrap_or_else(|e| unreachable!("xva: {e}")),
    )
    .unwrap_or(Value::Null);
    assert!(
        xva["simm"]["total_initial_margin"]
            .as_f64()
            .is_some_and(|v| v >= 0.0)
    );
    assert!(xva["saccr"]["total_ead"].as_f64().is_some_and(|v| v > 0.0));
    assert!(xva["wwr"]["sweep"].as_array().is_some_and(|a| a.len() >= 5));
}
