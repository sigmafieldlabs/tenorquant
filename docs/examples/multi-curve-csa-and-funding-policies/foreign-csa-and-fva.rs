use tenorquant::prelude::*;
use tenorquant::{
    CurveFrameworkMode, FundingPolicyMode, format_shorthand_key,
};

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 12, 12)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0430),
            ("USD.SOFR.OIS:2Y", 0.0415),
            ("USD.SOFR.OIS:5Y", 0.0405),
            ("USD.SOFR.OIS:10Y", 0.0420),
            ("EUR.ESTR.OIS:1Y", 0.0220),
            ("EUR.ESTR.OIS:2Y", 0.0215),
            ("EUR.ESTR.OIS:5Y", 0.0225),
            ("EUR.ESTR.OIS:10Y", 0.0245),
            ("FX.SPOT:EURUSD", 1.0650),
            ("EURUSD.XCS:1Y", -0.0018),
            ("EURUSD.XCS:2Y", -0.0020),
            ("EURUSD.XCS:5Y", -0.0024),
            ("EURUSD.XCS:10Y", -0.0026),
        ],
    )?;
    let tenors = ["1Y", "2Y", "5Y", "10Y"];
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", tenors)
        .rate_curve("EUR.ESTR.OIS", tenors)
        .fx_spot("EURUSD")
        .xcs_curve("EUR.ESTR.OIS", "USD.SOFR.OIS", tenors)
        .build()?;

    let usd_clean = Trade::ois("USD-5Y-ITM", "USD.SOFR.OIS", "5Y")
        .notional(20_000_000.0)
        .fixed_rate(0.0360)
        .pay_fixed(true)
        .build()?;
    let usd_eur_csa =
        usd_clean.clone().with_valuation_policy(ValuationPolicySpec {
            curve_framework: CurveFrameworkMode::MultiCurveCsa,
            collateral_currency: Some("EUR".into()),
            ..Default::default()
        });
    let usd_exp_fva =
        usd_clean.clone().with_valuation_policy(ValuationPolicySpec {
            funding_mode: FundingPolicyMode::ExplicitFva,
            funding_spread: 0.0080,
            ..Default::default()
        });
    let usd_funded =
        usd_clean.clone().with_valuation_policy(ValuationPolicySpec {
            funding_mode: FundingPolicyMode::DiscountOnFunding,
            funding_spread: 0.0080,
            ..Default::default()
        });

    let pv_usd = *usd_clean.valuation(&market)?.pv.amount();
    let pv_eur_csa = *usd_eur_csa.valuation(&market)?.pv.amount();
    let pv_funded = *usd_funded.valuation(&market)?.pv.amount();
    let fva = usd_exp_fva.valuation(&market)?.fva.unwrap_or(0.0);

    let csa_risk = usd_eur_csa.risk(&market, RiskOptions::new())?;
    let xcs_5y = csa_risk
        .delta
        .values
        .iter()
        .find(|(k, _)| format_shorthand_key(k) == "EURUSD.XCS:5Y")
        .map(|(_, &v)| v)
        .unwrap_or(0.0);

    println!("USD CSA clean PV   : {pv_usd:+.2} USD");
    println!(
        "EUR CSA PV         : {:+.2} USD | EURUSD.XCS:5Y delta {:+.2} USD/bp",
        pv_eur_csa, xcs_5y
    );
    println!(
        "Funded (+80bp) PV  : {pv_funded:+.2} USD | Explicit FVA {fva:+.2} USD"
    );
    Ok(())
}
