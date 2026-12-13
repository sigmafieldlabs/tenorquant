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
            ("CM.FWD:WTI:F27", 75.10),
            ("CM.FWD:WTI:G27", 74.60),
            ("CM.FWD:WTI:N27", 72.20),
            ("CM.FWD:WTI:Q27", 71.70),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y"])
        .commodity_forward_curve("WTI", ["F27", "G27", "N27", "Q27"], None)
        .build()?;

    let cma_jun = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "WTI-CMA-JUN27",
          "quantity": 1.0,
          "payload": {
            "type": "average_price_swap",
            "index": "WTI",
            "start_date": "2027-06-01",
            "end_date": "2027-06-30",
            "payment_date": "2027-07-06",
            "quantity": 60000.0,
            "fixed_price": 71.00,
            "pay_fixed": true
          }
        }"#,
    )?;
    let cma_val = cma_jun.valuation(&market)?;
    let cma_par = cma_val.par_rate_or_spread.unwrap_or(0.0);

    let apo_fresh = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "APO-DEC26-FRESH",
          "quantity": 1.0,
          "payload": {
            "type": "average_price_option",
            "index": "WTI",
            "start_date": "2026-12-01",
            "end_date": "2026-12-31",
            "payment_date": "2027-01-06",
            "quantity": 50000.0,
            "strike": 75.00,
            "call": true,
            "volatility": 0.32,
            "past_fixing_count": 0,
            "past_running_sum": 0.0,
            "long": true
          }
        }"#,
    )?;
    let apo_seas_hi = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "APO-NOV26-SEAS-HI",
          "quantity": 1.0,
          "payload": {
            "type": "average_price_option",
            "index": "WTI",
            "start_date": "2026-11-02",
            "end_date": "2026-11-30",
            "payment_date": "2026-12-04",
            "quantity": 50000.0,
            "strike": 75.00,
            "call": true,
            "volatility": 0.32,
            "past_fixing_count": 14,
            "past_running_sum": 1071.0,
            "long": true
          }
        }"#,
    )?;
    let apo_seas_lo = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "APO-NOV26-SEAS-LO",
          "quantity": 1.0,
          "payload": {
            "type": "average_price_option",
            "index": "WTI",
            "start_date": "2026-11-02",
            "end_date": "2026-11-30",
            "payment_date": "2026-12-04",
            "quantity": 50000.0,
            "strike": 75.00,
            "call": true,
            "volatility": 0.32,
            "past_fixing_count": 14,
            "past_running_sum": 1029.0,
            "long": true
          }
        }"#,
    )?;

    let pv_fresh = *apo_fresh.valuation(&market)?.pv.amount();
    let pv_hi = *apo_seas_hi.valuation(&market)?.pv.amount();
    let pv_lo = *apo_seas_lo.valuation(&market)?.pv.amount();

    println!(
        "Jun-27 WTI CMA Swap : Fair avg {cma_par:.4} | PV {} USD",
        fmt_usd(*cma_val.pv.amount(), true)
    );
    println!(
        "Unseasoned Dec APO  : PV {} USD (0 fixings in)",
        fmt_usd(pv_fresh, false)
    );
    println!(
        "Seasoned Nov APO    : High avg (76.50) {} vs \
         Low avg (73.50) {} USD",
        fmt_usd(pv_hi, false),
        fmt_usd(pv_lo, false)
    );
    let risk = cma_jun.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
