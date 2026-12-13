use tenorquant::prelude::*;

fn fmt_usd(x: f64) -> String {
    let s = format!("{:.2}", x.abs());
    let (i, d) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in i.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    if x < 0.0 {
        format!("-{grouped}.{d}")
    } else {
        format!("{grouped}.{d}")
    }
}

fn main() -> Result<()> {
    let quotes = datasets::equity_and_single_stock_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .equity_spot("SPX")
        .equity_spot("AAPL")
        .build()?;

    for rho in [0.10, 0.50, 0.85] {
        let json = format!(
            r#"{{
              "schema_version": 1,
              "trade_id": "WORST-OF-NOTE",
              "quantity": 1.0,
              "payload": {{
                "type": "cross_asset_worst_of",
                "currency": "USD",
                "notional": 10000000.0,
                "maturity_date": "2028-11-20",
                "redemption_floor_pct": 1.00,
                "upside_participation": 1.25,
                "strike_ratio": 1.00,
                "legs": [
                  ["SPX", 5900.0, 0.18, 0.0, 0.0],
                  ["AAPL", 225.0, 0.28, 0.0, 0.0]
                ],
                "correlation": {rho},
                "mc_paths": 1024,
                "mc_seed": 42
              }}
            }}"#
        );
        let note = Trade::from_json(&json)?;
        let pv = *note.valuation(&market)?.pv.amount();
        println!(
            "2Y Worst-Of Protected Call Note @ rho={rho:.2} : {} USD",
            fmt_usd(pv)
        );
    }
    Ok(())
}
