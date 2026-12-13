use tenorquant::prelude::*;

fn fmt_usd_signed(x: f64) -> String {
    let v = if x.abs() < 1e-9 { 0.0 } else { x };
    let sign = if v < 0.0 { "-" } else { "+" };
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
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("CM.FWD:WTI:H27", 74.20),
            ("CM.FWD:WTI:M27", 72.60),
            ("CM.FWD:WTI:U27", 71.30),
            ("CM.FWD:WTI:Z27", 70.20),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .commodity_forward_curve("WTI", ["H27", "M27", "U27", "Z27"], None)
        .build()?;

    let otc_fwd = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "WTI-OTC-Z27",
          "quantity": 1.0,
          "payload": {
            "type": "commodity_forward",
            "index": "WTI",
            "contract_month": "Z27",
            "quantity": 50000.0,
            "strike": 68.50,
            "long": true
          }
        }"#,
    )?;
    let nymex_fut = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "NYMEX-CL-Z27",
          "quantity": 1.0,
          "payload": {
            "type": "commodity_forward",
            "index": "WTI",
            "contract_month": "Z27",
            "contract_id": "NYMEX.CL.FUT",
            "quantity": 50.0,
            "strike": 68.50,
            "long": true
          }
        }"#,
    )?;

    let v_otc = otc_fwd.valuation(&market)?;
    let v_fut = nymex_fut.valuation(&market)?;
    let fair_z27 = v_otc.par_rate_or_spread.unwrap_or(0.0);

    println!(
        "OTC WTI Z27 (50k bbl)      : Fair {fair_z27:.2} | \
         Discounted PV {} USD",
        fmt_usd_signed(*v_otc.pv.amount())
    );
    println!(
        "NYMEX CL Z27 (50x1k bbl)   : Fair {fair_z27:.2} | \
         Margined MTM  {} USD",
        fmt_usd_signed(*v_fut.pv.amount())
    );
    let risk = otc_fwd.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
