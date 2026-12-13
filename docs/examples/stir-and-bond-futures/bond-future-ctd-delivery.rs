use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let cand_7y = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "TYH7-CTD-7Y",
          "quantity": 1.0,
          "payload": {
            "type": "bond_future",
            "currency": "USD",
            "delivery_date": "2027-03-31",
            "futures_price": 110.2500,
            "contracts": 50.0,
            "contract_notional": 100000.0,
            "bond_issue_date": "2026-05-15",
            "bond_maturity_date": "2033-11-15",
            "bond_coupon_rate": 0.0375,
            "conversion_factor": 0.8732,
            "long": true
          }
        }"#,
    )?;
    let cand_10y = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "TYH7-ALT-10Y",
          "quantity": 1.0,
          "payload": {
            "type": "bond_future",
            "currency": "USD",
            "delivery_date": "2027-03-31",
            "futures_price": 110.2500,
            "contracts": 50.0,
            "contract_notional": 100000.0,
            "bond_issue_date": "2026-05-15",
            "bond_maturity_date": "2036-05-15",
            "bond_coupon_rate": 0.0450,
            "conversion_factor": 0.8965,
            "long": true
          }
        }"#,
    )?;

    let v_7y = cand_7y.valuation(&market)?;
    let v_10y = cand_10y.valuation(&market)?;
    let imp_7y = v_7y.par_rate_or_spread.unwrap_or(0.0);
    let imp_10y = v_10y.par_rate_or_spread.unwrap_or(0.0);

    println!(
        "7Y 3.75% (CF 0.8732)  : Converted clean {imp_7y:.4} | \
         Fut PV {:+.2} USD",
        *v_7y.pv.amount()
    );
    println!(
        "10Y 4.50% (CF 0.8965) : Converted clean {imp_10y:.4} | \
         Fut PV {:+.2} USD",
        *v_10y.pv.amount()
    );
    let risk = cand_7y.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
