use tenorquant::prelude::*;

fn fmt_num(x: f64) -> String {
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
    format!("{grouped}.{dec_part}")
}

fn main() -> Result<()> {
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let swap = Trade::ois("USD-OIS-10Y", "USD.SOFR.OIS", "10Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0410)
        .pay_fixed(true)
        .build()?;
    let reloaded = Trade::from_json(&swap.to_json()?)?;
    let risk = reloaded.risk(&market, RiskOptions::new())?;
    let max_delta = risk
        .delta
        .values
        .values()
        .fold(0.0_f64, |acc, &d| acc.max(d.abs()));

    let as_of = Date::from_ymd(2026, 11, 20)?;
    let bad_rejected = matches!(
        Quotes::from_pairs(as_of, [("BAD.KEY", 0.05)]),
        Err(Error::Validation(rep)) if !rep.is_empty()
    );

    let pv_diff =
        (*swap.valuation(&market)?.pv.amount() - *risk.pv.amount()).abs();
    println!("JSON round-trip PV diff : {pv_diff:.8}");
    println!("Peak quote bucket DV01  : {} USD / +1 bp", fmt_num(max_delta));
    println!("Structured issue caught : {bad_rejected}");
    Ok(())
}
