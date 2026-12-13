use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0425),
            ("USD.SOFR.OIS:2Y", 0.0410),
            ("USD.SOFR.OIS:5Y", 0.0395),
            ("USD.SOFR.OIS:10Y", 0.0405),
            ("ZCINF:US.CPI.U:1Y", 0.0260),
            ("ZCINF:US.CPI.U:2Y", 0.0245),
            ("ZCINF:US.CPI.U:5Y", 0.0235),
            ("ZCINF:US.CPI.U:10Y", 0.0240),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .cpi_curve("US.CPI.U", "USD", 315.0, 3, ["1Y", "2Y", "5Y", "10Y"], None)
        .build()?;

    let cpi_5y_lag =
        market.cpi_value("US.CPI.U", Date::from_ymd(2031, 8, 20)?)?;

    let zciis = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "ZCIIS-5Y-215",
          "quantity": 1.0,
          "payload": {
            "type": "zc_inflation_swap",
            "cpi_index": "US.CPI.U",
            "currency": "USD",
            "tenor": "5Y",
            "notional": 20000000.0,
            "fixed_rate": 0.0215,
            "base_cpi": 315.0,
            "observation_lag_months": 3,
            "pay_fixed": true
          }
        }"#,
    )?;
    let z_val = zciis.valuation(&market)?;
    let z_par = z_val.par_rate_or_spread.unwrap_or(0.0) * 100.0;

    let yoyiis = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "YOYIIS-5Y-PAR",
          "quantity": 1.0,
          "payload": {
            "type": "yoy_inflation_swap",
            "cpi_index": "US.CPI.U",
            "currency": "USD",
            "tenor": "5Y",
            "notional": 20000000.0,
            "observation_lag_months": 3,
            "pay_fixed": true
          }
        }"#,
    )?;
    let y_val = yoyiis.valuation(&market)?;
    let y_par = y_val.par_rate_or_spread.unwrap_or(0.0) * 100.0;

    println!("5Y Lagged CPI (Aug 2031) : {cpi_5y_lag:.4} (Base 315.0000)");
    println!(
        "5Y ZCIIS (2.15% K)       : PV {:+.2} USD | Par {z_par:.4}%",
        *z_val.pv.amount()
    );
    println!("5Y YoYIIS (annual)       : Par YoY rate {y_par:.4}%");
    let risk = zciis.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
