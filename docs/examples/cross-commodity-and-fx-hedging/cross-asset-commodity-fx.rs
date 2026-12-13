use tenorquant::prelude::*;

fn fmt_eur(x: f64, signed: bool) -> String {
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

fn build_note(id: &str, corr: f64, quanto_corr: f64) -> Result<Trade> {
    Trade::from_json(&format!(
        r#"{{
          "schema_version": 1,
          "trade_id": "{id}",
          "quantity": 1.0,
          "payload": {{
            "type": "cross_asset_worst_of",
            "currency": "EUR",
            "notional": 10000000.0,
            "maturity_date": "2027-11-22",
            "redemption_floor_pct": 1.00,
            "upside_participation": 1.50,
            "strike_ratio": 1.00,
            "legs": [
              ["CM:WTI:Z27", 70.20, 0.30, 0.08, {quanto_corr}],
              ["FX:EURUSD", 1.0850, 0.08, 0.0, 0.0]
            ],
            "correlation": {corr},
            "mc_paths": 1024,
            "mc_seed": 42
          }}
        }}"#
    ))
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0425),
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("EUR.ESTR.OIS:6M", 0.0245),
            ("EUR.ESTR.OIS:1Y", 0.0235),
            ("EUR.ESTR.OIS:2Y", 0.0230),
            ("FX.SPOT:EURUSD", 1.0850),
            ("CM.FWD:WTI:Z27", 70.20),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .rate_curve("EUR.ESTR.OIS", ["6M", "1Y", "2Y"])
        .fx_spot("EURUSD")
        .commodity_forward_curve("WTI", ["Z27"], None)
        .build()?;

    let note_neg = build_note("WORSTOF-NEG-35", -0.35, 0.0)?;
    let note_pos_no_q = build_note("WORSTOF-POS-NOQ", 0.35, 0.0)?;
    let note_pos_quanto = build_note("WORSTOF-POS-QUANTO", 0.35, -0.35)?;

    let pv_neg = *note_neg.valuation(&market)?.pv.amount();
    let pv_noq = *note_pos_no_q.valuation(&market)?.pv.amount();
    let pv_qto = *note_pos_quanto.valuation(&market)?.pv.amount();

    println!(
        "Worst-Of EUR Note (rho = -0.35, no quanto) : {} EUR",
        fmt_eur(pv_neg, false)
    );
    println!(
        "Worst-Of EUR Note (rho = +0.35, no quanto) : {} EUR",
        fmt_eur(pv_noq, false)
    );
    println!(
        "Worst-Of EUR Note (rho = +0.35, quanto)    : {} EUR (Quanto {} EUR)",
        fmt_eur(pv_qto, false),
        fmt_eur(pv_qto - pv_noq, true)
    );
    let risk = note_pos_quanto.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    Ok(())
}
