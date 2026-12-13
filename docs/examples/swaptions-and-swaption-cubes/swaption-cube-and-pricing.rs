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

    let atm_pay =
        Trade::swaption("SWPT-1Yx5Y-ATM-P", "USD.SOFR.OIS", "1Y", "5Y")
            .notional(10_000_000.0)
            .payer(true)
            .build()?;
    let atm_rec =
        Trade::swaption("SWPT-1Yx5Y-ATM-R", "USD.SOFR.OIS", "1Y", "5Y")
            .notional(10_000_000.0)
            .payer(false)
            .build()?;
    let otm_pay =
        Trade::swaption("SWPT-1Yx5Y-410-P", "USD.SOFR.OIS", "1Y", "5Y")
            .notional(10_000_000.0)
            .strike(0.0410)
            .payer(true)
            .build()?;
    let interp =
        Trade::swaption("SWPT-18Mx7Y-ATM", "USD.SOFR.OIS", "18M", "7Y")
            .notional(10_000_000.0)
            .payer(true)
            .build()?;

    let v_pay = atm_pay.valuation(&market)?;
    let v_rec = atm_rec.valuation(&market)?;
    let v_otm = otm_pay.valuation(&market)?;
    let v_int = interp.valuation(&market)?;
    let f_1x5 = v_pay.par_rate_or_spread.unwrap_or(0.0) * 100.0;
    let f_int = v_int.par_rate_or_spread.unwrap_or(0.0);
    let vol_int =
        market.swaption_vol("USD.SOFR.OIS", 1.5, 7.0, f_int, f_int)? * 1e4;

    println!(
        "1Yx5Y fwd par : {f_1x5:.4}% | ATM Payer : ${:.2} | ATM Rec : ${:.2}",
        v_pay.pv.amount(),
        v_rec.pv.amount()
    );
    println!(
        "1Yx5Y 4.10% P : ${:.2} | 18Mx7Y ATM : ${:.2} ({vol_int:.2} bp)",
        v_otm.pv.amount(),
        v_int.pv.amount()
    );
    let risk = otm_pay.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
