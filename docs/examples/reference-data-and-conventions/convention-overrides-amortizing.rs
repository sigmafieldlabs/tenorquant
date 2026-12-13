use tenorquant::prelude::*;
use tenorquant::rates::CompoundingMethod;
use tenorquant::{ConventionOverridesSpec, NotionalProfileSpec};

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 12, 15)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:2Y", 0.0410),
            ("USD.SOFR.OIS:5Y", 0.0405),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .build()?;

    let bullet = Trade::ois("CORP-5Y", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0350)
        .pay_fixed(true)
        .build()?;
    let amort = bullet
        .clone()
        .with_convention_overrides(ConventionOverridesSpec {
            fixed_frequency: Some(Frequency::Quarterly),
            fixed_day_count: Some(DayCount::Thirty360BondBasis),
            rfr_method: Some(CompoundingMethod::Averaging),
            lookback_days: Some(2),
            lockout_days: Some(2),
            notional_profile: Some(NotionalProfileSpec::LinearAmortizing {
                final_notional: 2_000_000.0,
            }),
            ..Default::default()
        });

    let b_risk = bullet.risk(&market, RiskOptions::new())?;
    let a_risk = amort.risk(&market, RiskOptions::new())?;
    let b_dv01: f64 = b_risk.delta.values.values().sum();
    let a_dv01: f64 = a_risk.delta.values.values().sum();
    let b_pv = *b_risk.pv.amount();
    let a_pv = *a_risk.pv.amount();

    println!("Bullet 10M     : PV {b_pv:+.2} USD | DV01 {b_dv01:+.2} USD/bp");
    println!("Amort 10M->2M  : PV {a_pv:+.2} USD | DV01 {a_dv01:+.2} USD/bp");
    println!("{a_risk}");
    a_risk.show();
    Ok(())
}
