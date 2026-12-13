use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0430),
            ("USD.SOFR.OIS:6M", 0.0418),
            ("USD.SOFR.OIS:1Y", 0.0405),
            ("USD.SOFR.OIS:2Y", 0.0392),
            ("USD.SOFR.OIS:5Y", 0.0388),
            ("USD.SOFR.OIS:10Y", 0.0402),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let bench_5y = Trade::ois("CHK-5Y", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .build()?;
    let par_5y = bench_5y
        .valuation(&market)?
        .par_rate_or_spread
        .unwrap_or(0.0)
        * 100.0;
    let d1 = Date::from_ymd(2028, 11, 20)?;
    let d2 = Date::from_ymd(2031, 11, 20)?;
    let fwd_2y3y =
        market.forward_rate("USD.SOFR", d1, d2, DayCount::Act360)? * 100.0;

    println!(
        "Repriced 5Y OIS par : {par_5y:.4}% | 2Y->5Y fwd : {fwd_2y3y:.4}%"
    );
    let rep = market.report();
    println!("{rep}");
    rep.show();
    Ok(())
}
