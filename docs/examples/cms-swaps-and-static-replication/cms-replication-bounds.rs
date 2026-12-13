use tenorquant::VolatilityModel;
use tenorquant::prelude::*;
use tenorquant::rates::CmsReplicationConfig;

fn build_market(vol_bp: f64) -> Result<Market> {
    let v = vol_bp / 10_000.0;
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let q = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0400),
            ("USD.SOFR.OIS:2Y", 0.0400),
            ("USD.SOFR.OIS:5Y", 0.0400),
            ("USD.SOFR.OIS:10Y", 0.0400),
            ("USD.SOFR.OIS:15Y", 0.0400),
            ("SWAPTION:USD.SOFR.OIS:1Yx10Y", v),
            ("SWAPTION:USD.SOFR.OIS:2Yx10Y", v),
            ("SWAPTION:USD.SOFR.OIS:5Yx10Y", v),
        ],
    )?;
    Market::calibrate(&q)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y", "15Y"])
        .swaption_atm_cube(
            "USD.SOFR.OIS",
            ["1Y", "2Y", "5Y"],
            ["10Y"],
            VolatilityModel::Normal,
        )
        .build()
}

fn main() -> Result<()> {
    let mkt_low = build_market(45.0)?;
    let mkt_high = build_market(110.0)?;

    let cms_std = Trade::cms_swap("CMS-STD", "USD.SOFR.OIS", "5Y", "10Y")
        .notional(10_000_000.0)
        .pay_cms(false)
        .replication(CmsReplicationConfig {
            lower_strike: -0.02,
            upper_strike: 0.20,
            quadrature_intervals: 120,
        })
        .build()?;
    let cms_tight = Trade::cms_swap("CMS-TIGHT", "USD.SOFR.OIS", "5Y", "10Y")
        .notional(10_000_000.0)
        .pay_cms(false)
        .replication(CmsReplicationConfig {
            lower_strike: 0.02,
            upper_strike: 0.06,
            quadrature_intervals: 40,
        })
        .build()?;

    let par_low =
        cms_std.valuation(&mkt_low)?.par_rate_or_spread.unwrap_or(0.0) * 100.0;
    let par_high = cms_std
        .valuation(&mkt_high)?
        .par_rate_or_spread
        .unwrap_or(0.0)
        * 100.0;
    let par_tight = cms_tight
        .valuation(&mkt_high)?
        .par_rate_or_spread
        .unwrap_or(0.0)
        * 100.0;
    let trunc_bp = (par_tight - par_high) * 100.0;

    println!("Flat 4.00% curve | CMS par @  45bp vol : {par_low:.4}%");
    println!("Flat 4.00% curve | CMS par @ 110bp vol : {par_high:.4}%");
    println!(
        "Truncated [2%, 6%] wing par @ 110bp    : {par_tight:.4}% \
         ({trunc_bp:+.2} bp)"
    );
    Ok(())
}
