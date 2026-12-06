//! Deterministic, zero-I/O synthetic market snapshots and sample books for Rust, Python, and WASM.

use tenorquant_core::Date;

use crate::Result;
use crate::book::Book;
use crate::market::Market;
use crate::quotes::Quotes;
use crate::trade::Trade;

/// Deterministic USD SOFR OIS benchmark quotes and recent overnight fixings on `2026-11-20`.
///
/// # Errors
///
/// Propagates internal validation errors if built-in constants fail to parse.
pub fn usd_rates_quotes() -> Result<Quotes> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    Quotes::builder(as_of)
        .close("NY_EOD")
        .source("SYNTHETIC")
        .quotes([
            ("USD.SOFR.OIS:1Y", 0.0425),
            ("USD.SOFR.OIS:2Y", 0.0410),
            ("USD.SOFR.OIS:5Y", 0.0395),
            ("USD.SOFR.OIS:10Y", 0.0405),
        ])
        .fixing("USD.SOFR", Date::from_ymd(2026, 11, 18)?, 0.0430)
        .fixing("USD.SOFR", Date::from_ymd(2026, 11, 19)?, 0.0431)
        .fixing("USD.SOFR", Date::from_ymd(2026, 11, 20)?, 0.0430)
        .build()
}

/// Multi-currency G10 + credit snapshot (`USD.SOFR`, `EUR.ESTR`, `GBP.SONIA`, `EURUSD`, `GBPUSD`,
/// `GBPUSD.XCS`, and `CDS.ACME.SNRFOR.USD.XR14`) on Friday `2026-11-20`.
///
/// # Errors
///
/// Propagates internal validation errors if built-in constants fail to parse.
pub fn g10_cross_currency_quotes() -> Result<Quotes> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    Quotes::builder(as_of)
        .close("LDN_NY_EOD")
        .source("SYNTHETIC")
        .quotes([
            ("USD.SOFR.OIS:1Y", 0.0425),
            ("USD.SOFR.OIS:2Y", 0.0410),
            ("USD.SOFR.OIS:5Y", 0.0395),
            ("EUR.ESTR.OIS:1Y", 0.0245),
            ("EUR.ESTR.OIS:2Y", 0.0235),
            ("EUR.ESTR.OIS:5Y", 0.0230),
            ("GBP.SONIA.OIS:1Y", 0.0440),
            ("GBP.SONIA.OIS:2Y", 0.0420),
            ("GBP.SONIA.OIS:5Y", 0.0400),
            ("FX.SPOT:EURUSD", 1.0850),
            ("FX.SPOT:GBPUSD", 1.2620),
            ("GBPUSD.XCS:1Y", -0.0008),
            ("GBPUSD.XCS:2Y", -0.0010),
            ("GBPUSD.XCS:5Y", -0.0012),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0065),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0085),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0105),
        ])
        .fixing("USD.SOFR", Date::from_ymd(2026, 11, 20)?, 0.0430)
        .fixing("EUR.ESTR", Date::from_ymd(2026, 11, 20)?, 0.0250)
        .fixing("GBP.SONIA", Date::from_ymd(2026, 11, 20)?, 0.0445)
        .build()
}

/// Paired next-business-day snapshot on Monday `2026-11-23` with parallel/steepening moves and new
/// overnight fixings for end-to-end EOD P&L explain testing.
///
/// # Errors
///
/// Propagates internal validation errors if built-in constants fail to parse.
pub fn g10_cross_currency_next_quotes() -> Result<Quotes> {
    let as_of = Date::from_ymd(2026, 11, 23)?;
    let prev_pub = tenorquant_data::Timestamp::new("2026-11-20T17:00:00Z")?;
    let prior = |value: f64| tenorquant_data::Fixing {
        value,
        published: prev_pub.clone(),
        revised: false,
        sequence: None,
    };
    Quotes::builder(as_of)
        .close("LDN_NY_EOD")
        .source("SYNTHETIC")
        .quotes([
            ("USD.SOFR.OIS:1Y", 0.0430),
            ("USD.SOFR.OIS:2Y", 0.0418),
            ("USD.SOFR.OIS:5Y", 0.0405),
            ("EUR.ESTR.OIS:1Y", 0.0242),
            ("EUR.ESTR.OIS:2Y", 0.0232),
            ("EUR.ESTR.OIS:5Y", 0.0228),
            ("GBP.SONIA.OIS:1Y", 0.0444),
            ("GBP.SONIA.OIS:2Y", 0.0425),
            ("GBP.SONIA.OIS:5Y", 0.0406),
            ("FX.SPOT:EURUSD", 1.0890),
            ("FX.SPOT:GBPUSD", 1.2665),
            ("GBPUSD.XCS:1Y", -0.0009),
            ("GBPUSD.XCS:2Y", -0.0011),
            ("GBPUSD.XCS:5Y", -0.0013),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0068),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0089),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0110),
        ])
        .fixing_entry("USD.SOFR", Date::from_ymd(2026, 11, 20)?, prior(0.0430))
        .fixing("USD.SOFR", Date::from_ymd(2026, 11, 23)?, 0.0432)
        .fixing_entry("EUR.ESTR", Date::from_ymd(2026, 11, 20)?, prior(0.0250))
        .fixing("EUR.ESTR", Date::from_ymd(2026, 11, 23)?, 0.0249)
        .fixing_entry("GBP.SONIA", Date::from_ymd(2026, 11, 20)?, prior(0.0445))
        .fixing("GBP.SONIA", Date::from_ymd(2026, 11, 23)?, 0.0446)
        .build()
}

