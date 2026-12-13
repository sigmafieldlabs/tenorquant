use tenorquant::compute_simm_public_json;
use tenorquant::prelude::*;

fn fmt(x: f64) -> String {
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
    let sign = if x < 0.0 { "-" } else { "" };
    format!("{sign}{grouped}.{d}")
}

fn main() -> Result<()> {
    let im_unhedged = compute_simm_public_json(
        r#"{
          "schema_version": 1,
          "portfolio_id": "NS-UNHEDGED",
          "calculation_currency": "USD",
          "records": [
            {
              "risk_type": "Risk_IRCurve",
              "qualifier": "USD",
              "bucket": "USD",
              "label1": "5Y",
              "label2": "OIS",
              "amount_usd": 45000.0
            },
            {
              "risk_type": "Risk_FX",
              "qualifier": "EUR",
              "bucket": "1",
              "label1": "",
              "label2": "",
              "amount_usd": 12000000.0
            }
          ]
        }"#,
    )?;
    let im_hedged = compute_simm_public_json(
        r#"{
          "schema_version": 1,
          "portfolio_id": "NS-CURVE-HEDGED",
          "calculation_currency": "USD",
          "records": [
            {
              "risk_type": "Risk_IRCurve",
              "qualifier": "USD",
              "bucket": "USD",
              "label1": "5Y",
              "label2": "OIS",
              "amount_usd": 45000.0
            },
            {
              "risk_type": "Risk_FX",
              "qualifier": "EUR",
              "bucket": "1",
              "label1": "",
              "label2": "",
              "amount_usd": 12000000.0
            },
            {
              "risk_type": "Risk_IRCurve",
              "qualifier": "USD",
              "bucket": "USD",
              "label1": "10Y",
              "label2": "OIS",
              "amount_usd": -40000.0
            }
          ]
        }"#,
    )?;

    println!(
        "Unhedged 5Y IR + EUR FX SIMM IM   : {} USD",
        fmt(im_unhedged)
    );
    println!(
        "5s10s Curve-Hedged Book SIMM IM   : {} USD",
        fmt(im_hedged)
    );
    println!(
        "Initial Margin Saved by 10Y Hedge : {} USD",
        fmt(im_unhedged - im_hedged)
    );
    Ok(())
}
