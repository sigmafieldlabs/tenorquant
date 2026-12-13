use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let market = datasets::calibrate_g10_market(&quotes)?;

    let book = Book::from_trades([
        Trade::ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y")
            .notional(20_000_000.0)
            .fixed_rate(0.0375)
            .pay_fixed(true)
            .desk("Rates")
            .build()?,
        Trade::ois("EUR-OIS-5Y", "EUR.ESTR.OIS", "5Y")
            .notional(15_000_000.0)
            .fixed_rate(0.0250)
            .pay_fixed(false)
            .desk("Rates")
            .build()?,
        Trade::fx_forward("EURUSD-FWD-1Y", "EURUSD", "1Y")
            .base_notional(10_000_000.0)
            .fixed_forward(1.0950)
            .desk("FX")
            .build()?,
        Trade::standard_cds("ACME-CDS-5Y", "ACME.SNRFOR.USD.XR14", "2031-12-20")
            .notional(15_000_000.0)
            .coupon(0.0100)
            .protection_buyer(true)
            .desk("Credit")
            .build()?,
    ])?;

    let rep = book.report(&market, None, Currency::new("USD")?)?;
    println!("{rep}");
    rep.show();
    Ok(())
}
