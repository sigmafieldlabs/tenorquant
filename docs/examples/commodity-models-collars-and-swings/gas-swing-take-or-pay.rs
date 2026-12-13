use tenorquant::prelude::*;

fn fmt_usd(x: f64, signed: bool) -> String {
    let v = if x.abs() < 1e-9 { 0.0 } else { x };
    let sign = if v < 0.0 {
        "-"
    } else if signed {
        "+"
    } else {
        ""
    };
    let s = format!("{:.2}", v.abs());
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
            ("USD.SOFR.OIS:6M", 0.0425),
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("CM.FWD:HENRY_HUB:F27", 4.10),
            ("CM.FWD:HENRY_HUB:G27", 3.95),
            ("CM.FWD:HENRY_HUB:H27", 3.45),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y"])
        .commodity_forward_curve("HENRY_HUB", ["F27", "G27", "H27"], None)
        .build()?;

    let base_top = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "HH-TOP-BASE-F27",
          "quantity": 1.0,
          "payload": {
            "type": "commodity_swing",
            "index": "HENRY_HUB",
            "contract_month": "F27",
            "maturity_date": "2026-12-29",
            "strike": 4.00,
            "volatility": 0.55,
            "min_daily_quantity": 10000.0,
            "max_daily_quantity": 10000.0,
            "min_cumulative_quantity": 310000.0,
            "max_cumulative_quantity": 310000.0,
            "exercise_dates_count": 31,
            "long": true
          }
        }"#,
    )?;
    let swing_dec = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "HH-SWING-DEC-F27",
          "quantity": 1.0,
          "payload": {
            "type": "commodity_swing",
            "index": "HENRY_HUB",
            "contract_month": "F27",
            "maturity_date": "2026-12-29",
            "strike": 4.00,
            "volatility": 0.55,
            "min_daily_quantity": 10000.0,
            "max_daily_quantity": 25000.0,
            "min_cumulative_quantity": 310000.0,
            "max_cumulative_quantity": 775000.0,
            "exercise_dates_count": 31,
            "long": true
          }
        }"#,
    )?;
    let coupled = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "HH-SWING-COUPLED",
          "quantity": 1.0,
          "payload": {
            "type": "commodity_swing",
            "index": "HENRY_HUB",
            "contract_month": "F27",
            "maturity_date": "2026-12-29",
            "strike": 4.00,
            "volatility": 0.55,
            "min_daily_quantity": 10000.0,
            "max_daily_quantity": 25000.0,
            "min_cumulative_quantity": 310000.0,
            "max_cumulative_quantity": 500000.0,
            "exercise_dates_count": 31,
            "long": true
          }
        }"#,
    )?;

    let pv_base = *base_top.valuation(&market)?.pv.amount();
    let pv_swing = *swing_dec.valuation(&market)?.pv.amount();
    let flex_pv = pv_swing - pv_base;
    let guard_triggered = coupled.valuation(&market).is_err();

    println!(
        "Mandatory 310k MMBtu Take-or-Pay : PV {} USD",
        fmt_usd(pv_base, true)
    );
    println!(
        "Decoupled 310k-775k Gas Swing    : PV {} USD (Flex +{} USD)",
        fmt_usd(pv_swing, true),
        fmt_usd(flex_pv, false)
    );
    println!("CM06 coupled-ACQ guard triggered : {guard_triggered}");
    Ok(())
}
