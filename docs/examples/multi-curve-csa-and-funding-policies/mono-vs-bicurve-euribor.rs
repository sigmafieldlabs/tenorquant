use tenorquant::prelude::*;
use tenorquant::{
    CurveFrameworkMode, InterpolationMethod, TradeEnvelope, TradePayloadSpec,
};

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 12, 12)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("EUR.ESTR.OIS:1Y", 0.0220),
            ("EUR.ESTR.OIS:2Y", 0.0215),
            ("EUR.ESTR.OIS:5Y", 0.0225),
            ("EUR.ESTR.OIS:10Y", 0.0245),
            ("EUR.EURIBOR.6M.IRS:1Y", 0.0248),
            ("EUR.EURIBOR.6M.IRS:2Y", 0.0246),
            ("EUR.EURIBOR.6M.IRS:5Y", 0.0260),
            ("EUR.EURIBOR.6M.IRS:10Y", 0.0282),
        ],
    )?;
    let tenors = ["1Y", "2Y", "5Y", "10Y"];
    let market = Market::calibrate(&quotes)
        .rate_curve("EUR.ESTR.OIS", tenors)
        .ibor_curve(
            "EUR.EURIBOR.6M.IRS",
            tenors,
            None,
            Some(InterpolationMethod::MonotoneConvex),
        )
        .build()?;

    let par_irs = TradeEnvelope::new(
        "EUR-IRS-PAR",
        TradePayloadSpec::IborSwap {
            convention: "EUR.EURIBOR.6M.IRS".into(),
            second_convention: None,
            tenor: "5Y".into(),
            notional: 10_000_000.0,
            fixed_or_spread: Some(0.0260),
            pay_first: true,
            trade_date: None,
        },
    )
    .into_trade()?;

    let itm_bi = TradeEnvelope::new(
        "EUR-IRS-ITM",
        TradePayloadSpec::IborSwap {
            convention: "EUR.EURIBOR.6M.IRS".into(),
            second_convention: None,
            tenor: "5Y".into(),
            notional: 10_000_000.0,
            fixed_or_spread: Some(0.0220),
            pay_first: true,
            trade_date: None,
        },
    )
    .into_trade()?;

    let itm_mono = itm_bi.clone().with_valuation_policy(ValuationPolicySpec {
        curve_framework: CurveFrameworkMode::MonoCurve,
        discount_curve_id: Some("EUR.EURIBOR.6M".into()),
        ..Default::default()
    });

    let raw_par = *par_irs.valuation(&market)?.pv.amount();
    let pv_par = if raw_par.abs() < 1e-8 { 0.0 } else { raw_par };
    let pv_bi = *itm_bi.valuation(&market)?.pv.amount();
    let pv_mono = *itm_mono.valuation(&market)?.pv.amount();
    let bi_risk = itm_bi.risk(&market, RiskOptions::new())?;

    println!("5Y Par IRS (2.60%) : PV {pv_par:+.2} EUR");
    println!("5Y ITM Bi-Curve    : PV {pv_bi:+.2} EUR");
    println!("5Y ITM Mono-Curve  : PV {pv_mono:+.2} EUR");
    println!("{bi_risk}");
    bi_risk.show();
    Ok(())
}
