use tenorquant::prelude::*;

fn fmt_signed(x: f64) -> String {
    let s = format!("{:.2}", x.abs());
    let (i, d) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in i.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    let sign = if x >= 0.0 { "+" } else { "-" };
    format!("{sign}{grouped}.{d}")
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:3Y", 0.0402),
            ("USD.SOFR.OIS:5Y", 0.0392),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0075),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0110),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0145),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "3Y", "5Y"])
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    for (y, lbl) in [(2027, "1Y"), (2029, "3Y"), (2031, "5Y")] {
        let dt = Date::from_ymd(y, 12, 20)?;
        let q_surv =
            market.survival_probability("ACME.SNRFOR.USD.XR14", dt)? * 100.0;
        println!("ACME {lbl} IMM Survival Q(0, {dt}) : {q_surv:.3}%");
    }

    let cds_5y = Trade::standard_cds(
        "ACME-CDS-5Y",
        "ACME.SNRFOR.USD.XR14",
        "2031-12-20",
    )
    .notional(10_000_000.0)
    .coupon(0.0100)
    .recovery_rate(0.40)
    .protection_buyer(true)
    .build()?;
    let val = cds_5y.valuation(&market)?;
    let par_bp = val.par_rate_or_spread.unwrap_or(0.0) * 10_000.0;
    println!(
        "5Y CDS (100bp Cpn) Upfront PV : {} USD | Par {par_bp:.2} bp",
        fmt_signed(*val.pv.amount())
    );
    let risk = cds_5y.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
