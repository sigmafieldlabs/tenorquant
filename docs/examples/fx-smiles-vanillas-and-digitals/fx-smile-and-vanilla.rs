use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0432),
            ("USD.SOFR.OIS:1Y", 0.0418),
            ("EUR.ESTR.OIS:6M", 0.0246),
            ("EUR.ESTR.OIS:1Y", 0.0238),
            ("FX.SPOT:EURUSD", 1.0850),
            ("FXOPT:EURUSD:6M:ATM", 0.0805),
            ("FXOPT:EURUSD:6M:25RR", -0.0080),
            ("FXOPT:EURUSD:6M:25BF", 0.0026),
            ("FXOPT:EURUSD:1Y:ATM", 0.0845),
            ("FXOPT:EURUSD:1Y:25RR", -0.0095),
            ("FXOPT:EURUSD:1Y:25BF", 0.0032),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y"])
        .rate_curve("EUR.ESTR.OIS", ["6M", "1Y"])
        .fx_spot("EURUSD")
        .fx_vol_surface("EURUSD", ["6M", "1Y"])
        .build()?;

    let exp = Date::from_ymd(2027, 5, 20)?;
    for k in [1.0400, 1.0850, 1.1400] {
        let vol = market.fx_vol("EURUSD", exp, k)? * 100.0;
        println!("6M EURUSD Implied Vol @ K={k:.4} : {vol:.3}%");
    }

    let call_6m = Trade::fx_option("EURUSD-CALL-6M", "EURUSD", "6M", 1.1000)
        .base_notional(10_000_000.0)
        .call(true)
        .build()?;
    let risk = call_6m.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
