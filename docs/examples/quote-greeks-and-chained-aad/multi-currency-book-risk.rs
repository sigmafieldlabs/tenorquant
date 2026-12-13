use std::collections::BTreeMap;
use tenorquant::{format_shorthand_key, prelude::*};

fn fmt_usd(x: f64) -> String {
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
    let quotes = datasets::desk_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;

    let book = Book::from_trades([
        Trade::ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y")
            .notional(20_000_000.0)
            .fixed_rate(0.0375)
            .pay_fixed(true)
            .desk("Rates")
            .build()?,
        Trade::fx_option("EURUSD-CALL-1Y", "EURUSD", "1Y", 1.0900)
            .base_notional(15_000_000.0)
            .call(true)
            .desk("FX Vol")
            .build()?,
        Trade::standard_cds(
            "ACME-CDS-5Y",
            "ACME.SNRFOR.USD.XR14",
            "2031-12-20",
        )
        .notional(15_000_000.0)
        .coupon(0.0100)
        .protection_buyer(true)
        .desk("Credit")
        .build()?,
    ])?;

    let risk = book.risk(&market, Currency::new("USD")?, RiskOptions::new())?;
    let delta_map: BTreeMap<String, f64> = risk
        .delta
        .values
        .iter()
        .map(|(k, &v)| (format_shorthand_key(k), v))
        .collect();
    let active = risk
        .delta
        .values
        .values()
        .filter(|&&d| d.abs() > 1e-6)
        .count();
    let total_keys = risk.delta.values.len();

    println!(
        "Book PV (USD)                : {} USD",
        fmt_usd(*risk.total_pv.amount())
    );
    println!("Active quote delta buckets   : {active} / {total_keys}");
    for key in [
        "USD.SOFR.OIS:5Y",
        "FX.SPOT:EURUSD",
        "FXOPT:EURUSD:1Y:ATM",
        "FXOPT:EURUSD:1Y:25RR",
        "CDS.ACME.SNRFOR.USD.XR14:5Y",
    ] {
        let d = delta_map.get(key).copied().unwrap_or(0.0);
        println!("  {key:<28} : {d:+9.2} USD / +1 bp");
    }
    println!(
        "Aggregate Credit CS01        : {} USD / +1 bp",
        fmt_usd(risk.total_cs01)
    );
    println!(
        "Aggregate Jump-to-Default    : {} USD",
        fmt_usd(risk.total_jump_to_default)
    );
    Ok(())
}