/// Calibrates the standard G10 + credit multi-stage [`Market`] from `quotes`.
///
/// # Errors
///
/// Propagates validation or calibration errors.
pub fn calibrate_g10_market(quotes: &Quotes) -> Result<Market> {
    Market::calibrate(quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("GBP.SONIA.OIS", ["1Y", "2Y", "5Y"])
        .fx_spot("EURUSD")
        .fx_spot("GBPUSD")
        .xcs_curve("GBP.SONIA.OIS", "USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()
}

/// Multi-asset sample derivatives [`Book`] spanning USD/EUR OIS, EUR/USD FX forward, GBP/USD RFR
/// cross-currency swap, and USD ISDA standard CDS, with explicit inception trade date `2026-11-20`.
///
/// # Errors
///
/// Propagates trade validation errors.
pub fn sample_book() -> Result<Book> {
    let inception = Date::from_ymd(2026, 11, 20)?;
    Book::builder()
        .trade(
            Trade::ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y")
                .trade_date(inception)
                .notional(10_000_000.0)
                .fixed_rate(0.0390)
                .pay_fixed(true)
                .desk("RATES")
                .strategy("CARRY")
                .build()?,
        )
        .trade(
            Trade::ois("EUR-OIS-2Y", "EUR.ESTR.OIS", "2Y")
                .trade_date(inception)
                .notional(5_000_000.0)
                .fixed_rate(0.0240)
                .pay_fixed(false)
                .desk("RATES")
                .strategy("RV")
                .build()?,
        )
        .trade(
            Trade::fx_forward("EURUSD-FWD-6M", "EURUSD", "6M")
                .trade_date(inception)
                .base_notional(3_000_000.0)
                .fixed_forward(1.0920)
                .desk("FX")
                .strategy("HEDGE")
                .build()?,
        )
        .trade(
            Trade::cross_currency_swap("GBPUSD-XCS-2Y", "GBP.SONIA.OIS", "USD.SOFR.OIS", "2Y")
                .trade_date(inception)
                .base_notional(4_000_000.0)
                .initial_fx_rate(1.2620)
                .base_spread(-0.0009)
                .pay_base(false)
                .desk("FX")
                .strategy("BASIS")
                .build()?,
        )
        .trade(
            Trade::standard_cds("ACME-CDS-5Y", "ACME.SNRFOR.USD.XR14", "2031-12-20")
                .trade_date(inception)
                .notional(5_000_000.0)
                .coupon(0.01)
                .protection_buyer(true)
                .desk("CREDIT")
                .strategy("MACRO_HEDGE")
                .build()?,
        )
        .build()
}

/// Synthetic single-stock equity and listed index quotes (`USD.SOFR`, `SPX`, `AAPL`, `HSI`, and
/// `HKD` forwards) on `2026-11-20` (`AP05` / `AP06` / `ADR-0021`).
///
/// # Errors
///
/// Propagates internal validation errors if built-in constants fail to parse.
pub fn equity_and_single_stock_quotes() -> Result<Quotes> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    Quotes::builder(as_of)
        .close("NY_EOD")
        .source("SYNTHETIC")
        .quotes([
            ("USD.SOFR.OIS:6M", 0.0430),
            ("USD.SOFR.OIS:1Y", 0.0425),
            ("USD.SOFR.OIS:2Y", 0.0410),
            ("EQ.SPOT:SPX", 5_900.0),
            ("EQ.FWD:SPX:6M", 5_980.0),
            ("EQ.FWD:SPX:1Y", 6_065.0),
            ("EQ.SPOT:AAPL", 225.0),
            ("EQ.FWD:AAPL:6M", 229.2),
            ("EQ.FWD:AAPL:1Y", 233.5),
        ])
        .build()
}

/// Synthetic multi-currency hybrid PRDC & convertible-bond quotes (`USD.SOFR`, `EUR.ESTR`,
/// `JPY.TONA`, `EURUSD`, `USDJPY`, `AAPL`, and `ACME` CDS) on `2026-11-20` (`AP07` / `ADR-0021`).
///
/// # Errors
///
/// Propagates internal validation errors if built-in constants fail to parse.
pub fn hybrid_cross_asset_quotes() -> Result<Quotes> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    Quotes::builder(as_of)
        .close("GLOBAL_EOD")
        .source("SYNTHETIC")
        .quotes([
            ("USD.SOFR.OIS:1Y", 0.0450),
            ("USD.SOFR.OIS:2Y", 0.0440),
            ("USD.SOFR.OIS:5Y", 0.0420),
            ("EUR.ESTR.OIS:1Y", 0.0280),
            ("EUR.ESTR.OIS:2Y", 0.0270),
            ("EUR.ESTR.OIS:5Y", 0.0260),
            ("JPY.TONA.OIS:1Y", 0.0080),
            ("JPY.TONA.OIS:2Y", 0.0100),
            ("JPY.TONA.OIS:5Y", 0.0120),
            ("FX.SPOT:EURUSD", 1.0800),
            ("FX.SPOT:USDJPY", 150.00),
            ("EQ.SPOT:AAPL", 225.00),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0120),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0145),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0165),
        ])
        .build()
}
