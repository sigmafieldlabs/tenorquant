use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::desk_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;

    let book = Book::from_trades([
        Trade::ois("USD-OIS-10Y", "USD.SOFR.OIS", "10Y")
            .notional(20_000_000.0)
            .fixed_rate(0.0398)
            .pay_fixed(false)
            .desk("Rates")
            .build()?,
        Trade::fx_option("EURUSD-CALL-1Y", "EURUSD", "1Y", 1.0900)
            .base_notional(15_000_000.0)
            .call(true)
            .desk("FX Vol")
            .build()?,
        Trade::index_option("SPX-M27-5500P", "CBOE.SPX.OPT", "M27", 5500.0)
            .call(false)
            .contracts(15.0)
            .long(true)
            .desk("Equity Vol")
            .build()?,
        Trade::standard_cds(
            "ACME-CDS-5Y",
            "ACME.SNRFOR.USD.XR14",
            "2031-12-20",
        )
        .notional(15_000_000.0)
        .coupon(0.0100)
        .protection_buyer(false)
        .desk("Credit")
        .build()?,
    ])?;

    let scenarios_json = r#"[
      {
        "name": "Rates +100bp Parallel",
        "mode": "additive",
        "shocks": {
          "USD.SOFR.OIS:*": 0.0100,
          "EUR.ESTR.OIS:*": 0.0100
        }
      },
      {
        "name": "2s10s Bear Steepener",
        "mode": "additive",
        "shocks": {
          "USD.SOFR.OIS:2Y": -0.0025,
          "USD.SOFR.OIS:5Y": 0.0025,
          "USD.SOFR.OIS:10Y": 0.0060
        }
      },
      {
        "name": "Risk-Off Tail Hedge Test",
        "mode": "additive",
        "shocks": {
          "EQ.SPOT:SPX": -600.0,
          "EQ.FWD:SPX:*": -600.0,
          "EQOPT:CBOE.SPX.OPT:*": 0.0600,
          "CDS.ACME.SNRFOR.USD.XR14:*": 0.0075,
          "USD.SOFR.OIS:*": -0.0050
        }
      },
      {
        "name": "USD Rally (-5% EURUSD)",
        "mode": "relative",
        "shocks": {
          "FX.SPOT:EURUSD": -0.0500
        }
      }
    ]"#;

    let report = run_book_scenarios_report(
        &book,
        &market,
        scenarios_json,
        Currency::new("USD")?,
    )?;
    println!("{report}");
    report.show();
    Ok(())
}
