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

fn main() -> Result<()> {
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let bond = Trade::fixed_bond(
        "UST-425-31",
        "USD",
        Date::from_ymd(2026, 5, 15)?,
        Date::from_ymd(2031, 11, 15)?,
        0.0425,
    )
    .notional(10_000_000.0)
    .frequency(Frequency::SemiAnnual)
    .day_count(DayCount::ActActIcma)
    .build()?;

    let frn = Trade::frn(
        "SOFR-FRN-31",
        "USD.SOFR.OIS",
        Date::from_ymd(2026, 11, 20)?,
        Date::from_ymd(2031, 11, 20)?,
        0.0035,
    )
    .notional(10_000_000.0)
    .frequency(Frequency::Quarterly)
    .build()?;

    let b_val = bond.valuation(&market)?;
    let f_val = frn.valuation(&market)?;
    let b_risk = bond.risk(&market, RiskOptions::new())?;
    let f_risk = frn.risk(&market, RiskOptions::new())?;
    let b_dv01: f64 = b_risk.delta.values.values().sum();
    let f_dv01: f64 = f_risk.delta.values.values().sum();

    let dirty_100 = *b_val.pv.amount() / 100_000.0;
    let ai_100 = 100.0 * 0.0425 * (5.0 / (2.0 * 181.0));
    let clean_100 = dirty_100 - ai_100;
    let frn_pv = *f_val.pv.amount();

    println!(
        "5Y 4.25% Bond : Dirty {dirty_100:.4} | Clean {clean_100:.4} | \
         AI {ai_100:.4} | DV01 {b_dv01:+.2} USD/bp"
    );
    println!(
        "5Y SOFR+35bp  : Dirty {:.4} | PV {} USD | DV01 {f_dv01:+.2} USD/bp",
        frn_pv / 100_000.0,
        fmt_usd(frn_pv)
    );
    println!("{b_risk}");
    Ok(())
}
