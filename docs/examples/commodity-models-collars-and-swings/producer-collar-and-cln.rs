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
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("CM.FWD:WTI:H27", 74.20),
            ("CM.FWD:WTI:M27", 72.60),
            ("CM.FWD:WTI:Z27", 70.20),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .commodity_forward_curve("WTI", ["H27", "M27", "Z27"], None)
        .build()?;

    let zcc = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "WTI-ZCC-Z27",
          "quantity": 1.0,
          "payload": {
            "type": "commodity_collar",
            "index": "WTI",
            "contract_month": "Z27",
            "quantity": 100000.0,
            "put_strike": 64.00,
            "vol_put": 0.34,
            "vol_call": 0.28,
            "producer_hedge": true
          }
        }"#,
    )?;
    let seagull = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "WTI-3WAY-Z27",
          "quantity": 1.0,
          "payload": {
            "type": "commodity_collar",
            "index": "WTI",
            "contract_month": "Z27",
            "quantity": 100000.0,
            "put_strike": 64.00,
            "call_strike": 80.00,
            "sub_put_strike": 52.00,
            "vol_put": 0.34,
            "vol_call": 0.28,
            "vol_sub_put": 0.38,
            "producer_hedge": true
          }
        }"#,
    )?;
    let tpl = StructuredTemplate::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "WTI-CLN-Z27",
          "product_category": "commodity_cln",
          "setup": {
            "schema_version": 1,
            "name": "cln_analytic",
            "category_assignments": {
              "commodity_cln": {
                "model_id": "BLACK76",
                "engine": { "engine": "closed_form" }
              }
            }
          },
          "spec": {
            "type": "commodity_linked_note",
            "index": "WTI",
            "currency": "USD",
            "contract_month": { "year": 2027, "month": 12 },
            "maturity_date": "2027-11-22",
            "notional": 10000000.0,
            "redemption_floor_pct": 1.00,
            "participation": 1.10,
            "reference_price": 70.20,
            "call_strike_pct": 1.00,
            "cap_strike_pct": 1.25,
            "volatility": 0.29
          }
        }"#,
    )?;
    let cln = Trade::structured(tpl, Vec::new())?.build()?;

    let zcc_val = zcc.valuation(&market)?;
    let zcc_cap = zcc_val.par_rate_or_spread.unwrap_or(0.0);
    let sg_pv = *seagull.valuation(&market)?.pv.amount();
    let cln_pv = *cln.valuation(&market)?.pv.amount();

    println!(
        "2-Way Zero-Cost Collar (64P)   : Solved cap {zcc_cap:.2} | PV {} USD",
        fmt_usd(*zcc_val.pv.amount(), true)
    );
    println!(
        "3-Way Seagull (52P/64P/80C)    : Ceiling 80.00 | PV {} USD",
        fmt_usd(sg_pv, true)
    );
    println!(
        "100%-Protected WTI Bull CLN    : PV {} USD ({:.2}% of par)",
        fmt_usd(cln_pv, false),
        cln_pv / 100_000.0
    );
    let risk = cln.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
