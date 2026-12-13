use tenorquant::prelude::*;
use tenorquant::{
    DirectCreditInputKind, DirectRateInputKind, InterpolationMethod,
    ZeroCompoundingKind, format_shorthand_key,
};

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 12, 15)?;
    let base_pairs = [
        ("ZERO:USD.SCRATCH:1Y", 0.0420),
        ("ZERO:USD.SCRATCH:2Y", 0.0410),
        ("ZERO:USD.SCRATCH:5Y", 0.0400),
        ("ZERO:USD.SCRATCH:10Y", 0.0415),
        ("HAZARD:ACME.SNRFOR.USD.XR14:1Y", 0.0120),
        ("HAZARD:ACME.SNRFOR.USD.XR14:3Y", 0.0140),
        ("HAZARD:ACME.SNRFOR.USD.XR14:5Y", 0.0165),
    ];
    let spec = MarketSpec::new(vec![
        MarketStageSpec::DirectRateCurve {
            curve_id: "USD.SCRATCH".into(),
            currency: Some("USD".into()),
            is_discount_default: true,
            route_index: None,
            input_kind: DirectRateInputKind::ZeroRate,
            compounding: ZeroCompoundingKind::Continuous,
            day_count: Some(DayCount::Act365F),
            interpolation: Some(InterpolationMethod::LinearZeroRate),
            pillars: vec!["1Y".into(), "2Y".into(), "5Y".into(), "10Y".into()],
        },
        MarketStageSpec::DirectCreditCurve {
            credit_id: "ACME.SNRFOR.USD.XR14".into(),
            input_kind: DirectCreditInputKind::HazardRate,
            recovery_rate: 0.40,
            interpolation: Some(InterpolationMethod::LogLinear),
            pillars: vec!["1Y".into(), "3Y".into(), "5Y".into()],
        },
    ]);
    let market =
        Market::calibrate_spec(&Quotes::from_pairs(as_of, base_pairs)?, &spec)?;

    let swap = Trade::ois("SCRATCH-OIS-5Y", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0390)
        .pay_fixed(true)
        .build()?;
    let s_risk = swap.risk(&market, RiskOptions::new())?;
    let aad_5y = s_risk
        .delta
        .values
        .iter()
        .find(|(k, _)| format_shorthand_key(k) == "ZERO:USD.SCRATCH:5Y")
        .map(|(_, &v)| v)
        .unwrap_or(0.0);

    let mut bumped = base_pairs;
    bumped[2].1 += 1e-4;
    let m_bump =
        Market::calibrate_spec(&Quotes::from_pairs(as_of, bumped)?, &spec)?;
    let s_pv = *s_risk.pv.amount();
    let fd_5y = *swap.valuation(&m_bump)?.pv.amount() - s_pv;

    let cds =
        Trade::standard_cds("SCRATCH-CDS-5Y", "ACME.SNRFOR.USD.XR14", "5Y")
            .notional(10_000_000.0)
            .coupon(0.0100)
            .build()?;
    let c_risk = cds.risk(&market, RiskOptions::new())?;
    let haz_5y = c_risk
        .delta
        .values
        .iter()
        .find(|(k, _)| {
            format_shorthand_key(k) == "HAZARD:ACME.SNRFOR.USD.XR14:5Y"
        })
        .map(|(_, &v)| v)
        .unwrap_or(0.0);
    let c_pv = *c_risk.pv.amount();

    println!(
        "Direct OIS 5Y : PV {:+.2} USD | AAD 5Y={:+.2} vs FD={:+.2}",
        s_pv, aad_5y, fd_5y
    );
    println!(
        "Direct CDS 5Y : PV {:+.2} USD | 5Y Hazard Delta={:+.2} USD/bp",
        c_pv, haz_5y
    );
    Ok(())
}
