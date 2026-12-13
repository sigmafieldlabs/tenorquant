use tenorquant::VolatilityModel;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:2Y", 0.0405),
            ("USD.SOFR.OIS:5Y", 0.0392),
            ("USD.SOFR.OIS:10Y", 0.0400),
            ("USD.SOFR.OIS:15Y", 0.0410),
            ("SWAPTION:USD.SOFR.OIS:1Yx10Y", 0.0085),
            ("SWAPTION:USD.SOFR.OIS:2Yx10Y", 0.0088),
            ("SWAPTION:USD.SOFR.OIS:5Yx10Y", 0.0090),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y", "15Y"])
        .swaption_atm_cube(
            "USD.SOFR.OIS",
            ["1Y", "2Y", "5Y"],
            ["10Y"],
            VolatilityModel::Normal,
        )
        .build()?;

    let ois_5y = Trade::ois("SOFR-5Y", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .build()?;
    let ois_par =
        ois_5y.valuation(&market)?.par_rate_or_spread.unwrap_or(0.0) * 100.0;

    let cms_par_trade =
        Trade::cms_swap("CMS-5Y-10Y-PAR", "USD.SOFR.OIS", "5Y", "10Y")
            .notional(10_000_000.0)
            .pay_cms(false)
            .build()?;
    let cms_par = cms_par_trade
        .valuation(&market)?
        .par_rate_or_spread
        .unwrap_or(0.0)
        * 100.0;

    let cms_itm =
        Trade::cms_swap("CMS-5Y-10Y-REC", "USD.SOFR.OIS", "5Y", "10Y")
            .notional(10_000_000.0)
            .fixed_rate(0.0392)
            .pay_cms(false)
            .build()?;
    let risk = cms_itm.risk(&market, RiskOptions::new())?;
    let wedge_bp = (cms_par - ois_par) * 100.0;

    println!("5Y SOFR OIS par rate         : {ois_par:.4}%");
    println!("5Y Swap receiving 10Y CMS    : {cms_par:.4}% (par fixed rate)");
    println!("10Y CMS vs 5Y OIS pickup     : {wedge_bp:+.2} bp");
    println!("{risk}");
    risk.show();
    Ok(())
}
