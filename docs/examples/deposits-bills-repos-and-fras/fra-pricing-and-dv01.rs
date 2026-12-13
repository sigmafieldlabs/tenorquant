use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0435),
            ("USD.SOFR.OIS:6M", 0.0422),
            ("USD.SOFR.OIS:1Y", 0.0405),
            ("USD.SOFR.OIS:2Y", 0.0390),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y"])
        .build()?;

    let fra_3x6 = Trade::fra("FRA-3X6", "USD.SOFR.OIS", "3M", "3M")
        .notional(25_000_000.0)
        .fixed_rate(0.0390)
        .build()?;
    let val_3x6 = fra_3x6.valuation(&market)?;
    let par_3x6 = val_3x6.par_rate_or_spread.unwrap_or(0.0) * 100.0;

    let fra_6x12 = Trade::fra("FRA-6X12", "USD.SOFR.OIS", "6M", "6M")
        .notional(25_000_000.0)
        .build()?;
    let val_6x12 = fra_6x12.valuation(&market)?;
    let par_6x12 = val_6x12.par_rate_or_spread.unwrap_or(0.0) * 100.0;
    let pv_6x12 = if val_6x12.pv.amount().abs() < 1e-9 {
        0.0
    } else {
        *val_6x12.pv.amount()
    };

    println!(
        "3x6 FRA (3.90% K) : PV {:+.2} USD | Par fwd {par_3x6:.4}%",
        *val_3x6.pv.amount()
    );
    println!(
        "6x12 FRA (at par) : PV {pv_6x12:+.2} USD | Par fwd {par_6x12:.4}%"
    );
    let risk = fra_3x6.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
