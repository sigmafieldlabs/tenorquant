use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0418),
            ("USD.SOFR.OIS:2Y", 0.0402),
            ("USD.SOFR.OIS:5Y", 0.0388),
            ("EUR.ESTR.OIS:1Y", 0.0238),
            ("EUR.ESTR.OIS:2Y", 0.0228),
            ("FX.SPOT:EURUSD", 1.0850),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y"])
        .fx_spot("EURUSD")
        .build()?;

    let book = Book::from_trades([
        Trade::ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y")
            .notional(10_000_000.0)
            .fixed_rate(0.0375)
            .pay_fixed(true)
            .desk("Rates")
            .build()?,
        Trade::fx_forward("EURUSD-FWD-1Y", "EURUSD", "1Y")
            .base_notional(10_000_000.0)
            .fixed_forward(1.1000)
            .desk("FX")
            .build()?,
    ])?;

    println!("TenorQuant version : {}", version());
    println!("Snapshot SHA-256   : {}...", &quotes.hash()[..16]);
    let rep = book.report(&market, None, Currency::new("USD")?)?;
    println!("{rep}");
    rep.show();
    Ok(())
}
