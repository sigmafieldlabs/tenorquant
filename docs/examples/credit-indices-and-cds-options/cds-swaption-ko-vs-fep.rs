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

fn fmt_signed(x: f64) -> String {
    let sign = if x >= 0.0 { "+" } else { "-" };
    format!("{sign}{}", fmt_usd(x.abs()))
}

fn make_swaption(tid: &str, payer: bool, fep: bool) -> Result<Trade> {
    let json = format!(
        r#"{{
          "schema_version": 1,
          "trade_id": "{tid}",
          "quantity": 1.0,
          "payload": {{
            "type": "cds_option",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "expiry_or_tenor": "6M",
            "cds_maturity_or_tenor": "2031-12-20",
            "notional": 10000000.0,
            "strike_spread": 0.0175,
            "running_coupon": 0.0100,
            "recovery_rate": 0.40,
            "spread_volatility": 0.48,
            "payer": {payer},
            "front_end_protection": {fep},
            "long": true
          }}
        }}"#
    );
    Trade::from_json(&json)
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:3Y", 0.0402),
            ("USD.SOFR.OIS:5Y", 0.0392),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0120),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0150),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0175),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "3Y", "5Y"])
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    let usd = Currency::new("USD")?;
    let payer_ko = make_swaption("PAYER-KO", true, false)?;
    let recv_ko = make_swaption("RECV-KO", false, false)?;
    let payer_fep = make_swaption("PAYER-FEP", true, true)?;

    let val_p = payer_ko.valuation(&market)?;
    let val_r = recv_ko.valuation(&market)?;
    let fwd_sp_bp = val_p.par_rate_or_spread.unwrap_or(0.0) * 10_000.0;
    let jtd_ko = Book::from_trades([payer_ko])?
        .risk(&market, usd, RiskOptions::new())?
        .total_jump_to_default;
    let jtd_fep = Book::from_trades([payer_fep])?
        .risk(&market, usd, RiskOptions::new())?
        .total_jump_to_default;

    println!(
        "Forward 6Mx5Y CDS Spread : {fwd_sp_bp:.2} bps (Strike 175.00 bps)"
    );
    println!(
        "Payer Option PV : {} | Receiver Option PV : {} USD",
        fmt_usd(*val_p.pv.amount()),
        fmt_usd(*val_r.pv.amount())
    );
    println!(
        "Immediate JTD   : Single-Name KO {} vs Index FEP {} USD",
        fmt_signed(jtd_ko),
        fmt_signed(jtd_fep)
    );
    Ok(())
}
