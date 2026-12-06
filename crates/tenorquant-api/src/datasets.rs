//! Deterministic, zero-I/O synthetic market snapshots and sample books for Rust, Python, and WASM.

use tenorquant_core::Date;

use crate::book::Book;
use crate::market::Market;
use crate::quotes::Quotes;
use crate::trade::Trade;
use crate::{Error, Result, ValidationReport, VolatilityModel};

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

const QUOTES_CSV: &str = "\
instrument,value
USD.SOFR.OIS:3M,0.0442
USD.SOFR.OIS:6M,0.0432
USD.SOFR.OIS:1Y,0.0418
USD.SOFR.OIS:2Y,0.0402
USD.SOFR.OIS:5Y,0.0388
USD.SOFR.OIS:10Y,0.0398
EUR.ESTR.OIS:3M,0.0252
EUR.ESTR.OIS:6M,0.0246
EUR.ESTR.OIS:1Y,0.0238
EUR.ESTR.OIS:2Y,0.0228
EUR.ESTR.OIS:5Y,0.0224
EUR.ESTR.OIS:10Y,0.0236
GBP.SONIA.OIS:1Y,0.0438
GBP.SONIA.OIS:2Y,0.0418
GBP.SONIA.OIS:5Y,0.0396
GBP.SONIA.OIS:10Y,0.0404
JPY.TONA.OIS:1Y,0.0062
JPY.TONA.OIS:2Y,0.0078
JPY.TONA.OIS:5Y,0.0096
JPY.TONA.OIS:10Y,0.0118
FX.SPOT:EURUSD,1.0850
FX.SPOT:GBPUSD,1.2620
FX.SPOT:USDJPY,149.40
GBPUSD.XCS:1Y,-0.0008
GBPUSD.XCS:2Y,-0.0010
GBPUSD.XCS:5Y,-0.0012
SWAPTION:USD.SOFR.OIS:1Yx5Y,0.0086
SWAPTION:USD.SOFR.OIS:2Yx5Y,0.0089
FXOPT:EURUSD:3M:ATM,0.0760
FXOPT:EURUSD:3M:25RR,-0.0065
FXOPT:EURUSD:3M:25BF,0.0022
FXOPT:EURUSD:6M:ATM,0.0805
FXOPT:EURUSD:6M:25RR,-0.0080
FXOPT:EURUSD:6M:25BF,0.0026
FXOPT:EURUSD:1Y:ATM,0.0845
FXOPT:EURUSD:1Y:25RR,-0.0095
FXOPT:EURUSD:1Y:25BF,0.0032
EQ.SPOT:SPX,5900.0
EQ.FWD:SPX:3M,5942.0
EQ.FWD:SPX:6M,5982.0
EQ.FWD:SPX:1Y,6060.0
EQOPT:CBOE.SPX.OPT:H27:5500,0.2240
EQOPT:CBOE.SPX.OPT:H27:5900,0.1720
EQOPT:CBOE.SPX.OPT:H27:6300,0.1460
EQOPT:CBOE.SPX.OPT:M27:5500,0.2280
EQOPT:CBOE.SPX.OPT:M27:5900,0.1790
EQOPT:CBOE.SPX.OPT:M27:6300,0.1540
EQOPT:CBOE.SPX.OPT:Z27:5500,0.2320
EQOPT:CBOE.SPX.OPT:Z27:5900,0.1860
EQOPT:CBOE.SPX.OPT:Z27:6300,0.1630
CDS.ACME.SNRFOR.USD.XR14:1Y,0.0068
CDS.ACME.SNRFOR.USD.XR14:3Y,0.0088
CDS.ACME.SNRFOR.USD.XR14:5Y,0.0108
CDS:EUROTECH.SNRFOR.EUR.MM14:1Y,0.0075
CDS:EUROTECH.SNRFOR.EUR.MM14:5Y,0.0112
FIXING:USD.SOFR:2026-11-20,0.0435
FIXING:EUR.ESTR:2026-11-20,0.0250
FIXING:GBP.SONIA:2026-11-20,0.0442
FIXING:JPY.TONA:2026-11-20,0.0052
";

