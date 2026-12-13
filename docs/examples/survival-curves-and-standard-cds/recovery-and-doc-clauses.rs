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
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0180),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0240),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0285),
        ],
    )?;

    let usd = Currency::new("USD")?;
    let mat = Date::from_ymd(2031, 12, 20)?;
    for (rec, tier_lbl) in [(0.40, "Senior 40% R"), (0.20, "Subord 20% R")] {
        let mkt = Market::calibrate(&quotes)
            .rate_curve("USD.SOFR.OIS", ["1Y", "3Y", "5Y"])
            .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, rec)
            .build()?;
        let cds =
            Trade::standard_cds("ACME-5Y", "ACME.SNRFOR.USD.XR14", "2031-12-20")
                .notional(10_000_000.0)
                .coupon(0.0100)
                .recovery_rate(rec)
                .protection_buyer(true)
                .build()?;
        let q5 =
            mkt.survival_probability("ACME.SNRFOR.USD.XR14", mat)? * 100.0;
        let bk_risk =
            Book::from_trades([cds])?.risk(&mkt, usd, RiskOptions::new())?;
        let jtd = bk_risk.total_jump_to_default;
        println!(
            "{tier_lbl} | 5Y Surv {q5:.2}% | Upfront {} | JTD {} USD",
            fmt_signed(*bk_risk.total_pv.amount()),
            fmt_signed(jtd)
        );
    }
    Ok(())
}
