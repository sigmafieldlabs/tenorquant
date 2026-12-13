use tenorquant::prelude::*;

fn fmt_commas(v: f64) -> String {
    let sign = if v < 0.0 { "-" } else { "" };
    let raw = format!("{:.2}", v.abs());
    let (int_part, dec_part) = raw.split_once('.').unwrap_or((&raw, "00"));
    let mut out = String::new();
    for (i, ch) in int_part.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    let grouped: String = out.chars().rev().collect();
    format!("{sign}{grouped}.{dec_part}")
}

fn main() -> Result<()> {
    let quotes = datasets::desk_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;
    let book = datasets::desk_book()?;
    let usd = Currency::new("USD")?;

    let swap = Trade::ois("USD-OIS-5Y-SAMPLE", "USD.SOFR.OIS", "5Y")
        .notional(25_000_000.0)
        .fixed_rate(0.0365)
        .pay_fixed(true)
        .build()?;
    let val = swap.valuation(&market)?;
    let book_val = book.valuation(&market, usd)?;
    let book_risk = book.risk(&market, usd, RiskOptions::new())?;

    let par_pct = val.par_rate_or_spread.unwrap_or(0.0) * 100.0;
    println!(
        "Single 5Y OIS PV : {} {} (par {par_pct:.4}%)",
        fmt_commas(*val.pv.amount()),
        val.pv.currency().code()
    );
    println!(
        "20-trade Book PV : {} {}",
        fmt_commas(*book_val.total.amount()),
        book_val.reporting_currency.code()
    );
    println!(
        "Book Credit Risk : CS01 {} USD | JTD {} USD",
        fmt_commas(book_risk.total_cs01),
        fmt_commas(book_risk.total_jump_to_default)
    );
    Ok(())
}