const NEXT_QUOTES_CSV: &str = "\
instrument,value
USD.SOFR.OIS:3M,0.0445
USD.SOFR.OIS:6M,0.0436
USD.SOFR.OIS:1Y,0.0424
USD.SOFR.OIS:2Y,0.0410
USD.SOFR.OIS:5Y,0.0397
USD.SOFR.OIS:10Y,0.0408
EUR.ESTR.OIS:3M,0.0250
EUR.ESTR.OIS:6M,0.0243
EUR.ESTR.OIS:1Y,0.0235
EUR.ESTR.OIS:2Y,0.0224
EUR.ESTR.OIS:5Y,0.0220
EUR.ESTR.OIS:10Y,0.0232
GBP.SONIA.OIS:1Y,0.0442
GBP.SONIA.OIS:2Y,0.0423
GBP.SONIA.OIS:5Y,0.0402
GBP.SONIA.OIS:10Y,0.0410
JPY.TONA.OIS:1Y,0.0065
JPY.TONA.OIS:2Y,0.0082
JPY.TONA.OIS:5Y,0.0101
JPY.TONA.OIS:10Y,0.0124
FX.SPOT:EURUSD,1.0910
FX.SPOT:GBPUSD,1.2675
FX.SPOT:USDJPY,148.60
GBPUSD.XCS:1Y,-0.0009
GBPUSD.XCS:2Y,-0.0011
GBPUSD.XCS:5Y,-0.0013
SWAPTION:USD.SOFR.OIS:1Yx5Y,0.0089
SWAPTION:USD.SOFR.OIS:2Yx5Y,0.0092
FXOPT:EURUSD:3M:ATM,0.0785
FXOPT:EURUSD:3M:25RR,-0.0060
FXOPT:EURUSD:3M:25BF,0.0023
FXOPT:EURUSD:6M:ATM,0.0825
FXOPT:EURUSD:6M:25RR,-0.0075
FXOPT:EURUSD:6M:25BF,0.0027
FXOPT:EURUSD:1Y:ATM,0.0865
FXOPT:EURUSD:1Y:25RR,-0.0090
FXOPT:EURUSD:1Y:25BF,0.0033
EQ.SPOT:SPX,5958.0
EQ.FWD:SPX:3M,6001.0
EQ.FWD:SPX:6M,6042.0
EQ.FWD:SPX:1Y,6122.0
EQOPT:CBOE.SPX.OPT:H27:5500,0.2190
EQOPT:CBOE.SPX.OPT:H27:5900,0.1680
EQOPT:CBOE.SPX.OPT:H27:6300,0.1430
EQOPT:CBOE.SPX.OPT:M27:5500,0.2230
EQOPT:CBOE.SPX.OPT:M27:5900,0.1750
EQOPT:CBOE.SPX.OPT:M27:6300,0.1510
EQOPT:CBOE.SPX.OPT:Z27:5500,0.2280
EQOPT:CBOE.SPX.OPT:Z27:5900,0.1820
EQOPT:CBOE.SPX.OPT:Z27:6300,0.1600
CDS.ACME.SNRFOR.USD.XR14:1Y,0.0072
CDS.ACME.SNRFOR.USD.XR14:3Y,0.0094
CDS.ACME.SNRFOR.USD.XR14:5Y,0.0115
CDS:EUROTECH.SNRFOR.EUR.MM14:1Y,0.0078
CDS:EUROTECH.SNRFOR.EUR.MM14:5Y,0.0116
FIXING:USD.SOFR:2026-11-20,0.0435
FIXING:USD.SOFR:2026-11-23,0.0436
FIXING:EUR.ESTR:2026-11-20,0.0250
FIXING:EUR.ESTR:2026-11-23,0.0249
FIXING:GBP.SONIA:2026-11-20,0.0442
FIXING:GBP.SONIA:2026-11-23,0.0444
FIXING:JPY.TONA:2026-11-20,0.0052
FIXING:JPY.TONA:2026-11-23,0.0054
";

const TRADES_CSV: &str = "\
id,type,instrument,term,notional,strike_or_rate,side,desk,strategy,trade_date
USD-OIS-2Y,ois,USD.SOFR.OIS,2Y,30000000,0.0378,pay,Rates,Carry,2026-11-20
USD-OIS-5Y,ois,USD.SOFR.OIS,5Y,25000000,0.0365,pay,Rates,Macro,2026-11-20
USD-OIS-10Y,ois,USD.SOFR.OIS,10Y,15000000,0.0418,receive,Rates,Curve,2026-11-20
EUR-OIS-5Y,ois,EUR.ESTR.OIS,5Y,18000000,0.0248,receive,Rates,RV,2026-11-20
GBP-OIS-5Y,ois,GBP.SONIA.OIS,5Y,12000000,0.0378,pay,Rates,Macro,2026-11-20
JPY-OIS-5Y,ois,JPY.TONA.OIS,5Y,2000000000,0.0080,pay,Rates,Macro,2026-11-20
USD-SWPT-1Yx5Y,swaption,USD.SOFR.OIS,1Yx5Y,15000000,0.0385,payer,Rates,Vol,2026-11-20
EURUSD-FWD-6M,fx_forward,EURUSD,6M,15000000,1.0760,long,FX & Basis,Macro,2026-11-20
USDJPY-FWD-6M,fx_forward,USDJPY,6M,-10000000,147.90,short,FX & Basis,Hedge,2026-11-20
GBPUSD-XCS-5Y,xcs,GBP.SONIA.OIS/USD.SOFR.OIS,5Y,12000000,-0.0004,receive,FX & Basis,Basis,2026-11-20
EURUSD-CALL-6M,fx_option,EURUSD,6M,15000000,1.0850,call,FX & Basis,Smile,2026-11-20
EURUSD-PUT-1Y,fx_option,EURUSD,1Y,12000000,1.0700,put,FX & Basis,Tail,2026-11-20
SPX-FWD-6M,index_forward,SPX,6M,35,5880.0,long,Equity Vol,Delta1,2026-11-20
SPX-H27-5900C,index_option,CBOE.SPX.OPT,H27,20,5900.0,call,Equity Vol,Convexity,2026-11-20
SPX-H27-5500P,index_option,CBOE.SPX.OPT,H27,-20,5500.0,short_put,Equity Vol,Skew,2026-11-20
SPX-M27-5900C,index_option,CBOE.SPX.OPT,M27,22,5900.0,call,Equity Vol,Convexity,2026-11-20
SPX-Z27-5500P,index_option,CBOE.SPX.OPT,Z27,15,5500.0,put,Equity Vol,Tail,2026-11-20
ACME-CDS-3Y,cds,ACME.SNRFOR.USD.XR14,2029-12-20,12000000,0.0100,sell_protection,Credit,Curve,2026-11-20
ACME-CDS-5Y,cds,ACME.SNRFOR.USD.XR14,2031-12-20,25000000,0.0100,buy_protection,Credit,Hedge,2026-11-20
EURO-CDS-5Y,cds,EUROTECH.SNRFOR.EUR.MM14,2031-12-20,15000000,0.0100,buy_protection,Credit,Macro,2026-11-20
";

