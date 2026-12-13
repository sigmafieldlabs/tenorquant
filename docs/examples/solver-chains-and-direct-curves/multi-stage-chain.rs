use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 12, 12)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0430),
            ("USD.SOFR.OIS:2Y", 0.0415),
            ("USD.SOFR.OIS:5Y", 0.0405),
            ("EUR.ESTR.OIS:1Y", 0.0220),
            ("EUR.ESTR.OIS:2Y", 0.0215),
            ("EUR.ESTR.OIS:5Y", 0.0225),
            ("EUR.EURIBOR.6M.IRS:1Y", 0.0248),
            ("EUR.EURIBOR.6M.IRS:2Y", 0.0246),
            ("EUR.EURIBOR.6M.IRS:5Y", 0.0260),
            ("FX.SPOT:EURUSD", 1.0650),
            ("EURUSD.XCS:1Y", -0.0018),
            ("EURUSD.XCS:2Y", -0.0020),
            ("EURUSD.XCS:5Y", -0.0024),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0065),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0082),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0098),
            ("SWAPTION:USD.SOFR.OIS:1Yx2Y", 0.0092),
            ("SWAPTION:USD.SOFR.OIS:1Yx5Y", 0.0085),
        ],
    )?;

    let tenors = ["1Y", "2Y", "5Y"];
    let market = Market::calibrate(&quotes)
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .xcs_curve("EUR.ESTR.OIS", "USD.SOFR.OIS", tenors)
        .swaption_atm_cube(
            "USD.SOFR.OIS",
            ["1Y"],
            ["2Y", "5Y"],
            VolatilityModel::Normal,
        )
        .ibor_curve("EUR.EURIBOR.6M.IRS", tenors, None, None)
        .fx_spot("EURUSD")
        .rate_curve("USD.SOFR.OIS", tenors)
        .rate_curve("EUR.ESTR.OIS", tenors)
        .build()?;

    let rep = market.report();
    println!("{rep}");
    rep.show();
    Ok(())
}
