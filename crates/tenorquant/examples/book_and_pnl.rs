//! Multi-currency derivatives book valuation, chained quote delta/gamma, and
//! EOD P&L explain.

use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let next_quotes = datasets::g10_cross_currency_next_quotes()?;

    let market = datasets::calibrate_g10_market(&quotes)?;
    let next_market = datasets::calibrate_g10_market(&next_quotes)?;
    let trade_date = Date::from_ymd(2026, 11, 20)?;
    let usd = Currency::new("USD")?;
    let (usd_ois, gbp_ois) = ("USD.SOFR.OIS", "GBP.SONIA.OIS");

    let ois = Trade::ois("USD-OIS-5Y", usd_ois, "5Y")
        .trade_date(trade_date)
        .notional(10_000_000.0)
        .fixed_rate(0.0390)
        .pay_fixed(true)
        .desk("RATES")
        .build()?;
    let fx_fwd = Trade::fx_forward("EURUSD-FWD-6M", "EURUSD", "6M")
        .trade_date(trade_date)
        .base_notional(3_000_000.0)
        .fixed_forward(1.0920)
        .desk("FX")
        .build()?;
    let xcs = Trade::cross_currency_swap("GBP-XCS-2Y", gbp_ois, usd_ois, "2Y")
        .trade_date(trade_date)
        .base_notional(4_000_000.0)
        .initial_fx_rate(1.2620)
        .base_spread(-0.0009)
        .pay_base(false)
        .desk("FX")
        .build()?;
    let cds_id = "ACME.SNRFOR.USD.XR14";
    let cds = Trade::standard_cds("ACME-CDS-5Y", cds_id, "2031-12-20")
        .trade_date(trade_date)
        .notional(5_000_000.0)
        .coupon(0.01)
        .protection_buyer(true)
        .desk("CREDIT")
        .build()?;

    let book = Book::builder().trades([ois, fx_fwd, xcs, cds]).build()?;

    let valuation = book.valuation(&market, usd)?;
    let risk = book.risk(&market, usd, RiskOptions::new().with_gamma(true))?;
    let explain = book.explain(&market, &next_market, usd, true)?;

    valuation.show();
    risk.show();
    explain.show();
    Ok(())
}
