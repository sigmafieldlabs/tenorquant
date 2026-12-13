use tenorquant::analyze_xva_report;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let long_5y = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "FIXED-LEG-5Y",
          "quantity": 1.0,
          "payload": {
            "type": "fixed_bond",
            "currency": "USD",
            "issue_date": "2026-11-20",
            "maturity_date": "2031-11-20",
            "coupon_rate": 0.0435,
            "notional": 10000000.0,
            "frequency": "semi_annual",
            "day_count": "act_act_icma"
          }
        }"#,
    )?;
    let short_2y = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "OFFSET-LEG-2Y",
          "quantity": -1.0,
          "payload": {
            "type": "fixed_bond",
            "currency": "USD",
            "issue_date": "2026-11-20",
            "maturity_date": "2028-11-20",
            "coupon_rate": 0.0410,
            "notional": 10000000.0,
            "frequency": "semi_annual",
            "day_count": "act_act_icma"
          }
        }"#,
    )?;
    let book = Book::from_trades([long_5y, short_2y])?;

    let xva_report = analyze_xva_report(
        &book,
        &market,
        r#"{
          "cpty_hazard_rate": 0.0180,
          "cpty_recovery": 0.40,
          "own_hazard_rate": 0.0085,
          "own_recovery": 0.40,
          "borrowing_spread": 0.0065,
          "lending_spread": 0.0030,
          "wwr_sensitivity_b": 0.0000001,
          "paths": 256
        }"#,
        Currency::new("USD")?,
    )?;
    println!("{xva_report}");
    xva_report.show();
    Ok(())
}
