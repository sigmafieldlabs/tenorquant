use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 12, 15)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0400),
            ("USD.SOFR.OIS:2Y", 0.0400),
            ("USD.SOFR.OIS:5Y", 0.0400),
            ("GBP.SONIA.OIS:1Y", 0.0400),
            ("GBP.SONIA.OIS:2Y", 0.0400),
            ("GBP.SONIA.OIS:5Y", 0.0400),
            ("JPY.TONA.OIS:1Y", 0.0085),
            ("JPY.TONA.OIS:2Y", 0.0095),
            ("JPY.TONA.OIS:5Y", 0.0110),
            ("CHF.SARON.OIS:1Y", 0.0120),
            ("CHF.SARON.OIS:2Y", 0.0125),
            ("CHF.SARON.OIS:5Y", 0.0135),
            ("SEK.SIOR.OIS:1Y", 0.0250),
            ("SEK.SIOR.OIS:2Y", 0.0245),
            ("SEK.SIOR.OIS:5Y", 0.0240),
        ],
    )?;

    let tenors = ["1Y", "2Y", "5Y"];
    let market = Market::calibrate(&quotes)
        .allow_provisional(true)
        .rate_curve("USD.SOFR.OIS", tenors)
        .rate_curve("GBP.SONIA.OIS", tenors)
        .rate_curve("JPY.TONA.OIS", tenors)
        .rate_curve("CHF.SARON.OIS", tenors)
        .rate_curve("SEK.SIOR.OIS", tenors)
        .build()?;

    let d5 = Date::from_ymd(2031, 12, 15)?;
    let usd = Currency::new("USD")?;
    let gbp = Currency::new("GBP")?;
    let jpy = Currency::new("JPY")?;
    let z_usd = market.zero_rate(usd, d5, DayCount::Act365F)? * 100.0;
    let z_gbp = market.zero_rate(gbp, d5, DayCount::Act365F)? * 100.0;
    let z_jpy = market.zero_rate(jpy, d5, DayCount::Act365F)? * 100.0;

    let chf_lch = Trade::ois("CHF-LCH-2D", "CHF.SARON.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0120)
        .clearing_profile("LCH.CHF.SARON.OIS")
        .build()?;
    let chf_eux = Trade::ois("CHF-EUX-0D", "CHF.SARON.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0120)
        .clearing_profile("EUREX.CHF.SARON.OIS.0D")
        .build()?;
    let pv_lch = *chf_lch.valuation(&market)?.pv.amount();
    let pv_eux = *chf_eux.valuation(&market)?.pv.amount();

    println!("Calibrated curves : {}", market.curve_ids().join(","));
    println!(
        "5Y zero @ 4% par  : USD={:.4}% | GBP={:.4}% | JPY={:.4}%",
        z_usd, z_gbp, z_jpy
    );
    println!(
        "CHF 5Y CCP lag    : LCH(2D)={:+.2} CHF | Eurex(0D)={:+.2} CHF",
        pv_lch, pv_eux
    );
    Ok(())
}
