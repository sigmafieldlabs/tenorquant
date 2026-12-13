use tenorquant::prelude::*;

fn fmt_int(x: f64) -> String {
    let s = format!("{:.0}", x.round());
    let mut rev = String::new();
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    rev.chars().rev().collect()
}

fn main() -> Result<()> {
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let n_10y = 10_000_000.0;
    let probe_2y = Trade::ois("PROBE-2Y", "USD.SOFR.OIS", "2Y")
        .notional(n_10y)
        .pay_fixed(false)
        .build()?;
    let probe_10y = Trade::ois("PROBE-10Y", "USD.SOFR.OIS", "10Y")
        .notional(n_10y)
        .pay_fixed(true)
        .build()?;
    let dv01_2y: f64 = probe_2y
        .risk(&market, RiskOptions::new())?
        .delta
        .values
        .values()
        .sum::<f64>()
        .abs();
    let dv01_10y: f64 = probe_10y
        .risk(&market, RiskOptions::new())?
        .delta
        .values
        .values()
        .sum();
    let n_2y = (n_10y * dv01_10y / dv01_2y).round();

    let steepener = Book::from_trades([
        Trade::ois("REC-SOFR-2Y", "USD.SOFR.OIS", "2Y")
            .notional(n_2y)
            .fixed_rate(0.0410)
            .pay_fixed(false)
            .desk("USD Swaps")
            .strategy("2s10s Steepener")
            .build()?,
        Trade::ois("PAY-SOFR-10Y", "USD.SOFR.OIS", "10Y")
            .notional(n_10y)
            .fixed_rate(0.0405)
            .pay_fixed(true)
            .desk("USD Swaps")
            .strategy("2s10s Steepener")
            .build()?,
    ])?;

    let usd = Currency::new("USD")?;
    let book_risk = steepener.risk(&market, usd, RiskOptions::new())?;
    let raw_net: f64 = book_risk.delta.values.values().sum();
    let net_dv01 = if raw_net.abs() < 1e-9 { 0.0 } else { raw_net };
    println!(
        "2Y Rec notional : {} USD | 10Y Pay notional : {} USD",
        fmt_int(n_2y),
        fmt_int(n_10y)
    );
    println!("Net parallel DV01 : {net_dv01:+.2} USD/bp");
    let rep = steepener.report(&market, None, usd)?;
    println!("{rep}");
    rep.show();
    Ok(())
}
