use tenorquant::prelude::*;

fn main() -> Result<()> {
    let mkt0 = datasets::calibrate_g10_market(
        &datasets::g10_cross_currency_quotes()?,
    )?;
    let mkt1 = datasets::calibrate_g10_market(
        &datasets::g10_cross_currency_next_quotes()?,
    )?;
    let book = datasets::sample_book()?;

    let eod_tearsheet =
        book.report(&mkt0, Some(&mkt1), Currency::new("USD")?)?;
    println!("{eod_tearsheet}");
    eod_tearsheet.show();
    Ok(())
}
