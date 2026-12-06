//! Calibrate multi-currency RFR curves, an SPX SSVI option-chain surface, an
//! EUR/USD SABR smile surface, and ISDA credit survival curves from CSV quotes.

use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let csv = datasets::file("quotes.csv")?;
    let quotes = Quotes::from_csv_shorthand(as_of, csv)?;

    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y", "5Y", "10Y"])
        .rate_curve("EUR.ESTR.OIS", ["3M", "6M", "1Y", "2Y", "5Y", "10Y"])
        .rate_curve("GBP.SONIA.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .rate_curve("JPY.TONA.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .fx_spot("EURUSD")
        .fx_spot("GBPUSD")
        .fx_spot("USDJPY")
        .xcs_curve("GBP.SONIA.OIS", "USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .fx_vol_surface("EURUSD", ["3M", "6M", "1Y"])
        .equity_spot("SPX")
        .equity_dividend_curve("SPX", ["3M", "6M", "1Y"])
        .equity_ssvi_surface(
            "CBOE.SPX.OPT",
            ["H27", "M27", "Z27"],
            [5500.0, 5900.0, 6300.0],
        )
        .build()?;

    market.report().show();
    Ok(())
}
