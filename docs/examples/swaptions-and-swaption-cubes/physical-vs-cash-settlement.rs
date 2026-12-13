use tenorquant::format_shorthand_key;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0418),
            ("USD.SOFR.OIS:2Y", 0.0402),
            ("USD.SOFR.OIS:5Y", 0.0388),
            ("USD.SOFR.OIS:10Y", 0.0398),
            ("USD.SOFR.OIS:15Y", 0.0406),
            ("SWAPTION:USD.SOFR.OIS:1Yx5Y", 0.0086),
            ("SWAPTION:USD.SOFR.OIS:1Yx10Y", 0.0082),
            ("SWAPTION:USD.SOFR.OIS:2Yx5Y", 0.0089),
            ("SWAPTION:USD.SOFR.OIS:2Yx10Y", 0.0085),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y", "15Y"])
        .swaption_atm_cube(
            "USD.SOFR.OIS",
            ["1Y", "2Y"],
            ["5Y", "10Y"],
            VolatilityModel::Normal,
        )
        .build()?;

    let modes = [
        ("Physical                 ", SwaptionSettlement::Physical),
        (
            "Collateralized cash (T+2)",
            SwaptionSettlement::CollateralizedCashPrice {
                settlement_lag_days: 2,
            },
        ),
        (
            "Par-yield curve     (T+2)",
            SwaptionSettlement::ParYieldCurve {
                settlement_lag_days: 2,
            },
        ),
    ];
    let hdr = concat!(
        "Settlement convention     |      PV (USD) | Rate DV01/bp",
        " |  Vol Vega/bp"
    );
    println!("{hdr}");
    println!("{}", "-".repeat(hdr.len()));

    for (label, settlement) in modes {
        let sw =
            Trade::swaption("SWPT-2Yx10Y", "USD.SOFR.OIS", "2Y", "10Y")
                .notional(25_000_000.0)
                .strike(0.0380)
                .payer(true)
                .settlement(settlement)
                .build()?;
        let rsk = sw.risk(&market, RiskOptions::new())?;
        let mut dv01 = 0.0_f64;
        let mut vega = 0.0_f64;
        for (k, &v) in &rsk.delta.values {
            let s = format_shorthand_key(k);
            if s.starts_with("USD.") {
                dv01 += v;
            }
            if s.starts_with("SWAPTION:") {
                vega += v;
            }
        }
        println!(
            "{label} | ${:12.2} | ${dv01:+11.2} | ${vega:+11.2}",
            rsk.pv.amount()
        );
    }
    Ok(())
}
