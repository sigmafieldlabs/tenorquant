//! ISDA SIMM initial margin, Hull-White Wrong-Way-Risk CVA, and zero-booking
//! FpML/CDM interop.

use tenorquant::prelude::*;

fn main() -> Result<()> {
    let simm_usd = compute_simm_public_json(
        r#"{
            "schema_version": 1,
            "portfolio_id": "NETTING.SET.01",
            "calculation_currency": "USD",
            "records": [
                {
                    "trade_id": "IRS-USD-5Y",
                    "risk_type": "Risk_IRCurve",
                    "qualifier": "USD",
                    "bucket": "USD",
                    "label1": "5Y",
                    "label2": "OIS",
                    "amount_usd": 4500.0
                },
                {
                    "trade_id": "FX-EURUSD-6M",
                    "risk_type": "Risk_FX",
                    "qualifier": "EUR",
                    "bucket": "EUR",
                    "label1": "",
                    "label2": "",
                    "amount_usd": -12000.0
                }
            ]
        }"#,
    )?;
    assert!(simm_usd > 0.0);

    let wwr_json = compute_hull_white_wwr_cva_json(
        r#"{
            "times": [1.0, 2.0, 3.0],
            "exposures": [
                [1.25, 1.80, 2.10],
                [0.45, 0.70, 0.90],
                [2.10, 2.95, 3.40],
                [0.10, 0.15, 0.20]
            ],
            "discount_factors": [0.960789, 0.923116, 0.886920],
            "market_survival_probabilities": [0.980199, 0.960789, 0.941765],
            "lgd": 0.60,
            "wwr_slope_b": 0.35
        }"#,
    )?;
    assert!(wwr_json.contains("\"cva\""));

    let cdm_envelope = validate_trade_import_json(
        "cdm",
        r#"{
            "tradeId": "CDM-SOFR-5Y",
            "payout": {
                "payoutType": "interestRateSwap",
                "convention": "USD.SOFR.OIS",
                "tenor": "5Y",
                "notional": 10000000.0,
                "fixedRate": 0.04,
                "payFixed": true
            }
        }"#,
    )?;
    let imported = Trade::from_json(&cdm_envelope)?;
    assert_eq!(imported.id(), "CDM-SOFR-5Y");

    Ok(())
}
