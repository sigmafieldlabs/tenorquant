use tenorquant::prelude::*;

fn fmt_usd(x: f64, signed: bool) -> String {
    let sign = if x < 0.0 {
        "-"
    } else if signed {
        "+"
    } else {
        ""
    };
    let s = format!("{:.2}", x.abs());
    let (int_part, dec_part) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    format!("{sign}{grouped}.{dec_part}")
}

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

    let tips_new = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "TIPS-175-NEW",
          "quantity": 1.0,
          "payload": {
            "type": "inflation_linked_bond",
            "cpi_index": "US.CPI.U",
            "currency": "USD",
            "issue_date": "2026-11-20",
            "maturity_date": "2031-11-20",
            "real_coupon_rate": 0.0175,
            "notional": 10000000.0,
            "base_cpi": 315.0,
            "observation_lag_months": 3,
            "deflation_floor": true
          }
        }"#,
    )?;
    let tips_flr = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "TIPS-DEF-FLOORED",
          "quantity": 1.0,
          "payload": {
            "type": "inflation_linked_bond",
            "cpi_index": "US.CPI.U",
            "currency": "USD",
            "issue_date": "2026-11-20",
            "maturity_date": "2031-11-20",
            "real_coupon_rate": 0.0175,
            "notional": 10000000.0,
            "base_cpi": 365.0,
            "observation_lag_months": 3,
            "deflation_floor": true
          }
        }"#,
    )?;
    let tips_unflr = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "TIPS-DEF-UNFLOORED",
          "quantity": 1.0,
          "payload": {
            "type": "inflation_linked_bond",
            "cpi_index": "US.CPI.U",
            "currency": "USD",
            "issue_date": "2026-11-20",
            "maturity_date": "2031-11-20",
            "real_coupon_rate": 0.0175,
            "notional": 10000000.0,
            "base_cpi": 365.0,
            "observation_lag_months": 3,
            "deflation_floor": false
          }
        }"#,
    )?;
    let zc_floor = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "ZC-DEF-FLOOR-0PCT",
          "quantity": 1.0,
          "payload": {
            "type": "inflation_cap_floor",
            "cpi_index": "US.CPI.U",
            "currency": "USD",
            "tenor": "5Y",
            "notional": 10000000.0,
            "strike": 0.0000,
            "is_cap": false,
            "is_yoy": false,
            "cpi_volatility": 0.0150,
            "base_cpi": 315.0,
            "observation_lag_months": 3,
            "long": true
          }
        }"#,
    )?;
    let yoy_cap = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "YOY-CAP-3PCT",
          "quantity": 1.0,
          "payload": {
            "type": "inflation_cap_floor",
            "cpi_index": "US.CPI.U",
            "currency": "USD",
            "tenor": "5Y",
            "notional": 10000000.0,
            "strike": 0.0300,
            "is_cap": true,
            "is_yoy": true,
            "cpi_volatility": 0.0150,
            "base_cpi": 315.0,
            "observation_lag_months": 3,
            "long": true
          }
        }"#,
    )?;

    let pv_new = *tips_new.valuation(&market)?.pv.amount();
    let pv_flr = *tips_flr.valuation(&market)?.pv.amount();
    let pv_unflr = *tips_unflr.valuation(&market)?.pv.amount();
    let pv_zcf = *zc_floor.valuation(&market)?.pv.amount();
    let pv_yoyc = *yoy_cap.valuation(&market)?.pv.amount();

    println!(
        "5Y 1.75% New TIPS (Base 315)   : PV {} USD",
        fmt_usd(pv_new, false)
    );
    println!(
        "Deflated-Base TIPS (Base 365)  : Floored {} | \
         Unfloored {} | Floor lift {} USD",
        fmt_usd(pv_flr, false),
        fmt_usd(pv_unflr, false),
        fmt_usd(pv_flr - pv_unflr, true)
    );
    println!(
        "5Y 0% ZC Deflation Floor       : PV {} USD | \
         5Y 3% YoY Cap : PV {} USD",
        fmt_usd(pv_zcf, false),
        fmt_usd(pv_yoyc, false)
    );
    Ok(())
}
