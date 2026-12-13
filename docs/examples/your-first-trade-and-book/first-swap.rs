use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let par_swap = Trade::ois("SOFR-5Y-PAR", "USD.SOFR.OIS", "5Y")
        .notional(25_000_000.0)
        .pay_fixed(true)
        .build()?;
    let par_val = par_swap.valuation(&market)?;

    let off_mkt = Trade::ois("SOFR-5Y-365", "USD.SOFR.OIS", "5Y")
        .notional(25_000_000.0)
        .fixed_rate(0.0365)
        .pay_fixed(true)
        .build()?;
    let risk = off_mkt.risk(&market, RiskOptions::new())?;

    let par_pct = par_val.par_rate_or_spread.unwrap_or(0.0) * 100.0;
    println!(
        "Par-struck 5Y OIS : PV {:+.2} USD | Par {par_pct:.4}%",
        *par_val.pv.amount()
    );
    println!("{risk}");
    Ok(())
}
