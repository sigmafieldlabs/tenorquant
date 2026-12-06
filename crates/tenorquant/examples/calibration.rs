//! Multi-currency RFR, cross-currency basis, and ISDA credit calibration from
//! bundled quotes.

use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::g10_cross_currency_quotes()?;

    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("GBP.SONIA.OIS", ["1Y", "2Y", "5Y"])
        .fx_spot("EURUSD")
        .fx_spot("GBPUSD")
        .xcs_curve("GBP.SONIA.OIS", "USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    let usd = Currency::new("USD")?;
    let df_5y = market.discount_factor(usd, Date::from_ymd(2031, 11, 20)?)?;
    assert!(df_5y > 0.80 && df_5y < 0.85);

    market.report().show();
    Ok(())
}
