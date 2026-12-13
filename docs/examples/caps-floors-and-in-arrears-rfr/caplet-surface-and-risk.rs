use tenorquant::VolatilityModel;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:2Y", 0.0405),
            ("USD.SOFR.OIS:3Y", 0.0398),
            ("USD.SOFR.OIS:5Y", 0.0392),
            ("CAP:USD.SOFR.OIS:1Y:0.04", 0.0072),
            ("CAP:USD.SOFR.OIS:2Y:0.04", 0.0082),
            ("CAP:USD.SOFR.OIS:3Y:0.04", 0.0088),
            ("CAP:USD.SOFR.OIS:5Y:0.04", 0.0092),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "3Y", "5Y"])
        .caplet_surface(
            "USD.SOFR.OIS",
            ["1Y", "2Y", "3Y", "5Y"],
            0.04,
            VolatilityModel::Normal,
        )
        .build()?;

    for yr in [1.0, 2.0, 3.0, 5.0] {
        let vol_bp = market.caplet_vol("USD.SOFR", yr, 0.04)? * 10_000.0;
        println!(
            "Stripped forward caplet normal vol @ T={yr:.1}Y : \
             {vol_bp:.2} bp/yr"
        );
    }

    let cap_5y = Trade::cap("SOFR-CAP-5Y", "USD.SOFR.OIS", "5Y", 0.0400)
        .notional(25_000_000.0)
        .build()?;
    let risk = cap_5y.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
