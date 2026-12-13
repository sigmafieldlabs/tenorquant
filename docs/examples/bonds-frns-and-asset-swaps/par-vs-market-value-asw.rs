use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let par_asw = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "ASW-PAR-9650",
          "quantity": 1.0,
          "payload": {
            "type": "bond_asset_swap",
            "currency": "USD",
            "issue_date": "2026-11-20",
            "maturity_date": "2031-11-20",
            "coupon_rate": 0.0350,
            "notional": 10000000.0,
            "bond_clean_price": 96.50,
            "float_convention": "USD.SOFR.OIS",
            "market_value_mode": false
          }
        }"#,
    )?;
    let mv_asw = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "ASW-MV-9650",
          "quantity": 1.0,
          "payload": {
            "type": "bond_asset_swap",
            "currency": "USD",
            "issue_date": "2026-11-20",
            "maturity_date": "2031-11-20",
            "coupon_rate": 0.0350,
            "notional": 10000000.0,
            "bond_clean_price": 96.50,
            "float_convention": "USD.SOFR.OIS",
            "market_value_mode": true
          }
        }"#,
    )?;
    let off_asw = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "ASW-PAR-25BP",
          "quantity": 1.0,
          "payload": {
            "type": "bond_asset_swap",
            "currency": "USD",
            "issue_date": "2026-11-20",
            "maturity_date": "2031-11-20",
            "coupon_rate": 0.0350,
            "notional": 10000000.0,
            "bond_clean_price": 96.50,
            "spread": 0.0025,
            "float_convention": "USD.SOFR.OIS",
            "market_value_mode": false
          }
        }"#,
    )?;

    let par_val = par_asw.valuation(&market)?;
    let mv_val = mv_asw.valuation(&market)?;
    let s_par = par_val.par_rate_or_spread.unwrap_or(0.0) * 10_000.0;
    let s_mv = mv_val.par_rate_or_spread.unwrap_or(0.0) * 10_000.0;
    let ratio = s_mv / s_par;

    println!("Par-Par ASW (96.50 clean)      : Fair spread {s_par:+.2} bps");
    println!("Market-Value ASW (96.50 clean) : Fair spread {s_mv:+.2} bps");
    println!(
        "Spread ratio (MV / Par-Par)    : {ratio:.4} (100 / 96.50 = {:.4})",
        100.0 / 96.50
    );
    let risk = off_asw.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
