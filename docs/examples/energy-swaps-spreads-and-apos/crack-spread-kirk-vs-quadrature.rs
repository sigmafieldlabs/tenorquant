use tenorquant::prelude::*;

fn fmt_usd(x: f64) -> String {
    let sign = if x < 0.0 { "-" } else { "" };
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

fn make_crack(tid: &str, corr: f64, exact: bool) -> Result<Trade> {
    Trade::from_json(&format!(
        r#"{{
          "schema_version": 1,
          "trade_id": "{tid}",
          "quantity": 1.0,
          "payload": {{
            "type": "commodity_spread_option",
            "leg1_index": "RBOB",
            "leg1_month": "M27",
            "leg1_vol": 0.34,
            "leg2_index": "WTI",
            "leg2_month": "M27",
            "leg2_vol": 0.30,
            "expiry_date": "2027-05-25",
            "quantity": 100000.0,
            "strike": 18.00,
            "correlation": {corr},
            "call": true,
            "use_exact_quadrature": {exact},
            "long": true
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
            ("CM.FWD:RBOB:M27", 90.60),
            ("CM.FWD:RBOB:Z27", 84.20),
            ("CM.FWD:WTI:M27", 72.60),
            ("CM.FWD:WTI:Z27", 70.20),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y"])
        .commodity_forward_curve("RBOB", ["M27", "Z27"], None)
        .commodity_forward_curve("WTI", ["M27", "Z27"], None)
        .build()?;

    let k_88 = make_crack("CRACK-KIRK-88", 0.88, false)?;
    let q_88 = make_crack("CRACK-QUAD-88", 0.88, true)?;
    let k_40 = make_crack("CRACK-KIRK-40", 0.40, false)?;
    let q_40 = make_crack("CRACK-QUAD-40", 0.40, true)?;

    let vk88 = k_88.valuation(&market)?;
    let vq88 = q_88.valuation(&market)?;
    let vk40 = k_40.valuation(&market)?;
    let vq40 = q_40.valuation(&market)?;
    let fwd_sp = vq88.par_rate_or_spread.unwrap_or(0.0);

    println!(
        "M27 RBOB-WTI Crack (fwd {fwd_sp:.2}, rho=0.88) : \
         Kirk {} | Exact GH {} USD",
        fmt_usd(*vk88.pv.amount()),
        fmt_usd(*vq88.pv.amount())
    );
    println!(
        "M27 RBOB-WTI Crack (fwd {fwd_sp:.2}, rho=0.40) : \
         Kirk {} | Exact GH {} USD",
        fmt_usd(*vk40.pv.amount()),
        fmt_usd(*vq40.pv.amount())
    );
    println!("{}", q_88.risk(&market, RiskOptions::new())?);
    Ok(())
}
