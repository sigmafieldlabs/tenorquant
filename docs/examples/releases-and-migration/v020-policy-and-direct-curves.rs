use tenorquant::{
    CurveFrameworkMode, DirectCreditInputKind, DirectRateInputKind,
    FundingPolicyMode, InterpolationMethod, ZeroCompoundingKind, prelude::*,
};

fn fmt_usd(x: f64) -> String {
    let v = if x.abs() < 1e-9 { 0.0 } else { x };
    let sign = if v < 0.0 { "-" } else { "+" };
    let s = format!("{:.2}", v.abs());
    let (int_part, dec_part) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    format!("{sign}{grouped}.{dec_part}")
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("ZERO:USD.DIRECT:1Y", 0.0420),
            ("ZERO:USD.DIRECT:2Y", 0.0410),
            ("ZERO:USD.DIRECT:5Y", 0.0400),
            ("HAZARD:ACME.SNRFOR.USD.XR14:1Y", 0.0110),
            ("HAZARD:ACME.SNRFOR.USD.XR14:3Y", 0.0135),
            ("HAZARD:ACME.SNRFOR.USD.XR14:5Y", 0.0160),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .direct_rate_curve(
            "USD.DIRECT",
            Some("USD".into()),
            true,
            None,
            DirectRateInputKind::ZeroRate,
            ZeroCompoundingKind::Continuous,
            None,
            Some(InterpolationMethod::LinearZeroRate),
            ["1Y", "2Y", "5Y"],
        )
        .direct_credit_curve(
            "ACME.SNRFOR.USD.XR14",
            DirectCreditInputKind::HazardRate,
            0.40,
            None,
            ["1Y", "3Y", "5Y"],
        )
        .build()?;

    let ois_csa = Trade::ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0365)
        .pay_fixed(true)
        .build()?;
    let ois_funded = ois_csa.clone().with_valuation_policy(
        ValuationPolicySpec {
            curve_framework: CurveFrameworkMode::Default,
            funding_mode: FundingPolicyMode::DiscountOnFunding,
            funding_spread: 0.0080,
            ..Default::default()
        },
    );

    let pv_csa = *ois_csa.valuation(&market)?.pv.amount();
    let pv_fnd = *ois_funded.valuation(&market)?.pv.amount();
    println!("CSA-discounted 5Y OIS PV     : {} USD", fmt_usd(pv_csa));
    println!("Treasury-funded (+80bp) PV   : {} USD", fmt_usd(pv_fnd));
    println!(
        "Implied +80bp funding cost   : {} USD",
        fmt_usd(pv_csa - pv_fnd)
    );

    let risk = ois_funded.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