/// Returns a bundled CSV dataset text by filename (`"quotes.csv"`, `"next_quotes.csv"`, `"trades.csv"`).
///
/// # Errors
///
/// Returns [`Error::Validation`] if `name` is unknown.
pub fn file(name: &str) -> Result<&'static str> {
    match name {
        "quotes.csv" => Ok(QUOTES_CSV),
        "next_quotes.csv" => Ok(NEXT_QUOTES_CSV),
        "trades.csv" => Ok(TRADES_CSV),
        other => {
            let mut report = ValidationReport::new();
            report.push(
                "name",
                format!(
                    "unknown bundled dataset file {other:?}; expected quotes.csv, next_quotes.csv, or trades.csv"
                ),
            );
            Err(Error::Validation(report))
        }
    }
}

/// Multi-asset desk quotes (`quotes.csv`) on Friday `2026-11-20` spanning G10 RFR curves, FX spot,
/// cross-currency basis, swaption vols, `EUR/USD` SABR smile quotes, `SPX` listed option chains,
/// and USD/EUR ISDA credit spreads.
///
/// # Errors
///
/// Propagates internal CSV validation errors if built-in constants fail to parse.
pub fn desk_quotes() -> Result<Quotes> {
    Quotes::from_csv_shorthand(Date::from_ymd(2026, 11, 20)?, QUOTES_CSV)
}

/// Paired next-business-day multi-asset desk quotes (`next_quotes.csv`) on Monday `2026-11-23`.
///
/// # Errors
///
/// Propagates internal CSV validation errors if built-in constants fail to parse.
pub fn desk_next_quotes() -> Result<Quotes> {
    Quotes::from_csv_shorthand(Date::from_ymd(2026, 11, 23)?, NEXT_QUOTES_CSV)
}

/// Calibrates the full multi-asset desk [`Market`] (G10 RFR curves, FX spots, cross-currency
/// basis, `USD` swaption cube, `EUR/USD` SABR smile surface, `SPX` dividend & SSVI option surface,
/// and `USD`/`EUR` ISDA credit survival curves).
///
/// # Errors
///
/// Propagates validation or calibration errors.
pub fn calibrate_desk_market(quotes: &Quotes) -> Result<Market> {
    Market::calibrate(quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y", "5Y", "10Y"])
        .rate_curve("EUR.ESTR.OIS", ["3M", "6M", "1Y", "2Y", "5Y", "10Y"])
        .rate_curve("GBP.SONIA.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .rate_curve("JPY.TONA.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .fx_spot("EURUSD")
        .fx_spot("GBPUSD")
        .fx_spot("USDJPY")
        .xcs_curve("GBP.SONIA.OIS", "USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .cds_curve("EUROTECH.SNRFOR.EUR.MM14", ["1Y", "5Y"], 0.01, 0.40)
        .swaption_atm_cube(
            "USD.SOFR.OIS",
            ["1Y", "2Y"],
            ["5Y"],
            VolatilityModel::Normal,
        )
        .fx_vol_surface("EURUSD", ["3M", "6M", "1Y"])
        .equity_spot("SPX")
        .equity_dividend_curve("SPX", ["3M", "6M", "1Y"])
        .equity_ssvi_surface(
            "CBOE.SPX.OPT",
            ["H27", "M27", "Z27"],
            [5500.0, 5900.0, 6300.0],
        )
        .build()
}

/// Loads the bundled 20-trade multi-desk derivatives [`Book`] (`trades.csv`) across Rates,
/// FX & Basis, Equity Vol, and Credit desks.
///
/// # Errors
///
/// Propagates CSV or trade validation errors.
pub fn desk_book() -> Result<Book> {
    Book::from_csv(TRADES_CSV)
}
