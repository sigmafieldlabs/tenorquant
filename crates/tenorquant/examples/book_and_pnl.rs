//! Load a 20-trade multi-desk derivatives book from CSV and report valuation,
//! chained quote Greeks, 99% Value-at-Risk, and day-over-day P&L attribution.

use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::desk_quotes()?;
    let next_quotes = datasets::desk_next_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;
    let next_market = datasets::calibrate_desk_market(&next_quotes)?;

    let book = Book::from_csv(datasets::file("trades.csv")?)?;
    let usd = Currency::new("USD")?;

    book.report(&market, Some(&next_market), usd)?.show();
    Ok(())
}
